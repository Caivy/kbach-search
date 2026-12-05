//! The meaning-search model is an optional download, not part of the installer. Its files are
//! pinned by URL, size and SHA-256; each downloads to `<name>.part` (resumed after a cancel or a
//! dropped connection) and is renamed into place only once its hash matches. App updates download
//! their installer the same way.
use crate::scan::Cancelled;
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedFile {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// Granite R1 107m at the revision the bakeoff measured; the same pins as `packaging/windows/inputs.txt` used to bundle.
pub fn granite_r1_files() -> Vec<PinnedFile> {
    const REPO: &str = "https://huggingface.co/gety-ai/granite-embedding-107m-multilingual-onnx/resolve/4713bc4053d578f45e263e5857262b69f1f4296f";
    vec![
        PinnedFile {
            name: "model.onnx".into(),
            url: format!("{REPO}/onnx/model.onnx"),
            sha256: "c43a57d8fea11ef50f7bc26a3b71bc3f8128f0d38365d4bf3778f730657e5715".into(),
            size: 427_531_801,
        },
        PinnedFile {
            name: "tokenizer.json".into(),
            url: format!("{REPO}/tokenizer.json"),
            sha256: "14917dd757b81bc44d4af6b028367351702656670c1954e055dabdfcf21593cf".into(),
            size: 17_082_798,
        },
    ]
}

pub fn total_size(files: &[PinnedFile]) -> u64 {
    files.iter().map(|f| f.size).sum()
}

/// Every file is in place at its pinned size. Files are only renamed into place after their hash
/// matched, so the size is enough to tell a finished download from a missing one.
pub fn is_installed(dir: &Path, files: &[PinnedFile]) -> bool {
    files
        .iter()
        .all(|f| std::fs::metadata(dir.join(&f.name)).is_ok_and(|m| m.len() == f.size))
}

/// Downloads every missing file into `dir`. `progress(done, total)` reports bytes across all files.
/// A cancel returns [`Cancelled`] and keeps the partial file for the next attempt.
pub fn download(
    dir: &Path,
    files: &[PinnedFile],
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let total = total_size(files);
    let mut before = 0;
    for file in files {
        let target = dir.join(&file.name);
        if std::fs::metadata(&target).is_ok_and(|m| m.len() == file.size) {
            before += file.size;
            progress(before, total);
            continue;
        }
        let part = dir.join(format!("{}.part", file.name));
        if std::fs::metadata(&part).is_ok_and(|m| m.len() > file.size) {
            std::fs::remove_file(&part)?;
        }
        if !std::fs::metadata(&part).is_ok_and(|m| m.len() == file.size) {
            fetch(&file.url, &part, file.size, cancel, |got| {
                progress(before + got, total)
            })?;
        }
        let actual = sha256_file(&part)?;
        if !actual.eq_ignore_ascii_case(&file.sha256) {
            let _ = std::fs::remove_file(&part);
            bail!(
                "{} failed its checksum (got {actual}); try the download again",
                file.name
            );
        }
        std::fs::rename(&part, &target)
            .with_context(|| format!("move {} into place", file.name))?;
        before += file.size;
        progress(before, total);
    }
    Ok(())
}

/// Deletes the downloaded files, any partial ones, and the folder once it is empty.
pub fn remove(dir: &Path, files: &[PinnedFile]) -> Result<()> {
    for file in files {
        for path in [
            dir.join(&file.name),
            dir.join(format!("{}.part", file.name)),
        ] {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("delete {}", path.display())),
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Windows 10 and later ship curl.exe, which brings TLS, proxies' CONNECT, redirects and resume
/// without a Rust HTTP stack in the app.
fn curl() -> PathBuf {
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let path = PathBuf::from(root).join("System32").join("curl.exe");
        if path.exists() {
            return path;
        }
    }
    PathBuf::from("curl")
}

/// A curl.exe command that opens no console window.
pub fn curl_command() -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(curl());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn fetch(
    url: &str,
    part: &Path,
    size: u64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<()> {
    let mut command = curl_command();
    command
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto-redir", "=https", "--max-filesize"])
        .arg(size.to_string())
        .args([
            "--retry",
            "3",
            "--retry-delay",
            "2",
            "--connect-timeout",
            "30",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
        ])
        .args(["--continue-at", "-", "--output"])
        .arg(part)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn().context("start curl.exe for the download")?;
    let mut stderr = child.stderr.take();
    let error = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_string(&mut text);
        }
        text
    });
    let size = || std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Cancelled.into());
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        progress(size());
        std::thread::sleep(Duration::from_millis(200));
    };
    progress(size());
    let error = error.join().unwrap_or_default();
    if !status.success() {
        bail!(
            "download failed: {}",
            error
                .trim()
                .lines()
                .last()
                .unwrap_or("curl exited with an error")
        );
    }
    Ok(())
}

