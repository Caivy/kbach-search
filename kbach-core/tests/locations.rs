use kbach_core::{
    config::Config,
    index::Index,
    location::SearchLocation,
    locations,
    scan::DirectoryCache,
    search::{Opts, Rank, Searcher},
};
use std::{path::Path, sync::atomic::AtomicBool};
#[test]
fn scanner_excludes_hidden_and_reuses_directories_but_detects_file_edits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for name in ["visible", "node_modules", ".hidden"] {
        std::fs::create_dir(dir.path().join(name))?;
        std::fs::write(dir.path().join(name).join("a.txt"), "hello")?;
    }
    #[cfg(windows)]
    {
        let hidden = std::process::Command::new("attrib.exe")
            .arg("+H")
            .arg(dir.path().join(".hidden"))
            .status()?;
        assert!(hidden.success());
    }
    let cancel = AtomicBool::new(false);
    let mut cache = DirectoryCache::default();
    let first = cache.walk(dir.path(), &kbach_core::config::default_excluded(), &cancel)?;
    assert_eq!(first.files.len(), 1);
    assert_eq!(first.directories_read, 2);
    let next = cache.walk(dir.path(), &kbach_core::config::default_excluded(), &cancel)?;
    assert_eq!(next.directories_read, 0);
    assert_eq!(next.directories_reused, 2);
    let mut idx = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    idx.scan(|_| {})?;
    std::fs::write(dir.path().join("visible/a.txt"), "hello changed content")?;
    let report = idx.scan(|_| {})?;
    assert_eq!(report.changed, 1);
    assert_eq!(report.directories_read, 0);
    Ok(())
}
#[test]
#[cfg(not(windows))]
fn volume_identity_survives_remount_and_disconnect() -> anyhow::Result<()> {
    use kbach_core::location::Root;

    let dir = tempfile::tempdir()?;
    let mut location = SearchLocation {
        id: "usb".into(),
        root: Root::Volume {
            serial: 0xb01277,
            label: "test".into(),
            mount: Some(dir.path().into()),
        },
        excluded: vec![],
    };
    std::fs::write(dir.path().join("alpha.txt"), "alpha")?;
    let db = location.db_path();
    location.open()?.unwrap().scan(|_| {})?;
    let moved = tempfile::tempdir()?;
    std::fs::write(moved.path().join("alpha.txt"), "alpha")?;
    if let Root::Volume { mount, .. } = &mut location.root {
        *mount = Some(moved.path().into());
    }
    assert_eq!(location.db_path(), db);
    assert_eq!(
        location
            .open()?
            .unwrap()
            .conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))?,
        1
    );
    if let Root::Volume { mount, .. } = &mut location.root {
        *mount = None;
    }
    assert!(locations::search(&[location], Path::new("unused"), "alpha", opts())?.is_empty());
    assert!(db.exists());
    std::fs::remove_dir_all(db.parent().unwrap())?;
    Ok(())
}
fn opts() -> Opts {
    Opts {
        meaning: false,
        rank: Rank::Digup,
        top: 10,
        gate: 1.5,
    }
}

#[test]
fn fresh_filename_is_searchable_before_model_initialization() -> anyhow::Result<()> {
    use kbach_core::{embed::Embedder, scan::IndexStage};

    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("zephyr audit marker.png"), b"filename only")?;
    let location = SearchLocation::folder(dir.path())?;
    let locations = std::slice::from_ref(&location);
    let (tx, rx) = std::sync::mpsc::channel();
    locations::index_with_embedder(
        locations,
        move || {
            assert!(matches!(
                rx.try_recv(),
                Ok((_, IndexStage::Scanning { files_seen: 1 }))
            ));
            let hits = locations::search(locations, Path::new("unused"), "zephyr", opts()).unwrap();
            assert_eq!(hits.len(), 1);
            assert!(hits[0].path.ends_with("zephyr audit marker.png"));
            None::<Embedder>
        },
        &tx,
        &AtomicBool::new(false),
    )?;
    std::fs::remove_dir_all(location.db_path().parent().unwrap())?;
    Ok(())
}

