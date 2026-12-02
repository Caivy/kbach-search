//! The Explorer bar's controller: what its list shows (quick switch, history, search results),
//! what a pick does, and, on Windows, which Explorer window or Open/Save dialog it docks under.
use super::*;
use kbach_search::bar;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Quick,
    Search,
    History,
}

/// What picking a shown row opens.
#[derive(Clone, Debug)]
struct Item {
    path: String,
    folder: bool,
}

#[derive(Debug)]
struct State {
    /// The docked window and whether it is an Open/Save dialog.
    #[cfg_attr(not(windows), allow(dead_code))]
    target: Option<(isize, bool)>,
    /// The last window reported in the foreground, for the dialog retry.
    #[cfg_attr(not(windows), allow(dead_code))]
    foreground: isize,
    mode: Mode,
    open: bool,
    /// One per shown row.
    items: Vec<Item>,
    headers: usize,
    hint: bool,
    /// Off Windows, the demo corpus stands in for the one folder open in File Explorer.
    #[cfg_attr(windows, allow(dead_code))]
    demo_folder: Option<String>,
}

thread_local! {
    /// The bar's controller, kept for the whole run (UI thread only).
    static BAR: RefCell<Option<BarCtl>> = Default::default();
}

/// Runs `f` with the bar's controller, if it is registered.
pub(crate) fn with_bar(f: impl FnOnce(&BarCtl)) {
    if let Some(ctl) = BAR.with(|b| b.borrow().clone()) {
        f(&ctl);
    }
}

#[derive(Clone)]
pub(crate) struct BarCtl {
    window: slint::Weak<Bar>,
    model: Arc<Mutex<LauncherModel>>,
    config: Arc<Mutex<Config>>,
    tx: mpsc::Sender<SearchRequest>,
    state: Rc<RefCell<State>>,
}

impl BarCtl {
    /// Wires the bar's callbacks and registers the controller for `with_bar`.
    pub(crate) fn register(
        window: &Bar,
        model: Arc<Mutex<LauncherModel>>,
        config: Arc<Mutex<Config>>,
        tx: mpsc::Sender<SearchRequest>,
        options: OptionsCtl,
        demo_folder: Option<String>,
    ) {
        let ctl = Self {
            window: window.as_weak(),
            model,
            config,
            tx,
            state: Rc::new(RefCell::new(State {
                target: None,
                foreground: 0,
                mode: Mode::Quick,
                open: false,
                items: vec![],
                headers: 0,
                hint: false,
                demo_folder,
            })),
        };
        let c = ctl.clone();
        window.on_search(move |q| c.on_search(q.as_str()));
        let c = ctl.clone();
        window.on_action(move |a| c.on_action(a.as_str()));
        let c = ctl.clone();
        window.on_pick(move |i| c.pick(i.max(0) as usize));
        let c = ctl.clone();
        window.on_history(move || c.history());
        window.on_options(move || options.open(Some(4)));
        BAR.with(|b| *b.borrow_mut() = Some(ctl));
    }

    /// Follows the launcher's theme after Options is saved.
    pub(crate) fn apply_theme(&self, dark: bool) {
        if let Some(bar) = self.window.upgrade() {
            bar.invoke_apply_theme(dark);
        }
    }

    fn dark(bar: &Bar) -> bool {
        bar.global::<Theme>().get_dark()
    }

    /// A list row: the name with its match spans, the parent folder as detail.
    fn row(path: &str, name: &str, spans: &[(usize, usize)], folder: bool, dark: bool) -> BarRow {
        let display = kbach_search::display_path(path);
        let parent = std::path::Path::new(&display)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        BarRow {
            name: styled(name, spans, dark),
            khmer: kbach_search::has_khmer(name),
            detail: kbach_search::elide_middle(&parent, 24).into(),
            header: Default::default(),
            icon: if folder { folder_icon() } else { app_icon(name) },
            folder,
            extension: if folder {
                Default::default()
            } else {
                extension(name).into()
            },
            keys: Default::default(),
        }
    }

