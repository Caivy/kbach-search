//! Watches the search locations while the app runs, so new, edited, renamed and deleted files
//! reach the index without a restart. `ReadDirectoryChangesW` reports changes anywhere under a
//! directory and needs no administrator rights. Each settled batch of changed paths updates
//! just those paths; programs write logs all the time, so a change must cost what it touches,
//! not a walk of the drive.
use kbach_search::debug;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::{
            CreateFileW, GetFileAttributesW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
        },
        System::IO::CancelIoEx,
    },
};

/// How long changes must stop before their paths are updated: a copy or a save is many changes.
const QUIET: Duration = Duration::from_secs(1);
/// Programs write logs without pause; changes elsewhere still wait no longer than this.
const LONGEST_WAIT: Duration = Duration::from_secs(4);

/// A search location's id, root and excluded folders.
pub type Root = (String, PathBuf, Vec<PathBuf>);

/// What changed since the last batch: paths relative to each location's root, by location id.
/// `lost` when Windows had more changes than it could report, so only a full index run is sure
/// to catch them.
#[derive(Default, Debug)]
pub struct Changes {
    pub paths: BTreeMap<String, BTreeSet<PathBuf>>,
    pub lost: bool,
}

/// One read's worth of changes from one location; `None` when the changes were lost.
type Report = (String, Option<Vec<PathBuf>>);

struct Watch {
    roots: Vec<Root>,
    stop: Arc<AtomicBool>,
    handles: Vec<isize>,
}

static CURRENT: Mutex<Option<Watch>> = Mutex::new(None);

/// Watches these roots and calls `changed` once their changes settle. A call with the same roots
/// keeps the running watch; other roots replace it, and no roots stop it.
pub fn watch(roots: Vec<Root>, changed: impl Fn(Changes) + Send + 'static) {
    let Ok(mut current) = CURRENT.lock() else {
        return;
    };
    if current.as_ref().is_some_and(|w| w.roots == roots) {
        return;
    }
    if let Some(old) = current.take() {
        old.stop.store(true, Ordering::Relaxed);
        for handle in old.handles {
            // The reading thread closes its own handle once its read returns.
            unsafe {
                let _ = CancelIoEx(HANDLE(handle as *mut _), None);
            }
        }
    }
    if roots.is_empty() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (changes, settled) = mpsc::channel();
    let mut handles = Vec::new();
    for (id, root, excluded) in &roots {
        let handle = match unsafe {
            CreateFileW(
                &HSTRING::from(root.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        } {
            Ok(handle) => handle.0 as isize,
            Err(error) => {
                debug::log(&format!("watch: cannot watch {}: {error}", root.display()));
                continue;
            }
        };
        handles.push(handle);
        let (id, root, excluded) = (id.clone(), root.clone(), excluded.clone());
        let (stop, changes) = (stop.clone(), changes.clone());
        debug::spawn("watch", move || {
            read(handle, &id, &root, &excluded, &stop, &changes)
        });
    }
    drop(changes);
    debug::log(&format!("watch: watching {} locations", handles.len()));
    debug::spawn("watch-settle", move || settle(&settled, changed));
    *current = Some(Watch {
        roots,
        stop,
        handles,
    });
}

/// Reads change records until stopped, sending the indexed paths each read reports. Changes the
/// buffer could not hold arrive as an empty read, and are sent as lost.
fn read(
    handle: isize,
    id: &str,
    root: &Path,
    excluded: &[PathBuf],
    stop: &AtomicBool,
    changes: &mpsc::Sender<Report>,
) {
    let handle = HANDLE(handle as *mut _);
    // DWORD-aligned, as the records are.
    let mut buffer = vec![0u32; 16 * 1024];
    while !stop.load(Ordering::Relaxed) {
        let mut bytes = 0u32;
        let read = unsafe {
            ReadDirectoryChangesW(
                handle,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 4) as u32,
                true,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE,
                Some(&mut bytes),
                None,
                None,
            )
        };
        if let Err(error) = read {
            if !stop.load(Ordering::Relaxed) {
                debug::log(&format!(
                    "watch: stopped watching {}: {error}",
                    root.display()
                ));
            }
            break;
        }
        let bytes = bytes as usize;
        let records = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), bytes) };
        let report = if bytes == 0 {
            None
        } else {
            let paths: Vec<PathBuf> = changed_paths(records)
                .filter(|rel| indexed(root, &root.join(rel), excluded))
                .collect();
            if paths.is_empty() {
                continue;
            }
            Some(paths)
        };
        let _ = changes.send((id.to_string(), report));
    }
    unsafe {
        let _ = CloseHandle(handle);
    }
}

