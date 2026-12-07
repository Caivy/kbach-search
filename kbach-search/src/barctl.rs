//! The Explorer bar's controller, in two modes: the bar docked under Open/Save dialogs (quick
//! switch, history and search results), and the type-to-search panel that typing in a File
//! Explorer folder opens inside that window's bottom-right corner.
use super::*;
use kbach_search::debug;
use kbach_search::{
    bar,
    type_search::{self, Edges, Entry, Found},
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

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

/// What asked for a pick, named in the log so an unexpected pick shows which path fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    Enter,
    CtrlEnter,
    /// Enter and Ctrl+Enter typed in File Explorer as the panel opened, passed on by the
    /// keyboard hook.
    #[cfg_attr(not(windows), allow(dead_code))]
    TypedEnter,
    #[cfg_attr(not(windows), allow(dead_code))]
    TypedCtrlEnter,
    Click,
    /// Ctrl+1..9.
    CtrlNumber(usize),
    CtrlG,
}

impl std::fmt::Display for Trigger {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Trigger::Enter => write!(f, "enter"),
            Trigger::CtrlEnter => write!(f, "ctrl+enter"),
            Trigger::TypedEnter => write!(f, "enter typed as the panel opened"),
            Trigger::TypedCtrlEnter => write!(f, "ctrl+enter typed as the panel opened"),
            Trigger::Click => write!(f, "click"),
            Trigger::CtrlNumber(n) => write!(f, "ctrl+{n}"),
            Trigger::CtrlG => write!(f, "ctrl+g"),
        }
    }
}

/// The type-to-search panel's Explorer folder and frame.
#[derive(Debug)]
struct Panel {
    /// None for a location with no file path, such as This PC.
    folder: Option<PathBuf>,
    /// The frame the panel was placed in: the panel closes when the window moves.
    #[cfg_attr(not(windows), allow(dead_code))]
    frame: Edges,
    /// When it opened, and whether it already took the keyboard back from a File Explorer
    /// window that took it right after.
    #[cfg_attr(not(windows), allow(dead_code))]
    opened: Instant,
    #[cfg_attr(not(windows), allow(dead_code))]
    retaken: bool,
}

/// How soon after the panel opens a File Explorer window taking the keyboard back counts as that
/// window finishing its own activation, not the user clicking it.
#[cfg_attr(not(windows), allow(dead_code))]
const RETAKE: Duration = Duration::from_millis(1000);

