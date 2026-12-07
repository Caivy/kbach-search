//! The first-run window's controller: the places it offers, saving the picked ones and indexing
//! them, the index run's progress, and the double Ctrl practice.
use super::*;
use kbach_search::places::{self, Place, PlaceKind as Kind};
use std::{cell::RefCell, rc::Rc};

/// The window's title, which also finds its native window.
const TITLE: &str = "Kbach";

thread_local! {
    /// The open first-run window and the places behind its tiles (UI thread only).
    static WELCOME: RefCell<Option<(Welcome, Rc<RefCell<Vec<Place>>>)>> = Default::default();
    /// What `resume` needs to open the window again (UI thread only).
    static SETUP: RefCell<Option<(slint::Weak<Launcher>, Arc<Mutex<Config>>, Look)>> = Default::default();
}

/// Remembers the launcher, config and fonts, so a summon can bring the flow back later.
pub fn init(launcher: &Launcher, config: Arc<Mutex<Config>>, look: Look) {
    SETUP.with(|s| *s.borrow_mut() = Some((launcher.as_weak(), config, look)));
}

/// While no place is chosen, shows the first-run window (again, or for the first time when the app
/// started at sign-in) instead of the launcher. False once places are chosen (UI thread only).
pub fn resume() -> bool {
    let Some((launcher, config, look)) = SETUP.with(|s| s.borrow().clone()) else {
        return false;
    };
    if !config.lock().is_ok_and(|c| c.locations.is_empty()) {
        return false;
    }
    let shown = WELCOME.with(|w| {
        w.borrow().as_ref().map(|(window, _)| {
            let _ = window.show();
        })
    });
    if shown.is_some() {
        #[cfg(windows)]
        slint::Timer::single_shot(Duration::from_millis(50), || {
            native::centre(TITLE);
        });
        return true;
    }
    match launcher.upgrade() {
        Some(launcher) => match open(&launcher, config, &look, WelcomeStep::Welcome) {
            Ok(()) => true,
            Err(e) => {
                debug::log(&format!("first run: reopen: {e:#}"));
                false
            }
        },
        None => false,
    }
}

/// Opens the first-run window on `step`.
pub fn open(
    launcher: &Launcher,
    config: Arc<Mutex<Config>>,
    look: &Look,
    step: WelcomeStep,
) -> anyhow::Result<()> {
    let window = Welcome::new()?;
    look.apply(&window.global::<Theme>());
    let dark = launcher.global::<Theme>().get_dark();
    window.invoke_apply_theme(dark);
    let places = Rc::new(RefCell::new(places::offered(known_folders(), drive_places())));
    show_places(&window, &places.borrow());

    let (w, p) = (window.as_weak(), places.clone());
    window.on_toggle_place(move |i| {
        let Some(window) = w.upgrade() else {
            return;
        };
        if let Some(place) = p.borrow_mut().get_mut(i as usize) {
            place.checked = !place.checked;
        }
        show_places(&window, &p.borrow());
    });
    let (w, p) = (window.as_weak(), places.clone());
    window.on_browse(move || {
        let Some(folder) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        match kbach_core::location::SearchLocation::folder(&folder) {
            Ok(location) => places::add_folder(&mut p.borrow_mut(), location),
            Err(e) => debug::log(&format!("first run: add folder: {e:#}")),
        }
        if let Some(window) = w.upgrade() {
            show_places(&window, &p.borrow());
        }
    });
    let (w, p, l) = (window.as_weak(), places.clone(), launcher.as_weak());
    window.on_start(move || {
        let chosen = places::chosen(&p.borrow());
        if chosen.is_empty() {
            return;
        }
        let Ok(mut c) = config.lock() else {
            return;
        };
        c.locations = chosen;
        if let Err(e) = c.save(&Config::path()) {
            debug::log(&format!("save: {e:#}"));
        }
        if let Some(launcher) = l.upgrade() {
            launcher.set_has_locations(true);
        }
        start_index(c.clone(), l.clone());
        if let Some(window) = w.upgrade() {
            window.set_step(WelcomeStep::Indexing);
        }
    });
    let w = window.as_weak();
    window.on_dismiss(move || {
        if let Some(window) = w.upgrade() {
            let _ = window.hide();
        }
    });
    let (w, l) = (window.as_weak(), launcher.as_weak());
    window.on_finish(move || {
        if let Some(window) = w.upgrade() {
            let _ = window.hide();
        }
        if let Some(launcher) = l.upgrade() {
            show_launcher(&launcher);
        }
    });

    window.set_step(step);
    window.show()?;
    // The native window exists from the next event loop turn.
    slint::Timer::single_shot(Duration::from_millis(50), || {
        #[cfg(windows)]
        native::centre(TITLE);
    });
    WELCOME.with(|w| *w.borrow_mut() = Some((window, places)));
    Ok(())
}

