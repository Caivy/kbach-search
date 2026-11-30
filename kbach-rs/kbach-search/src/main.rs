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
    import { LineEdit, Button, ScrollView, CheckBox, Palette } from "std-widgets.slint";
    export struct LocationChoice { label: string, checked: bool }
    export struct ResultRow { name: styled-text, path: string, source: string, passage: styled-text, extension: string, icon: image }
    export component Launcher inherits Window {
        title: "kbach-search"; width: 640px; height: 420px; no-frame: true;
        in property <bool> dark: false;
        callback theme(bool);
        theme(dark) => { Palette.color-scheme = dark ? ColorScheme.dark : ColorScheme.light; }
        init => { Palette.color-scheme = ColorScheme.light; }
        property <color> surface: dark ? #1f2229 : #fcfcfd;
        property <color> rule: dark ? #30353f : #e4e7ec;
        property <color> ink: dark ? #e7e9ec : #1a1d23;
        property <color> sub: dark ? #9aa1ac : #6b7280;
        background: transparent; default-font-family: root.latin-font;
        in property <string> latin-font: "Inter";
        in property <string> installed-font: "Noto Sans Khmer";
        in property <[ResultRow]> rows;
        in property <int> selected: 0;
        in-out property <bool> settings: false;
        in property <[LocationChoice]> locations;
        in property <bool> has-locations: false;
        in-out property <bool> gpu: true;
        in-out property <bool> autostart: false;
        in-out property <string> exclusions;
        in property <[string]> excluded-folders;
        callback edit-excluded(int, string);
        callback remove-excluded(int);
        callback add-excluded();
        callback choose-location(int, bool);
        callback save-settings(bool, bool, string);
        callback reindex();

        in property <string> status: "Press Ctrl twice to show this window";
        in property <string> summon-warning;
        in property <string> device: "Meaning search on CPU";
        in-out property <string> query;
        callback action(string);
        forward-focus: keys;
        callback search(string); callback add-folder(); callback open(int);
        Rectangle { x: 8px; y: 8px; width: parent.width - 16px; height: parent.height - 16px; border-radius:14px; clip:true; background:root.surface; border-width:1px; border-color:root.rule; drop-shadow-blur:12px; drop-shadow-offset-y:4px; drop-shadow-color:#14203c40;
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
                if root.query == "": Text {x:22px;y:20px;text:"Search your files";font-size:23px;color:root.dark ? #6a717c : #a3a9b3;}
                HorizontalLayout { padding-left:22px; padding-right:22px;
                    TextInput { text <=> root.query; font-family:root.installed-font; vertical-alignment:center; color:root.ink; font-size:23px; edited => { root.search(self.text); } }
                }
            }
            if root.settings: ScrollView { VerticalLayout { padding:22px; spacing:12px;
                Text {text:"Search locations";font-size:16px;font-weight:600;}
                for location[i] in root.locations: CheckBox {text:location.label;checked:location.checked;toggled => {root.choose-location(i,self.checked);} }
                Button {text:"Add a folder";clicked => {root.add-folder();}}
                Text {text:"Excluded folders (one per line)";font-size:14px;}
                for folder[i] in root.excluded-folders: HorizontalLayout {
                    LineEdit {text:folder;edited => {root.edit-excluded(i,self.text);} }
                    Button {text:"Remove";clicked => {root.remove-excluded(i);} }
                }
                Button {text:"Add excluded folder";clicked => {root.add-excluded();}}
                CheckBox {text:"Use GPU for meaning search";checked <=> root.gpu;toggled => {root.save-settings(root.gpu,root.autostart,root.exclusions);root.search(root.query);}}
                CheckBox {text:"Start with Windows";checked <=> root.autostart;toggled => {root.save-settings(root.gpu,root.autostart,root.exclusions);}}
                Button {text:"Start indexing / Reindex";clicked => {root.save-settings(root.gpu,root.autostart,root.exclusions);root.reindex();}}
                Button {text:"Back to search";clicked => {root.settings=false;}}
            } }
            if !root.settings: ScrollView { VerticalLayout { spacing:0px;
                if root.rows.length == 0 && root.has-locations: Rectangle { height:120px;
                    VerticalLayout { padding:22px; spacing:6px;
                        Text { text: root.query == "" ? "Type to search your files" : "No files match this search"; font-size:16px; font-weight:600; color:root.ink; }
                        Text { text: root.query == "" ? "Search by file name, by the words inside a file, or by meaning in Khmer or English." : "Try fewer words, part of a file name, or the same idea in Khmer or English."; wrap:word-wrap; font-size:14px; color:root.sub; }
                    }
                }
                if root.rows.length == 0 && !root.has-locations: Rectangle { height:210px;
                    VerticalLayout { padding:22px; spacing:10px;
                        Text { text:"No folders to search yet"; font-size:16px; font-weight:600; color:root.ink; }
                        Text { text:"Add a folder or choose drives to find files by name, by the words inside them, and by meaning in Khmer or English."; wrap:word-wrap; font-size:14px; color:root.sub; }
                        Rectangle {width:190px;height:36px;horizontal-stretch:0;border-radius:7px;background:root.dark ? #93a9ff : #2347c5;
                            Text {text:"Add a folder    Ctrl+O";font-size:14px;color:root.surface;horizontal-alignment:center;vertical-alignment:center;}
                            TouchArea {clicked => {root.add-folder();}}
                        }
                    }
                }
                for row[i] in root.rows: Rectangle { height: row.source == "" ? 65px : 95px;
                    background: i == root.selected ? (root.dark ? #2a2f39 : #edf0f6) : root.surface;
                    HorizontalLayout { padding-top:10px; padding-bottom:10px; padding-left:22px; padding-right:22px; spacing:14px;
                        if row.icon.width > 0: Image { width:32px; height:32px; source:row.icon; image-rendering:smooth; }
                        if row.icon.width == 0: Rectangle { width:30px; height:34px; border-radius:5px; background:root.dark ? #2a2e36 : #f1f3f6; border-width:1px; border-color:root.rule; Rectangle {x:6px;y:5px;width:18px;height:3px;background:row.extension == "XLSX" ? #1e8a4c : #2b5fc2;} Text {text:row.extension; font-size:8px; color:#2347c5; horizontal-alignment:center;vertical-alignment:bottom;y:18px;height:12px;} }
                        VerticalLayout { horizontal-stretch:1; min-width:0px; spacing:3px;
                            StyledText {default-font-family:root.installed-font;text:row.name; default-font-size:15.5px; default-color:root.ink; max-lines:1;}
                            Text {text:row.path; font-size:12.5px; color:root.sub; overflow:elide;}
                            if row.source != "": HorizontalLayout { spacing:8px;
                                Rectangle { width:row.source == "Meaning" ? 58px : 34px; height:20px; border-radius:4px; background:row.source == "Meaning" ? (root.dark ? #1f3833 : #e3f3f0) : (root.dark ? #2a2e36 : #f1f3f6); Text {text:row.source;font-size:11px;horizontal-alignment:center;vertical-alignment:center;color:row.source == "Meaning" ? (root.dark ? #5ccbb9 : #0e7f73) : root.sub;} }
                                Rectangle {horizontal-stretch:1;
                                    StyledText {text:row.passage;default-font-family:root.installed-font;default-font-size:13px;default-color:root.sub;max-lines:1;}
                                    if row.source == "Meaning": HorizontalLayout {y:19px;height:1px;spacing:3px;for dot in 65: Rectangle {width:2px;height:1px;background:root.dark ? #5ccbb9 : #0e7f73;} }
                                }
                            }
                        }
                        Text {width:44px;horizontal-alignment:right;text:i < 5 ? "Ctrl+" + (i+1) : ""; font-size:12.5px; color:#a3a9b3;}
                    }
                    TouchArea { clicked => {root.open(i);} }
                }
            } }
            Rectangle { height:36px; border-width:1px; border-color:root.rule;
                HorizontalLayout {spacing:8px;padding-left:22px;padding-right:22px; Text {text:root.summon-warning == "" ? root.status : root.summon-warning + " · " + root.status;font-size:12px;color:root.sub;vertical-alignment:center;} Rectangle {horizontal-stretch:1;} Text{text:root.device;font-size:12px;color:root.sub;vertical-alignment:center;} Rectangle {width:44px; Text{text:"Settings";font-size:11px;color:root.sub;vertical-alignment:center;} TouchArea{clicked=>{root.settings=true;}}} }
            }
        }
        }
        }
    }
}
fn main() -> anyhow::Result<()> {
    match run() {
        Ok(()) => Ok(()),
        Err(error) if std::env::var("SLINT_BACKEND").as_deref() != Ok("winit-software") => {
            log(&format!(
                "launcher failed: {error:#}; retrying winit-software"
            ));
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(std::env::args_os().skip(1))
                .env("SLINT_BACKEND", "winit-software")
                .status()?;
            anyhow::ensure!(status.success(), "software renderer retry failed");
            Ok(())
        }
        Err(error) => Err(error),
    }
}
fn run() -> anyhow::Result<()> {
    log(&format!(
        "starting kbach-search, renderer {}",
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "winit-femtovg".into())
    ));
    if std::env::var_os("SLINT_BACKEND").is_none() {
        std::env::set_var("SLINT_BACKEND", "winit-femtovg");
    }
    let ui = Launcher::new()?;
    #[cfg(windows)]
    {
        for base in [
            std::env::var_os("WINDIR").map(|p| std::path::PathBuf::from(p).join("Fonts")),
            std::env::var_os("LOCALAPPDATA")
                .map(|p| std::path::PathBuf::from(p).join("Microsoft/Windows/Fonts")),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(files) = std::fs::read_dir(base) {
                for file in files.flatten() {
                    let name = file.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with("misans")
                        && (name.ends_with(".ttf") || name.ends_with(".otf"))
                    {
                        if name.contains("latin") {
                            ui.set_latin_font("MiSans Latin".into());
                        }
                        if name.contains("khmer") {
                            ui.set_installed_font("MiSans Khmer".into());
                        }
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        ui.set_dark(native::dark());
        ui.invoke_theme(ui.get_dark());
    }
    #[cfg(windows)]
    {
        let weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                log("close: hiding to tray");
                let _ = ui.hide();
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    #[cfg(windows)]
    let _instance = {
        let summon = ui.as_weak();
        let instance = native::start(move || {
            let weak = summon.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    if ui.window().is_visible() && native::focused() {
                        log("summon: hiding foreground launcher");
                        let _ = ui.hide();
                    } else {
                        log("summon: showing launcher");
                        let _ = ui.show();
                        native::position();
                    }
                }
            });
        })?;
        if !instance.summon_available {
            ui.set_summon_warning("Summon unavailable; open from the tray".into());
        }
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
                                label: location_label(l).into(),
                                checked: c.locations.iter().any(|x| x.id == l.id),
                            })
                            .collect::<Vec<_>>(),
                    )));
                    ui.set_has_locations(!c.locations.is_empty());
                }
            }
        }
    }
    let exclusions = Arc::new(Mutex::new(
        config
            .lock()
            .ok()
            .and_then(|c| c.locations.first().map(|l| l.excluded.clone()))
            .unwrap_or_else(kbach_core::config::default_excluded),
    ));
    refresh_exclusions(&ui, &exclusions);
    for remove in [false, true] {
        let items = exclusions.clone();
        let weak = ui.as_weak();
        if remove {
            ui.on_remove_excluded(move |i| {
                if let Ok(mut rows) = items.lock() {
                    if (i as usize) < rows.len() {
                        rows.remove(i as usize);
                    }
                }
                if let Some(ui) = weak.upgrade() {
                    refresh_exclusions(&ui, &items);
                    ui.invoke_save_settings(ui.get_gpu(), ui.get_autostart(), ui.get_exclusions());
                }
            });
        } else {
            ui.on_edit_excluded(move |i, text| {
                if let Ok(mut rows) = items.lock() {
                    if let Some(row) = rows.get_mut(i as usize) {
                        *row = std::path::PathBuf::from(text.as_str());
                    }
                }
                if let Some(ui) = weak.upgrade() {
                    refresh_exclusions(&ui, &items);
                    ui.invoke_save_settings(ui.get_gpu(), ui.get_autostart(), ui.get_exclusions());
                }
            });
        }
    }
    let items = exclusions.clone();
    let ew = ui.as_weak();
    ui.on_add_excluded(move || {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            if let Ok(mut rows) = items.lock() {
                rows.push(folder);
            }
            if let Some(ui) = ew.upgrade() {
                refresh_exclusions(&ui, &items);
                ui.invoke_save_settings(ui.get_gpu(), ui.get_autostart(), ui.get_exclusions());
            }
        }
    });
    let cc = config.clone();
    let ch = choices.clone();
    let cw = ui.as_weak();
    ui.on_choose_location(move |i, checked| {
        if let (Ok(mut c), Ok(choices)) = (cc.lock(), ch.lock()) {
            if let Some(l) = choices.get(i as usize) {
                c.locations.retain(|x| x.id != l.id);
                if checked {
                    c.locations.push(l.clone());
                }
                let _ = c.save(&Config::path());
                if let Some(ui) = cw.upgrade() {
                    ui.set_has_locations(!c.locations.is_empty());
                }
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
        // One read-only searcher per location, kept across queries: `search` picks up newly indexed
        // files itself, so indexing never forces a reload. A location without an index yet is retried.
        let mut searchers: Vec<Option<(std::path::PathBuf, Searcher)>> = Vec::new();
        let mut pending = None;
        let mut revision: Option<(Vec<String>, bool)> = None;
        while let Some(query) = pending.take().or_else(|| rx.recv().ok()) {
            let Ok(c) = worker_config.lock().map(|c| c.clone()) else {
                break;
            };
            let current = Some((
                c.locations.iter().map(|l| l.id.clone()).collect::<Vec<_>>(),
                c.force_cpu,
            ));
            if current != revision {
                searchers = c.locations.iter().map(|_| None).collect();
                revision = current;
            }
            for (slot, location) in searchers.iter_mut().zip(&c.locations) {
                if slot.is_none() {
                    match location.open_read() {
                        Ok(Some(index)) => {
                            let root = index.root.clone();
                            match Searcher::open(index, &path) {
                                Ok(mut s) => {
                                    s.set_force_cpu(c.force_cpu);
                                    *slot = Some((root, s));
                                }
                                Err(e) => log(&format!("search open: {e:#}")),
                            }
                        }
                        Ok(None) => {}
                        Err(e) => log(&format!("search open: {e:#}")),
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
                for (root, s) in searchers.iter_mut().flatten() {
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
                                let source = kbach_core::locations::match_source(&h, &query);
                                let (name_spans, passage_spans) = match source {
                                    kbach_core::locations::MatchSource::Filename { spans } => {
                                        (spans, vec![])
                                    }
                                    kbach_core::locations::MatchSource::Text { spans, .. } => (
                                        vec![],
                                        spans
                                            .into_iter()
                                            .map(|(a, b)| {
                                                (a + h.loc.len() + 2, b + h.loc.len() + 2)
                                            })
                                            .collect(),
                                    ),
                                    _ => (vec![], vec![]),
                                };
                                let path = root.join(&h.path);
                                rows.push(Row {
                                    name_spans,
                                    passage_spans,
                                    id: path.to_string_lossy().into(),
                                    name: path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into(),
                                    path: path.to_string_lossy().into(),
                                    source: match kbach_core::locations::match_source(&h, &query) {
                                        kbach_core::locations::MatchSource::Filename { .. } => "",
                                        kbach_core::locations::MatchSource::Text { .. } => "Text",
                                        kbach_core::locations::MatchSource::Meaning { .. } => {
                                            "Meaning"
                                        }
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
                                    extension: extension(&r.name).into(),
                                    icon: app_icon(&r.name),
                                    name: styled(&r.name, &r.name_spans, ui.get_dark()),
                                    path: kbach_search::display_path(&r.path).into(),
                                    source: r.source.clone().into(),
                                    passage: styled(&r.passage, &r.passage_spans, ui.get_dark()),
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
    let fw = ui.as_weak();
    let fc = choices.clone();
    ui.on_add_folder(move || {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            if let Ok(location) = kbach_core::location::SearchLocation::folder(&folder) {
                if let Ok(mut c) = config.lock() {
                    if !c.locations.iter().any(|l| l.id == location.id) {
                        c.locations.push(location.clone());
                    }
                    if let (Some(ui), Ok(mut choices)) = (fw.upgrade(), fc.lock()) {
                        if !choices.iter().any(|l| l.id == location.id) {
                            choices.push(location);
                        }
                        ui.set_locations(ModelRc::new(VecModel::from(
                            choices
                                .iter()
                                .map(|l| LocationChoice {
                                    label: location_label(l).into(),
                                    checked: c.locations.iter().any(|x| x.id == l.id),
                                })
                                .collect::<Vec<_>>(),
                        )));
                        ui.set_has_locations(!c.locations.is_empty());
                    }
                    if let Err(e) = c.save(&Config::path()) {
                        log(&format!("save: {e:#}"));
                    }
                    let c = c.clone();
                    start_index(c, fw.clone());
                }
            }
        }
    });
    if std::env::args().any(|a| a == "--demo-screenshot") {
        let location =
            kbach_core::location::SearchLocation::folder(std::path::Path::new("../demo/corpus"))?;
        let mut emb = embed::Embedder::load_with_cpu(&model_path(), true)?;
        let (events, _rx) = mpsc::channel();
        kbach_core::locations::index(
            std::slice::from_ref(&location),
            Some(&mut emb),
            &events,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        let query = "ការ";
        let hits = kbach_core::locations::search_with_cpu(
            &[location],
            &model_path(),
            query,
            Opts {
                meaning: true,
                rank: Rank::Digup,
                top: 4,
                gate: 1.5,
            },
            true,
        )?;
        ui.set_query(query.into());
        ui.set_dark(std::env::var_os("KBACH_DARK").is_some());
        ui.invoke_theme(ui.get_dark());
        ui.set_settings(std::env::var_os("KBACH_SETTINGS").is_some());
        if std::env::var_os("KBACH_EMPTY").is_some() {
            ui.set_query("".into());
        }
        if std::env::var_os("KBACH_EMPTY").is_none() {
            ui.set_rows(ModelRc::new(VecModel::from(
                hits.into_iter()
                    .map(|h| {
                        let name = h
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let (source, passage, name_spans, passage_spans) = match h.match_source {
                            kbach_core::locations::MatchSource::Filename { spans } => {
                                ("", String::new(), spans, vec![])
                            }
                            kbach_core::locations::MatchSource::Text {
                                location,
                                snippet,
                                spans,
                            } => {
                                let offset = location.len() + 2;
                                (
                                    "Text",
                                    format!("{location}  {snippet}"),
                                    vec![],
                                    spans
                                        .into_iter()
                                        .map(|(a, b)| (a + offset, b + offset))
                                        .collect(),
                                )
                            }
                            kbach_core::locations::MatchSource::Meaning {
                                location,
                                passage,
                                ..
                            } => ("Meaning", format!("{location}  {passage}"), vec![], vec![]),
                        };
                        ResultRow {
                            extension: extension(&name).into(),
                            icon: app_icon(&name),
                            name: styled(&name, &name_spans, ui.get_dark()),
                            path: h
                                .path
                                .parent()
                                .unwrap_or(std::path::Path::new(""))
                                .display()
                                .to_string()
                                .into(),
                            source: source.into(),
                            passage: styled(&passage, &passage_spans, ui.get_dark()),
                        }
                    })
                    .collect::<Vec<_>>(),
            )));
        }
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
    if !std::env::args().any(|a| a == "--background") {
        ui.show()?;
        #[cfg(windows)]
        native::position();
    }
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
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    };
    static CURRENT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    static SERIAL: Mutex<()> = Mutex::new(());
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut current) = CURRENT.get_or_init(|| Mutex::new(None)).lock() {
        if let Some(old) = current.replace(cancel.clone()) {
            old.store(true, Ordering::Relaxed);
        }
    }
    std::thread::spawn(move || {
        let Ok(_serial) = SERIAL.lock() else { return };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let (events, rx) = mpsc::channel();
        let progress = weak.clone();
        let ids = config
            .locations
            .iter()
            .map(|l| l.id.clone())
            .collect::<Vec<_>>();
        let progress_cancel = cancel.clone();
        let progress_thread = std::thread::spawn(move || {
            let mut stages = std::collections::BTreeMap::new();
            for id in ids {
                stages.insert(id, kbach_core::scan::IndexStage::Idle);
            }
            let mut last_update: Option<std::time::Instant> = None;
            // Re-running the visible query on every progress tick kept restarting the 350 ms meaning
            // debounce, so meaning results never arrived while indexing. Rerun on stage changes, or every 2 s.
            let mut last_rerun: Option<(
                std::mem::Discriminant<kbach_core::scan::IndexStage>,
                std::time::Instant,
            )> = None;
            for (id, stage) in rx {
                stages.insert(id, stage);
                let stage = kbach_search::aggregate_stage(stages.values());
                if matches!(stage,
                    kbach_core::scan::IndexStage::Extracting { done, total }
                    | kbach_core::scan::IndexStage::Embedding { done, total }
                    if done > 0 && done < total)
                    && last_update.is_some_and(|last| last.elapsed() < Duration::from_millis(100))
                {
                    continue;
                }
                last_update = Some(std::time::Instant::now());
                let kind = std::mem::discriminant(&stage);
                let rerun = last_rerun
                    .is_none_or(|(k, at)| k != kind || at.elapsed() >= Duration::from_secs(2));
                if rerun {
                    last_rerun = Some((kind, std::time::Instant::now()));
                }
                let text = match stage {
                    kbach_core::scan::IndexStage::Scanning { files_seen } => {
                        format!("Found {files_seen} files")
                    }
                    kbach_core::scan::IndexStage::Extracting { done, total } => {
                        format!("Indexing {done} of {total} files")
                    }
                    kbach_core::scan::IndexStage::Embedding { done, total } => {
                        format!("Meaning search ready for {done} of {total} documents")
                    }
                    kbach_core::scan::IndexStage::Ready => "Ready".into(),
                    _ => "Idle".into(),
                };
                let cancel = progress_cancel.clone();
                let _ = progress.upgrade_in_event_loop(move |ui| {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    ui.set_status(text.into());
                    if rerun {
                        ui.invoke_search(ui.get_query());
                    }
                });
            }
        });
        let (mut emb, label) = match embed::Embedder::load_with_cpu(&model_path(), config.force_cpu)
        {
            Ok(emb) => {
                let label = match &emb.device {
                    embed::Device::Cpu => "Meaning search on CPU".to_string(),
                    embed::Device::DirectMl { adapter } => format!("Meaning search on {adapter}"),
                };
                (Some(emb), label)
            }
            Err(e) => {
                log(&format!("meaning search unavailable: {e:#}"));
                (None, format!("Meaning search unavailable: {e:#}"))
            }
        };
        let device_cancel = cancel.clone();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !device_cancel.load(Ordering::Relaxed) {
                ui.set_device(label.into());
            }
        });
        if let Err(e) =
            kbach_core::locations::index(&config.locations, emb.as_mut(), &events, &cancel)
        {
            if e.is::<kbach_core::scan::Cancelled>() {
                return;
            }
            log(&format!("index: {e:#}"));
            drop(events);
            // Queue the terminal status after the progress consumer has drained.
            progress_thread.join().ok();
            let message = format!("Indexing stopped: {e:#}");
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if !cancel.load(Ordering::Relaxed) {
                    ui.set_status(message.into());
                }
            });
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

/// The registered app's icon for this file's type, looked up once per extension (UI thread only).
fn app_icon(name: &str) -> slint::Image {
    thread_local! {
        static ICONS: std::cell::RefCell<std::collections::HashMap<String, slint::Image>> = Default::default();
    }
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    ICONS.with(|icons| {
        icons
            .borrow_mut()
            .entry(ext)
            .or_insert_with_key(|_ext| {
                #[cfg(windows)]
                let pixels = native::extension_icon(_ext);
                #[cfg(not(windows))]
                let pixels: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> = None;
                pixels.map(slint::Image::from_rgba8).unwrap_or_default()
            })
            .clone()
    })
}

fn extension(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("FILE")
        .to_uppercase()
}

fn styled(text: &str, spans: &[(usize, usize)], dark: bool) -> slint::StyledText {
    slint::StyledText::from_markdown(&kbach_search::highlight(text, spans, dark))
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(text))
}

fn refresh_exclusions(ui: &Launcher, items: &Mutex<Vec<std::path::PathBuf>>) {
    if let Ok(rows) = items.lock() {
        let strings = rows
            .iter()
            .map(|p| slint::SharedString::from(p.to_string_lossy().as_ref()))
            .collect::<Vec<_>>();
        ui.set_exclusions(
            strings
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
        );
        ui.set_excluded_folders(ModelRc::new(VecModel::from(strings)));
    }
}

fn location_label(location: &kbach_core::location::SearchLocation) -> String {
    let mount = location
        .mount()
        .unwrap_or(std::path::Path::new("Disconnected"));
    match &location.root {
        kbach_core::location::Root::Volume { label, .. } => {
            #[cfg(windows)]
            {
                return format!(
                    "{}  {}  {:.1} GB",
                    mount.display(),
                    label,
                    native::volume_size(mount) as f64 / 1_000_000_000.0
                );
            }
            #[cfg(not(windows))]
            format!("{}  {}", mount.display(), label)
        }
        _ => kbach_search::display_path(&mount.display().to_string()),
    }
}
