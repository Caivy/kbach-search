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
use slint::{ComponentHandle, Model, ModelRc, VecModel};
slint::slint! {
    import "../fonts/Inter.ttf";
    import "../fonts/NotoSansKhmer.ttf";
    import { LineEdit, Button, ScrollView, CheckBox, Palette } from "std-widgets.slint";
    export struct LocationChoice { label: string, checked: bool }
    export struct ResultRow { name: styled-text, folder: string, path: string, source: string, location: string, extension: string, icon: image, kind: string, modified: string, size: string }
    export struct GridCell { text: string, hit: bool }
    export struct GridRow { number: string, focus: bool, cells: [GridCell] }
    export struct TextBlock { text: styled-text, focus: bool, heading: bool }
    export struct PdfPage { image: image, number: int, focus: bool, aspect: float }

    component FileIcon inherits Rectangle {
        in property <image> icon; in property <string> ext; in property <length> size: 32px; in property <bool> dark;
        width: size; height: size;
        if icon.width > 0: Image { width: parent.width; height: parent.height; source: root.icon; image-rendering: smooth; }
        if icon.width == 0: Rectangle { border-radius: 5px; background: root.dark ? #2a2e36 : #f1f3f6; border-width: 1px; border-color: root.dark ? #30353f : #e4e7ec;
            Text { text: root.ext; font-size: root.size * 0.24; font-weight: 600; color: root.dark ? #93a9ff : #2347c5; horizontal-alignment: center; vertical-alignment: center; }
        }
    }
    // Styled text is clipped to this box, so a long passage can never spill over its neighbours.
    component Clipped inherits Rectangle {
        in property <styled-text> text; in property <string> font; in property <length> size: 13px; in property <color> ink; in property <int> lines: 1;
        clip: true; min-width: 0px; horizontal-stretch: 1;
        height: root.lines * root.size * 1.8;
        StyledText { x: 0px; y: 0px; width: parent.width; height: parent.height; text: root.text; default-font-family: root.font; default-font-size: root.size; default-color: root.ink; max-lines: root.lines; vertical-alignment: top; }
    }
    component ActionButton inherits Rectangle {
        in property <string> label; in property <string> keys; in property <bool> primary; in property <color> ink; in property <color> faint; in property <color> accent; in property <color> surface; in property <color> rule;
        callback clicked();
        border-radius: 7px; height: 32px; background: primary ? accent : surface; border-width: primary ? 0px : 1px; border-color: rule;
        HorizontalLayout { padding-left: 12px; padding-right: 12px; spacing: 8px;
            Text { text: root.label; font-size: 12.5px; font-weight: 600; color: root.primary ? root.surface : root.ink; vertical-alignment: center; }
            Text { text: root.keys; font-size: 11px; color: root.primary ? root.surface : root.faint; vertical-alignment: center; }
        }
        TouchArea { clicked => { root.clicked(); } }
    }

    export component Launcher inherits Window {
        title: "kbach-search"; width: 1180px; height: 720px; no-frame: true;
        in property <bool> dark: false;
        callback theme(bool);
        theme(dark) => { Palette.color-scheme = dark ? ColorScheme.dark : ColorScheme.light; }
        init => { Palette.color-scheme = ColorScheme.light; }
        property <color> surface: dark ? #1f2229 : #fcfcfd;
        property <color> rail: dark ? #1b1e24 : #f5f6f8;
        property <color> paper: dark ? #262a32 : #ffffff;
        property <color> rule: dark ? #30353f : #e4e7ec;
        property <color> ink: dark ? #e7e9ec : #1a1d23;
        property <color> sub: dark ? #9aa1ac : #6b7280;
        property <color> faint: dark ? #6a717c : #a3a9b3;
        property <color> chosen: dark ? #2a2f39 : #edf0f6;
        property <color> accent: dark ? #93a9ff : #2347c5;
        property <color> focus-row: dark ? #24324f : #e6ecfb;
        property <color> hit-cell: dark ? #5a4a17 : #fff1b8;
        property <color> name-mark: accent;
        property <color> text-mark: dark ? #c9a45c : #a86b00;
        property <color> meaning-mark: dark ? #5ccbb9 : #0e7f73;
        background: transparent; default-font-family: root.latin-font;
        in property <string> latin-font: "Inter";
        in property <string> installed-font: "Noto Sans Khmer";
        in property <[ResultRow]> rows;
        callback select(int);
        in property <int> selected: 0;
        // Preview of the selected file: 0 message, 1 picture, 2 sheet, 3 document text, 4 loading, 5 PDF pages.
        in property <int> preview-kind: 4;
        in property <string> preview-message;
        in property <image> preview-image;
        in property <[string]> sheet-tabs;
        in property <int> sheet-active;
        in property <[string]> sheet-columns;
        in property <[GridRow]> sheet-rows;
        in property <[TextBlock]> text-blocks;
        in property <[PdfPage]> pdf-pages;
        // Pages shown above the matched one, and the sum of their height-to-width ratios, so the
        // pane can open scrolled to the match.
        in property <int> pdf-before;
        in property <float> pdf-before-aspect;
        in property <string> pdf-note;
        callback sheet-tab(int);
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
        function mark(source: string) -> color { return source == "Meaning" ? root.meaning-mark : source == "Text" ? root.text-mark : root.name-mark; }
        function found-by(source: string) -> string { return source == "Meaning" ? "Similar meaning" : source == "Text" ? "Words inside" : "File name"; }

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
            Rectangle { height: 64px; border-width: 1px; border-color: root.rule;
                if root.query == "": Text {x:24px;y:17px;text:"Search your files";font-size:22px;color:root.faint;}
                HorizontalLayout { padding-left:24px; padding-right:24px;
                    TextInput { text <=> root.query; font-family:root.installed-font; vertical-alignment:center; color:root.ink; font-size:22px; edited => { root.search(self.text); } }
                }
            }
            if root.settings: ScrollView { vertical-stretch: 1; VerticalLayout { padding:22px; spacing:12px;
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
            if !root.settings && root.rows.length == 0: VerticalLayout { vertical-stretch: 1; padding:24px; spacing:8px; alignment: start;
                Text { text: !root.has-locations ? "No folders to search yet" : root.query == "" ? "Type to search your files" : "No files match this search"; font-size:16px; font-weight:600; color:root.ink; }
                Text { text: !root.has-locations ? "Add a folder or choose drives to find files by name, by the words inside them, and by meaning in Khmer or English." : root.query == "" ? "Search by file name, by the words inside a file, or by meaning in Khmer or English." : "Try fewer words, part of a file name, or the same idea in Khmer or English."; wrap:word-wrap; font-size:14px; color:root.sub; }
                if !root.has-locations: Rectangle {width:190px;height:36px;border-radius:7px;background:root.accent;
                    Text {text:"Add a folder    Ctrl+O";font-size:14px;color:root.surface;horizontal-alignment:center;vertical-alignment:center;}
                    TouchArea {clicked => {root.add-folder();}}
                }
            }
            if !root.settings && root.rows.length > 0: HorizontalLayout { vertical-stretch: 1;
                // Results: compact rows, about ten visible.
                Rectangle { width: 420px;
                    ScrollView { VerticalLayout { alignment: start; padding-top: 6px; padding-bottom: 6px;
                        for row[i] in root.rows: Rectangle { height: 58px; background: i == root.selected ? root.chosen : root.surface;
                            HorizontalLayout { padding-left:18px; padding-right:14px; spacing:12px;
                                VerticalLayout { alignment: center; FileIcon { size: 28px; icon: row.icon; ext: row.extension; dark: root.dark; } }
                                VerticalLayout { alignment: center; spacing: 1px; horizontal-stretch: 1; min-width: 0px;
                                    Clipped { text: row.name; font: root.installed-font; size: 14px; ink: root.ink; lines: 1; }
                                    Text { text: row.folder; font-size: 11.5px; color: root.sub; overflow: elide; }
                                }
                                VerticalLayout { alignment: center; spacing: 4px;
                                    Text { text: i < 9 ? "Ctrl+" + (i+1) : ""; font-size: 10.5px; color: root.faint; horizontal-alignment: right; }
                                    HorizontalLayout { alignment: end; Rectangle { width: 7px; height: 7px; border-radius: 3.5px; background: root.mark(row.source); } }
                                }
                            }
                            TouchArea { clicked => { root.select(i); } double-clicked => { root.open(i); } }
                        }
                    } }
                }
                Rectangle { width: 1px; background: root.rule; }
                // Preview of the selected file.
                if root.selected < root.rows.length: VerticalLayout { horizontal-stretch: 1; min-width: 0px;
                    Rectangle { background: root.surface; VerticalLayout { padding-bottom: 10px;
                        HorizontalLayout { padding-left: 20px; padding-right: 18px; padding-top: 14px; padding-bottom: 6px; spacing: 14px;
                            VerticalLayout { alignment: center; FileIcon { size: 36px; icon: root.rows[root.selected].icon; ext: root.rows[root.selected].extension; dark: root.dark; } }
                            VerticalLayout { alignment: center; spacing: 2px; horizontal-stretch: 1; min-width: 0px;
                                Clipped { text: root.rows[root.selected].name; font: root.installed-font; size: 16px; ink: root.ink; lines: 1; }
                                HorizontalLayout { spacing: 14px;
                                    Text { text: root.rows[root.selected].modified + "    " + root.rows[root.selected].size; font-size: 12px; color: root.sub; }
                                    Text { text: root.found-by(root.rows[root.selected].source) + (root.rows[root.selected].location == "" ? "" : ", " + root.rows[root.selected].location); font-size: 12px; color: root.mark(root.rows[root.selected].source); overflow: elide; horizontal-stretch: 1; }
                                }
                            }
                            VerticalLayout { alignment: center; HorizontalLayout { spacing: 8px;
                                ActionButton { label: "Open"; keys: "Enter"; primary: true; ink: root.ink; faint: root.faint; accent: root.accent; surface: root.surface; rule: root.rule; clicked => { root.action("open"); } }
                                ActionButton { label: "Show in folder"; ink: root.ink; faint: root.faint; accent: root.accent; surface: root.surface; rule: root.rule; clicked => { root.action("reveal"); } }
                                ActionButton { label: "Copy path"; ink: root.ink; faint: root.faint; accent: root.accent; surface: root.surface; rule: root.rule; clicked => { root.action("c"); } }
                            } }
                        }
                        HorizontalLayout { padding-left: 70px; padding-right: 20px; Text { text: root.rows[root.selected].path; font-size: 11.5px; color: root.faint; overflow: elide; min-width: 0px; horizontal-stretch: 1; } }
                    } }
                    Rectangle { height: 1px; background: root.rule; }
                    Rectangle { vertical-stretch: 1; background: root.rail; clip: true;
                        if root.preview-kind == 4: Text { text: "Loading preview"; font-size: 13px; color: root.faint; }
                        if root.preview-kind == 0: VerticalLayout { alignment: center; spacing: 14px; padding: 40px;
                            HorizontalLayout { alignment: center; FileIcon { size: 64px; icon: root.rows[root.selected].icon; ext: root.rows[root.selected].extension; dark: root.dark; } }
                            Text { text: root.preview-message; font-size: 13.5px; color: root.sub; wrap: word-wrap; horizontal-alignment: center; }
                        }
                        if root.preview-kind == 1: Image { x: 20px; y: 20px; width: parent.width - 40px; height: parent.height - 40px; source: root.preview-image; image-fit: contain; image-rendering: smooth; }
                        if root.preview-kind == 2: VerticalLayout {
                            ScrollView { vertical-stretch: 1; VerticalLayout { alignment: start; spacing: 0px;
                                HorizontalLayout { spacing: 0px; alignment: start;
                                    Rectangle { width: 52px; height: 26px; background: root.chosen; border-width: 0.5px; border-color: root.rule; }
                                    for c in root.sheet-columns: Rectangle { width: 124px; height: 26px; background: root.chosen; border-width: 0.5px; border-color: root.rule;
                                        Text { text: c; font-size: 11.5px; color: root.sub; horizontal-alignment: center; vertical-alignment: center; }
                                    }
                                }
                                for r in root.sheet-rows: HorizontalLayout { spacing: 0px; alignment: start;
                                    Rectangle { width: 52px; height: 26px; background: r.focus ? root.focus-row : root.chosen; border-width: 0.5px; border-color: root.rule;
                                        Text { text: r.number; font-size: 11.5px; color: root.sub; horizontal-alignment: center; vertical-alignment: center; }
                                    }
                                    for cell in r.cells: Rectangle { width: 124px; height: 26px; clip: true; border-width: 0.5px; border-color: root.rule;
                                        background: cell.hit ? root.hit-cell : r.focus ? root.focus-row : root.paper;
                                        Text { x: 6px; width: parent.width - 12px; text: cell.text; font-family: root.installed-font; font-size: 12.5px; color: root.ink; vertical-alignment: center; overflow: elide; }
                                    }
                                }
                            } }
                            Rectangle { height: 34px; background: root.surface; border-width: 0.5px; border-color: root.rule;
                                HorizontalLayout { padding-left: 12px; spacing: 4px; alignment: start;
                                    for tab[t] in root.sheet-tabs: Rectangle { border-radius: 5px; background: t == root.sheet-active ? root.chosen : transparent;
                                        HorizontalLayout { padding-left: 12px; padding-right: 12px;
                                            Text { text: tab; font-family: root.installed-font; font-size: 12px; font-weight: t == root.sheet-active ? 600 : 400; color: t == root.sheet-active ? root.accent : root.sub; vertical-alignment: center; }
                                        }
                                        TouchArea { clicked => { root.sheet-tab(t); } }
                                    }
                                }
                            }
                        }
                        if root.preview-kind == 5: ScrollView { width: parent.width; height: parent.height;
                            content-y: -(root.pdf-before * 42px + root.pdf-before-aspect * (self.visible-width - 44px));
                            VerticalLayout { alignment: start; padding: 22px; padding-top: 12px; spacing: 0px;
                                for p in root.pdf-pages: VerticalLayout { spacing: 6px; padding-bottom: 18px;
                                    Text { height: 18px; text: "Page " + p.number + (p.focus ? "  ·  match" : ""); font-size: 11.5px; font-weight: p.focus ? 600 : 400; color: p.focus ? root.accent : root.sub; vertical-alignment: center; }
                                    Rectangle { height: self.width * p.aspect; background: #ffffff; border-width: 1px; border-color: p.focus ? root.accent : root.rule; drop-shadow-blur: 6px; drop-shadow-color: #0000001a;
                                        Image { x: 1px; y: 1px; width: parent.width - 2px; height: parent.height - 2px; source: p.image; image-fit: fill; image-rendering: smooth; }
                                    }
                                }
                                if root.pdf-note != "": Text { text: root.pdf-note; font-size: 12px; color: root.faint; wrap: word-wrap; horizontal-alignment: center; }
                            }
                        }
                        if root.preview-kind == 3: ScrollView { width: parent.width; height: parent.height;
                            VerticalLayout { alignment: start; padding: 22px;
                                Rectangle { background: root.paper; border-radius: 8px; border-width: 1px; border-color: root.rule;
                                    VerticalLayout { padding-left: 28px; padding-right: 28px; padding-top: 22px; padding-bottom: 22px; spacing: 4px;
                                        for b in root.text-blocks: Rectangle { border-radius: 5px; background: b.focus ? root.focus-row : transparent;
                                            VerticalLayout { padding-left: 8px; padding-right: 8px; padding-top: b.heading ? 12px : 5px; padding-bottom: 5px;
                                                StyledText { text: b.text; default-font-family: root.installed-font; default-font-size: b.heading ? 12px : 14px; default-color: !b.heading ? root.ink : b.focus ? root.accent : root.sub; }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Rectangle { height:34px; border-width:1px; border-color:root.rule;
                HorizontalLayout {spacing:8px;padding-left:24px;padding-right:24px; Text {text:root.summon-warning == "" ? root.status : root.summon-warning + " · " + root.status;font-size:12px;color:root.sub;vertical-alignment:center;overflow:elide;horizontal-stretch:1;} Text{text:root.device;font-size:12px;color:root.sub;vertical-alignment:center;} Rectangle {width:52px; Text{text:"Settings";font-size:12px;color:root.sub;vertical-alignment:center;} TouchArea{clicked=>{root.settings=true;}}} }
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
    start_preview_worker(ui.as_weak());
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
                            rows.extend(
                                hits.iter()
                                    .map(|h| row_from_hit(root.join(&h.path), h, &query)),
                            );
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
                        show_rows(&ui, &m);
                    }
                });
            }
        }
    });
    let sm = model.clone();
    let sw = ui.as_weak();
    ui.on_select(move |i| {
        if let (Ok(mut m), Some(ui)) = (sm.lock(), sw.upgrade()) {
            if let Some(row) = m.rows.get(i as usize) {
                m.selected = Some(row.id.clone());
                ui.set_selected(i);
                preview_selected(&ui, &m, None);
            }
        }
    });
    let tw = ui.as_weak();
    let tm = model.clone();
    ui.on_sheet_tab(move |t| {
        if let (Some(ui), Ok(m)) = (tw.upgrade(), tm.lock()) {
            let tab = ui.get_sheet_tabs().row_data(t as usize).unwrap_or_default();
            preview_selected(&ui, &m, Some(format!("sheet '{tab}' row 0")));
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
                        preview_selected(&ui, &m, None);
                    }
                    "down" => {
                        m.move_selection(1);
                        ui.set_selected(
                            m.rows
                                .iter()
                                .position(|r| Some(&r.id) == m.selected.as_ref())
                                .unwrap_or(0) as i32,
                        );
                        preview_selected(&ui, &m, None);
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
        // PROTOTYPE: KBACH_DEMO_FOLDER / KBACH_DEMO_QUERY stress the layouts with longer passages.
        let folder = std::env::var("KBACH_DEMO_FOLDER").unwrap_or_else(|_| "../demo/corpus".into());
        let location = kbach_core::location::SearchLocation::folder(std::path::Path::new(&folder))?;
        let mut emb = embed::Embedder::load_with_cpu(&model_path(), true)?;
        let (events, _rx) = mpsc::channel();
        kbach_core::locations::index(
            std::slice::from_ref(&location),
            Some(&mut emb),
            &events,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        let demo_query = std::env::var("KBACH_DEMO_QUERY").unwrap_or_else(|_| "ការ".into());
        let query = demo_query.as_str();
        let hits = kbach_core::locations::search_with_cpu(
            &[location],
            &model_path(),
            query,
            Opts {
                meaning: true,
                rank: Rank::Digup,
                top: 12,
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
            let mut m = LauncherModel::default();
            m.set_query(query.into());
            m.apply(Message::MeaningResults {
                query: query.into(),
                rows: hits
                    .iter()
                    .map(|h| row_from_hit(h.path.clone(), &h.hit, query))
                    .collect(),
            });
            show_rows(&ui, &m);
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

fn row_from_hit(path: std::path::PathBuf, h: &kbach_core::search::Hit, query: &str) -> Row {
    use kbach_core::locations::MatchSource;
    let (source, name_spans, passage_spans) = match kbach_core::locations::match_source(h, query) {
        MatchSource::Filename { spans } => ("", spans, vec![]),
        MatchSource::Text { spans, .. } => ("Text", vec![], spans),
        MatchSource::Meaning { .. } => ("Meaning", vec![], vec![]),
    };
    Row {
        name_spans,
        passage_spans,
        id: path.to_string_lossy().into(),
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        path: path.to_string_lossy().into(),
        source: source.into(),
        location: if source.is_empty() {
            String::new()
        } else {
            h.loc.clone()
        },
        passage: h.snippet.clone(),
        tier: h.tier,
        score: h.score,
    }
}

fn kind_label(name: &str) -> &'static str {
    match extension(name).to_ascii_lowercase().as_str() {
        "doc" | "docx" | "odt" | "rtf" | "wps" => "Word document",
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" | "et" => "Spreadsheet",
        "ppt" | "pptx" | "odp" | "dps" => "Presentation",
        "pdf" => "PDF document",
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "bmp" | "webp" | "gif" | "avif" | "heic" => {
            "Picture"
        }
        "html" | "htm" => "Web page",
        _ => "Text file",
    }
}

/// `C:\Users\Admin\Documents\iCare\JADE` -> `Documents › iCare › JADE`, the part people recognise.
fn folder_trail(path: &str) -> String {
    let display = kbach_search::display_path(path);
    let parent = std::path::Path::new(&display)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parts: Vec<&str> = parent
        .split(['\\', '/'])
        .filter(|p| !p.is_empty())
        .collect();
    let tail = parts.len().saturating_sub(3);
    let mut out = parts[tail..].join("  ›  ");
    if tail > 0 {
        out = format!("{}  ›  …  ›  {out}", parts[0]);
    }
    out
}

fn human_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} bytes"),
    }
}

/// Day-month-year from a timestamp (UTC; good enough for a prototype).
fn human_date(t: std::time::SystemTime) -> String {
    let days = t
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let names = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{day} {} {year}", names[(month - 1) as usize])
}

/// Pushes the model's rows and selection to the window, and previews the selected file.
fn show_rows(ui: &Launcher, m: &LauncherModel) {
    let dark = ui.get_dark();
    ui.set_selected(
        m.rows
            .iter()
            .position(|r| Some(&r.id) == m.selected.as_ref())
            .unwrap_or(0) as i32,
    );
    let rows: Vec<ResultRow> = m
        .rows
        .iter()
        .map(|r| {
            let meta = std::fs::metadata(&r.path).ok();
            ResultRow {
                extension: extension(&r.name).into(),
                icon: app_icon(&r.name),
                name: styled(&r.name, &r.name_spans, dark),
                folder: folder_trail(&r.path).into(),
                path: kbach_search::display_path(&r.path).into(),
                source: r.source.clone().into(),
                location: r.location.clone().into(),
                kind: kind_label(&r.name).into(),
                modified: meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(human_date)
                    .unwrap_or_default()
                    .into(),
                size: meta.map(|m| human_size(m.len())).unwrap_or_default().into(),
            }
        })
        .collect();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));
    preview_selected(ui, m, None);
}

struct PreviewRequest {
    generation: u64,
    path: std::path::PathBuf,
    location: String,
    query: String,
}

/// The newest preview asked for; a result for an older request is dropped when it arrives.
static PREVIEW_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static PREVIEW_REQUESTS: std::sync::OnceLock<Mutex<mpsc::Sender<PreviewRequest>>> =
    std::sync::OnceLock::new();

/// Loads previews one at a time on its own thread, always skipping to the newest request.
fn start_preview_worker(weak: slint::Weak<Launcher>) {
    let (tx, rx) = mpsc::channel::<PreviewRequest>();
    let _ = PREVIEW_REQUESTS.set(Mutex::new(tx));
    std::thread::spawn(move || {
        while let Ok(mut request) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                request = newer;
            }
            let preview =
                kbach_search::preview::load(&request.path, &request.location, &request.query);
            let generation = request.generation;
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if PREVIEW_GENERATION.load(std::sync::atomic::Ordering::Relaxed) == generation {
                    show_preview(&ui, preview);
                }
            });
        }
    });
}

/// Asks for a preview of the selected row unless that exact preview is already shown or loading.
/// `location` overrides the row's match location (a sheet tab the person clicked).
fn preview_selected(ui: &Launcher, m: &LauncherModel, location: Option<String>) {
    thread_local! {
        static SHOWN: std::cell::RefCell<Option<(String, String, String)>> = const { std::cell::RefCell::new(None) };
    }
    let Some(row) = m
        .rows
        .iter()
        .find(|r| Some(&r.id) == m.selected.as_ref())
        .or(m.rows.first())
    else {
        SHOWN.with(|s| *s.borrow_mut() = None);
        return;
    };
    let key = (
        row.path.clone(),
        location.unwrap_or_else(|| row.location.clone()),
        m.query.clone(),
    );
    if SHOWN.with(|s| s.borrow().as_ref() == Some(&key)) {
        return;
    }
    let generation = PREVIEW_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    ui.set_preview_kind(4);
    if let Some(Ok(tx)) = PREVIEW_REQUESTS.get().map(|t| t.lock()) {
        let _ = tx.send(PreviewRequest {
            generation,
            path: key.0.clone().into(),
            location: key.1.clone(),
            query: key.2.clone(),
        });
    }
    SHOWN.with(|s| *s.borrow_mut() = Some(key));
}

fn show_preview(ui: &Launcher, preview: kbach_search::preview::Preview) {
    use kbach_search::preview::Preview;
    match preview {
        Preview::Message(message) => {
            ui.set_preview_message(message.into());
            ui.set_preview_kind(0);
        }
        Preview::Image {
            width,
            height,
            rgba,
        } => {
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                &rgba, width, height,
            );
            ui.set_preview_image(slint::Image::from_rgba8(buffer));
            ui.set_preview_kind(1);
        }
        Preview::Sheet {
            tabs,
            active,
            columns,
            rows,
        } => {
            let tabs: Vec<slint::SharedString> = tabs.into_iter().map(Into::into).collect();
            let columns: Vec<slint::SharedString> = columns.into_iter().map(Into::into).collect();
            let rows: Vec<GridRow> = rows
                .into_iter()
                .map(|r| GridRow {
                    number: r.number.to_string().into(),
                    focus: r.focus,
                    cells: ModelRc::new(VecModel::from(
                        r.cells
                            .into_iter()
                            .map(|c| GridCell {
                                text: c.text.into(),
                                hit: c.hit,
                            })
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect();
            ui.set_sheet_tabs(ModelRc::new(VecModel::from(tabs)));
            ui.set_sheet_active(active as i32);
            ui.set_sheet_columns(ModelRc::new(VecModel::from(columns)));
            ui.set_sheet_rows(ModelRc::new(VecModel::from(rows)));
            ui.set_preview_kind(2);
        }
        Preview::Text { blocks } => {
            let dark = ui.get_dark();
            let blocks: Vec<TextBlock> = blocks
                .into_iter()
                .map(|b| TextBlock {
                    text: if b.heading {
                        slint::StyledText::from_markdown(&format!("**{}**", b.text))
                            .unwrap_or_else(|_| slint::StyledText::from_plain_text(&b.text))
                    } else {
                        styled(&b.text, &b.spans, dark)
                    },
                    focus: b.focus,
                    heading: b.heading,
                })
                .collect();
            ui.set_text_blocks(ModelRc::new(VecModel::from(blocks)));
            ui.set_preview_kind(3);
        }
        Preview::Pages {
            pages,
            focus,
            total,
        } => {
            let aspect = |p: &kbach_core::pdf::PageImage| p.height as f32 / p.width.max(1) as f32;
            ui.set_pdf_before(focus as i32);
            ui.set_pdf_before_aspect(pages[..focus].iter().map(aspect).sum());
            let last = pages.last().map_or(0, |p| p.number);
            ui.set_pdf_note(if last < total {
                format!("Page {last} of {total}. Press Enter to open the whole PDF.").into()
            } else {
                Default::default()
            });
            let pages: Vec<PdfPage> = pages
                .iter()
                .enumerate()
                .map(|(i, p)| PdfPage {
                    aspect: aspect(p),
                    image: slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                        &p.rgba, p.width, p.height,
                    )),
                    number: p.number as i32,
                    focus: i == focus,
                })
                .collect();
            ui.set_pdf_pages(ModelRc::new(VecModel::from(pages)));
            ui.set_preview_kind(5);
        }
    }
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
