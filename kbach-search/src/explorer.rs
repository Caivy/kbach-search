//! The Explorer bar's native side: which window it docks under, where it goes, and what picking a
//! row does there. The hook thread only reports foreground changes, and moves and closes of the
//! watched window; the UI thread decides what to do with them.
use std::sync::{
    atomic::{AtomicIsize, Ordering},
    OnceLock,
};
use windows::{
    core::{w, Interface, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, Threading::GetCurrentProcessId, Variant::VARIANT},
        UI::{
            Accessibility::*, Input::KeyboardAndMouse::IsWindowEnabled, Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

/// What the hook thread reports.
#[derive(Clone, Copy, Debug)]
pub enum BarEvent {
    /// A window became the foreground window.
    Foreground(isize),
    /// The watched window moved or resized.
    Moved,
    /// The watched window was destroyed or hidden.
    Gone,
}

/// The windows the bar docks under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Explorer,
    Dialog,
}

static EVENTS: OnceLock<Box<dyn Fn(BarEvent) + Send + Sync>> = OnceLock::new();
static WATCHED: AtomicIsize = AtomicIsize::new(0);

pub fn on_events(events: impl Fn(BarEvent) + Send + Sync + 'static) {
    let _ = EVENTS.set(Box::new(events));
}

/// Out-of-context WinEvent hooks for foreground changes, and moves and closes of the watched
/// window. Call on a thread that pumps messages: the callbacks arrive through its message loop.
pub fn install_hooks() {
    unsafe {
        for event in [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_HIDE,
        ] {
            let hook = SetWinEventHook(event, event, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT);
            if hook.is_invalid() {
                super::log(&format!("explorer bar: WinEvent hook {event} failed"));
            }
        }
    }
    super::log("explorer bar: WinEvent hooks installed");
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    let Some(send) = EVENTS.get() else {
        return;
    };
    let handle = hwnd.0 as isize;
    if handle == 0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        return send(BarEvent::Foreground(handle));
    }
    if object != OBJID_WINDOW.0
        || child != CHILDID_SELF as i32
        || handle != WATCHED.load(Ordering::Relaxed)
    {
        return;
    }
    match event {
        EVENT_OBJECT_LOCATIONCHANGE => send(BarEvent::Moved),
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => send(BarEvent::Gone),
        _ => {}
    }
}

/// Reports moves and closes of this window (0 for none).
pub fn watch(target: isize) {
    WATCHED.store(target, Ordering::Relaxed);
}

fn hwnd(handle: isize) -> HWND {
    HWND(handle as *mut _)
}

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 64];
    let len = unsafe { GetClassNameW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// File Explorer windows, and Open/Save dialogs that have a file name box.
pub fn classify(window: isize) -> Option<Target> {
    let window = hwnd(window);
    match class_name(window).as_str() {
        "CabinetWClass" => Some(Target::Explorer),
        "#32770" => file_name_box(window).map(|_| Target::Dialog),
        _ => None,
    }
}

/// A dialog whose controls may not exist yet when it first comes to the front.
pub fn maybe_dialog(window: isize) -> bool {
    class_name(hwnd(window)) == "#32770"
}

/// The window still exists and is shown (a minimised window counts as shown).
pub fn alive(window: isize) -> bool {
    let window = hwnd(window);
    unsafe { IsWindow(Some(window)).as_bool() && IsWindowVisible(window).as_bool() }
}

/// The cursor in this window's client area, in physical px from its top-left corner.
pub fn cursor_in(window: isize) -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point).ok()?;
        ScreenToClient(hwnd(window), &mut point).as_bool().then_some((point.x, point.y))
    }
}

/// The window in the foreground now, or 0 for none.
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Windows of this process: the launcher, Options, the bar, a folder picker.
pub fn own(window: isize) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd(window), Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}