/// Shows the index run's progress while the window is open (UI thread only).
pub fn progress(progress: &kbach_search::IndexProgress) {
    with_window(|window| window.set_progress(read_progress(progress)));
}

/// Takes the double Ctrl as practice while the window shows the shortcut, so the launcher does not
/// open over the flow. False when the launcher should take it (UI thread only).
pub fn take_summon() -> bool {
    let mut taken = false;
    with_window(|window| {
        if window.window().is_visible() && window.get_step() == WelcomeStep::Indexing {
            window.set_learned(true);
            taken = true;
        }
    });
    taken
}

/// The window for the screenshot (demo only).
pub fn window() -> Option<slint::Weak<Welcome>> {
    WELCOME.with(|w| w.borrow().as_ref().map(|(window, _)| window.as_weak()))
}

fn with_window(f: impl FnOnce(&Welcome)) {
    if let Some(window) = WELCOME.with(|w| w.borrow().as_ref().map(|(w, _)| w.clone_strong())) {
        f(&window);
    }
}

fn read_progress(progress: &kbach_search::IndexProgress) -> ReadProgress {
    let (count, label) = progress.count();
    ReadProgress {
        count: count.into(),
        label: label.into(),
        fraction: progress.fraction().unwrap_or_default(),
        known: progress.fraction().is_some(),
        done: progress.fraction() == Some(1.0),
    }
}

fn show_places(window: &Welcome, places: &[Place]) {
    let tiles: Vec<PlaceTile> = places
        .iter()
        .map(|p| PlaceTile {
            label: p.label.clone().into(),
            detail: p.detail.clone().into(),
            kind: match p.kind {
                Kind::Folder => PlaceKind::Folder,
                Kind::Drive => PlaceKind::Drive,
            },
            checked: p.checked,
        })
        .collect();
    window.set_any_picked(places.iter().any(|p| p.checked));
    // Update the tiles in place when only their checks changed: a new model rebuilds every tile and
    // drops the keyboard focus from the one just toggled.
    let model = window.get_places();
    if model.row_count() == tiles.len() {
        for (i, tile) in tiles.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&tile) {
                model.set_row_data(i, tile);
            }
        }
    } else {
        window.set_places(ModelRc::new(VecModel::from(tiles)));
    }
}

fn known_folders() -> Vec<(&'static str, std::path::PathBuf)> {
    #[cfg(windows)]
    return native::document_folders();
    #[cfg(not(windows))]
    vec![]
}

/// Each drive with its label and size.
fn drive_places() -> Vec<(kbach_core::location::SearchLocation, String)> {
    drives()
        .into_iter()
        .map(|location| {
            let detail = match &location.root {
                kbach_core::location::Root::Volume { label, mount, .. } => {
                    #[cfg(windows)]
                    let size = mount.as_deref().map(native::volume_size).unwrap_or(0);
                    #[cfg(not(windows))]
                    let size = {
                        let _ = mount;
                        0
                    };
                    places::drive_detail(label, size)
                }
                kbach_core::location::Root::Folder(_) => String::new(),
            };
            (location, detail)
        })
        .collect()
}