#[test]
fn config_roundtrip_and_merged_ranking() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut locations = Vec::new();
    for (folder, file) in [("a", "invoice.txt"), ("b", "invoice later.png")] {
        let root = dir.path().join(folder);
        std::fs::create_dir(&root)?;
        std::fs::write(root.join(file), "hello text content here")?;
        let location = SearchLocation::folder(&root)?;
        location.open()?.unwrap().scan(|_| {})?;
        locations.push(location);
    }
    let config = Config {
        locations,
        force_cpu: true,
        start_with_windows: false,
        ..Config::default()
    };
    let path = dir.path().join("config.toml");
    config.save(&path)?;
    assert_eq!(config, Config::load(&path)?);
    let (tx, rx) = std::sync::mpsc::channel();
    locations::index(&config.locations, None, &tx, &AtomicBool::new(false))?;
    drop(tx);
    let events: Vec<_> = rx.into_iter().collect();
    assert!(events
        .iter()
        .any(|(_, s)| matches!(s, kbach_core::scan::IndexStage::Ready)));
    assert!(events[..2]
        .iter()
        .all(|(_, s)| matches!(s, kbach_core::scan::IndexStage::Scanning { .. })));
    assert!(events[2..]
        .iter()
        .all(|(_, s)| !matches!(s, kbach_core::scan::IndexStage::Scanning { .. })));
    let results = locations::search(&config.locations, Path::new("unused"), "invoice", opts())?;
    assert_eq!(results.len(), 2);
    assert!(results[0].path.ends_with("invoice.txt"));
    for location in &config.locations {
        std::fs::remove_dir_all(location.db_path().parent().unwrap())?;
    }
    Ok(())
}

#[test]
fn cancel_before_scan_leaves_existing_index_untouched() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("photo.jpg"), b"filename only")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    index.scan(|_| {})?;
    assert!(index
        .scan_with(&[], &AtomicBool::new(true), |_| {})
        .is_err());
    assert_eq!(
        index
            .conn
            .query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn extraction_counts_unchanged_files_and_survives_disappearing_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "searchable alpha content")?;
    std::fs::write(dir.path().join("b.txt"), "searchable beta content")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    index.scan(|_| {})?;
    let cancel = AtomicBool::new(false);
    let report = index.scan_names(&[], &cancel)?;
    std::fs::remove_file(dir.path().join("a.txt"))?;
    let mut visited = 0;
    let mut committed = false;
    let stats = index.scan_report(
        report,
        &cancel,
        |_| visited += 1,
        |_| {
            committed = true;
            Ok(())
        },
    )?;
    assert_eq!(visited, 2);
    assert_eq!(stats.unchanged, 1);
    assert_eq!(stats.errors, 1);
    assert!(committed);
    let status: String =
        index
            .conn
            .query_row("SELECT status FROM files WHERE path='a.txt'", [], |r| {
                r.get(0)
            })?;
    assert_eq!(status, "error");
    Ok(())
}

#[test]
fn new_file_metadata_failure_is_persisted() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    let report = kbach_core::scan::ScanReport {
        files: vec![index.root.join("vanished.txt")],
        ..Default::default()
    };
    let stats = index.scan_report(report, &AtomicBool::new(false), |_| {}, |_| Ok(()))?;
    assert_eq!(stats.errors, 1);
    let (status, error): (String, String) = index.conn.query_row(
        "SELECT status,error FROM files WHERE path='vanished.txt'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(status, "error");
    assert!(!error.is_empty());
    Ok(())
}

#[test]
fn cancelled_extraction_keeps_committed_batches_and_does_not_prune() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("old.txt"), "existing searchable content")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    index.scan(|_| {})?;
    std::fs::remove_file(dir.path().join("old.txt"))?;
    let files = (0..130)
        .map(|i| {
            let path = index.root.join(format!("new{i}.txt"));
            std::fs::write(&path, "new searchable content").unwrap();
            path
        })
        .collect();
    let cancel = AtomicBool::new(false);
    let mut visited = 0;
    let error = index
        .scan_report(
            kbach_core::scan::ScanReport {
                files,
                ..Default::default()
            },
            &cancel,
            |_| {
                visited += 1;
                if visited == 65 {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            },
            |_| Ok(()),
        )
        .unwrap_err();
    assert!(error.is::<kbach_core::scan::Cancelled>());
    let count: i64 = index
        .conn
        .query_row("SELECT count(*) FROM files", [], |r| r.get(0))?;
    assert_eq!(count, 65); // Original file plus one complete batch; unfinished work rolled back.
    let old: i64 =
        index
            .conn
            .query_row("SELECT count(*) FROM files WHERE path='old.txt'", [], |r| {
                r.get(0)
            })?;
    assert_eq!(old, 1);
    Ok(())
}