    /// Shows these rows (or the hint when there are none) and opens the list.
    fn set_rows(&self, mode: Mode, rows: Vec<(BarRow, Item)>, hint: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let headers = rows.iter().filter(|(r, _)| !r.header.is_empty()).count();
        let (rows, items): (Vec<BarRow>, Vec<Item>) = rows.into_iter().unzip();
        let height = bar::list_height(rows.len(), headers, !hint.is_empty());
        {
            let mut s = self.state.borrow_mut();
            s.mode = mode;
            s.open = true;
            s.headers = headers;
            s.hint = !hint.is_empty();
            s.items = items;
        }
        bar.set_rows(ModelRc::new(VecModel::from(rows)));
        bar.set_hint(hint.into());
        bar.set_selected(0);
        bar.set_list_height(height);
        bar.set_list_open(true);
        self.place();
    }

    fn close_list(&self) {
        self.state.borrow_mut().open = false;
        if let Some(bar) = self.window.upgrade() {
            bar.set_list_open(false);
        }
        self.place();
    }

    /// Docks the bar under its target, its list on the side with room (Windows only).
    fn place(&self) {
        #[cfg(windows)]
        {
            let Some(bar) = self.window.upgrade() else {
                return;
            };
            let Some((target, _)) = self.live_target() else {
                return;
            };
            let Some(window) = explorer::bar_window() else {
                return;
            };
            let s = self.state.borrow();
            let scale = bar.window().scale_factor();
            let physical = |logical: f32| (logical * scale).round() as i32;
            let height = bar::window_height(s.items.len(), s.headers, s.hint, s.open);
            let row = physical(bar::BOX_HEIGHT);
            let above = explorer::place(
                window,
                target,
                physical(bar::WIDTH),
                row,
                physical(height) - row,
            );
            drop(s);
            bar.set_list_above(above);
        }
    }

    /// Folders open in other File Explorer windows, named after their window.
    fn open_folders(&self) -> Vec<(String, String)> {
        #[cfg(windows)]
        {
            let target = self.state.borrow().target.map(|(t, _)| t);
            explorer::open_folders()
                .into_iter()
                .filter(|f| Some(f.window) != target)
                .map(|f| (f.name, f.path))
                .collect()
        }
        #[cfg(not(windows))]
        {
            let folder = self.state.borrow().demo_folder.clone();
            folder
                .and_then(|f| std::fs::canonicalize(f).ok())
                .map(|p| {
                    let name = history::file_name(&p);
                    vec![(name, p.to_string_lossy().into_owned())]
                })
                .unwrap_or_default()
        }
    }

