#![cfg_attr(windows, windows_subsystem = "windows")]
use kbach_core::{
    config::Config,
    embed,
    search::{Opts, Rank, Searcher},
};
use kbach_search::{LauncherModel, Message, Row};
use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
#[cfg(windows)]
#[path = "windows.rs"]
mod native;
use slint::{ComponentHandle, ModelRc, VecModel};
slint::slint! {
    import "../fonts/Inter.ttf";
    import "../fonts/NotoSansKhmer.ttf";
    import { LineEdit, Button, ScrollView, CheckBox } from "std-widgets.slint";
    export struct LocationChoice { label: string, checked: bool }
    export struct ResultRow { name: string, path: string, source: string, passage: string }
    export component Launcher inherits Window {
        title: "kbach-search"; width: 640px; height: 420px; no-frame: true;
        in property <bool> dark: false;
        property <color> surface: dark ? #1f2229 : #fcfcfd;
        property <color> rule: dark ? #30353f : #e4e7ec;
        property <color> ink: dark ? #e7e9ec : #1a1d23;
        property <color> sub: dark ? #9aa1ac : #6b7280;
        background: surface; default-font-family: "Inter";
        in property <[ResultRow]> rows;
        in property <int> selected: 0;
        in-out property <bool> settings: false;
        in property <[LocationChoice]> locations;
        in-out property <bool> gpu: true;
        in-out property <bool> autostart: false;
        in-out property <string> exclusions;
        callback choose-location(int, bool);
        callback save-settings(bool, bool, string);
        callback reindex();

        in property <string> status: "Press Ctrl twice to show this window";
        in property <string> device: "Meaning search on CPU";
        in-out property <string> query;
        callback action(string);
        forward-focus: keys;
        callback search(string); callback add-folder(); callback open(int);
        keys := FocusScope { key-pressed(event) => {
            if event.text == Key.Escape {root.action("hide");return accept;}
            if event.text == Key.UpArrow {root.action("up");return accept;}
            if event.text == Key.DownArrow {root.action("down");return accept;}
            if event.text == Key.Return {root.action(event.modifiers.control ? "reveal" : "open");return accept;}
            if event.modifiers.control {root.action(event.text);return accept;}
            return reject;
        }
        VerticalLayout { spacing: 0px;
            Rectangle { height: 73px; border-width: 1px; border-color: root.rule;
                HorizontalLayout { padding-left:22px; padding-right:22px;
                    TextInput { text <=> root.query; color:root.ink; font-size:23px; edited => { root.search(self.text); } }
                }
            }
            if root.settings: ScrollView { VerticalLayout { padding:22px; spacing:12px;
                Text {text:"Search locations";font-size:16px;font-weight:600;}
                for location[i] in root.locations: CheckBox {text:location.label;checked:location.checked;toggled => {root.choose-location(i,self.checked);} }
                Button {text:"Add a folder";clicked => {root.add-folder();}}
                Text {text:"Excluded folders (one per line)";font-size:14px;}
                LineEdit {text <=> root.exclusions;}
                CheckBox {text:"Use GPU for meaning search";checked <=> root.gpu;}
                CheckBox {text:"Start with Windows";checked <=> root.autostart;}
                Button {text:"Start indexing / Reindex";clicked => {root.save-settings(root.gpu,root.autostart,root.exclusions);root.reindex();}}
                Button {text:"Back to search";clicked => {root.settings=false;}}
            } }
            if !root.settings: ScrollView { VerticalLayout { spacing:0px;
                if root.rows.length == 0: Rectangle { height:210px;
                    VerticalLayout { padding:22px; spacing:10px;
                        Text { text:"No folders to search yet"; font-size:16px; font-weight:600; color:root.ink; }
                        Text { text:"Add a folder or choose drives to find files by name, by the words inside them, and by meaning in Khmer or English."; wrap:word-wrap; font-size:14px; color:root.sub; }
                        Button { text:"Add a folder    Ctrl+O"; clicked => { root.add-folder(); } }
                    }
                }
                for row[i] in root.rows: Rectangle { height: row.source == "" ? 65px : 95px;
                    background: i == root.selected ? (root.dark ? #2a2f39 : #edf0f6) : root.surface;
                    HorizontalLayout { padding-top:10px; padding-bottom:10px; padding-left:22px; padding-right:22px; spacing:14px;
                        Rectangle { width:30px; height:34px; border-radius:5px; background:#f1f3f6; border-width:1px; border-color:root.rule; Text {text:"FILE"; font-size:8px; color:#2347c5; horizontal-alignment:center;vertical-alignment:center;} }
                        VerticalLayout { spacing:3px;
                            Text {text:row.name; font-size:15.5px; font-weight:500; color:root.ink; overflow:elide;}
                            Text {text:row.path; font-size:12.5px; color:root.sub; overflow:elide;}
                            if row.source != "": Text {text:row.source + "  " + row.passage; font-size:13px; color:row.source == "Meaning" ? #0e7f73 : #6b7280; overflow:elide;}
                        }
                        Text {text:i < 5 ? "Ctrl+" + (i+1) : ""; font-size:12.5px; color:#a3a9b3;}
                    }
                    TouchArea { clicked => {root.open(i);} }
                }
            } }
            Rectangle { height:36px; border-width:1px; border-color:root.rule;
                HorizontalLayout {padding-left:22px;padding-right:22px; Text {text:root.status;font-size:12px;color:root.sub;} Text{text:root.device;font-size:12px;color:root.sub;} Button{text:"Settings";clicked=>{root.settings=true;}} }
            }
        }
        }
    }
}
fn main() -> anyhow::Result<()> {
    log("starting kbach-search");
    let ui = Launcher::new()?;
    #[cfg(windows)]
    ui.set_dark(native::dark());
    #[cfg(windows)]
    let _instance = {
        let (tx, rx) = mpsc::channel();
        let instance = native::start(tx)?;
        let weak = ui.as_weak();
        let timer = Box::leak(Box::new(slint::Timer::default()));
        let had_focus = std::cell::Cell::new(false);
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(30),
            move || {
                if let Some(ui) = weak.upgrade() {
                    let focused = native::focused();
                    if ui.window().is_visible() && had_focus.get() && !focused {
                        let _ = ui.hide();
                    }
                    had_focus.set(focused);
                }
                if rx.try_recv().is_ok() {
                    if let Some(ui) = weak.upgrade() {
                        if ui.window().is_visible() {
                            let _ = ui.hide();
                        } else {
                            let _ = ui.show();
                            native::position();
                        }
                    }
                }
            },
        );
        instance
    };
    #[cfg(windows)]
    let (_tray, _tray_timer) = {
        let (tray, ids) = native::tray()?;
        let weak = ui.as_weak();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(50),
            move || {
                while let Ok(event) = tray_icon::menu::MenuEvent::receiver().try_recv() {
                    if let Some(ui) = weak.upgrade() {
                        if event.id == ids[0] {
                            let _ = ui.show();
                            native::position();
                        } else if event.id == ids[1] {
                            ui.set_settings(true);
                            let _ = ui.show();
                            native::position();
                        } else if event.id == ids[2] {
                            ui.invoke_reindex();
                        } else if event.id == ids[3] {
                            let _ = slint::quit_event_loop();
                        }
                    }
                }
            },
        );
        (tray, timer)
    };
    let first_run = !Config::path().exists();
    let config = Arc::new(Mutex::new(Config::load(&Config::path())?));
    ui.set_exclusions(
        kbach_core::config::default_excluded()
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n")
            .into(),
    );
    ui.set_gpu(!config.lock().map(|c| c.force_cpu).unwrap_or(false));
    ui.set_autostart(config.lock().map(|c| c.start_with_windows).unwrap_or(false));
    let choices = Arc::new(Mutex::new(
        Vec::<kbach_core::location::SearchLocation>::new(),
    ));
    {
        use kbach_core::location::{Root, SearchLocation, SystemVolumes, VolumePlatform};
        if let Ok(volumes) = SystemVolumes.volumes() {
            if let Ok(mut choices) = choices.lock() {
                for v in volumes {
                    if first_run && v.fixed {
                        if let Ok(mut c) = config.lock() {
                            c.locations.push(kbach_core::location::SearchLocation {
                                id: format!("volume-{:08x}", v.serial),
                                root: Root::Volume {
                                    serial: v.serial,
                                    label: v.label.clone(),
                                    mount: Some(v.mount.clone()),
                                },
                                excluded: kbach_core::config::default_excluded(),
                            });
                        }
                    }
                    choices.push(SearchLocation {
                        id: format!("volume-{:08x}", v.serial),
                        root: Root::Volume {
                            serial: v.serial,
                            label: v.label,
                            mount: Some(v.mount),
                        },
                        excluded: kbach_core::config::default_excluded(),
                    });
                }
                if let Ok(c) = config.lock() {
                    choices.extend(
                        c.locations
                            .iter()
                            .filter(|l| matches!(l.root, Root::Folder(_)))
                            .cloned(),
                    );
                    ui.set_locations(ModelRc::new(VecModel::from(
                        choices
                            .iter()
                            .map(|l| LocationChoice {
                                label: format!(
                                    "{}",
                                    l.mount()
                                        .unwrap_or(std::path::Path::new("Disconnected"))
                                        .display()
                                )
                                .into(),
                                checked: c.locations.iter().any(|x| x.id == l.id),
                            })
                            .collect::<Vec<_>>(),
                    )));
                }
            }
        }
    }
    let cc = config.clone();
    let ch = choices.clone();
    ui.on_choose_location(move |i, checked| {
        if let (Ok(mut c), Ok(choices)) = (cc.lock(), ch.lock()) {
            if let Some(l) = choices.get(i as usize) {
                c.locations.retain(|x| x.id != l.id);
                if checked {
                    c.locations.push(l.clone());
                }
                let _ = c.save(&Config::path());
            }
        }
    });
    let sc = config.clone();
    ui.on_save_settings(move |gpu, autostart, excluded| {
        if let Ok(mut c) = sc.lock() {
            c.force_cpu = !gpu;
            c.start_with_windows = autostart;
            #[cfg(windows)]
            if let Err(e) = native::autostart(autostart) {
                log(&format!("autostart: {e:#}"));
            }
            for l in &mut c.locations {
                l.excluded = excluded
                    .lines()
                    .filter(|s| !s.is_empty())
                    .map(std::path::PathBuf::from)
                    .collect();
            }
            let _ = c.save(&Config::path());
        }
    });
    let ic = config.clone();
    let iw = ui.as_weak();
    ui.on_reindex(move || {
        if let Ok(c) = ic.lock() {
            start_index(c.clone(), iw.clone());
        }
    });
    if let Ok(c) = config.lock() {
        if !first_run && !c.locations.is_empty() {
            start_index(c.clone(), ui.as_weak());
        }
    }
    let model = Arc::new(Mutex::new(LauncherModel::default()));
    let (tx, rx) = mpsc::channel::<String>();
    let weak = ui.as_weak();
    let worker_config = config.clone();
    let worker_model = model.clone();
    std::thread::spawn(move || {
        let path = model_path();
        let mut searchers: Vec<(std::path::PathBuf, Searcher)> = Vec::new();
        let mut pending = None;
        let mut revision = Vec::new();
        loop {
            let query = match pending.take().or_else(|| rx.recv().ok()) {
                Some(q) => q,
                None => break,
            };
            if let Ok(c) = worker_config.lock() {
                let current = c
                    .locations
                    .iter()
                    .map(|l| {
                        (
                            l.id.clone(),
                            std::fs::metadata(l.db_path())
                                .and_then(|m| m.modified())
                                .ok(),
                            c.force_cpu,
                        )
                    })
                    .collect::<Vec<_>>();
                if current != revision {
                    searchers.clear();
                    revision = current;
                }
            }
            if searchers.is_empty() {
                if let Ok(c) = worker_config.lock() {
                    for location in &c.locations {
                        if let Ok(Some(index)) = location.open() {
                            let root = index.root.clone();
                            if let Ok(mut s) = Searcher::open(index, &path) {
                                s.set_force_cpu(c.force_cpu);
                                searchers.push((root, s));
                            }
                        }
                    }
                }
            }
            for meaning in [false, true] {
                if meaning {
                    match rx.recv_timeout(Duration::from_millis(350)) {
                        Ok(q) => {
                            pending = Some(q);
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(_) => {}
                    }
                }
                let mut rows = Vec::new();
                for (root, s) in &mut searchers {
                    match s.search(
                        &query,
                        Opts {
                            meaning,
                            rank: Rank::Digup,
                            top: 50,
                            gate: 1.5,
                        },
                    ) {
                        Ok((hits, _)) => {
                            for h in hits {
                                let path = root.join(&h.path);
                                rows.push(Row {
                                    id: path.to_string_lossy().into(),
                                    name: path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into(),
                                    path: path.to_string_lossy().into(),
                                    source: if h.loc == "filename" || h.reason.contains("filename")
                                    {
                                        ""
                                    } else if h.tier > 0 || !h.reason.contains("meaning") {
                                        "Text"
                                    } else {
                                        "Meaning"
                                    }
                                    .into(),
                                    passage: format!("{}  {}", h.loc, h.snippet),
                                    tier: h.tier,
                                    score: h.score,
                                });
                            }
                        }
                        Err(e) => log(&format!("search: {e:#}")),
                    }
                }
                let wm = worker_model.clone();
                let q = query.clone();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if let Ok(mut m) = wm.lock() {
                        m.apply(if meaning {
                            Message::MeaningResults { query: q, rows }
                        } else {
                            Message::KeywordResults { query: q, rows }
                        });
                        ui.set_selected(
                            m.rows
                                .iter()
                                .position(|r| Some(&r.id) == m.selected.as_ref())
                                .unwrap_or(0) as i32,
                        );
                        ui.set_rows(ModelRc::new(VecModel::from(
                            m.rows
                                .iter()
                                .map(|r| ResultRow {
                                    name: r.name.clone().into(),
                                    path: r.path.clone().into(),
                                    source: r.source.clone().into(),
                                    passage: r.passage.clone().into(),
                                })
                                .collect::<Vec<_>>(),
                        )));
                    }
                });
            }
        }
    });
    let qm = model.clone();
    ui.on_search(move |q| {
        if let Ok(mut m) = qm.lock() {
            m.set_query(q.to_string());
        }
        let _ = tx.send(q.to_string());
    });
    let am = model.clone();
    let aw = ui.as_weak();
    ui.on_action(move |action| {
        if let Some(ui) = aw.upgrade() {
            if action == "hide" {
                let _ = ui.hide();
                return;
            }
            if action == "o" {
                ui.invoke_add_folder();
                return;
            }
            if let Ok(mut m) = am.lock() {
                match action.as_str() {
                    "up" => {
                        m.move_selection(-1);
                        ui.set_selected(
                            m.rows
                                .iter()
                                .position(|r| Some(&r.id) == m.selected.as_ref())
                                .unwrap_or(0) as i32,
                        );
                    }
                    "down" => {
                        m.move_selection(1);
                        ui.set_selected(
                            m.rows
                                .iter()
                                .position(|r| Some(&r.id) == m.selected.as_ref())
                                .unwrap_or(0) as i32,
                        );
                    }
                    "open" | "reveal" | "c" => {
                        if let Some(row) =
                            m.rows.iter().find(|r| Some(&r.id) == m.selected.as_ref())
                        {
                            if action == "open" {
                                open_file(&row.path);
                            } else if action == "reveal" {
                                let _ = std::process::Command::new("explorer.exe")
                                    .arg(format!("/select,{}", row.path))
                                    .spawn();
                            } else {
                                let mut clipboard = arboard::Clipboard::new().ok();
                                if let Some(c) = clipboard.as_mut() {
                                    let _ = c.set_text(row.path.clone());
                                }
                            }
                        }
                    }
                    number => {
                        if let Ok(n) = number.parse::<usize>() {
                            if let Some(row) = m.shortcut(n) {
                                open_file(&row.path);
                            }
                        }
                    }
                }
            }
        }
    });
    let om = model.clone();
    ui.on_open(move |i| {
        if let Ok(m) = om.lock() {
            if let Some(row) = m.rows.get(i as usize) {
                open_file(&row.path);
            }
        }
    });
    ui.on_add_folder(move || {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            if let Ok(location) = kbach_core::location::SearchLocation::folder(&folder) {
                if let Ok(mut c) = config.lock() {
                    c.locations.push(location);
                    if let Err(e) = c.save(&Config::path()) {
                        log(&format!("save: {e:#}"));
                    }
                    let c = c.clone();
                    std::thread::spawn(move || {
                        let (events, _rx) = mpsc::channel();
                        let mut emb =
                            embed::Embedder::load_with_cpu(&model_path(), c.force_cpu).ok();
                        if let Err(e) = kbach_core::locations::index(
                            &c.locations,
                            emb.as_mut(),
                            &events,
                            &std::sync::atomic::AtomicBool::new(false),
                        ) {
                            log(&format!("index: {e:#}"));
                        }
                    });
                }
            }
        }
    });
    if std::env::args().any(|a| a == "--demo-screenshot") {
        ui.set_query("សន្យាជួល".into());
        ui.set_rows(ModelRc::new(VecModel::from(vec![
            ResultRow {
                name: "សន្យាជួលផ្ទះ_ទួលគោក_2025.docx".into(),
                path: "D:\\Documents\\Contracts\\2025".into(),
                source: "".into(),
                passage: "".into(),
            },
            ResultRow {
                name: "Tenants 2025.xlsx".into(),
                path: "D:\\Documents\\Property".into(),
                source: "Text".into(),
                passage: "sheet 'Rent' row 14  កិច្ចសន្យាជួលផុតកំណត់ ខែមីនា".into(),
            },
            ResultRow {
                name: "Lease agreement – Toul Kork.docx".into(),
                path: "D:\\Documents\\Contracts\\English".into(),
                source: "Meaning".into(),
                passage: "This lease is made between the landlord and the tenant".into(),
            },
        ])));
    }
    let screenshot_timer = slint::Timer::default();
    if std::env::args().any(|a| a == "--demo-screenshot") {
        let weak = ui.as_weak();
        screenshot_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(2),
            move || {
                if let Some(ui) = weak.upgrade() {
                    match ui.window().take_snapshot() {
                        Ok(buffer) => {
                            let path = std::env::var("KBACH_SCREENSHOT").unwrap_or_else(|_| {
                                "../docs/verification/phase-c-launcher.png".into()
                            });
                            if let Ok(file) = std::fs::File::create(path) {
                                let mut encoder =
                                    png::Encoder::new(file, buffer.width(), buffer.height());
                                encoder.set_color(png::ColorType::Rgba);
                                encoder.set_depth(png::BitDepth::Eight);
                                if let Ok(mut writer) = encoder.write_header() {
                                    let _ = writer.write_image_data(buffer.as_bytes());
                                }
                            }
                        }
                        Err(e) => log(&format!("snapshot: {e}")),
                    };
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    ui.show()?;
    #[cfg(windows)]
    native::position();
    slint::run_event_loop_until_quit()?;
    Ok(())
}

fn open_file(path: &str) {
    #[cfg(windows)]
    {
        use windows::{
            core::PCWSTR,
            Win32::{
                Foundation::HWND,
                UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            },
        };
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(
                Some(HWND::default()),
                windows::core::w!("open"),
                PCWSTR(wide.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

fn log(message: &str) {
    use std::io::Write;
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("kbach-search/logs");
    let _ = std::fs::create_dir_all(&base);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(base.join("launcher.log"))
    {
        let _ = writeln!(file, "{:?} {message}", std::time::SystemTime::now());
    }
}

fn start_index(config: Config, weak: slint::Weak<Launcher>) {
    std::thread::spawn(move || {
        let (events, rx) = mpsc::channel();
        let progress = weak.clone();
        std::thread::spawn(move || {
            for (_, stage) in rx {
                let text = match stage {
                    kbach_core::scan::IndexStage::Scanning { files_seen } => {
                        format!("Found {files_seen} files")
                    }
                    kbach_core::scan::IndexStage::Extracting { done, total } => {
                        format!("Indexing {done} of {total} files")
                    }
                    kbach_core::scan::IndexStage::Embedding { done, total } => {
                        format!("Meaning search ready for {done} of {total} passages")
                    }
                    kbach_core::scan::IndexStage::Ready => "Ready".into(),
                    _ => "Idle".into(),
                };
                let _ = progress.upgrade_in_event_loop(move |ui| {
                    ui.set_status(text.into());
                    ui.invoke_search(ui.get_query());
                });
            }
        });
        let mut emb = embed::Embedder::load_with_cpu(&model_path(), config.force_cpu).ok();
        if let Some(e) = &emb {
            let label = match &e.device {
                embed::Device::Cpu => "Meaning search on CPU".to_string(),
                embed::Device::DirectMl { adapter } => format!("Meaning search on {adapter}"),
            };
            let _ = weak.upgrade_in_event_loop(move |ui| ui.set_device(label.into()));
        }
        if let Err(e) = kbach_core::locations::index(
            &config.locations,
            emb.as_mut(),
            &events,
            &std::sync::atomic::AtomicBool::new(false),
        ) {
            log(&format!("index: {e:#}"));
        }
    });
}

fn model_path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.parent()
                .map(|p| p.join("models/granite-r1-107m/model.onnx"))
        })
        .filter(|p| p.exists())
        .unwrap_or_else(embed::default_model_path)
}