/// The file's SHA-256 in lowercase hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file served from disk through curl's file:// support, pinned like the real model.
    fn served(dir: &Path, name: &str, bytes: &[u8]) -> PinnedFile {
        let source = dir.join(format!("source-{name}"));
        std::fs::write(&source, bytes).unwrap();
        let path = source.to_string_lossy().replace('\\', "/");
        PinnedFile {
            name: name.into(),
            url: format!("file:///{}", path.trim_start_matches('/')),
            sha256: sha256_file(&source).unwrap(),
            size: bytes.len() as u64,
        }
    }

    #[test]
    fn downloads_verifies_and_reports_every_byte() {
        let tmp = tempfile::tempdir().unwrap();
        let files = vec![
            served(tmp.path(), "model.onnx", &vec![7u8; 300_000]),
            served(tmp.path(), "tokenizer.json", b"{\"tokens\": []}"),
        ];
        let dir = tmp.path().join("models");
        assert!(!is_installed(&dir, &files));
        let mut last = (0, 0);
        download(&dir, &files, &AtomicBool::new(false), |d, t| last = (d, t)).unwrap();
        assert!(is_installed(&dir, &files));
        assert_eq!(last, (total_size(&files), total_size(&files)));
        assert!(!dir.join("model.onnx.part").exists());

        remove(&dir, &files).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn a_partial_file_resumes() {
        let tmp = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let files = vec![served(tmp.path(), "model.onnx", &bytes)];
        let dir = tmp.path().join("models");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.onnx.part"), &bytes[..50_000]).unwrap();
        download(&dir, &files, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(std::fs::read(dir.join("model.onnx")).unwrap(), bytes);
    }

    #[test]
    fn a_wrong_checksum_leaves_nothing_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut file = served(tmp.path(), "model.onnx", b"not the model");
        file.sha256 = "0".repeat(64);
        let dir = tmp.path().join("models");
        let error =
            download(&dir, &[file.clone()], &AtomicBool::new(false), |_, _| {}).unwrap_err();
        assert!(error.to_string().contains("checksum"), "{error:#}");
        assert!(!dir.join("model.onnx").exists() && !dir.join("model.onnx.part").exists());
        assert!(!is_installed(&dir, &[file]));
    }

    #[test]
    fn a_cancel_stops_before_installing() {
        let tmp = tempfile::tempdir().unwrap();
        let files = vec![served(tmp.path(), "model.onnx", b"bytes")];
        let dir = tmp.path().join("models");
        let error = download(&dir, &files, &AtomicBool::new(true), |_, _| {}).unwrap_err();
        assert!(error.is::<Cancelled>());
        assert!(!is_installed(&dir, &files));
    }

    #[test]
    fn a_failed_fetch_reports_curls_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let mut file = served(tmp.path(), "model.onnx", b"bytes");
        file.url = format!("{}-missing", file.url);
        let error = download(
            &tmp.path().join("models"),
            &[file],
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap_err();
        assert!(
            error.to_string().starts_with("download failed"),
            "{error:#}"
        );
    }

    #[test]
    fn the_pins_match_the_default_model() {
        let files = granite_r1_files();
        assert_eq!(files.len(), 2);
        assert_eq!(total_size(&files), 444_614_599);
        assert!(files
            .iter()
            .all(|f| f.url.starts_with("https://") && f.sha256.len() == 64));
    }
}