#[test]
fn parallel_batch_matches_single_file_scans() -> anyhow::Result<()> {
    let parallel_dir = tempfile::tempdir()?;
    let sequential_dir = tempfile::tempdir()?;
    let mut parallel = Index::open(
        parallel_dir.path(),
        Some(&parallel_dir.path().join(".index.sqlite")),
    )?;
    let mut sequential = Index::open(
        sequential_dir.path(),
        Some(&sequential_dir.path().join(".index.sqlite")),
    )?;
    for i in 0..70 {
        let name = format!("file{i}.txt");
        let text = format!("document {i} with searchable unique content");
        std::fs::write(parallel_dir.path().join(&name), &text)?;
        std::fs::write(sequential_dir.path().join(&name), &text)?;
        sequential.scan(|_| {})?;
    }
    parallel.scan(|_| {})?;
    fn contents(index: &Index) -> anyhow::Result<Vec<(String, String, String)>> {
        let mut stmt = index.conn.prepare("SELECT f.path,f.sha256,p.text FROM files f JOIN passages p ON p.file_id=f.id ORDER BY f.path,p.ord")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    assert_eq!(contents(&parallel)?, contents(&sequential)?);
    Ok(())
}

#[cfg(unix)]
#[test]
fn extraction_reports_progress_while_another_file_is_blocked() -> anyhow::Result<()> {
    use std::{ffi::CString, sync::mpsc, time::Duration};
    let dir = tempfile::tempdir()?;
    let slow = dir.path().join("blocked.txt");
    let fast = dir.path().join("fast.txt");
    std::fs::write(&fast, "searchable fast content")?;
    let name = CString::new(slow.as_os_str().as_encoded_bytes())?;
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    let (release, wait) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let streamed = wait.recv_timeout(Duration::from_secs(3)).is_ok();
        use std::io::Write;
        let mut pipe = std::fs::OpenOptions::new().write(true).open(&slow).unwrap();
        std::fs::remove_file(&slow).unwrap();
        std::fs::write(&slow, "searchable slow content").unwrap();
        pipe.write_all(b"searchable slow content").unwrap();
        streamed
    });
    index.scan_report(
        kbach_core::scan::ScanReport {
            files: vec![dir.path().join("blocked.txt"), fast],
            ..Default::default()
        },
        &AtomicBool::new(false),
        |message| {
            if message.contains("fast.txt") {
                let _ = release.send(());
            }
        },
        |_| Ok(()),
    )?;
    assert!(
        writer.join().unwrap(),
        "progress waited for the blocked file"
    );
    Ok(())
}

#[test]
fn filename_matches_rank_above_content_matches_and_programs_are_not_listed() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("AMEEncodingLog.txt"),
        "log line: sale officer poster exported",
    )?;
    std::fs::write(dir.path().join("Sales and Marketing Officer.png"), b"png")?;
    std::fs::write(dir.path().join("sale officer.dll"), b"MZ")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    index.scan(|_| {})?;
    let mut searcher = Searcher::open(index, Path::new("unused"))?;
    let (hits, _) = searcher.search("sale officer", opts())?;
    let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(
        paths,
        ["Sales and Marketing Officer.png", "AMEEncodingLog.txt"]
    );
    Ok(())
}

#[test]
fn an_open_searcher_sees_files_indexed_after_it_opened() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join(".index.sqlite");
    std::fs::write(dir.path().join("first.txt"), "first file")?;
    let mut index = Index::open(dir.path(), Some(&db))?;
    index.scan(|_| {})?;
    let mut searcher = Searcher::open(
        Index::open_read(dir.path(), &db)?.unwrap(),
        Path::new("unused"),
    )?;
    assert!(searcher.search("budget", opts())?.0.is_empty());
    std::fs::write(
        dir.path().join("budget 2026.xlsx"),
        b"not really a workbook",
    )?;
    std::fs::write(dir.path().join("notes.txt"), "the budget is approved")?;
    index.scan(|_| {})?;
    let (hits, _) = searcher.search("budget", opts())?;
    let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(paths, ["budget 2026.xlsx", "notes.txt"]);
    // A removal and an addition between two queries leave the file count unchanged.
    std::fs::remove_file(dir.path().join("budget 2026.xlsx"))?;
    std::fs::write(dir.path().join("budget 2027.xlsx"), b"next year")?;
    index.scan(|_| {})?;
    let (hits, _) = searcher.search("budget", opts())?;
    let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(paths, ["budget 2027.xlsx", "notes.txt"]);
    Ok(())
}

