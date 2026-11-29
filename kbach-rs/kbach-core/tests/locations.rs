use kbach_core::{
    config::Config,
    index::Index,
    location::{Root, SearchLocation},
    locations,
    scan::DirectoryCache,
    search::{Opts, Rank},
};
use std::{path::Path, sync::atomic::AtomicBool};
#[test]
fn scanner_excludes_hidden_and_reuses_directories_but_detects_file_edits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for name in ["visible", "node_modules", ".hidden"] {
        std::fs::create_dir(dir.path().join(name))?;
        std::fs::write(dir.path().join(name).join("a.txt"), "hello")?;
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
fn volume_identity_survives_remount_and_disconnect() -> anyhow::Result<()> {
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
fn config_roundtrip_and_merged_ranking() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut locations = Vec::new();
    for (folder, file) in [("a", "invoice.txt"), ("b", "invoice later.bin")] {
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
fn cancelled_scan_preserves_existing_index() -> anyhow::Result<()> {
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
