#![cfg_attr(windows, windows_subsystem = "windows")]
use kbach_core::{
    config::Config,
    embed,
    locations::{LocationHit, LocationSearch, MatchSource},
    search::{Opts, Rank},
};
use kbach_search::debug;
use kbach_search::{
    bar::{Pending, SearchRequest, Surface},
    history::{self, History, Kind, Origin},
    meaning::{self, Download, OnSave},
    update::{self, Installation, UpdateAction, UpdateEvent, UpdateState, UpdateWork},
    LauncherModel, Message, PreviewRequest, Row,
};
use std::{
    collections::HashSet,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
#[cfg(windows)]
mod explorer;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(windows)]
mod watch;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
slint::slint! {
    export { Theme } from "../ui/theme.slint";
    export { Launcher, ResultRow, ActionItem, GridCell, GridRow, TextBlock, PdfPage } from "../ui/launcher.slint";
    export { Options, LocationChoice } from "../ui/options.slint";
    export { Bar, BarRow } from "../ui/bar.slint";
    export { Welcome, WelcomeStep, PlaceTile, PlaceKind, ReadProgress } from "../ui/welcome.slint";
}
mod barctl;
mod welcome;
use barctl::{with_bar, BarCtl};
fn main() -> anyhow::Result<()> {
    // Setup runs this once so Windows Defender scans the new executable during install, not at first launch.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // A windows-subsystem app has no stderr: without this a panicking worker thread dies unseen.
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        debug::log(&format!("panic in {}: {info}", thread.name().unwrap_or("unnamed thread")));
    }));
    match run() {
        Ok(()) => Ok(()),
        Err(error) if std::env::var("SLINT_BACKEND").as_deref() != Ok("winit-software") => {
            debug::log(&format!(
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
    let startup = debug::span("startup", "");
    debug::log(&format!(
        "starting kbach-search {}, renderer {}",
        env!("CARGO_PKG_VERSION"),
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "winit-femtovg".into())
    ));
    debug::start_watchdog();
    let heartbeat = slint::Timer::default();
    heartbeat.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        debug::heartbeat,
    );
    if std::env::var_os("SLINT_BACKEND").is_none() {
        std::env::set_var("SLINT_BACKEND", "winit-femtovg");
    }
    // COM on the UI thread: the Explorer bar reads File Explorer windows through IShellWindows.
    #[cfg(windows)]
    native::com_init();
    let ui = Launcher::new()?;
    let config = Arc::new(Mutex::new(Config::load(&Config::path())?));
    let look = Look::detect();
    look.apply(&ui.global::<Theme>());
    ui.invoke_apply_theme(config.lock().map(|c| dark_theme(c.theme)).unwrap_or(false));
    let demo = std::env::args().any(|a| a == "--demo-screenshot");
    #[cfg_attr(not(windows), allow(unused_variables))]
    let live = start_live_sources(ui.as_weak(), demo);
    #[cfg(windows)]
    {
        let weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                debug::log("close: hiding to tray");
                let _ = ui.hide();
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    #[cfg(windows)]
    explorer::set_type_search(config.lock().is_ok_and(|c| c.explorer_type_search));
    #[cfg(windows)]
    explorer::on_events(|event| {
        let _ = slint::invoke_from_event_loop(move || with_bar(|bar| bar.on_event(event, true)));
    });
    // The demo screenshot runs beside an installed copy: it neither takes the single instance nor
    // hooks the keyboard.
    #[cfg(windows)]
    let _instance = if demo {
        None
    } else {
        let summon = ui.as_weak();
        let summon_live = live.clone();
        let instance = native::start(move |request| {
            let weak = summon.clone();
            let live = summon_live.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let toggle = matches!(request, native::Summon::Toggle);
                if toggle && welcome::take_summon() {
                    debug::log("summon: the first-run window took the double Ctrl as practice");
                    return;
                }
                let _s = debug::span("summon", if toggle { "toggle" } else { "show" });
                if let Some(ui) = weak.upgrade() {
                    if toggle
                        && ui.window().is_visible()
                        && native::focused()
                    {
                        debug::log("summon: hiding foreground launcher");
                        native::return_to_previous();
                        let _ = ui.hide();
                    } else if welcome::resume() {
                        debug::log("summon: no place chosen yet, showing the first-run window");
                    } else {
                        debug::log("summon: showing launcher");
                        let _ = ui.show();
                        native::position();
                        ui.invoke_refresh_recent();
                        let _ = live.send(());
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
        Some(instance)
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
                            if !welcome::resume() {
                                show_launcher(&ui);
                            }
                        } else if event.id == ids[1] {
                            ui.invoke_options();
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
    ui.set_has_locations(config.lock().is_ok_and(|c| !c.locations.is_empty()));
    let options = OptionsCtl::new(&ui, config.clone(), &look)?;
    // A download stopped by quitting resumes where its partial file ends.
    if let Ok(c) = config.lock() {
        MEANING_ON.store(c.meaning_search, std::sync::atomic::Ordering::Relaxed);
        ui.set_meaning_on(c.meaning_search);
        if c.meaning_search && !model_installed() {
            start_model_download(config.clone(), ui.as_weak());
        }
    }
    let oc = options.clone();
    ui.on_options(move || {
        oc.open(None);
    });
    let ic = config.clone();
    let iw = ui.as_weak();
    ui.on_reindex(move || {
        if let Ok(c) = ic.lock() {
            start_index(c.clone(), iw.clone());
        }
    });
    if let Ok(c) = config.lock() {
        if !c.locations.is_empty() {
            start_index(c.clone(), ui.as_weak());
        }
    }
    let model = Arc::new(Mutex::new(LauncherModel::default()));
    if let (Ok(mut m), Ok(c)) = (model.lock(), config.lock()) {
        m.set_places_chosen(!c.locations.is_empty());
    }
    let preview = start_preview_worker(ui.as_weak(), model.clone());
    let bar = Bar::new()?;
    look.apply(&bar.global::<Theme>());
    bar.invoke_apply_theme(ui.global::<Theme>().get_dark());
    let bar_model = Arc::new(Mutex::new(LauncherModel::default()));
    let (tx, rx) = mpsc::channel::<SearchRequest>();
    let weak = ui.as_weak();
    let bar_weak = bar.as_weak();
    let worker_bar_model = bar_model.clone();
    let worker_config = config.clone();
    let worker_model = model.clone();
    let worker_preview = preview.clone();
    // One search worker for both windows: requests carry their surface, and each reply goes to that
    // surface's own model. The bar's keyword searches are served while a launcher meaning search
    // waits out its debounce.
    debug::spawn("search", move || {
        let reply = |surface: Surface, query: &str, meaning: bool, rows: Vec<Row>| {
            let query = query.to_owned();
            match surface {
                Surface::Launcher => {
                    let wm = worker_model.clone();
                    let preview = worker_preview.clone();
                    let _ = weak.upgrade_in_event_loop(move |ui| {
                        if let Ok(mut m) = wm.lock() {
                            m.apply(if meaning {
                                Message::MeaningResults { query, rows }
                            } else {
                                Message::KeywordResults { query, rows }
                            });
                            show_rows(&ui, &mut m, &preview);
                        }
                    });
                }
                Surface::Bar => {
                    let bm = worker_bar_model.clone();
                    let _ = bar_weak.upgrade_in_event_loop(move |_| {
                        if let Ok(mut m) = bm.lock() {
                            m.apply(Message::KeywordResults { query, rows });
                        }
                        with_bar(|bar| {
                            bar.landed();
                            bar.show_search();
                        });
                    });
                }
            }
        };
        let open = debug::span("search.open", "");
        let mut search = LocationSearch::new(&model_path());
        drop(open);
        let mut meaning_was_ready = false;
        let mut pending = Pending::default();
        loop {
            if pending.is_empty() {
                match rx.recv() {
                    Ok(request) => pending.push(request),
                    Err(_) => return,
                }
            }
            while let Ok(request) = rx.try_recv() {
                pending.push(request);
            }
            let Some(request) = pending.take_next() else {
                continue;
            };
            if request.query.trim().is_empty() {
                continue;
            }
            let Ok(c) = worker_config.lock().map(|c| c.clone()) else {
                return;
            };
            // Switching meaning search off drops the loaded model with the open searchers.
            let meaning_ready = meaning_ready(&c);
            if meaning_was_ready && !meaning_ready {
                search = LocationSearch::new(&model_path());
            }
            meaning_was_ready = meaning_ready;
            let rows = keyword_rows(&mut search, &c, request.surface, &request.query);
            reply(request.surface, &request.query, false, rows);
            if !request.meaning || !meaning_ready {
                continue;
            }
            let deadline = std::time::Instant::now() + Duration::from_millis(350);
            let mut superseded = false;
            loop {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                if left.is_zero() {
                    break;
                }
                match rx.recv_timeout(left) {
                    Ok(newer) => {
                        pending.push(newer);
                        if pending.has(request.surface) {
                            superseded = true;
                            break;
                        }
                        if let Some(other) = pending.take_next() {
                            if !other.query.trim().is_empty() {
                                let rows =
                                    keyword_rows(&mut search, &c, other.surface, &other.query);
                                reply(other.surface, &other.query, false, rows);
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            if superseded {
                continue;
            }
            let rows = find(&mut search, &c, &request.query, true);
            reply(request.surface, &request.query, true, rows);
        }
    });
    let demo_folder = std::env::var("KBACH_DEMO_FOLDER").unwrap_or_else(|_| "../demo/corpus".into());
    BarCtl::register(
        &bar,
        bar_model.clone(),
        config.clone(),
        tx.clone(),
        options.clone(),
        demo.then(|| demo_folder.clone()),
    );
    let sm = model.clone();
    let sw = ui.as_weak();
    let select_preview = preview.clone();
    ui.on_select(move |i| {
        if let (Ok(mut m), Some(ui)) = (sm.lock(), sw.upgrade()) {
            if let Some(row) = m.rows.get(i as usize) {
                m.selected = Some(row.id.clone());
                ui.set_selected(i);
                keep_selected_in_view(&ui, &m);
                preview_selected(&ui, &mut m, &select_preview, None);
            }
        }
    });
    let tw = ui.as_weak();
    let tm = model.clone();
    let tab_preview = preview.clone();
    ui.on_sheet_tab(move |t| {
        if let (Some(ui), Ok(mut m)) = (tw.upgrade(), tm.lock()) {
            if let Some(tab) = ui.get_sheet_tabs().row_data(t as usize) {
                preview_selected(&ui, &mut m, &tab_preview, Some(tab.to_string()));
            }
        }
    });
    let qm = model.clone();
    let qw = ui.as_weak();
    let qc = config.clone();
    let query_preview = preview.clone();
    ui.on_search(move |q| {
        if let Some(ui) = qw.upgrade() {
            ui.set_query_khmer(kbach_search::has_khmer(q.as_str()));
            ui.set_actions_open(false);
        }
        let recent = qc
            .lock()
            .map(|c| recent_rows(q.as_str(), &c))
            .unwrap_or_default();
        if let Ok(mut m) = qm.lock() {
            m.set_query(q.to_string());
            // Recent matches show at once; with none, the old rows stay until search results land.
            let show = q.trim().is_empty() || !recent.is_empty();
            m.apply(Message::Recent {
                query: q.to_string(),
                rows: recent,
            });
            if show {
                if let Some(ui) = qw.upgrade() {
                    show_rows(&ui, &mut m, &query_preview);
                }
            }
        }
        let _ = tx.send(SearchRequest {
            surface: Surface::Launcher,
            query: q.to_string(),
            meaning: true,
        });
    });
    let am = model.clone();
    let aw = ui.as_weak();
    let action_preview = preview.clone();
    let update_options = options.clone();
    ui.on_action(move |action| {
        if let Some(ui) = aw.upgrade() {
            if action == "update" {
                update_options.open(Some(ABOUT_PAGE));
                return;
            }
            if action == "hide" {
                #[cfg(windows)]
                native::return_to_previous();
                let _ = ui.hide();
                return;
            }
            if action == "o" {
                ui.invoke_add_folder();
                return;
            }
            if action == "reindex" {
                ui.invoke_reindex();
                return;
            }
            if action == "quit" {
                let _ = slint::quit_event_loop();
                return;
            }
            if let Ok(mut m) = am.lock() {
                match action.as_str() {
                    "up" | "down" => {
                        m.move_selection(if action == "up" { -1 } else { 1 });
                        show_selection(&ui, &m);
                        keep_selected_in_view(&ui, &m);
                        preview_selected(&ui, &mut m, &action_preview, None);
                    }
                    "copy-name" => {
                        if let Some(row) = m.selected_row() {
                            copy_text(&row.name);
                        }
                    }
                    "open" | "reveal" | "c" => {
                        if let Some(row) = m.selected_row().cloned() {
                            match action.as_str() {
                                "open" => open_row(&row),
                                "reveal" => reveal_row(&row),
                                _ => copy_text(&kbach_search::display_path(&row.path)),
                            }
                        }
                    }
                    "remove" => {
                        if let Some(row) = m.selected_row().cloned() {
                            if let Ok(mut h) = HISTORY.lock() {
                                h.remove(std::path::Path::new(&row.id), history::now());
                                save_history(h.clone());
                            }
                            drop(m);
                            ui.invoke_refresh_recent();
                        }
                    }
                    number => {
                        if let Ok(n) = number.parse::<usize>() {
                            if let Some(row) = m.shortcut(n).cloned() {
                                open_row(&row);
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
            if let Some(row) = m.rows.get(i as usize).cloned() {
                drop(m);
                open_row(&row);
            }
        }
    });
    let hm = model.clone();
    let hw = ui.as_weak();
    let hc = config.clone();
    let history_preview = preview.clone();
    ui.on_refresh_recent(move || {
        if let Some(ui) = hw.upgrade() {
            let query = ui.get_query().to_string();
            let rows = hc
                .lock()
                .map(|c| recent_rows(&query, &c))
                .unwrap_or_default();
            if let Ok(mut m) = hm.lock() {
                m.apply(Message::Recent { query, rows });
                show_rows(&ui, &mut m, &history_preview);
            }
        }
    });
    let cw = ui.as_weak();
    ui.on_caret_at_end(move |offset| {
        cw.upgrade()
            .is_some_and(|ui| offset.max(0) as usize >= ui.get_query().len())
    });
    let xm = model.clone();
    let xw = ui.as_weak();
    ui.on_open_actions(move || {
        if let (Some(ui), Ok(m)) = (xw.upgrade(), xm.lock()) {
            if let Some(row) = m.selected_row() {
                ui.set_action_items(ModelRc::new(VecModel::from(actions_for(row))));
                ui.set_actions_title(row.name.clone().into());
                ui.set_action_selected(0);
                ui.set_actions_open(true);
            }
        }
    });
    let rw = ui.as_weak();
    ui.on_run_action(move |id| {
        if let Some(ui) = rw.upgrade() {
            ui.set_actions_open(false);
            let action = match id.as_str() {
                "copy-path" => "c",
                other => other,
            };
            ui.invoke_action(action.into());
        }
    });
    let mw = ui.as_weak();
    let mc = config.clone();
    ui.on_turn_on_meaning(move || {
        let Some(ui) = mw.upgrade() else {
            return;
        };
        let Ok(mut c) = mc.lock() else {
            return;
        };
        let was = c.meaning_search;
        c.meaning_search = true;
        if let Err(e) = c.save(&Config::path()) {
            debug::log(&format!("save: {e:#}"));
        }
        let saved = c.clone();
        drop(c);
        if switch_meaning(was, &mc, &ui) {
            start_index(saved, ui.as_weak());
        }
        ui.invoke_search(ui.get_query());
    });
    let fw = ui.as_weak();
    let fc = config.clone();
    ui.on_add_folder(move || {
        // The picker blocks the event loop, so the launcher cannot hide itself as it loses the
        // keyboard, and staying topmost it would cover the picker's buttons. It steps aside while
        // the picker is open and comes back after.
        let shown = fw.upgrade().filter(|ui| ui.window().is_visible());
        if let Some(ui) = &shown {
            let _ = ui.hide();
        }
        let picked = rfd::FileDialog::new().pick_folder();
        if let Some(ui) = &shown {
            show_launcher(ui);
        }
        if let Some(folder) = picked {
            if let Ok(location) = kbach_core::location::SearchLocation::folder(&folder) {
                if let Ok(mut c) = fc.lock() {
                    if !c.locations.iter().any(|l| l.id == location.id) {
                        c.locations.push(location);
                    }
                    if let Some(ui) = fw.upgrade() {
                        ui.set_has_locations(!c.locations.is_empty());
                    }
                    if let Err(e) = c.save(&Config::path()) {
                        debug::log(&format!("save: {e:#}"));
                    }
                    start_index(c.clone(), fw.clone());
                }
                if let Some(ui) = fw.upgrade() {
                    ui.invoke_refresh_recent();
                }
            }
        }
    });
    ui.invoke_refresh_recent();
    let mut demo_progress = None;
    if demo && std::env::var_os("KBACH_OPTIONS").is_none() {
        // PROTOTYPE: KBACH_DEMO_FOLDER / KBACH_DEMO_QUERY stress the layouts with longer passages.
        let folder = demo_folder.clone();
        demo_history(std::path::Path::new(&folder));
        let location = kbach_core::location::SearchLocation::folder(std::path::Path::new(&folder))?;
        // Without the meaning model the demo finds by name and by the words inside.
        let mut emb = model_installed()
            .then(|| embed::Embedder::load_with_cpu(&model_path(), true))
            .transpose()?;
        let (events, stages) = mpsc::channel();
        kbach_core::locations::index(
            std::slice::from_ref(&location),
            emb.as_mut(),
            &events,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        // The run's last report, for the first-run window's capture.
        let (mut files, mut last) = (0, kbach_core::scan::IndexStage::Idle);
        for (_, stage) in stages.try_iter() {
            if let kbach_core::scan::IndexStage::Scanning { files_seen } = stage {
                files = files_seen;
            }
            last = stage;
        }
        demo_progress = kbach_search::IndexProgress::new(&last, files, false);
        let demo_query = std::env::var("KBACH_DEMO_QUERY").unwrap_or_else(|_| "ការ".into());
        let query = demo_query.as_str();
        let hits = kbach_core::locations::search_with_cpu(
            &[location],
            &model_path(),
            query,
            Opts {
                meaning: emb.is_some(),
                rank: Rank::Digup,
                top: 12,
                gate: 1.5,
            },
            true,
        )?;
        ui.set_query(query.into());
        ui.set_has_locations(true);
        if let Some(progress) = &demo_progress {
            mirror_progress(&ui, progress);
        }
        // KBACH_STATUS stands in for the footer's status, such as a model download.
        if let Ok(status) = std::env::var("KBACH_STATUS") {
            ui.set_status(status.into());
        }
        ui.invoke_apply_theme(std::env::var_os("KBACH_DARK").is_some());
        bar.invoke_apply_theme(std::env::var_os("KBACH_DARK").is_some());
        if std::env::var_os("KBACH_EMPTY").is_some() {
            ui.set_query("".into());
            ui.invoke_refresh_recent();
        }
        if let (None, Ok(mut m)) = (std::env::var_os("KBACH_EMPTY"), model.lock()) {
            m.set_query(query.into());
            m.apply(Message::Recent {
                query: query.into(),
                rows: recent_rows(query, &Config::default()),
            });
            m.apply(Message::MeaningResults {
                query: query.into(),
                rows: hits.into_iter().map(row_from_hit).collect(),
            });
            show_rows(&ui, &mut m, &preview);
        }
        if std::env::var_os("KBACH_ACTIONS").is_some() {
            ui.invoke_open_actions();
        }
        // KBACH_CARET=end puts the caret after the query, as End does; `all` selects it, as Ctrl+A does.
        if let Ok(caret) = std::env::var("KBACH_CARET") {
            let weak = ui.as_weak();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let end = ui.get_query().len() as i32;
                    ui.invoke_select_query(if caret == "all" { 0 } else { end }, end);
                }
            })?;
        }
    }
    // KBACH_BAR=quick|history|type|<query> captures the Explorer bar instead of the launcher;
    // `type` is the type-to-search panel, `KBACH_DEMO_QUERY` (default "d") typed in File Explorer.
    let bar_demo = demo.then(|| std::env::var("KBACH_BAR").ok()).flatten();
    if let Some(which) = &bar_demo {
        let query = match which.as_str() {
            "quick" | "history" => None,
            "type" => Some(std::env::var("KBACH_DEMO_QUERY").unwrap_or_else(|_| "d".into())),
            query => Some(query.to_string()),
        };
        let hits = match &query {
            None => vec![],
            Some(query) => {
                let location = kbach_core::location::SearchLocation::folder(
                    std::path::Path::new(&demo_folder),
                )?;
                let mut seen = HashSet::new();
                kbach_core::locations::LocationSearch::new(&model_path())
                    .search_names(&[location], true, query, 50, Err)?
                    .into_iter()
                    .filter(|hit| seen.insert(hit.path.clone()))
                    .map(row_from_hit)
                    .collect()
            }
        };
        bar.show()?;
        match (which.as_str(), query) {
            ("type", Some(query)) => {
                let folder = demo_explorer_folder()?;
                with_bar(|b| b.demo_panel(&folder, &query, hits));
            }
            _ => with_bar(|b| b.demo(which, hits)),
        }
    }
    // KBACH_OPTIONS=<page> captures the Options window on that page instead of the launcher.
    let options_page = demo
        .then(|| std::env::var("KBACH_OPTIONS").ok()?.parse::<i32>().ok())
        .flatten();
    if let Some(page) = options_page {
        options.open(Some(page));
    }
    // The first-run window opens while no place is chosen, unless Windows started the app at sign-in.
    // KBACH_WELCOME=welcome|folders|indexing captures it on that step instead of the launcher.
    let background = std::env::args().any(|a| a == "--background");
    let welcome_step = if demo {
        std::env::var("KBACH_WELCOME").ok().map(|step| match step.as_str() {
            "folders" => WelcomeStep::Folders,
            "indexing" => WelcomeStep::Indexing,
            _ => WelcomeStep::Welcome,
        })
    } else {
        let unset = config.lock().is_ok_and(|c| c.locations.is_empty());
        (unset && !background).then_some(WelcomeStep::Welcome)
    };
    welcome::init(&ui, config.clone(), look.clone());
    if let Some(step) = welcome_step {
        welcome::open(&ui, config.clone(), &look, step)?;
        if let Some(progress) = &demo_progress {
            welcome::progress(progress);
        }
    }
    let screenshot_timer = slint::Timer::default();
    if std::env::args().any(|a| a == "--demo-screenshot") {
        let weak = ui.as_weak();
        let welcome_window = welcome::window();
        let options_window = options.window.clone();
        let bar_weak = bar.as_weak();
        let bar_shot = bar_demo.is_some();
        screenshot_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(2),
            move || {
                if let Some(ui) = weak.upgrade() {
                    let welcome = welcome_window.as_ref().and_then(|w| w.upgrade());
                    let snapshot = match (options_page, options_window.upgrade(), bar_weak.upgrade()) {
                        (Some(_), Some(options), _) => options.window().take_snapshot(),
                        (None, _, Some(bar)) if bar_shot => bar.window().take_snapshot(),
                        _ => match welcome {
                            Some(welcome) => welcome.window().take_snapshot(),
                            None => ui.window().take_snapshot(),
                        },
                    };
                    let path = std::env::var("KBACH_SCREENSHOT")
                        .unwrap_or_else(|_| "../docs/verification/phase-c-launcher.png".into());
                    let written = snapshot.map_err(anyhow::Error::from).and_then(|buffer| {
                        write_png(
                            std::path::Path::new(&path),
                            buffer.width(),
                            buffer.height(),
                            buffer.as_bytes(),
                        )
                    });
                    if let Err(e) = written {
                        debug::log(&format!("snapshot: {e:#}"));
                    }
                    let _ = slint::quit_event_loop();
                }
            },
        );
    }
    // Slint has to believe the bar is shown; from then on Windows shows and hides it natively as
    // it docks under File Explorer and Open/Save dialogs.
    #[cfg(windows)]
    {
        bar.show()?;
        slint::invoke_from_event_loop(move || {
            if let Some(window) = explorer::bar_window() {
                explorer::keep_off_taskbar(window);
                explorer::hide(window);
            }
            // File Explorer or a dialog already in front sends no foreground event: dock now. The
            // demo keeps its staged bar instead of following whatever window is in front.
            let foreground = explorer::foreground();
            if foreground != 0 && !demo {
                with_bar(|bar| bar.on_event(explorer::BarEvent::Foreground(foreground), true));
            }
        })?;
    }
    let show = !background && options_page.is_none() && bar_demo.is_none() && welcome_step.is_none();
    if show {
        ui.show()?;
    }
    // winit creates the native window once the event loop starts; position it after that.
    slint::invoke_from_event_loop(move || {
        #[cfg(windows)]
        if show {
            native::position();
        }
        drop(startup);
    })?;
    let update_failure = std::env::args()
        .skip_while(|arg| arg != "--update-failed")
        .nth(1)
        .and_then(|code| code.parse::<u32>().ok());
    if let Some(code) = update_failure {
        UPDATE.with(|state| *state.borrow_mut() = UpdateState::InstallFailed { code });
        options.open(Some(ABOUT_PAGE));
    }
    if !demo && update_failure.is_none() {
        let weak = ui.as_weak();
        slint::Timer::single_shot(AUTO_UPDATE_CHECK_DELAY, move || {
            if let Some(ui) = weak.upgrade() {
                update_event(UpdateEvent::Check { manual: false }, &ui);
            }
        });
    }
    if let Some(port) = debug_port() {
        start_debug_server(port, &ui, &bar, &options);
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}

/// Shows the launcher where the tray's Open shows it.
fn show_launcher(ui: &Launcher) {
    let _ = ui.show();
    #[cfg(windows)]
    native::position();
}

fn write_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(())
}

/// `KBACH_DEBUG=<port>` serves the debug endpoint on that port, `--debug` on the default one.
fn debug_port() -> Option<u16> {
    std::env::var("KBACH_DEBUG")
        .ok()
        .and_then(|port| port.trim().parse().ok())
        .or_else(|| {
            std::env::args()
                .any(|a| a == "--debug")
                .then_some(debug::DEFAULT_PORT)
        })
}

/// The app's debug routes; `.agents/skills/debug-running-app` documents them.
fn start_debug_server(port: u16, ui: &Launcher, bar: &Bar, options: &OptionsCtl) {
    use kbach_search::debug::{on_ui, Request, Response, Route};
    use serde_json::json;
    let done = |result: Result<Option<()>, Response>| match result {
        Ok(Some(())) => Response::ok(json!({ "ok": true })),
        Ok(None) => Response::error(500, "launcher window gone"),
        Err(busy) => busy,
    };
    let launcher = ui.as_weak();
    let w = launcher.clone();
    let app_status = move || {
        let w = w.clone();
        on_ui(move || match w.upgrade() {
            Some(ui) => json!({
                "launcher_visible": ui.window().is_visible(),
                "query": ui.get_query().as_str(),
                "index_status": ui.get_status().as_str(),
                "device": ui.get_device().as_str(),
            }),
            None => json!({ "error": "launcher window gone" }),
        })
        .unwrap_or_else(|busy| busy.body)
    };
    let w = launcher.clone();
    let summon = Route {
        method: "POST",
        path: "/summon",
        run: Box::new(move |_: &Request| {
            let w = w.clone();
            done(on_ui(move || w.upgrade().map(|ui| show_launcher(&ui))))
        }),
    };
    let w = launcher.clone();
    let hide = Route {
        method: "POST",
        path: "/hide",
        run: Box::new(move |_: &Request| {
            let w = w.clone();
            done(on_ui(move || {
                w.upgrade().map(|ui| {
                    let _ = ui.hide();
                })
            }))
        }),
    };
    let w = launcher.clone();
    let query = Route {
        method: "POST",
        path: "/query",
        run: Box::new(move |request: &Request| {
            let Some(q) = request.param("q").map(str::to_owned) else {
                return Response::error(400, "missing q");
            };
            let w = w.clone();
            done(on_ui(move || {
                w.upgrade().map(|ui| {
                    show_launcher(&ui);
                    ui.set_query(q.as_str().into());
                    ui.invoke_search(q.into());
                })
            }))
        }),
    };
    let (w, b, o) = (launcher, bar.as_weak(), options.window.clone());
    let screenshot = Route {
        method: "GET",
        path: "/screenshot",
        run: Box::new(move |request: &Request| {
            let which = request.param("window").unwrap_or("launcher").to_owned();
            let (w, b, o) = (w.clone(), b.clone(), o.clone());
            let shot = on_ui(move || {
                let snapshot = match which.as_str() {
                    "launcher" => w.upgrade().map(|ui| ui.window().take_snapshot()),
                    "bar" => b.upgrade().map(|bar| bar.window().take_snapshot()),
                    "options" => o.upgrade().map(|o| o.window().take_snapshot()),
                    _ => None,
                };
                snapshot.map(|s| {
                    s.map(|b| (b.width(), b.height(), b.as_bytes().to_vec()))
                        .map_err(|e| e.to_string())
                })
            });
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let path = debug::log_dir().join(format!("screenshot-{millis}.png"));
            match shot {
                Err(busy) => busy,
                Ok(None) => Response::error(400, "window must be launcher, bar or options"),
                Ok(Some(Err(e))) => Response::error(500, &format!("snapshot: {e}")),
                Ok(Some(Ok((width, height, rgba)))) => {
                    let _ = std::fs::create_dir_all(debug::log_dir());
                    match write_png(&path, width, height, &rgba) {
                        Ok(()) => Response::ok(json!({ "path": path.display().to_string() })),
                        Err(e) => Response::error(500, &format!("png: {e:#}")),
                    }
                }
            }
        }),
    };
    let bar_search = Route {
        method: "POST",
        path: "/bar",
        run: Box::new(move |request: &Request| {
            let Some(q) = request.param("q").map(str::to_owned) else {
                return Response::error(400, "missing q");
            };
            let start = std::time::Instant::now();
            let before = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let b = before.clone();
            let typed = on_ui(move || {
                with_bar(|bar| b.store(bar.debug_type(&q), std::sync::atomic::Ordering::Relaxed))
            });
            if let Err(busy) = typed {
                return busy;
            }
            let before = before.load(std::sync::atomic::Ordering::Relaxed);
            // Waits for a worker reply and the folder walk (up to 30 s), then reports the rows shown.
            loop {
                let seen = on_ui(|| {
                    let mut out = None;
                    with_bar(|bar| out = Some(bar.debug_rows()));
                    out
                });
                let (landed, walking, folder, rows) = match seen {
                    Ok(Some(seen)) => seen,
                    Ok(None) => return Response::error(500, "bar not registered"),
                    Err(busy) => return busy,
                };
                let waited = start.elapsed();
                if (landed > before && !walking) || waited > std::time::Duration::from_secs(30) {
                    let count = rows.as_array().map_or(0, Vec::len);
                    return Response::ok(json!({
                        "landed": landed > before,
                        "folder": folder.map(|f| f.display().to_string()),
                        "elapsed_ms": waited.as_millis() as u64,
                        "count": count,
                        "rows": rows,
                    }));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }),
    };
    debug::serve(port, app_status, vec![summon, hide, query, screenshot, bar_search]);
}

/// The keyword rows for one surface: the launcher's full keyword search, or the bar's file names
/// only, which skips the document-content passes the bar would discard.
fn keyword_rows(search: &mut LocationSearch, c: &Config, surface: Surface, query: &str) -> Vec<Row> {
    match surface {
        Surface::Launcher => find(search, c, query, false),
        Surface::Bar => find_names(search, c, query),
    }
}

/// File-name matches across the saved locations, one row per file.
fn find_names(search: &mut LocationSearch, c: &Config, query: &str) -> Vec<Row> {
    let _s = debug::span("search.names", query);
    let mut seen_paths = HashSet::new();
    search
        .search_names(&c.locations, c.force_cpu, query, 50, |error| {
            debug::log(&format!("search: {error:#}"));
            Ok(())
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|result| seen_paths.insert(result.path.clone()))
        .map(row_from_hit)
        .collect()
}

/// One search for the worker: file names (and, with `meaning`, similar meaning) across the saved
/// locations, one row per file.
fn find(search: &mut LocationSearch, c: &Config, query: &str, meaning: bool) -> Vec<Row> {
    let _s = debug::span(
        if meaning { "search.meaning" } else { "search.keyword" },
        query,
    );
    let mut seen_paths = HashSet::new();
    search
        .search(
            &c.locations,
            c.force_cpu,
            query,
            Opts {
                meaning,
                rank: Rank::Digup,
                top: 50,
                gate: 1.5,
            },
            |error| {
                debug::log(&format!("search: {error:#}"));
                Ok(())
            },
        )
        .unwrap_or_default()
        .into_iter()
        .filter(|result| seen_paths.insert(result.path.clone()))
        .map(row_from_hit)
        .collect()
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

fn start_index(config: Config, weak: slint::Weak<Launcher>) {
    #[cfg(windows)]
    watch_locations(&config, &weak);
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    };
    static CURRENT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut current) = CURRENT.get_or_init(|| Mutex::new(None)).lock() {
        if let Some(old) = current.replace(cancel.clone()) {
            old.store(true, Ordering::Relaxed);
        }
    }
    debug::spawn("index", move || {
        let Ok(_writer) = INDEX_WRITER.lock() else {
            return;
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let _run = debug::span(
            "index.run",
            format!("{} locations", config.locations.len()),
        );
        let (events, rx) =
            mpsc::channel::<(kbach_core::location::LocationId, kbach_core::scan::IndexStage)>();
        let progress = weak.clone();
        let ids = config
            .locations
            .iter()
            .map(|l| l.id.clone())
            .collect::<Vec<_>>();
        let progress_cancel = cancel.clone();
        // With an index already on disk for every location, a run only looks for changes; counting
        // files up from zero again would read as indexing from scratch.
        let checking = config.locations.iter().all(|l| l.db_path().exists());
        let progress_thread = debug::spawn("index-progress", move || {
            let mut stages = std::collections::BTreeMap::new();
            for id in ids {
                stages.insert(id, kbach_core::scan::IndexStage::Idle);
            }
            let mut last_update: Option<std::time::Instant> = None;
            // Each location's last name count. A location that moves on to extraction keeps its
            // count here, so the total never drops while another location is still scanning.
            let mut files_seen = std::collections::BTreeMap::new();
            // Re-running the visible query on every progress tick kept restarting the 350 ms meaning
            // debounce, so meaning results never arrived while indexing. Rerun on stage changes, or every 2 s.
            let mut last_rerun: Option<(
                std::mem::Discriminant<kbach_core::scan::IndexStage>,
                std::time::Instant,
            )> = None;
            let mut logged_stage = None;
            let pending =
                Arc::new(kbach_search::Latest::<(kbach_search::IndexProgress, bool)>::default());
            for (id, stage) in rx {
                let names_committed =
                    matches!(stage, kbach_core::scan::IndexStage::Scanning { .. });
                if let kbach_core::scan::IndexStage::Scanning { files_seen: n } = stage {
                    files_seen.insert(id.clone(), n);
                }
                let files: usize = files_seen.values().sum();
                stages.insert(id, stage);
                let stage = kbach_search::aggregate_stage(stages.values());
                if logged_stage != Some(std::mem::discriminant(&stage)) {
                    logged_stage = Some(std::mem::discriminant(&stage));
                    debug::log(&format!("index stage {stage:?}"));
                }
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
                let rerun = names_committed
                    || last_rerun
                        .is_none_or(|(k, at)| k != kind || at.elapsed() >= Duration::from_secs(2));
                if rerun {
                    last_rerun = Some((kind, std::time::Instant::now()));
                }
                let Some(reported) = kbach_search::IndexProgress::new(&stage, files, checking)
                else {
                    continue;
                };
                if !pending.put((reported, rerun), |(_, rerun_a), (reported, rerun_b)| {
                    (reported, rerun_a || rerun_b)
                }) {
                    continue;
                }
                let cancel = progress_cancel.clone();
                let pending = pending.clone();
                let _ = progress.upgrade_in_event_loop(move |ui| {
                    let Some((reported, rerun)) = pending.take() else {
                        return;
                    };
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    mirror_progress(&ui, &reported);
                    let query = ui.get_query();
                    if rerun && !query.trim().is_empty() {
                        ui.invoke_search(query);
                    }
                });
            }
        });
        let device_window = weak.clone();
        let device_cancel = cancel.clone();
        let force_cpu = config.force_cpu;
        let meaning = meaning_ready(&config);
        let load_embedder = move || {
            let (embedder, label) =
                match meaning.then(|| embed::Embedder::load_with_cpu(&model_path(), force_cpu)) {
                    None => (None, String::new()),
                    Some(loaded) => match loaded {
                        Ok(emb) => {
                            let label = match &emb.device {
                                embed::Device::Cpu => "Meaning search on CPU".to_string(),
                                embed::Device::DirectMl { adapter } => {
                                    format!("Meaning search on {adapter}")
                                }
                            };
                            (Some(emb), label)
                        }
                        Err(e) => {
                            debug::log(&format!("meaning search unavailable: {e:#}"));
                            (None, format!("Meaning search unavailable: {e:#}"))
                        }
                    },
                };
            let _ = device_window.upgrade_in_event_loop(move |ui| {
                if !device_cancel.load(Ordering::Relaxed) {
                    ui.set_device(label.clone().into());
                    with_options(|o| o.set_device(label.clone().into()));
                    if let Ok(mut device) = DEVICE.lock() {
                        *device = label;
                    }
                    show_meaning_status();
                }
            });
            embedder
        };
        if let Err(e) = kbach_core::locations::index_with_embedder(
            &config.locations,
            load_embedder,
            &events,
            &cancel,
        ) {
            if e.is::<kbach_core::scan::Cancelled>() {
                return;
            }
            debug::log(&format!("index: {e:#}"));
            drop(events);
            // Queue the terminal status after the progress consumer has drained.
            progress_thread.join().ok();
            let message = format!("Indexing stopped: {e:#}");
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if !cancel.load(Ordering::Relaxed) {
                    mirror_status(&ui, message.into());
                }
            });
        }
    });
}

/// One index writer at a time: a full index run, or an update of the paths the watcher saw.
static INDEX_WRITER: Mutex<()> = Mutex::new(());

/// Keeps watching the configured locations. Changed paths are updated in place with the latest
/// configuration; changes Windows could not report in full run the whole index again.
#[cfg(windows)]
fn watch_locations(config: &Config, weak: &slint::Weak<Launcher>) {
    static LATEST: Mutex<Option<(Config, slint::Weak<Launcher>)>> = Mutex::new(None);
    if let Ok(mut latest) = LATEST.lock() {
        *latest = Some((config.clone(), weak.clone()));
    }
    let roots = config
        .locations
        .iter()
        .filter_map(|l| Some((l.id.clone(), l.mount()?.to_path_buf(), l.excluded.clone())))
        .collect();
    watch::watch(roots, |changes| {
        let Some((config, weak)) = LATEST.lock().ok().and_then(|l| l.clone()) else {
            return;
        };
        if changes.lost {
            debug::log("watch: changes were lost, indexing again");
            let _ = slint::invoke_from_event_loop(move || start_index(config, weak));
            return;
        }
        let Ok(_writer) = INDEX_WRITER.lock() else {
            return;
        };
        for (id, paths) in changes.paths {
            let Some(location) = config.locations.iter().find(|l| l.id == id) else {
                continue;
            };
            let paths: Vec<_> = paths.into_iter().collect();
            let _s = debug::span("watch.update", format!("{} paths", paths.len()));
            let updated = location.open().and_then(|index| match index {
                Some(mut index) => index
                    .update_paths(
                        &paths,
                        &location.excluded,
                        &std::sync::atomic::AtomicBool::new(false),
                    )
                    .map(Some),
                None => Ok(None),
            });
            match updated {
                Ok(Some(stats)) => debug::log(&format!(
                    "watch: {} paths in {id}: {} read, {} unchanged, {} removed, {} errors",
                    paths.len(),
                    stats.new + stats.changed,
                    stats.unchanged,
                    stats.removed,
                    stats.errors
                )),
                Ok(None) => {}
                Err(e) => debug::log(&format!("watch: updating {id}: {e:#}")),
            }
        }
        let _ = weak.upgrade_in_event_loop(|ui| {
            let query = ui.get_query();
            if !query.trim().is_empty() {
                ui.invoke_search(query);
            }
        });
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

/// The saved "Find by meaning" switch, for threads that do not hold the config.
static MEANING_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DOWNLOAD: Mutex<Download> = Mutex::new(Download::Idle);
/// Cancels the running download; replaced by each new one.
static DOWNLOAD_CANCEL: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>> = Mutex::new(None);
/// Where the index run loaded the model, such as "Meaning search on CPU".
static DEVICE: Mutex<String> = Mutex::new(String::new());

fn model_installed() -> bool {
    let model = model_path();
    model.exists() && model.with_file_name("tokenizer.json").exists()
}

fn meaning_ready(c: &Config) -> bool {
    c.meaning_search && model_installed()
}

/// Where Options downloads the model: the per-user folder `model_path` falls back to.
fn download_dir() -> std::path::PathBuf {
    let model = embed::default_model_path();
    model.parent().map(|p| p.to_path_buf()).unwrap_or(model)
}

/// Shows the line under "Find by meaning" (UI thread only).
fn show_meaning_status() {
    use std::sync::atomic::Ordering;
    let installed = model_installed();
    let download = DOWNLOAD.lock().map(|d| d.clone()).unwrap_or_default();
    let device = DEVICE.lock().map(|d| d.clone()).unwrap_or_default();
    let size =
        kbach_core::model_download::total_size(&kbach_core::model_download::granite_r1_files());
    let text = meaning::status(
        MEANING_ON.load(Ordering::Relaxed),
        installed,
        &download,
        &device,
        size,
    );
    with_options(|o| {
        o.set_meaning_status(text.into());
        o.set_model_installed(installed);
    });
}

fn set_download(state: Download, launcher: &slint::Weak<Launcher>) {
    let note = match &state {
        Download::Running { done, total } => Some(format!(
            "Downloading the meaning model: {} of {} MB",
            meaning::megabytes(*done),
            meaning::megabytes(*total)
        )),
        Download::Failed(e) => Some(format!("Meaning model download failed: {e}")),
        Download::Idle => None,
    };
    if let Ok(mut d) = DOWNLOAD.lock() {
        *d = state;
    }
    let _ = launcher.upgrade_in_event_loop(move |ui| {
        if let Some(note) = note {
            mirror_status(&ui, note.into());
        }
        show_meaning_status();
    });
}

/// Downloads the model in the background, then indexes so the passages get embedded.
fn start_model_download(config: Arc<Mutex<Config>>, launcher: slint::Weak<Launcher>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SERIAL: Mutex<()> = Mutex::new(());
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut current) = DOWNLOAD_CANCEL.lock() {
        if let Some(old) = current.replace(cancel.clone()) {
            old.store(true, Ordering::Relaxed);
        }
    }
    let files = kbach_core::model_download::granite_r1_files();
    let total = kbach_core::model_download::total_size(&files);
    set_download(Download::Running { done: 0, total }, &launcher);
    std::thread::spawn(move || {
        // A cancelled download may still be stopping curl; never let two write the same file.
        let Ok(_serial) = SERIAL.lock() else { return };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let mut last = std::time::Instant::now();
        let result = kbach_core::model_download::download(
            &download_dir(),
            &files,
            &cancel,
            |done, total| {
                if last.elapsed() >= Duration::from_millis(250) {
                    last = std::time::Instant::now();
                    set_download(Download::Running { done, total }, &launcher);
                }
            },
        );
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match result {
            Ok(()) => {
                debug::log("meaning model downloaded");
                set_download(Download::Idle, &launcher);
                if let Ok(c) = config.lock() {
                    if c.meaning_search {
                        start_index(c.clone(), launcher.clone());
                    }
                }
            }
            Err(e) => {
                debug::log(&format!("meaning model download: {e:#}"));
                set_download(Download::Failed(format!("{e:#}")), &launcher);
            }
        }
    });
}

fn cancel_model_download() {
    if let Ok(mut current) = DOWNLOAD_CANCEL.lock() {
        if let Some(cancel) = current.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    if let Ok(mut d) = DOWNLOAD.lock() {
        *d = Download::Idle;
    }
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

/// Explorer's folder icon (UI thread only).
fn folder_icon() -> slint::Image {
    thread_local! {
        static ICON: slint::Image = {
            #[cfg(windows)]
            let pixels = native::folder_icon();
            #[cfg(not(windows))]
            let pixels: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> = None;
            pixels.map(slint::Image::from_rgba8).unwrap_or_default()
        };
    }
    ICON.with(Clone::clone)
}

fn row_from_hit(result: LocationHit) -> Row {
    let LocationHit {
        path,
        hit,
        match_source,
        ..
    } = result;
    let rank = hit.rank();
    let passage_location = hit.passage_location();
    let (source, name_spans, passage_spans) = match match_source {
        MatchSource::Filename { spans } => ("", spans, vec![]),
        MatchSource::Text { spans, .. } => ("Text", vec![], spans),
        MatchSource::Meaning { .. } => ("Meaning", vec![], vec![]),
    };
    Row {
        name_spans,
        passage_spans,
        id: kbach_search::display_path(&path.to_string_lossy()),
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
            hit.loc
        },
        passage_location,
        passage: hit.snippet,
        rank,
        recent: None,
    }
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
fn show_rows(ui: &Launcher, m: &mut LauncherModel, preview: &mpsc::Sender<PreviewRequest>) {
    let _s = debug::span("ui.show_rows", format!("{} rows", m.rows.len()));
    m.set_places_chosen(ui.get_has_locations());
    let dark = ui.global::<Theme>().get_dark();
    // The preview pane opens only once a place is chosen.
    let wide = m.places_chosen() && !m.query.trim().is_empty() && !m.rows.is_empty();
    set_wide(ui, wide);
    show_selection(ui, m);
    let headers = m.headers();
    let visits: std::collections::HashMap<std::path::PathBuf, history::Visit> =
        if m.rows.iter().any(|r| r.recent.is_some()) {
            HISTORY
                .lock()
                .map(|h| h.visits())
                .unwrap_or_default()
                .into_iter()
                .map(|v| (v.path.clone(), v))
                .collect()
        } else {
            Default::default()
        };
    let now = history::now();
    let rows: Vec<ResultRow> = m
        .rows
        .iter()
        .zip(headers)
        .map(|(r, header)| {
            let meta = std::fs::metadata(&r.path).ok();
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .map(human_date)
                .unwrap_or_default();
            let visit = r
                .recent
                .and_then(|_| visits.get(std::path::Path::new(&r.id)));
            let folder = visit.map_or_else(
                || meta.as_ref().is_some_and(|m| m.is_dir()),
                |v| v.kind == Kind::Folder,
            );
            let what = match visit {
                Some(v) => v.origin.describe(&history::age(now - v.last)),
                None => format!("{}, {modified}", found_by(&r.source)),
            };
            ResultRow {
                extension: if folder {
                    Default::default()
                } else {
                    extension(&r.name).into()
                },
                icon: if folder {
                    folder_icon()
                } else {
                    app_icon(&r.name)
                },
                name: styled(&r.name, &r.name_spans, kbach_search::Mark::window(dark)),
                selected_name: styled(&r.name, &r.name_spans, kbach_search::Mark::Selected),
                khmer: kbach_search::has_khmer(&r.name),
                // One line: a newline would start a second paragraph. Both are one byte, so the
                // spans still fit.
                snippet: r
                    .snippet()
                    .map(|p| styled(&p.replace(['\n', '\r'], " "), &r.passage_spans, kbach_search::Mark::Selected))
                    .unwrap_or_default(),
                has_snippet: r.snippet().is_some(),
                snippet_khmer: r.snippet().is_some_and(kbach_search::has_khmer),
                meta: meta_line(&what, &r.path, wide).into(),
                header: header.into(),
                folder,
                path: kbach_search::display_path(&r.path).into(),
                source: r.source.clone().into(),
                location: r.location.clone().into(),
                modified: modified.into(),
                size: meta.map(|m| human_size(m.len())).unwrap_or_default().into(),
            }
        })
        .collect();
    ui.set_rows(ModelRc::new(VecModel::from(rows)));
    keep_selected_in_view(ui, m);
    preview_selected(ui, m, preview, None);
}

/// "File name", "Words inside" or "Similar meaning": what found the row.
fn found_by(source: &str) -> &'static str {
    match source {
        "Meaning" => "Similar meaning",
        "Text" => "Words inside",
        _ => "File name",
    }
}

/// `{what}, {when} - {folder}`, with the folder elided in the middle to fit the list.
fn meta_line(what: &str, path: &str, wide: bool) -> String {
    let display = kbach_search::display_path(path);
    let folder = std::path::Path::new(&display)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let budget: usize = if wide { 48 } else { 76 };
    let room = budget
        .saturating_sub(what.chars().count() + 3)
        .max(18);
    format!("{what} - {}", kbach_search::elide_middle(&folder, room))
}

/// The launcher is 640 px wide for the recent list or no results, 1100 px with the preview. Its
/// top edge stays put and it recentres horizontally.
fn set_wide(ui: &Launcher, wide: bool) {
    if ui.get_wide() == wide {
        return;
    }
    ui.set_wide(wide);
    #[cfg(windows)]
    native::recentre(((if wide { 1100.0 } else { 640.0 }) * ui.window().scale_factor()) as i32);
}

/// Highlights the selected row, or none.
fn show_selection(ui: &Launcher, m: &LauncherModel) {
    ui.set_selected(m.selected_row().map_or(-1, |_| m.selected_index() as i32));
}

/// Scrolls the result list just enough to show the selected row (and its group header).
fn keep_selected_in_view(ui: &Launcher, m: &LauncherModel) {
    let index = m.selected_index();
    let top = m.row_top(index);
    let header = if m.headers().get(index).is_some_and(|h| !h.is_empty()) {
        kbach_search::HEADER_HEIGHT
    } else {
        0.0
    };
    let scrolled = -ui.get_list_scroll();
    let height = ui.get_list_height();
    let row = kbach_search::ROW_HEIGHT
        + if m.selected_row().is_some_and(|r| r.snippet().is_some()) {
            kbach_search::SNIPPET_HEIGHT
        } else {
            0.0
        };
    if top - header < scrolled || index == 0 {
        ui.set_list_scroll(-(top - header));
    } else if height > 0.0 && top + row > scrolled + height {
        ui.set_list_scroll(-(top + row + 6.0 - height));
    }
}

/// The actions the Actions list offers for a row.
fn actions_for(row: &Row) -> Vec<ActionItem> {
    [
        ("open", "Open", "\u{E8E5}", "Enter"),
        ("reveal", "Show in folder", "\u{E838}", "Ctrl+Enter"),
        ("copy-path", "Copy path", "\u{E8C8}", "Ctrl+C"),
        ("copy-name", "Copy name", "\u{E8C8}", ""),
        ("remove", "Remove from recent", "\u{E711}", ""),
    ]
    .into_iter()
    .filter(|(id, ..)| *id != "remove" || row.recent.is_some())
    .map(|(id, label, glyph, keys)| ActionItem {
        id: id.into(),
        label: label.into(),
        glyph: glyph.into(),
        keys: keys.into(),
    })
    .collect()
}

/// Recent files and folders, stored and live. Lock it after the launcher model, never before.
static HISTORY: std::sync::LazyLock<Mutex<History>> =
    std::sync::LazyLock::new(|| Mutex::new(History::load(&History::path())));
/// The demo screenshot shows a made-up history and must never write the real one.
static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// History rows for what is typed: the recent list for an empty query (when suggestions are on),
/// otherwise the visits whose name kinda matches.
fn recent_rows(query: &str, config: &Config) -> Vec<Row> {
    let empty = query.trim().is_empty();
    if empty && !config.suggest_recent {
        return vec![];
    }
    HISTORY
        .lock()
        .map(|h| {
            h.suggest(
                query,
                &config.recent_sources,
                history::now(),
                if empty { 30 } else { 20 },
            )
            .iter()
            .map(Row::recent)
            .collect()
        })
        .unwrap_or_default()
}

/// Remembers a file or folder opened from kbach-search or picked in the Explorer bar.
fn record(path: &str, origin: Origin) {
    let path = std::path::PathBuf::from(kbach_search::display_path(path));
    let kind = if path.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    };
    if let Ok(mut h) = HISTORY.lock() {
        h.record(&path, kind, origin, history::now());
        save_history(h.clone());
    }
}

fn save_history(history: History) {
    if DEMO.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    debug::spawn("history-save", move || {
        static SAVING: Mutex<()> = Mutex::new(());
        let _saving = SAVING.lock();
        if let Err(e) = history.save(&History::path()) {
            debug::log(&format!("history: {e:#}"));
        }
    });
}

/// Opens a file with its app, or a folder in Explorer, and records it.
fn open_row(row: &Row) {
    if std::path::Path::new(&row.path).is_dir() {
        let _ = std::process::Command::new("explorer.exe")
            .arg(kbach_search::display_path(&row.path))
            .spawn();
    } else {
        open_file(&row.path);
    }
    record(&row.path, Origin::Kbach);
}

/// Shows the row selected in its folder, and records both.
fn reveal_row(row: &Row) {
    let path = kbach_search::display_path(&row.path);
    let mut explorer = std::process::Command::new("explorer.exe");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(
        &mut explorer,
        kbach_search::explorer_select_arg(&path),
    );
    let _ = explorer.spawn();
    record(&path, Origin::Kbach);
    if let Some(parent) = std::path::Path::new(&path).parent() {
        record(&parent.to_string_lossy(), Origin::Kbach);
    }
}

/// Reads Windows Recent, Downloads and Desktop on a background thread each time it is poked (on
/// summon), merges them into the history and refreshes the list.
fn start_live_sources(weak: slint::Weak<Launcher>, demo: bool) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel::<()>();
    if demo {
        return tx;
    }
    let _ = tx.send(());
    debug::spawn("live-sources", move || {
        #[cfg(windows)]
        native::com_init();
        #[allow(unused_mut, unused_variables)]
        let mut since = 0;
        while rx.recv().is_ok() {
            while rx.try_recv().is_ok() {}
            #[allow(unused_mut)]
            let mut visits: Vec<history::Visit> = vec![];
            #[cfg(windows)]
            {
                let started = history::now();
                visits.extend(native::windows_recent(since));
                since = started;
                let [downloads, desktop] = native::downloads_and_desktop();
                for (folder, origin) in [(downloads, Origin::Downloads), (desktop, Origin::Desktop)] {
                    if let Some(folder) = folder {
                        visits.extend(history::newest_entries(&folder, origin, 20));
                    }
                }
            }
            if visits.is_empty() {
                continue;
            }
            if let Ok(mut h) = HISTORY.lock() {
                h.merge_live(visits);
            }
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_refresh_recent());
        }
    });
    tx
}

/// The type-to-search capture's File Explorer folder, made in the temp folder: an app folder
/// with a models subfolder, like kbach-search's own install, and a recent file elsewhere.
fn demo_explorer_folder() -> anyhow::Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join("kbach-type-demo");
    let folder = root.join("kbach-search");
    let models = folder.join("models").join("granite-r1-107m");
    let elsewhere = root
        .join("Samnang")
        .join("[01] Catalogue 2026")
        .join("Product png");
    std::fs::create_dir_all(&models)?;
    std::fs::create_dir_all(&elsewhere)?;
    for name in [
        "DirectML.dll",
        "kbach-search.exe",
        "onnxruntime.dll",
        "onnxruntime_providers_shared.dll",
        "pdfium.dll",
        "PDFium-LICENSE.txt",
        "README.txt",
    ] {
        std::fs::write(folder.join(name), "")?;
    }
    for name in ["model.onnx", "tokenizer.json", "config.json"] {
        std::fs::write(models.join(name), "")?;
    }
    let picked = elsewhere.join("WKing D20.png");
    std::fs::write(&picked, "")?;
    if let Ok(mut history) = HISTORY.lock() {
        let now = history::now();
        for hours in [1, 5, 9] {
            history.record(&picked, Kind::File, Origin::ExplorerBar, now - hours * 3600);
        }
    }
    Ok(folder)
}

/// A made-up history over the demo corpus for `--demo-screenshot`, one row per origin.
fn demo_history(folder: &std::path::Path) {
    DEMO.store(true, std::sync::atomic::Ordering::Relaxed);
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return;
    };
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&folder)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect())
        .unwrap_or_default();
    files.sort();
    let now = history::now();
    let hour = 3600;
    let mut h = History::default();
    let ages = [
        (Origin::WindowsRecent, 17 * hour),
        (Origin::Kbach, 19 * hour),
        (Origin::Downloads, 20 * hour),
        (Origin::Desktop, 3 * 24 * hour),
        (Origin::ExplorerBar, 26 * hour),
    ];
    for (path, (origin, age)) in files.iter().zip(ages.iter().cycle()) {
        let visit = history::Visit {
            path: path.clone(),
            kind: Kind::File,
            origin: *origin,
            last: now - age,
            count: 1,
        };
        if origin.stored() {
            h.record(&visit.path, visit.kind, visit.origin, visit.last);
        } else {
            h.merge_live([visit]);
        }
    }
    h.merge_live([history::Visit {
        path: folder.clone(),
        kind: Kind::Folder,
        origin: Origin::WindowsRecent,
        last: now - 20 * hour,
        count: 1,
    }]);
    if let Ok(mut history) = HISTORY.lock() {
        *history = h;
    }
}

fn copy_text(text: &str) {
    if let Ok(mut clipboard) = arboard::Clipboard::new() {
        let _ = clipboard.set_text(text.to_owned());
    }
}

fn start_preview_worker(
    weak: slint::Weak<Launcher>,
    model: Arc<Mutex<LauncherModel>>,
) -> mpsc::Sender<PreviewRequest> {
    let (tx, rx) = mpsc::channel::<PreviewRequest>();
    debug::spawn("preview", move || {
        while let Ok(mut request) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                request = newer;
            }
            let load = debug::span("preview.load", request.path.clone());
            let preview = kbach_search::preview::load(
                std::path::Path::new(&request.path),
                &request.location,
                &request.query,
            );
            drop(load);
            let model = model.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if model.lock().is_ok_and(|m| m.accepts_preview(&request)) {
                    show_preview(&ui, preview);
                }
            });
        }
    });
    tx
}

fn preview_selected(
    ui: &Launcher,
    model: &mut LauncherModel,
    sender: &mpsc::Sender<PreviewRequest>,
    sheet_tab: Option<String>,
) {
    if let Some(request) = model.preview_request(sheet_tab) {
        ui.set_preview_kind(4);
        if sender.send(request).is_err() {
            show_preview(
                ui,
                kbach_search::preview::Preview::Message("Preview unavailable".into()),
            );
        }
    }
}

fn show_preview(ui: &Launcher, preview: kbach_search::preview::Preview) {
    use kbach_search::preview::Preview;
    let _s = debug::span("ui.show_preview", match &preview {
        Preview::Message(_) => "message",
        Preview::Image { .. } => "image",
        Preview::Sheet { .. } => "sheet",
        Preview::Text { .. } => "text",
        Preview::Pages { .. } => "pages",
    });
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
            let dark = ui.global::<Theme>().get_dark();
            let blocks: Vec<TextBlock> = blocks
                .into_iter()
                .map(|b| TextBlock {
                    text: if b.heading {
                        slint::StyledText::from_markdown(&format!("**{}**", b.text))
                            .unwrap_or_else(|_| slint::StyledText::from_plain_text(&b.text))
                    } else {
                        styled(&b.text, &b.spans, kbach_search::Mark::window(dark))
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

fn styled(text: &str, spans: &[(usize, usize)], mark: kbach_search::Mark) -> slint::StyledText {
    slint::StyledText::from_markdown(&kbach_search::highlight(text, spans, mark))
        .unwrap_or_else(|_| slint::StyledText::from_plain_text(text))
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

/// The font families this machine offers, picked once at startup.
#[derive(Clone)]
struct Look {
    latin: &'static str,
    khmer: &'static str,
    icons: &'static str,
}

impl Look {
    /// The bundled Kantumruy Pro for Latin and Khmer; an installed MiSans overrides each. Segoe
    /// Fluent Icons (Windows 11), then Segoe MDL2 Assets (Windows 10) for icon glyphs.
    fn detect() -> Self {
        #[allow(unused_mut)]
        let mut look = Self {
            latin: "Kantumruy Pro",
            khmer: "Kantumruy Pro",
            icons: "Segoe Fluent Icons",
        };
        #[cfg(windows)]
        {
            let mut files = HashSet::new();
            for base in [
                std::env::var_os("WINDIR").map(|p| std::path::PathBuf::from(p).join("Fonts")),
                std::env::var_os("LOCALAPPDATA")
                    .map(|p| std::path::PathBuf::from(p).join("Microsoft/Windows/Fonts")),
            ]
            .into_iter()
            .flatten()
            {
                if let Ok(entries) = std::fs::read_dir(base) {
                    files.extend(
                        entries
                            .flatten()
                            .map(|f| f.file_name().to_string_lossy().to_lowercase()),
                    );
                }
            }
            if !files.contains("segoeicons.ttf") {
                look.icons = "Segoe MDL2 Assets";
            }
            let misans = |part: &str| {
                files.iter().any(|name| {
                    name.starts_with("misans")
                        && name.contains(part)
                        && (name.ends_with(".ttf") || name.ends_with(".otf"))
                })
            };
            if misans("latin") {
                look.latin = "MiSans Latin";
            }
            if misans("khmer") {
                look.khmer = "MiSans Khmer";
            }
        }
        look
    }

    fn apply(&self, theme: &Theme) {
        theme.set_latin_font(self.latin.into());
        theme.set_khmer_font(self.khmer.into());
        theme.set_icon_font(self.icons.into());
    }
}

/// Light unless the Appearance option says Dark, or says Follow Windows and Windows apps are dark.
fn dark_theme(choice: kbach_core::config::ThemeChoice) -> bool {
    use kbach_core::config::ThemeChoice;
    match choice {
        ThemeChoice::Light => false,
        ThemeChoice::Dark => true,
        #[cfg(windows)]
        ThemeChoice::System => native::dark(),
        #[cfg(not(windows))]
        ThemeChoice::System => false,
    }
}

/// This machine's drives as search locations.
fn drives() -> Vec<kbach_core::location::SearchLocation> {
    use kbach_core::location::{Root, SearchLocation, SystemVolumes, VolumePlatform};
    SystemVolumes
        .volumes()
        .unwrap_or_default()
        .into_iter()
        .map(|v| SearchLocation {
            id: format!("volume-{:08x}", v.serial),
            root: Root::Volume {
                serial: v.serial,
                label: v.label,
                mount: Some(v.mount),
            },
            excluded: kbach_core::config::default_excluded(),
        })
        .collect()
}

thread_local! {
    /// The Options window, kept alive for the whole run, so index status reaches it while it is
    /// open (UI thread only).
    static OPTIONS: std::cell::RefCell<Option<Options>> = Default::default();
}

const ABOUT_PAGE: i32 = 5;
const AUTO_UPDATE_CHECK_DELAY: Duration = Duration::from_secs(10);

thread_local! {
    static UPDATE: std::cell::RefCell<UpdateState> = Default::default();
}

fn installation() -> &'static Installation {
    static INSTALLATION: std::sync::OnceLock<Installation> = std::sync::OnceLock::new();
    INSTALLATION.get_or_init(|| {
        #[cfg(windows)]
        if let Ok(exe) = std::env::current_exe() {
            return update::installation(&exe, native::registered_install_dir());
        }
        Installation::Portable
    })
}

fn updates_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("kbach-search")
        .join("updates")
}

fn update_event(event: UpdateEvent, launcher: &Launcher) {
    let work = UPDATE.with(|u| u.borrow_mut().apply(event));
    match work {
        UpdateWork::Nothing => {}
        UpdateWork::Check => start_update_check(launcher.as_weak()),
        UpdateWork::Download(release) => start_update_download(release, launcher.as_weak()),
        UpdateWork::Quit => {
            debug::log("update: setup started, quitting so it can replace the files");
            let _ = slint::quit_event_loop();
        }
    }
    show_update(launcher);
}

fn post_update_event(event: UpdateEvent, launcher: &slint::Weak<Launcher>) {
    let _ = launcher.upgrade_in_event_loop(move |ui| update_event(event, &ui));
}

fn start_update_check(launcher: slint::Weak<Launcher>) {
    debug::spawn("update-check", move || {
        let result = update::check(update::ReleaseVersion::current());
        match &result {
            Ok(Some(release)) => debug::log(&format!("update: {} available", release.version())),
            Ok(None) => {
                let _ = std::fs::remove_dir_all(updates_dir());
            }
            Err(e) => debug::log(&format!("update check: {e:#}")),
        }
        post_update_event(
            UpdateEvent::Checked(result.map_err(|e| format!("{e:#}"))),
            &launcher,
        );
    });
}

fn start_update_download(release: update::UpdateRelease, launcher: slint::Weak<Launcher>) {
    let dir = match installation() {
        Installation::Installed { dir } => dir.clone(),
        Installation::Portable => {
            let error = "this copy was not installed with Setup".into();
            post_update_event(UpdateEvent::Started(Err(error)), &launcher);
            return;
        }
    };
    debug::spawn("update-download", move || {
        let mut last = std::time::Instant::now();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let download_dir = updates_dir().join(format!("session-{}", std::process::id()));
        let result = update::download(&release, &download_dir, &cancel, |done, _| {
            if last.elapsed() >= Duration::from_millis(250) {
                last = std::time::Instant::now();
                post_update_event(UpdateEvent::Progress(done), &launcher);
            }
        })
        .and_then(|installer| {
            #[cfg(windows)]
            {
                debug::log(&format!("update: starting {}", installer.path().display()));
                installer.start(&dir).map(drop)
            }
            #[cfg(not(windows))]
            {
                let _ = (installer, &dir);
                anyhow::bail!("updates install only on Windows")
            }
        });
        if let Err(e) = &result {
            debug::log(&format!("update: {e:#}"));
        }
        post_update_event(
            UpdateEvent::Started(result.map_err(|e| format!("{e:#}"))),
            &launcher,
        );
    });
}

fn show_update(launcher: &Launcher) {
    let (view, note, page) = UPDATE.with(|u| {
        let state = u.borrow();
        let page = state
            .release()
            .map(|r| r.page().to_owned())
            .unwrap_or_default();
        (
            update::view(&state, installation()),
            update::launcher_note(&state),
            page,
        )
    });
    launcher.set_update_note(note.into());
    with_options(|o| {
        o.set_update_text(view.text.into());
        o.set_update_button(view.button.into());
        o.set_update_primary(view.action == UpdateAction::Install);
        o.set_update_page(if view.notes {
            page.into()
        } else {
            Default::default()
        });
    });
}

fn update_action(launcher: &Launcher) {
    let (action, page) = UPDATE.with(|u| {
        let state = u.borrow();
        let page = state.release().map(|r| r.page().to_owned());
        (update::view(&state, installation()).action, page)
    });
    match action {
        UpdateAction::Check => update_event(UpdateEvent::Check { manual: true }, launcher),
        UpdateAction::Install => update_event(UpdateEvent::Install, launcher),
        UpdateAction::OpenPage => page.iter().for_each(|page| open_file(page)),
        UpdateAction::None => {}
    }
}

fn with_options(f: impl FnOnce(&Options)) {
    if let Some(options) = OPTIONS.with(|o| o.borrow().as_ref().map(|w| w.clone_strong())) {
        f(&options);
    }
}

/// Applies the saved "Find by meaning" switch after it was `was`: downloads the model when it is
/// missing, or stops a download. True when the index must run again to embed or drop passages.
fn switch_meaning(was: bool, config: &Arc<Mutex<Config>>, launcher: &Launcher) -> bool {
    let on = config.lock().is_ok_and(|c| c.meaning_search);
    let download = DOWNLOAD.lock().map(|d| d.clone()).unwrap_or_default();
    let action = meaning::on_save(was, on, model_installed(), &download);
    MEANING_ON.store(on, std::sync::atomic::Ordering::Relaxed);
    match action {
        OnSave::Download => start_model_download(config.clone(), launcher.as_weak()),
        OnSave::Stop => cancel_model_download(),
        OnSave::Embed | OnSave::Nothing => {}
    }
    show_meaning_status();
    launcher.set_meaning_on(on);
    matches!(action, OnSave::Embed | OnSave::Stop)
}

/// Shows a note, such as a failed index run, in the launcher's footer and in Options.
fn mirror_status(ui: &Launcher, text: slint::SharedString) {
    ui.set_status(text.clone());
    with_options(|o| o.set_status(text));
}

/// Shows the index run's progress in the launcher's footer, in Options, and in the first-run window.
fn mirror_progress(ui: &Launcher, progress: &kbach_search::IndexProgress) {
    ui.set_status(progress.footer().into());
    with_options(|o| o.set_status(progress.status().into()));
    welcome::progress(progress);
}

/// The Options window and the draft `Settings` it edits. Apply and OK save the draft; Cancel and
/// closing drop it.
#[derive(Clone)]
struct OptionsCtl {
    window: slint::Weak<Options>,
    launcher: slint::Weak<Launcher>,
    config: Arc<Mutex<Config>>,
    draft: std::rc::Rc<std::cell::RefCell<Option<kbach_search::settings::Settings>>>,
}

impl OptionsCtl {
    fn new(launcher: &Launcher, config: Arc<Mutex<Config>>, look: &Look) -> anyhow::Result<Self> {
        let window = Options::new()?;
        look.apply(&window.global::<Theme>());
        window.invoke_apply_theme(launcher.global::<Theme>().get_dark());
        window.set_version(env!("CARGO_PKG_VERSION").into());
        let ctl = Self {
            window: window.as_weak(),
            launcher: launcher.as_weak(),
            config,
            draft: Default::default(),
        };
        OPTIONS.with(|o| *o.borrow_mut() = Some(window.clone_strong()));
        let c = ctl.clone();
        window.on_ok(move || {
            c.save();
            c.close();
        });
        let c = ctl.clone();
        window.on_apply(move || c.save());
        let c = ctl.clone();
        window.on_cancel(move || c.close());
        let c = ctl.clone();
        window.window().on_close_requested(move || {
            *c.draft.borrow_mut() = None;
            slint::CloseRequestResponse::HideWindow
        });
        let c = ctl.clone();
        window.on_choose_location(move |i, on| {
            c.edit(|d| d.set_location(i as usize, on));
        });
        let c = ctl.clone();
        window.on_remove_location(move |i| {
            c.edit(|d| d.remove_folder(i as usize));
            c.show_lists();
        });
        let c = ctl.clone();
        window.on_add_folder(move || {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                match kbach_core::location::SearchLocation::folder(&folder) {
                    Ok(location) => c.edit(|d| d.add_folder(location)),
                    Err(e) => debug::log(&format!("add folder: {e:#}")),
                }
                c.show_lists();
            }
        });
        let c = ctl.clone();
        window.on_add_excluded(move || {
            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                c.edit(|d| d.excluded.push(folder));
                c.show_lists();
            }
        });
        let c = ctl.clone();
        window.on_edit_excluded(move |i, text| {
            c.edit(|d| {
                if let Some(folder) = d.excluded.get_mut(i as usize) {
                    *folder = std::path::PathBuf::from(text.as_str());
                }
            });
        });
        let c = ctl.clone();
        window.on_remove_excluded(move |i| {
            c.edit(|d| {
                if (i as usize) < d.excluded.len() {
                    d.excluded.remove(i as usize);
                }
            });
            c.show_lists();
        });
        let c = ctl.clone();
        window.on_reindex(move || {
            if let Some(launcher) = c.launcher.upgrade() {
                launcher.invoke_reindex();
            }
        });
        window.on_remove_model(move || {
            let meaning_on = MEANING_ON.load(std::sync::atomic::Ordering::Relaxed);
            if meaning_on {
                with_options(|o| {
                    o.set_meaning_status("Select Apply to switch meaning search off first".into())
                });
                return;
            }
            cancel_model_download();
            let files = kbach_core::model_download::granite_r1_files();
            match kbach_core::model_download::remove(&download_dir(), &files) {
                Ok(()) => show_meaning_status(),
                Err(e) => {
                    debug::log(&format!("remove model: {e:#}"));
                    with_options(|o| {
                        o.set_meaning_status(format!("Could not remove the model: {e:#}").into())
                    });
                }
            }
        });
        let c = ctl.clone();
        window.on_update_action(move || {
            if let Some(launcher) = c.launcher.upgrade() {
                update_action(&launcher);
            }
        });
        window.on_open_update_page(|| {
            let page = UPDATE.with(|u| u.borrow().release().map(|r| r.page().to_owned()));
            if let Some(page) = page {
                open_file(&page);
            }
        });
        let c = ctl.clone();
        window.on_clear_history(move || {
            if let Ok(mut h) = HISTORY.lock() {
                h.clear(history::now());
                save_history(h.clone());
            }
            if let Some(launcher) = c.launcher.upgrade() {
                launcher.invoke_refresh_recent();
            }
            if let Some(window) = c.window.upgrade() {
                window.set_history_note("History cleared".into());
            }
        });
        Ok(ctl)
    }

    /// Opens on `page`, or where it was, with a fresh draft of the saved settings.
    fn open(&self, page: Option<i32>) {
        let (Some(window), Some(launcher)) = (self.window.upgrade(), self.launcher.upgrade())
        else {
            return;
        };
        let saved = self.config.lock().map(|c| c.clone()).unwrap_or_default();
        let draft = kbach_search::settings::Settings::new(
            &saved,
            drives(),
        );
        use kbach_core::config::ThemeChoice;
        window.set_autostart(saved.start_with_windows);
        window.set_meaning(saved.meaning_search);
        window.set_gpu(!saved.force_cpu);
        window.set_theme(match saved.theme {
            ThemeChoice::Light => 0,
            ThemeChoice::Dark => 1,
            ThemeChoice::System => 2,
        });
        window.set_suggest_recent(saved.suggest_recent);
        window.set_source_kbach(saved.recent_sources.kbach);
        window.set_source_windows(saved.recent_sources.windows_recent);
        window.set_source_downloads(saved.recent_sources.downloads);
        window.set_source_desktop(saved.recent_sources.desktop);
        window.set_type_search(saved.explorer_type_search);
        window.set_dialog_bar(saved.dialog_bar);
        window.set_device(launcher.get_device());
        let status = launcher.get_status();
        // Nothing shows until an index run reports.
        window.set_status(if status.is_empty() {
            "Not indexed yet".into()
        } else {
            status
        });
        window.set_history_note(Default::default());
        show_meaning_status();
        if let Some(launcher) = self.launcher.upgrade() {
            show_update(&launcher);
        }
        if let Some(page) = page {
            window.set_page(page);
        }
        *self.draft.borrow_mut() = Some(draft);
        self.show_lists();
        if let Err(e) = window.show() {
            debug::log(&format!("options: {e}"));
        }
        self.frame_theme(window.global::<Theme>().get_dark());
    }

    /// Matches the native title bar to the app's theme. The first show makes the native window on
    /// the next event loop turn, so a missing window is retried once.
    fn frame_theme(&self, dark: bool) {
        #[cfg(windows)]
        if !native::frame_theme("Options", dark) {
            slint::Timer::single_shot(Duration::from_millis(50), move || {
                native::frame_theme("Options", dark);
            });
        }
        #[cfg(not(windows))]
        let _ = dark;
    }

    fn close(&self) {
        *self.draft.borrow_mut() = None;
        if let Some(window) = self.window.upgrade() {
            let _ = window.hide();
        }
    }

    fn edit(&self, f: impl FnOnce(&mut kbach_search::settings::Settings)) {
        if let Some(draft) = self.draft.borrow_mut().as_mut() {
            f(draft);
        }
    }

    fn show_lists(&self) {
        let (Some(window), Some(draft)) = (self.window.upgrade(), self.draft.borrow().clone())
        else {
            return;
        };
        let locations: Vec<LocationChoice> = (0..draft.choices.len())
            .map(|i| LocationChoice {
                label: location_label(&draft.choices[i]).into(),
                checked: draft.is_on(i),
                removable: draft.removable(i),
            })
            .collect();
        let excluded: Vec<slint::SharedString> = draft
            .excluded
            .iter()
            .map(|p| p.to_string_lossy().as_ref().into())
            .collect();
        window.set_locations(ModelRc::new(VecModel::from(locations)));
        window.set_excluded(ModelRc::new(VecModel::from(excluded)));
    }

    /// Saves the draft: config, autostart, theme, and a reindex only when the locations or their
    /// excluded folders changed.
    fn save(&self) {
        let (Some(window), Some(launcher)) = (self.window.upgrade(), self.launcher.upgrade())
        else {
            return;
        };
        let Some(mut draft) = self.draft.borrow().clone() else {
            return;
        };
        use kbach_core::config::ThemeChoice;
        let c = &mut draft.config;
        c.start_with_windows = window.get_autostart();
        c.meaning_search = window.get_meaning();
        c.force_cpu = !window.get_gpu();
        c.theme = match window.get_theme() {
            1 => ThemeChoice::Dark,
            2 => ThemeChoice::System,
            _ => ThemeChoice::Light,
        };
        c.suggest_recent = window.get_suggest_recent();
        c.recent_sources.kbach = window.get_source_kbach();
        c.recent_sources.windows_recent = window.get_source_windows();
        c.recent_sources.downloads = window.get_source_downloads();
        c.recent_sources.desktop = window.get_source_desktop();
        c.explorer_type_search = window.get_type_search();
        c.dialog_bar = window.get_dialog_bar();
        let first_save = !Config::path().exists();
        let new = draft.to_config();
        let Ok(mut config) = self.config.lock() else {
            return;
        };
        let old = config.clone();
        let reindex = draft.needs_reindex(&old) || (first_save && !new.locations.is_empty());
        if new.start_with_windows != old.start_with_windows || first_save {
            #[cfg(windows)]
            if let Err(e) = native::autostart(new.start_with_windows) {
                debug::log(&format!("autostart: {e:#}"));
            }
        }
        *config = new.clone();
        drop(config);
        let reindex = switch_meaning(old.meaning_search, &self.config, &launcher) || reindex;
        if let Err(e) = new.save(&Config::path()) {
            debug::log(&format!("save: {e:#}"));
        }
        *self.draft.borrow_mut() = Some(kbach_search::settings::Settings::new(
            &new,
            draft.choices.clone(),
        ));
        let dark = dark_theme(new.theme);
        launcher.invoke_apply_theme(dark);
        window.invoke_apply_theme(dark);
        self.frame_theme(dark);
        with_bar(|b| b.apply_theme(dark));
        #[cfg(windows)]
        explorer::set_type_search(new.explorer_type_search);
        launcher.set_has_locations(!new.locations.is_empty());
        if reindex {
            start_index(new.clone(), launcher.as_weak());
        } else if new.force_cpu != old.force_cpu {
            launcher.invoke_search(launcher.get_query());
        }
        launcher.invoke_refresh_recent();
    }
}