#[test]
fn opening_a_searcher_does_not_break_an_indexer_mid_transaction() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join(".index.sqlite");
    std::fs::write(dir.path().join("a.txt"), "alpha")?;
    let mut index = Index::open(dir.path(), Some(&db))?;
    index.scan(|_| {})?;
    // A deferred transaction that has read: any commit by another connection now would make its
    // first write fail with SQLITE_BUSY_SNAPSHOT.
    let tx = index.conn.unchecked_transaction()?;
    tx.query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0))?;
    let _searcher = Searcher::open(
        Index::open_read(dir.path(), &db)?.unwrap(),
        Path::new("unused"),
    )?;
    tx.execute("UPDATE files SET size = size", [])?;
    tx.commit()?;
    Ok(())
}

#[test]
fn an_index_from_before_document_types_drops_program_files_on_the_next_scan() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("setup.dll"), b"MZ")?;
    std::fs::write(dir.path().join("report.txt"), "quarterly report")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    // As the previous version left it: every file listed, with a directory cache in the old shape.
    index.conn.execute(
        "INSERT INTO files(path,name_norm,stem_norm,kind,size,mtime_ns,sha256,status)
         VALUES('setup.dll','setup.dll','setup','nameonly',2,1,'name-2-1','name-only')",
        [],
    )?;
    index.conn.execute(
        "INSERT INTO meta VALUES('directories', '{\"dirs\":{}}')",
        [],
    )?;
    index.scan(|_| {})?;
    let paths: Vec<String> = index
        .conn
        .prepare("SELECT path FROM files ORDER BY path")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(paths, ["report.txt"]);
    Ok(())
}

#[test]
fn equal_filename_matches_prefer_the_newer_file_across_search_locations() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut locations = Vec::new();
    for (folder, seconds) in [("a-old", 1), ("z-new", 2)] {
        let root = dir.path().join(folder);
        std::fs::create_dir(&root)?;
        let file = std::fs::File::create(root.join("invoice.txt"))?;
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))?;
        let location = SearchLocation::folder(&root)?;
        location.open()?.unwrap().scan(|_| {})?;
        locations.push(location);
    }
    let hits = locations::search(&locations, Path::new("unused"), "invoice", opts())?;
    for location in &locations {
        std::fs::remove_dir_all(location.db_path().parent().unwrap())?;
    }
    assert_eq!(hits.len(), 2);
    assert!(hits[0].path.ends_with("z-new/invoice.txt"));
    Ok(())
}

#[test]
fn configured_search_reports_coverage_only_matches_as_text() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("notes.txt"),
        "A valuation was recorded in the property ledger.",
    )?;
    let location = SearchLocation::folder(dir.path())?;
    location.open()?.unwrap().scan(|_| {})?;
    let hits = locations::search(
        std::slice::from_ref(&location),
        Path::new("unused"),
        "valuation officer",
        opts(),
    )?;
    std::fs::remove_dir_all(location.db_path().parent().unwrap())?;
    assert!(matches!(
        &hits[0].match_source,
        locations::MatchSource::Text { .. }
    ));
    Ok(())
}

#[test]
fn reusable_search_retries_a_location_after_its_index_is_created() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let location = SearchLocation::folder(dir.path())?;
    let locations = std::slice::from_ref(&location);
    let mut search = locations::LocationSearch::new(Path::new("unused"));
    assert!(search
        .search(locations, false, "invoice", opts(), Err)?
        .is_empty());

    std::fs::write(dir.path().join("invoice.txt"), "payment details")?;
    location.open()?.unwrap().scan(|_| {})?;
    let hits = search.search(locations, false, "invoice", opts(), Err)?;
    drop(search);
    std::fs::remove_dir_all(location.db_path().parent().unwrap())?;
    assert!(hits[0].path.ends_with("invoice.txt"));
    Ok(())
}

#[test]
fn every_file_is_found_by_name_whatever_its_type() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("URecorder_20260711_092219.m4a"), b"audio")?;
    std::fs::write(dir.path().join("report.txt"), "quarterly report")?;
    let mut index = Index::open(dir.path(), Some(&dir.path().join(".index.sqlite")))?;
    index.scan(|_| {})?;
    let mut searcher = Searcher::open(index, Path::new("unused"))?;
    let (hits, _) = searcher.search("URecorder_20260711_092219", opts())?;
    let paths: Vec<&str> = hits.iter().map(|h| h.path.as_str()).collect();
    assert_eq!(paths, ["URecorder_20260711_092219.m4a"]);
    Ok(())
}