/// The dialog's file name box: control 1148, a ComboBoxEx32 holding an Edit, in Open dialogs;
/// 1001 or 1152 in some Save and older dialogs.
fn file_name_box(dialog: HWND) -> Option<HWND> {
    for id in [1148, 1001, 1152] {
        let Ok(control) = (unsafe { GetDlgItem(Some(dialog), id) }) else {
            continue;
        };
        match class_name(control).as_str() {
            "Edit" => return Some(control),
            "ComboBoxEx32" | "ComboBox" => {
                if let Some(edit) = child(control, w!("Edit")).or_else(|| {
                    child(control, w!("ComboBox")).and_then(|combo| child(combo, w!("Edit")))
                }) {
                    return Some(edit);
                }
            }
            _ => {}
        }
    }
    None
}

fn child(parent: HWND, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(Some(parent), None, class, PCWSTR::null()) }.ok()
}

/// This process's bar window.
pub fn bar_window() -> Option<isize> {
    let me = unsafe { GetCurrentProcessId() };
    let mut after = None;
    loop {
        let window = unsafe { FindWindowExW(None, after, None, w!("kbach-search bar")) }.ok()?;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == me {
            return Some(window.0 as isize);
        }
        after = Some(window);
    }
}

/// The visible frame, without the invisible resize borders Windows 10 and 11 add.
fn frame(window: HWND) -> RECT {
    let mut rect = RECT::default();
    let found = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if found.is_err() {
        unsafe {
            let _ = GetWindowRect(window, &mut rect);
        }
    }
    rect
}

/// Docks the bar's search row under the target, centred on its bottom edge, or inside that edge
/// when the work area has no room below for the collapsed bar. The row stays put while the list
/// opens and closes: the list opens below it, or above it when the window would cross the work
/// area's bottom. `width`, `row_height` and `list_height` are physical pixels, `list_height` 0
/// while the list is closed. Returns whether the list is above. The bar is owned by the target,
/// so it follows its z-order and hides when it minimises.
pub fn place(bar: isize, target: isize, width: i32, row_height: i32, list_height: i32) -> bool {
    let (bar, target) = (hwnd(bar), hwnd(target));
    unsafe {
        if IsIconic(target).as_bool() || !IsWindowVisible(target).as_bool() {
            hide(bar.0 as isize);
            return false;
        }
        let frame = frame(target);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST);
        let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            frame
        };
        let x = (frame.left + (frame.right - frame.left - width) / 2)
            .clamp(work.left, (work.right - width).max(work.left));
        let row = kbach_search::bar::row_y(frame.bottom, row_height, work.top, work.bottom);
        let side =
            kbach_search::bar::list_side(row, row_height, list_height, work.top, work.bottom);
        SetWindowLongPtrW(bar, GWLP_HWNDPARENT, target.0 as isize);
        let style = GetWindowLongPtrW(bar, GWL_EXSTYLE);
        SetWindowLongPtrW(bar, GWL_EXSTYLE, style | WS_EX_TOOLWINDOW.0 as isize);
        let _ = SetWindowPos(
            bar,
            Some(HWND_TOP),
            x,
            side.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        side.above
    }
}

/// Hides the bar and drops its owner, so closing the old target never takes the bar with it. A
/// bar in the foreground hands activation on as it hides: a hidden foreground window keeps the
/// keyboard, and the summon hook then never sees a Ctrl tap. Otherwise nothing is activated.
pub fn hide(bar: isize) {
    let bar = hwnd(bar);
    unsafe {
        if GetForegroundWindow() == bar {
            // SW_HIDE activates the window Windows picks next; if it picks none, take the
            // topmost window that can have the keyboard.
            let _ = ShowWindow(bar, SW_HIDE);
            if GetForegroundWindow() == bar {
                if let Some(next) = next_window() {
                    let _ = SetForegroundWindow(next);
                }
            }
            let now = GetForegroundWindow();
            super::log(&format!(
                "bar: hidden while in front, foreground now {}",
                if now == bar {
                    "still the bar".to_string()
                } else if now.is_invalid() {
                    "none".to_string()
                } else {
                    class_name(now)
                }
            ));
        } else {
            let _ = SetWindowPos(
                bar,
                None,
                0,
                0,
                0,
                0,
                SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        SetWindowLongPtrW(bar, GWLP_HWNDPARENT, 0);
    }
}

/// The topmost window that can take the keyboard: shown, enabled, not minimised, cloaked or a
/// tool window, and not one of this process's.
fn next_window() -> Option<HWND> {
    z_order().into_iter().map(hwnd).find(|&window| unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        IsWindowVisible(window).as_bool()
            && IsWindowEnabled(window).as_bool()
            && !IsIconic(window).as_bool()
            && style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as isize == 0
            && !cloaked(window)
            && !own(window.0 as isize)
    })
}

/// Hidden by DWM though visible to Windows, such as a window on another virtual desktop.
fn cloaked(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let found = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    };
    found.is_ok() && cloaked != 0
}