#[derive(Debug)]
struct State {
    /// The docked window: an Open/Save dialog, or the panel's Explorer window.
    #[cfg_attr(not(windows), allow(dead_code))]
    target: Option<isize>,
    /// Set while the bar is the type-to-search panel.
    panel: Option<Panel>,
    /// The last window reported in the foreground, for the dialog retry.
    #[cfg_attr(not(windows), allow(dead_code))]
    foreground: isize,
    /// The dialog the bar last handed a file to. Its app may hang opening the file, and docking
    /// on it again would block in `SetWindowPos` until the app answers, so the bar stays off it
    /// until another window comes to the front.
    #[cfg_attr(not(windows), allow(dead_code))]
    picked: Option<isize>,
    mode: Mode,
    open: bool,
    /// One per shown row.
    items: Vec<Item>,
    /// The open list's height (logical px).
    #[cfg_attr(not(windows), allow(dead_code))]
    list_height: f32,
    /// The entries under each folder the panel searched, and when they were walked.
    walks: HashMap<PathBuf, (Instant, Arc<Vec<Entry>>)>,
    /// Folders being walked now.
    walking: HashSet<PathBuf>,
    /// How many worker replies have reached the bar (the debug route waits on it).
    landed: u64,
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
                panel: None,
                foreground: 0,
                picked: None,
                mode: Mode::Quick,
                open: false,
                items: vec![],
                list_height: 0.0,
                walks: HashMap::new(),
                walking: HashSet::new(),
                landed: 0,
                demo_folder,
            })),
        };
        let c = ctl.clone();
        window.on_search(move |q| c.on_search(q.as_str()));
        let c = ctl.clone();
        window.on_action(move |a| c.on_action(a.as_str()));
        let c = ctl.clone();
        window.on_pick(move |i| c.pick(i.max(0) as usize, false, Trigger::Click));
        let c = ctl.clone();
        window.on_history(move || c.history());
        window.on_options(move || options.open(Some(4)));
        BAR.with(|b| *b.borrow_mut() = Some(ctl));
        // Takes typed keys whose wake-up went missing.
        #[cfg(windows)]
        {
            let timer = Box::leak(Box::new(slint::Timer::default()));
            timer.start(slint::TimerMode::Repeated, Duration::from_millis(50), || {
                with_bar(|bar| bar.take_typed(true))
            });
        }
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

    fn panel(&self) -> bool {
        self.state.borrow().panel.is_some()
    }

    /// How many rows the open list shows before it scrolls.
    fn visible_rows(&self) -> usize {
        if self.panel() {
            type_search::VISIBLE_ROWS
        } else {
            bar::MAX_ROWS
        }
    }

    /// The folder this bar searches first: the panel's, or the one an Open/Save dialog shows now.
    fn search_folder(&self) -> Option<PathBuf> {
        let s = self.state.borrow();
        if let Some(panel) = &s.panel {
            return panel.folder.clone();
        }
        #[cfg(windows)]
        {
            s.target.and_then(explorer::dialog_folder).map(PathBuf::from)
        }
        #[cfg(not(windows))]
        None
    }

    /// A list row: the name with its match spans, the whole parent folder as detail.
    fn row(path: &str, name: &str, spans: &[(usize, usize)], folder: bool, dark: bool) -> BarRow {
        let display = kbach_search::display_path(path);
        let parent = std::path::Path::new(&display)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        BarRow {
            name: styled(name, spans, kbach_search::Mark::window(dark)),
            selected_name: styled(name, spans, kbach_search::Mark::Selected),
            khmer: kbach_search::has_khmer(name),
            detail: parent.into(),
            header: Default::default(),
            icon: if folder { folder_icon() } else { app_icon(name) },
            folder,
            extension: if folder {
                Default::default()
            } else {
                extension(name).into()
            },
            keys: Default::default(),
            crumbs: Default::default(),
        }
    }

    /// Shows these rows (or the hint when there are none) and opens the list. The panel shows up
    /// to 9 rows and scrolls the rest.
    fn set_rows(&self, mode: Mode, rows: Vec<(BarRow, Item)>, hint: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let headers = rows.iter().filter(|(r, _)| !r.header.is_empty()).count();
        let width = if self.panel() { type_search::WIDTH } else { bar::WIDTH };
        let (rows, items): (Vec<BarRow>, Vec<Item>) = rows
            .into_iter()
            .enumerate()
            .map(|(i, (mut row, item))| {
                // Ctrl+1..9 open the first nine rows in every list; a row with its own key
                // (the quick switch's Ctrl+G) keeps that label.
                if row.keys.is_empty() && i < 9 {
                    row.keys = format!("Ctrl+{}", i + 1).into();
                }
                let name = history::file_name(Path::new(&item.path));
                row.detail = bar::fit_detail(&row.detail, &name, width, !row.keys.is_empty()).into();
                let crumbs: Vec<slint::SharedString> =
                    bar::crumbs(&item.path, width).into_iter().map(Into::into).collect();
                row.crumbs = ModelRc::new(VecModel::from(crumbs));
                (row, item)
            })
            .unzip();
        let shown = rows.len().min(self.visible_rows());
        let height = bar::list_height(shown, headers, !hint.is_empty());
        {
            let mut s = self.state.borrow_mut();
            s.mode = mode;
            s.open = true;
            s.list_height = height;
            s.items = items;
        }
        bar.set_rows(ModelRc::new(VecModel::from(rows)));
        bar.set_hint(hint.into());
        bar.set_selected(0);
        bar.set_list_scroll(0.0);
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

    /// Docks the bar under its dialog, its list on the side with room, or shows the panel in its
    /// Explorer window's corner (Windows only).
    fn place(&self) {
        #[cfg(windows)]
        {
            let Some(bar) = self.window.upgrade() else {
                return;
            };
            let Some(target) = self.live_target() else {
                return;
            };
            let Some(window) = explorer::bar_window() else {
                return;
            };
            let s = self.state.borrow();
            let scale = bar.window().scale_factor();
            let physical = |logical: f32| (logical * scale).round() as i32;
            let list = if s.open { s.list_height } else { 0.0 };
            let height = physical(bar::BOX_HEIGHT + list);
            if s.panel.is_some() {
                drop(s);
                let width = physical(type_search::WIDTH);
                let margin = physical(type_search::MARGIN);
                if !explorer::place_panel(window, target, width, height, margin) {
                    debug::log("bar: the panel's Explorer window is minimised or hidden, closing");
                    self.detach();
                }
                return;
            }
            let row = physical(bar::BOX_HEIGHT);
            let above = explorer::place(window, target, physical(bar::WIDTH), row, height - row);
            drop(s);
            bar.set_list_above(above);
        }
    }

    /// Folders open in other File Explorer windows, named after their window.
    fn open_folders(&self) -> Vec<(String, String)> {
        #[cfg(windows)]
        {
            let target = self.state.borrow().target;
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

    /// Typing: history matches at once, file name results when the worker replies. In the panel
    /// the folder's and its subfolders' entries come first.
    fn on_search(&self, query: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        bar.set_query_khmer(kbach_search::has_khmer(query));
        if query.trim().is_empty() {
            if self.panel() {
                self.close_list();
            } else {
                self.quick();
            }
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
        if let Some(folder) = self.search_folder() {
            self.walk(folder);
        }
        self.show_search();
        let _ = self.tx.send(SearchRequest {
            surface: Surface::Bar,
            query: query.to_string(),
            meaning: false,
        });
    }

    /// The debug route's lever: types `query` into the bar as a keystroke would, and returns how
    /// many worker replies had landed before.
    pub(crate) fn debug_type(&self, query: &str) -> u64 {
        let before = self.state.borrow().landed;
        if let Some(bar) = self.window.upgrade() {
            bar.set_query(query.into());
        }
        self.on_search(query);
        before
    }

    /// A worker reply reached the bar.
    pub(crate) fn landed(&self) {
        self.state.borrow_mut().landed += 1;
    }

    /// The debug route's view: worker replies landed so far, whether the searched folder is still
    /// being walked, the folder searched first, and the rows shown.
    pub(crate) fn debug_rows(&self) -> (u64, bool, Option<PathBuf>, serde_json::Value) {
        let folder = self.search_folder();
        let s = self.state.borrow();
        let details: Vec<String> = self.window.upgrade().map_or(vec![], |bar| {
            bar.get_rows().iter().map(|r| r.detail.to_string()).collect()
        });
        let rows = s
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                serde_json::json!({
                    "name": history::file_name(Path::new(&item.path)),
                    "detail": details.get(i),
                    "folder": item.folder,
                    "path": item.path,
                })
            })
            .collect();
        let walking = folder.as_ref().is_some_and(|f| s.walking.contains(f));
        (s.landed, walking, folder, serde_json::Value::Array(rows))
    }

    /// Shows the bar model's first rows; called after typing and when a search reply lands.
    pub(crate) fn show_search(&self) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        if bar.get_query().trim().is_empty() {
            return;
        }
        if self.panel() || self.search_folder().is_some() {
            return self.show_folder_rows();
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

    /// The rows of a bar with a folder: its entries and its subfolders' ranked together, then the
    /// history and index rows of the bar model.
    fn show_folder_rows(&self) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let query = bar.get_query().to_string();
        if query.trim().is_empty() {
            return self.close_list();
        }
        let folder = self.search_folder();
        let (entries, walking) = {
            let s = self.state.borrow();
            let folder = folder.as_ref();
            (
                folder.and_then(|f| s.walks.get(f)).map(|(_, e)| e.clone()),
                folder.is_some_and(|f| s.walking.contains(f)),
            )
        };
        let found: Vec<Found> = self
            .model
            .lock()
            .map(|m| {
                m.rows
                    .iter()
                    .take(type_search::MAX_ROWS)
                    .map(|r| Found {
                        name: r.name.clone(),
                        spans: r.name_spans.clone(),
                        path: r.path.clone(),
                        folder: Path::new(&r.path).is_dir(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let entries = entries.as_deref().map_or(&[][..], |e| e.as_slice());
        let hits = type_search::rows(&query, entries, found, type_search::MAX_ROWS);
        let dark = Self::dark(&bar);
        let rows = hits
            .into_iter()
            .map(|hit| {
                let mut row = Self::row(&hit.path, &hit.name, &hit.spans, hit.folder, dark);
                row.detail = hit.detail.into();
                let item = Item {
                    path: hit.path,
                    folder: hit.folder,
                };
                (row, item)
            })
            .collect();
        let hint = if walking {
            "Searching this folder..."
        } else {
            "No matches yet"
        };
        self.set_rows(Mode::Search, rows, hint);
    }

    /// Walks a searched folder on a background thread, unless a recent walk is cached or one
    /// is under way. The rows refresh when it lands.
    fn walk(&self, folder: PathBuf) {
        {
            let mut s = self.state.borrow_mut();
            let fresh = s
                .walks
                .get(&folder)
                .is_some_and(|(at, _)| at.elapsed() < type_search::STALE);
            if fresh || !s.walking.insert(folder.clone()) {
                return;
            }
        }
        debug::spawn("bar-walk", move || {
            let walk = debug::span("bar.walk", folder.display().to_string());
            let entries = type_search::walk(
                &folder,
                type_search::DEPTH,
                type_search::CAP,
                type_search::BUDGET,
            );
            drop(walk);
            let _ = slint::invoke_from_event_loop(move || {
                with_bar(|bar| bar.walked(folder, Arc::new(entries)))
            });
        });
    }

    fn walked(&self, folder: PathBuf, entries: Arc<Vec<Entry>>) {
        {
            let mut s = self.state.borrow_mut();
            s.walking.remove(&folder);
            s.walks.insert(folder.clone(), (Instant::now(), entries));
        }
        let searching = {
            let s = self.state.borrow();
            s.open && s.mode == Mode::Search
        };
        if searching && self.search_folder().as_ref() == Some(&folder) {
            self.show_folder_rows();
        }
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
                    let selected = (bar.get_selected() + step).rem_euclid(count);
                    bar.set_selected(selected);
                    // The list scrolls as little as keeps the selection in view.
                    let first = (-bar.get_list_scroll() / bar::ROW_HEIGHT).round().max(0.0);
                    let first = type_search::first_visible(
                        selected as usize,
                        first as usize,
                        self.visible_rows(),
                    );
                    bar.set_list_scroll(-(first as f32) * bar::ROW_HEIGHT);
                }
            }
            "pick" => self.pick(bar.get_selected().max(0) as usize, false, Trigger::Enter),
            "select" => self.pick(bar.get_selected().max(0) as usize, true, Trigger::CtrlEnter),
            "escape" => {
                #[cfg(windows)]
                {
                    if self.panel() {
                        // Hides the panel and gives the keyboard back to its Explorer window.
                        self.detach();
                        return;
                    }
                    self.close_list();
                    if let Some(target) = self.live_target() {
                        explorer::focus(target);
                    }
                }
                #[cfg(not(windows))]
                self.close_list();
            }
            "quick" => {
                if self.panel() {
                    return;
                }
                let shown = {
                    let s = self.state.borrow();
                    s.open && s.mode == Mode::Quick
                };
                if !shown {
                    self.quick();
                }
                self.pick(0, false, Trigger::CtrlG);
            }
            number => {
                if let Ok(n @ 1..=9) = number.parse::<usize>() {
                    self.pick(n - 1, false, Trigger::CtrlNumber(n));
                }
            }
        }
    }

    /// The box got focus: show what fits its text.
    fn open_list(&self, bar: &Bar) {
        let query = bar.get_query();
        if query.trim().is_empty() {
            if !self.panel() {
                self.quick();
            }
        } else {
            self.on_search(query.as_str());
        }
    }

    /// Opens a row. In a dialog, through its file name box. From the panel, a folder opens in its
    /// Explorer window and a file in its app, or, with `select` (Ctrl+Enter), selected in that
    /// window; the panel then closes. Only a row of the open list can be picked, so a pick closes
    /// the list and a second key press finds nothing to open. The log names what asked for the
    /// pick. Only a pick that went through is recorded.
    fn pick(&self, index: usize, select: bool, trigger: Trigger) {
        #[cfg(windows)]
        let Some(target) = self.live_target() else {
            return;
        };
        let item = {
            let s = self.state.borrow();
            s.open.then(|| s.items.get(index).cloned()).flatten()
        };
        let Some(item) = item else {
            return;
        };
        debug::log(&format!(
            "bar: pick row {} by {trigger}: {}",
            index + 1,
            item.path
        ));
        if let Some(bar) = self.window.upgrade() {
            bar.set_query(Default::default());
            bar.set_query_khmer(false);
        }
        self.close_list();
        #[cfg(windows)]
        let opened = if self.panel() {
            let opened = Self::open_in_explorer(target, &item, select);
            self.detach();
            opened
        } else {
            // A picked file closes the dialog, and its app may hang while it opens the file.
            // Moving a bar owned by that dialog waits on the app's thread, and once the bar
            // stops responding Windows gives its "Not Responding" ghost a taskbar button.
            if !item.folder {
                self.detach();
                self.state.borrow_mut().picked = Some(target);
            }
            Self::open(Some(target), &item)
        };
        #[cfg(not(windows))]
        let opened = {
            let _ = select;
            Self::open(None, &item)
        };
        if opened {
            record(&item.path, Origin::ExplorerBar);
        } else {
            debug::log("bar: pick did not go through, not recorded");
        }
    }

    /// Opens the item through the docked dialog, otherwise in a new Explorer window or the file's
    /// app. Returns whether it went through.
    #[cfg_attr(not(windows), allow(unused_variables))]
    fn open(dialog: Option<isize>, item: &Item) -> bool {
        #[cfg(windows)]
        if let Some(dialog) = dialog {
            return explorer::dialog_pick(dialog, &item.path);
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

    /// The panel's pick: a folder opens in its Explorer window, a file in its app, or, with
    /// `select`, selected in that window, which first goes to the file's folder if it shows
    /// another one.
    #[cfg(windows)]
    fn open_in_explorer(target: isize, item: &Item, select: bool) -> bool {
        if item.folder {
            return explorer::navigate(target, &item.path);
        }
        if !select {
            open_file(&item.path);
            return true;
        }
        if explorer::select(target, &item.path) {
            return true;
        }
        let Some(parent) = Path::new(&item.path).parent() else {
            return false;
        };
        if !explorer::navigate(target, &parent.to_string_lossy()) {
            return false;
        }
        Self::select_when_shown(target, item.path.clone(), 30);
        true
    }

    /// Selects the file once the Explorer window shows its folder, checking every 100 ms.
    #[cfg(windows)]
    fn select_when_shown(target: isize, path: String, tries: u32) {
        slint::Timer::single_shot(Duration::from_millis(100), move || {
            if explorer::select(target, &path) {
                return;
            }
            if tries == 0 {
                debug::log("bar: Ctrl+Enter could not select the file, its folder never showed");
            } else {
                Self::select_when_shown(target, path, tries - 1);
            }
        });
    }

    /// Docks under this Open/Save dialog, keeping the typed text only when it is the same one.
    #[cfg(windows)]
    fn attach(&self, target: isize) {
        if self.panel() {
            self.detach();
        }
        let changed = self.state.borrow().target != Some(target);
        self.state.borrow_mut().target = Some(target);
        explorer::watch(target);
        if let Some(bar) = self.window.upgrade() {
            bar.set_panel(false);
            if changed {
                bar.set_query(Default::default());
                bar.set_query_khmer(false);
            }
        }
        self.close_list();
    }

    /// Acts on the keys the hook took for the panel, in typing order. `late` when the timer found
    /// keys whose wake-up never came.
    #[cfg(windows)]
    fn take_typed(&self, late: bool) {
        let typed = explorer::take_typed();
        if late && !typed.is_empty() {
            debug::log(&format!(
                "bar: {} key(s) typed in File Explorer arrived without their wake-up",
                typed.len()
            ));
        }
        for (window, typing) in typed {
            self.typed(window, typing);
        }
    }

    /// A key the hook took from this File Explorer window: text opens the type-to-search panel
    /// there, or, with the panel already open there, the key acts on it as it would once the
    /// panel holds the keyboard (keys typed before it did).
    #[cfg(windows)]
    fn typed(&self, window: isize, typing: explorer::Typing) {
        if self.panel() && self.state.borrow().target == Some(window) {
            self.panel_key(typing);
        } else if let explorer::Typing::Text(text) = typing {
            self.open_panel(window, &text);
        } else {
            debug::log(&format!(
                "bar: {typing:?} typed as the panel opened came after it closed, dropped"
            ));
        }
        self.settle_keyboard();
    }

    /// A key typed for the open panel before it held the keyboard.
    #[cfg(windows)]
    fn panel_key(&self, typing: explorer::Typing) {
        use explorer::Typing;
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let edit = |change: &dyn Fn(&mut String)| {
            let mut query = bar.get_query().to_string();
            change(&mut query);
            bar.set_query(query.as_str().into());
            bar.invoke_caret_to(query.len() as i32);
            self.on_search(&query);
        };
        match typing {
            Typing::Text(text) => edit(&|query| query.push_str(&text)),
            Typing::Backspace => edit(&|query| {
                query.pop();
            }),
            // Enter picks only what the panel already lists for the whole query, folder walk
            // included; otherwise it is dropped, never kept for rows still to come.
            Typing::Enter { select, repeat } => {
                let ready = {
                    let s = self.state.borrow();
                    let walking = s
                        .panel
                        .as_ref()
                        .and_then(|p| p.folder.as_ref())
                        .is_some_and(|f| s.walking.contains(f));
                    s.open && !s.items.is_empty() && !walking
                };
                if repeat {
                    debug::log("bar: a held Enter typed as the panel opened, dropped");
                } else if ready {
                    let trigger = if select {
                        Trigger::TypedCtrlEnter
                    } else {
                        Trigger::TypedEnter
                    };
                    self.pick(bar.get_selected().max(0) as usize, select, trigger);
                } else {
                    debug::log("bar: Enter typed before the panel listed its rows, dropped");
                }
            }
            Typing::Escape => self.on_action("escape"),
            Typing::Up => self.on_action("up"),
            Typing::Down => self.on_action("down"),
        }
    }

    /// Opens the type-to-search panel in this Explorer window with the typed text.
    #[cfg(windows)]
    fn open_panel(&self, window: isize, text: &str) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        if !self.config.lock().is_ok_and(|c| c.explorer_type_search) {
            debug::log("bar: typing in File Explorer, but type to search is off in the settings");
            return;
        }
        self.detach();
        // Closing another panel stopped the hook taking keys; this one needs them until it holds
        // the keyboard.
        explorer::take_typing_for(window);
        let folder = explorer::folder(window).map(PathBuf::from);
        debug::log(&format!(
            "bar: type-to-search in {}",
            folder
                .as_ref()
                .map_or("a location with no folder".into(), |f| f.display().to_string())
        ));
        {
            let mut s = self.state.borrow_mut();
            s.target = Some(window);
            s.panel = Some(Panel {
                folder: folder.clone(),
                frame: explorer::frame_edges(window),
                opened: Instant::now(),
                retaken: false,
            });
        }
        explorer::watch(window);
        if let Some(folder) = folder {
            self.walk(folder);
        }
        bar.set_panel(true);
        bar.set_list_above(true);
        bar.set_query(text.into());
        self.on_search(text);
        if !self.panel() {
            return;
        }
        if let Some(panel) = explorer::bar_window() {
            if !explorer::activate(panel) {
                debug::log("bar: the panel could not take the keyboard");
            }
        }
        bar.invoke_caret_to(text.len() as i32);
    }

    /// Stops the hook taking File Explorer's keys for the panel once the panel is in front, so
    /// keys reach it directly, or once no panel is open. Until then the hook keeps passing them
    /// on, in the order they were typed.
    #[cfg(windows)]
    fn settle_keyboard(&self) {
        let in_front = explorer::bar_window().is_some_and(|bar| explorer::foreground() == bar);
        if !self.panel() || in_front {
            explorer::stop_taking_typing();
        }
    }

    /// The File Explorer window of a panel that just opened taking the keyboard back, as a window
    /// that is itself just opening does: the panel takes it again, once, rather than closing
    /// under the user's typing. True when it did.
    #[cfg(windows)]
    fn retake(&self, window: isize) -> bool {
        let retake = {
            let mut s = self.state.borrow_mut();
            let here = s.target == Some(window);
            match s.panel.as_mut() {
                Some(panel) if here && !panel.retaken && panel.opened.elapsed() < RETAKE => {
                    panel.retaken = true;
                    true
                }
                _ => false,
            }
        };
        if !retake {
            return false;
        }
        debug::log("bar: File Explorer took the keyboard back as the panel opened, taking it again");
        if let Some(bar) = explorer::bar_window() {
            if !explorer::activate(bar) {
                debug::log("bar: the panel could not take the keyboard back");
            }
        }
        self.settle_keyboard();
        true
    }

    /// The docked window, while it still exists. A closed target detaches the bar, so it never
    /// acts on a dead window. A target not shown yet, or hidden, keeps it: `place` hides the bar
    /// until the target's show event docks it.
    #[cfg(windows)]
    fn live_target(&self) -> Option<isize> {
        let target = self.state.borrow().target?;
        if explorer::alive(target) {
            return Some(target);
        }
        debug::log("bar: docked window closed, hiding the bar");
        self.detach();
        None
    }

    /// Hides the bar or the panel. The panel, when it has the keyboard, first gives it back to
    /// its Explorer window if that is still there.
    #[cfg(windows)]
    fn detach(&self) {
        let (target, panel) = {
            let mut s = self.state.borrow_mut();
            s.open = false;
            (s.target.take(), s.panel.take())
        };
        if panel.is_some() {
            explorer::stop_taking_typing();
        }
        if let Some(bar) = self.window.upgrade() {
            bar.set_list_open(false);
            if panel.is_some() {
                bar.set_query(Default::default());
                bar.set_query_khmer(false);
            }
        }
        let Some(target) = target else {
            return;
        };
        explorer::watch(0);
        if let Some(window) = explorer::bar_window() {
            if panel.is_some() && explorer::foreground() == window && explorer::restored(target) {
                explorer::focus(target);
            }
            explorer::hide(window);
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

    /// Follows the hook thread's reports. The bar docks under Open/Save dialogs (behind their
    /// setting), opens its list when the bar itself is focused, and hides otherwise and when the
    /// dialog closes. Typing in File Explorer opens the panel, which closes when it loses the
    /// keyboard or its Explorer window moves, minimises or closes.
    #[cfg(windows)]
    pub(crate) fn on_event(&self, event: explorer::BarEvent, retry: bool) {
        use explorer::{BarEvent, Target};
        let window = match event {
            BarEvent::Typed => return self.take_typed(false),
            BarEvent::Moved => {
                let moved = {
                    let s = self.state.borrow();
                    match (&s.panel, s.target) {
                        (Some(panel), Some(target)) => {
                            Some(explorer::frame_edges(target) != panel.frame)
                        }
                        _ => None,
                    }
                };
                match moved {
                    Some(true) => {
                        debug::log("bar: the panel's Explorer window moved, closing");
                        self.detach();
                    }
                    Some(false) => {}
                    None => self.place(),
                }
                return;
            }
            BarEvent::Gone => {
                // Destroyed: detach. Hidden: the bar hides with it until it is shown again.
                if self.live_target().is_some() {
                    self.place();
                }
                return;
            }
            BarEvent::Foreground(window) => window,
        };
        let bar_window = explorer::bar_window();
        // A late report of a window that was in front before the bar took the foreground, such
        // as a File Explorer window that has just opened. The bar's own report follows it, and
        // acting on this one would close the panel or list the user is typing in.
        if Some(window) != bar_window && bar_window.is_some_and(|bar| explorer::foreground() == bar)
        {
            if self.panel() {
                debug::log(&format!(
                    "bar: ignored a late foreground report ({window:#x}), the panel is in front"
                ));
            }
            return;
        }
        self.state.borrow_mut().foreground = window;
        if Some(window) == bar_window {
            if self.panel() {
                self.settle_keyboard();
                return;
            }
            if let Some(bar) = self.window.upgrade() {
                let open = self.state.borrow().open;
                if !open && self.live_target().is_some() {
                    if let Some(button) = Self::button_under_cursor(&bar, window) {
                        debug::log(&format!("bar: focused by the {button:?} button, no quick list"));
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
        if self.retake(window) {
            return;
        }
        {
            let mut s = self.state.borrow_mut();
            if s.picked == Some(window) {
                return;
            }
            s.picked = None;
        }
        let dialog_bar = self.config.lock().map(|c| c.dialog_bar).unwrap_or(false);
        match explorer::classify(window) {
            Some(Target::Dialog) if dialog_bar => self.attach(window),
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
                self.demo_search(query, hits);
            }
        }
    }

    /// The demo capture of the type-to-search panel (`KBACH_BAR=type`): `query` typed in File
    /// Explorer on `folder`, with these file name results.
    pub(crate) fn demo_panel(&self, folder: &Path, query: &str, hits: Vec<Row>) {
        let Some(bar) = self.window.upgrade() else {
            return;
        };
        let entries = type_search::walk(
            folder,
            type_search::DEPTH,
            type_search::CAP,
            Duration::from_secs(5),
        );
        {
            let mut s = self.state.borrow_mut();
            s.walks
                .insert(folder.to_path_buf(), (Instant::now(), Arc::new(entries)));
            s.panel = Some(Panel {
                folder: Some(folder.to_path_buf()),
                frame: Edges::default(),
                opened: Instant::now(),
                retaken: false,
            });
        }
        bar.set_panel(true);
        bar.set_list_above(true);
        bar.set_query(query.into());
        self.demo_search(query, hits);
        bar.invoke_caret_to(query.len() as i32);
    }

    fn demo_search(&self, query: &str, hits: Vec<Row>) {
        if let Some(bar) = self.window.upgrade() {
            bar.set_query_khmer(kbach_search::has_khmer(query));
        }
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