    /// The empty box: one row per folder open in File Explorer, the first on Ctrl+G.
    pub(crate) fn quick(&self) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let dark = Self::dark(&bar);
        let rows = self
            .open_folders()
            .into_iter()
            .enumerate()
            .map(|(i, (name, path))| {
                let mut row = Self::row(&path, &bar::quick_switch_name(&name), &[], true, dark);
                row.detail = Default::default();
                if i == 0 {
                    row.keys = "Ctrl+G".into();
                }
                (row, Item { path, folder: true })
            })
            .collect();
        self.set_rows(
            Mode::Quick,
            rows,
            "Open a folder in File Explorer to jump to it here",
        );
    }

    /// The history button: recent folders, then recent files, in the bar's own list.
    pub(crate) fn history(&self) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let dark = Self::dark(&bar);
        let sources = self
            .config
            .lock()
            .map(|c| c.recent_sources.clone())
            .unwrap_or_default();
        let visits = HISTORY
            .lock()
            .map(|h| h.recent(&sources, 60))
            .unwrap_or_default();
        let folders = visits.iter().filter(|v| v.kind == Kind::Folder).take(4);
        let folder_count = folders.clone().count();
        let files = visits
            .iter()
            .filter(|v| v.kind == Kind::File)
            .take(bar::MAX_ROWS - folder_count);
        let mut rows = vec![];
        for (group, visits) in [("Folder", folders.collect::<Vec<_>>()), ("File", files.collect())] {
            for (i, v) in visits.into_iter().enumerate() {
                let path = v.path.to_string_lossy().into_owned();
                let folder = v.kind == Kind::Folder;
                let mut row = Self::row(&path, &history::file_name(&v.path), &[], folder, dark);
                if i == 0 {
                    row.header = group.into();
                }
                rows.push((row, Item { path, folder }));
            }
        }
        self.set_rows(Mode::History, rows, "Nothing opened yet");
    }

    /// Typing: history matches at once, file name results when the worker replies.
    fn on_search(&self, query: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        bar.set_query_khmer(kbach_search::has_khmer(query));
        if query.trim().is_empty() {
            self.quick();
            return;
        }
        let recent = self
            .config
            .lock()
            .map(|c| recent_rows(query, &c))
            .unwrap_or_default();
        if let Ok(mut m) = self.model.lock() {
            m.set_query(query.to_string());
            m.apply(Message::Recent {
                query: query.to_string(),
                rows: recent,
            });
        }
        self.show_search();
        let _ = self.tx.send(SearchRequest {
            surface: Surface::Bar,
            query: query.to_string(),
            meaning: false,
        });
    }

    /// Shows the bar model's first rows; called after typing and when a search reply lands.
    pub(crate) fn show_search(&self) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        if bar.get_query().trim().is_empty() {
            return;
        }
        let dark = Self::dark(&bar);
        let rows = {
            let Ok(m) = self.model.lock() else {
                return;
            };
            m.rows
                .iter()
                .zip(m.headers())
                .take(bar::MAX_ROWS)
                .map(|(r, header)| {
                    let folder = std::path::Path::new(&r.path).is_dir();
                    let mut row = Self::row(&r.path, &r.name, &r.name_spans, folder, dark);
                    row.header = header.into();
                    let item = Item {
                        path: kbach_search::display_path(&r.path),
                        folder,
                    };
                    (row, item)
                })
                .collect::<Vec<_>>()
        };
        self.set_rows(Mode::Search, rows, "No matches yet");
    }

    fn on_action(&self, action: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        match action {
            "up" | "down" => {
                if !self.state.borrow().open {
                    self.open_list(&bar);
                    return;
                }
                let count = self.state.borrow().items.len() as i32;
                if count > 0 {
                    let step = if action == "up" { -1 } else { 1 };
                    bar.set_selected((bar.get_selected() + step).rem_euclid(count));
                }
            }
            "pick" => self.pick(bar.get_selected().max(0) as usize),
            "escape" => {
                self.close_list();
                #[cfg(windows)]
                if let Some((target, _)) = self.live_target() {
                    explorer::focus(target);
                }
            }
            "quick" => {
                if self.state.borrow().mode != Mode::Quick {
                    self.quick();
                }
                self.pick(0);
            }
            _ => {}
        }
    }

    /// The box got focus: show what fits its text.
    fn open_list(&self, bar: &Bar) {
        let query = bar.get_query();
        if query.trim().is_empty() {
            self.quick();
        } else {
            self.on_search(query.as_str());
        }
    }

    /// Opens a row: in a dialog through its file name box, in Explorer by navigating there. Only a
    /// pick that went through is recorded.
    fn pick(&self, index: usize) {
        #[cfg(windows)]
        let Some(target) = self.live_target() else {
            return;
        };
        let Some(item) = self.state.borrow().items.get(index).cloned() else {
            return;
        };
        if let Some(bar) = self.window.upgrade() {
            bar.set_query(Default::default());
            bar.set_query_khmer(false);
        }
        self.close_list();
        #[cfg(windows)]
        let opened = Self::open(Some(target), &item);
        #[cfg(not(windows))]
        let opened = Self::open(None, &item);
        if opened {
            record(&item.path, Origin::ExplorerBar);
        } else {
            log("bar: pick did not go through, not recorded");
        }
    }

    /// Opens the item through the docked dialog or Explorer window, otherwise in a new Explorer
    /// window or the file's app. Returns whether it went through.
    #[cfg_attr(not(windows), allow(unused_variables))]
    fn open(target: Option<(isize, bool)>, item: &Item) -> bool {
        #[cfg(windows)]
        match target {
            Some((dialog, true)) => return explorer::dialog_pick(dialog, &item.path),
            Some((window, false)) if item.folder => {
                if explorer::navigate(window, &item.path) {
                    explorer::focus(window);
                    return true;
                }
            }
            _ => {}
        }
        if item.folder {
            std::process::Command::new("explorer.exe")
                .arg(&item.path)
                .spawn()
                .is_ok()
        } else {
            open_file(&item.path);
            true
        }
    }

    /// Docks under this window, keeping the typed text only when it is the same window.
    #[cfg(windows)]
    fn attach(&self, target: isize, dialog: bool) {
        let changed = self.state.borrow().target.map(|(t, _)| t) != Some(target);
        self.state.borrow_mut().target = Some((target, dialog));
        explorer::watch(target);
        if changed {
            if let Some(bar) = self.window.upgrade() {
                bar.set_query(Default::default());
                bar.set_query_khmer(false);
            }
        }
        self.close_list();
    }

    /// The window the bar is docked under, while it still exists and is shown. A closed or hidden
    /// target detaches the bar, so it never lingers on screen or acts on a dead window.
    #[cfg(windows)]
    fn live_target(&self) -> Option<(isize, bool)> {
        let target = self.state.borrow().target?;
        if explorer::alive(target.0) {
            return Some(target);
        }
        log("bar: docked window closed, hiding the bar");
        self.detach();
        None
    }

    #[cfg(windows)]
    fn detach(&self) {
        let had = self.state.borrow_mut().target.take().is_some();
        self.state.borrow_mut().open = false;
        if let Some(bar) = self.window.upgrade() {
            bar.set_list_open(false);
        }
        if had {
            explorer::watch(0);
            if let Some(window) = explorer::bar_window() {
                explorer::hide(window);
            }
        }
    }

    /// The bar's button under the cursor as the bar comes to the front: the click that brought it
    /// there is that button's, so its own action follows instead of the quick list. Opening the
    /// list mid-click would move the button from under the cursor, and the click would be lost.
    #[cfg(windows)]
    fn button_under_cursor(bar: &Bar, window: isize) -> Option<bar::Button> {
        let scale = bar.window().scale_factor();
        let (x, y) = explorer::cursor_in(window)?;
        bar::button_at(x as f32 / scale, y as f32 / scale)
    }

    /// Follows the foreground window: docks under File Explorer and Open/Save dialogs (each behind
    /// its setting), opens the list when the bar itself is focused, hides otherwise and when the
    /// docked window closes.
    #[cfg(windows)]
    pub(crate) fn on_event(&self, event: explorer::BarEvent, retry: bool) {
        use explorer::{BarEvent, Target};
        let window = match event {
            BarEvent::Moved => return self.place(),
            BarEvent::Gone => {
                self.live_target();
                return;
            }
            BarEvent::Foreground(window) => window,
        };
        self.state.borrow_mut().foreground = window;
        if Some(window) == explorer::bar_window() {
            if let Some(bar) = self.window.upgrade() {
                let open = self.state.borrow().open;
                if !open && self.live_target().is_some() {
                    if let Some(button) = Self::button_under_cursor(&bar, window) {
                        log(&format!("bar: focused by the {button:?} button, no quick list"));
                    } else {
                        self.open_list(&bar);
                    }
                }
            }
            return;
        }
        if explorer::own(window) {
            return self.detach();
        }
        let (explorer_bar, dialog_bar) = self
            .config
            .lock()
            .map(|c| (c.explorer_bar, c.dialog_bar))
            .unwrap_or((false, false));
        match explorer::classify(window) {
            Some(Target::Explorer) if explorer_bar => self.attach(window, false),
            Some(Target::Dialog) if dialog_bar => self.attach(window, true),
            Some(_) => self.detach(),
            None => {
                self.detach();
                // A dialog's file name box can appear just after the dialog comes to the front.
                if retry && dialog_bar && explorer::maybe_dialog(window) {
                    let state = self.state.clone();
                    slint::Timer::single_shot(Duration::from_millis(300), move || {
                        if state.borrow().foreground == window {
                            with_bar(|bar| {
                                bar.on_event(BarEvent::Foreground(window), false)
                            });
                        }
                    });
                }
            }
        }
    }

    /// The demo capture: the bar's list for `KBACH_BAR` (quick, history, or a query searched with
    /// these file name results), above the search row with `KBACH_BAR_ABOVE`.
    pub(crate) fn demo(&self, which: &str, hits: Vec<Row>) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        bar.set_list_above(std::env::var_os("KBACH_BAR_ABOVE").is_some());
        match which {
            "quick" => self.quick(),
            "history" => self.history(),
            query => {
                bar.set_query(query.into());
                bar.set_query_khmer(kbach_search::has_khmer(query));
                let recent = recent_rows(query, &Config::default());
                if let Ok(mut m) = self.model.lock() {
                    m.set_query(query.to_string());
                    m.apply(Message::Recent {
                        query: query.to_string(),
                        rows: recent,
                    });
                    m.apply(Message::KeywordResults {
                        query: query.to_string(),
                        rows: hits,
                    });
                }
                self.show_search();
            }
        }
    }
}