/// Gives the keyboard back to the target.
pub fn focus(target: isize) {
    unsafe {
        let _ = SetForegroundWindow(hwnd(target));
    }
}

/// A folder open in a File Explorer window.
pub struct OpenFolder {
    pub window: isize,
    pub name: String,
    pub path: String,
}

fn shell_windows() -> Vec<IWebBrowser2> {
    let Ok(windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return vec![];
    };
    let count = unsafe { windows.Count() }.unwrap_or(0);
    (0..count)
        .filter_map(|i| {
            let item = unsafe { windows.Item(&VARIANT::from(i)) }.ok()?;
            item.cast::<IWebBrowser2>().ok()
        })
        .collect()
}

fn browser_window(browser: &IWebBrowser2) -> isize {
    unsafe { browser.HWND() }.map_or(0, |h| h.0)
}

/// Top-level windows, topmost first: `EnumWindows` walks the z-order from the top down.
fn z_order() -> Vec<isize> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> windows::core::BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<isize>) };
        list.push(window.0 as isize);
        true.into()
    }
    let mut list = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut list as *mut Vec<isize> as isize));
    }
    list
}

/// The folders open in File Explorer windows, from `IShellWindows`, the most recently active
/// window first. Locations with no file path, such as This PC, are left out.
pub fn open_folders() -> Vec<OpenFolder> {
    let mut folders: Vec<OpenFolder> = shell_windows()
        .iter()
        .filter_map(|browser| {
            let url = unsafe { browser.LocationURL() }.ok()?.to_string();
            let path = kbach_search::bar::file_url_to_path(&url)?;
            let name = unsafe { browser.LocationName() }
                .map(|n| n.to_string())
                .unwrap_or_default();
            Some(OpenFolder {
                window: browser_window(browser),
                name: if name.is_empty() {
                    path.clone()
                } else {
                    name
                },
                path,
            })
        })
        .collect();
    kbach_search::bar::sort_by_z_order(&mut folders, |f| f.window, &z_order());
    folders
}

/// Navigates this File Explorer window to a folder, through `IWebBrowser2::Navigate2`.
pub fn navigate(target: isize, path: &str) -> bool {
    shell_windows()
        .iter()
        .find(|browser| browser_window(browser) == target)
        .is_some_and(|browser| unsafe {
            browser
                .Navigate2(&VARIANT::from(path), None, None, None, None)
                .is_ok()
        })
}

/// Writes the path into the dialog's file name box and presses its OK button, which opens a
/// folder in the dialog or picks a file.
pub fn dialog_pick(dialog: isize, path: &str) -> bool {
    let dialog = hwnd(dialog);
    let Some(edit) = file_name_box(dialog) else {
        return false;
    };
    let text: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let _ = SetForegroundWindow(dialog);
        SendMessageW(
            edit,
            WM_SETTEXT,
            None,
            Some(LPARAM(text.as_ptr() as isize)),
        );
        let ok = GetDlgItem(Some(dialog), IDOK.0).map_or(0, |b| b.0 as isize);
        PostMessageW(
            Some(dialog),
            WM_COMMAND,
            WPARAM(IDOK.0 as usize | ((BN_CLICKED as usize) << 16)),
            LPARAM(ok),
        )
        .is_ok()
    }
}