/// The paths, relative to the watched root, in a buffer of `FILE_NOTIFY_INFORMATION` records.
fn changed_paths(records: &[u8]) -> impl Iterator<Item = PathBuf> + '_ {
    let mut offset = Some(0usize);
    std::iter::from_fn(move || {
        let at = offset?;
        let field = |i: usize| -> Option<u32> {
            Some(u32::from_ne_bytes(
                records.get(at + i..at + i + 4)?.try_into().ok()?,
            ))
        };
        let next = field(0)? as usize;
        let length = field(8)? as usize;
        let name = records.get(at + 12..at + 12 + length)?;
        offset = (next != 0).then_some(at + next);
        let wide: Vec<u16> = name
            .chunks_exact(2)
            .map(|c| u16::from_ne_bytes([c[0], c[1]]))
            .collect();
        Some(PathBuf::from(String::from_utf16_lossy(&wide)))
    })
}

/// Whether a scan would list this path: not under an excluded folder, and neither it nor a
/// folder above it hidden or a system file. A path that no longer exists counts: it was deleted.
fn indexed(root: &Path, path: &Path, excluded: &[PathBuf]) -> bool {
    path.ancestors()
        .take_while(|a| *a != root && a.starts_with(root))
        .all(|a| !kbach_core::scan::is_excluded(a, root, excluded) && !hidden(a))
}

fn hidden(path: &Path) -> bool {
    let attributes = unsafe { GetFileAttributesW(&HSTRING::from(path.as_os_str())) };
    attributes != INVALID_FILE_ATTRIBUTES && attributes & 6 != 0
}

/// Hands `changed` each burst of changes, once they have paused for `QUIET` or have kept
/// coming for `LONGEST_WAIT`. Ends when every reading thread has stopped.
fn settle(reports: &mpsc::Receiver<Report>, changed: impl Fn(Changes)) {
    let add = |batch: &mut Changes, (id, paths): Report| match paths {
        Some(paths) => batch.paths.entry(id).or_default().extend(paths),
        None => batch.lost = true,
    };
    while let Ok(report) = reports.recv() {
        let first = Instant::now();
        let mut batch = Changes::default();
        add(&mut batch, report);
        loop {
            match reports.recv_timeout(QUIET) {
                Ok(report) => {
                    add(&mut batch, report);
                    if first.elapsed() >= LONGEST_WAIT {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        changed(batch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(next: u32, name: &str) -> Vec<u8> {
        let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_ne_bytes).collect();
        let mut out = Vec::new();
        out.extend(next.to_ne_bytes());
        out.extend(1u32.to_ne_bytes());
        out.extend((wide.len() as u32).to_ne_bytes());
        out.extend(wide);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    #[test]
    fn change_records_give_their_relative_paths() {
        let name = r"Telegram Desktop\URecorder.m4a";
        let mut buffer = record(record(0, name).len() as u32, name);
        buffer.extend(record(0, "notes.txt"));
        let paths: Vec<PathBuf> = changed_paths(&buffer).collect();
        assert_eq!(
            paths,
            [
                PathBuf::from(r"Telegram Desktop\URecorder.m4a"),
                PathBuf::from("notes.txt")
            ]
        );
    }

    #[test]
    fn changes_under_excluded_folders_are_ignored() {
        let root = Path::new(r"C:\");
        let excluded = kbach_core::config::default_excluded();
        assert!(!indexed(
            root,
            &root.join(r"Users\Admin\AppData\Local\x.log"),
            &excluded
        ));
        assert!(!indexed(
            root,
            &root.join(r"Code\app\node_modules\pkg\index.js"),
            &excluded
        ));
        assert!(indexed(
            root,
            &root.join(r"kbach-watch-test\gone.m4a"),
            &excluded
        ));
    }
}
