//! The Explorer bar's native side: which window it docks under, where it goes, what picking a
//! row does there, and when typing in File Explorer opens the type-to-search panel. The hook
//! thread only reports foreground changes, moves and closes of the watched window, and keys
//! typed for the panel; the UI thread decides what to do with them.
use kbach_search::type_search::{self, Edges};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering},
        Mutex, OnceLock,
    },
    time::Instant,
};
use windows::{
    core::{w, Interface, BSTR, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{
            Com::*,
            Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId},
            Variant::VARIANT,
        },
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

/// What the hook thread reports.
#[derive(Clone, Debug)]
pub enum BarEvent {
    /// A window became the foreground window.
    Foreground(isize),
    /// The watched window was shown, moved or resized.
    Moved,
    /// The watched window was destroyed or hidden.
    Gone,
    /// Keys typed for the type-to-search panel are waiting in `take_typed`.
    Typed,
}

/// A key the hook took from File Explorer for the type-to-search panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typing {
    /// Text: opens the panel, or joins its box.
    Text(String),
    /// Keys the panel acts on, taken only while it opens, before it holds the keyboard.
    Backspace,
    /// Taken only while the File Explorer window, not the panel, is in front, so it never also
    /// opens Explorer's own selection. `select` for Ctrl+Enter, `repeat` for the auto-repeat of a
    /// held key.
    Enter {
        select: bool,
        repeat: bool,
    },
    Escape,
    Up,
    Down,
}

/// The windows the bar docks under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Explorer,
    Dialog,
}

static EVENTS: OnceLock<Box<dyn Fn(BarEvent) + Send + Sync>> = OnceLock::new();
static WATCHED: AtomicIsize = AtomicIsize::new(0);
static TYPE_SEARCH: AtomicBool = AtomicBool::new(false);
/// This process's bar window, once `bar_window` has found it.
static BAR: AtomicIsize = AtomicIsize::new(0);
/// The File Explorer window a type-to-search panel is opening in (0 for none), and when the hook
/// last took a key typed there (`now`). Until the panel holds the keyboard, the hook takes that
/// window's typing whether it lands in Explorer or already in the bar, so a burst of keys
/// reaches the box in order.
static OPENING: AtomicIsize = AtomicIsize::new(0);
static OPENING_AT: AtomicU64 = AtomicU64::new(0);
/// The hook stops taking keys for a panel this long after the last one it took (ms), in case the
/// panel never reports that it holds the keyboard.
const OPENING_FOR: u64 = 2000;

/// Milliseconds since this process first asked, never 0.
fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Follows the "Type to search in File Explorer" setting.
pub fn set_type_search(on: bool) {
    TYPE_SEARCH.store(on, Ordering::Relaxed);
}

/// The keyboard hook asks this of every key press: true when the key types into File Explorer's
/// file list, or into the panel opening for it, in which case it has gone to the UI thread for
/// the type-to-search panel and the hook swallows it, so Explorer's own type-to-select never
/// also acts on it.
pub fn take_key(vk: u32, scan: u32) -> bool {
    if !TYPE_SEARCH.load(Ordering::Relaxed) {
        let foreground = unsafe { GetForegroundWindow() };
        if class_name(foreground) == "CabinetWClass" {
            skipped(Skip::Off, foreground);
        }
        return false;
    }
    let (Some((window, typing)), Some(send)) = (typed(vk, scan), EVENTS.get()) else {
        return false;
    };
    SKIP.store(0, Ordering::Relaxed);
    if let Ok(mut typed) = TYPED.lock() {
        typed.push_back((window, typing));
    }
    send(BarEvent::Typed);
    true
}

/// Keys the hook took for the panel, in typing order, until the UI thread takes them. Each key
/// also wakes the UI thread, but on Windows that wake-up was seen not to arrive, leaving a key
/// unhandled for good; the UI thread also takes them on a timer, so a key is never lost or
/// overtaken by a later one.
static TYPED: Mutex<std::collections::VecDeque<(isize, Typing)>> =
    Mutex::new(std::collections::VecDeque::new());

/// Takes the keys typed for the panel since the last call, oldest first.
pub fn take_typed() -> Vec<(isize, Typing)> {
    TYPED.lock().map(|mut typed| typed.drain(..).collect()).unwrap_or_default()
}

/// Why the hook left a key typed in File Explorer to Explorer. Logged when the reason changes, so
/// a run shows why typing did not open the panel; never which key was typed.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Skip {
    Off = 1,
    Modifier,
    Focus,
    NoText,
    NotSearch,
}
static SKIP: AtomicU8 = AtomicU8::new(0);

/// Logs `skip` unless it was the last reason logged. Called from the keyboard hook: the class
/// names are read only when the reason changes, and the log is written on another thread.
fn skipped(skip: Skip, window: HWND) {
    if SKIP.swap(skip as u8, Ordering::Relaxed) == skip as u8 {
        return;
    }
    let why = match skip {
        Skip::Off => "type to search is off".to_string(),
        Skip::Modifier => {
            let held = [(VK_CONTROL, "Ctrl"), (VK_MENU, "Alt"), (VK_LWIN, "Win"), (VK_RWIN, "Win")]
                .into_iter()
                .filter(|(key, _)| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
                .map(|(_, name)| name)
                .collect::<Vec<_>>()
                .join("+");
            format!("{held} reads as held")
        }
        Skip::Focus => format!("the keyboard is not in its file list ({})", focus_detail(window)),
        Skip::NoText => "the key types no text".to_string(),
        Skip::NotSearch => "the key's text does not start a search".to_string(),
    };
    kbach_search::debug::spawn("hook-log", move || {
        kbach_search::debug::log(&format!("type-to-search: left a key to File Explorer: {why}"))
    });
}

/// Where a File Explorer window's thread has the keyboard, by window class, for the log.
fn focus_detail(window: HWND) -> String {
    unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut info).is_err() {
            return "no thread info".into();
        }
        let busy = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE;
        let focus = info.hwndFocus;
        if focus.is_invalid() {
            return format!("no focus, busy={}", (info.flags & busy).0 != 0);
        }
        format!(
            "focus {} in {}, inside the window={}, busy={}",
            class_name(focus),
            class_name(GetAncestor(focus, GA_PARENT)),
            IsChild(window, focus).as_bool(),
            (info.flags & busy).0 != 0
        )
    }
}

/// The hook keeps taking this File Explorer window's typing for the panel opening in it.
pub fn take_typing_for(window: isize) {
    OPENING_AT.store(now(), Ordering::Relaxed);
    OPENING.store(window, Ordering::Relaxed);
}

/// The panel holds the keyboard, or closed: keys go where Windows sends them again.
pub fn stop_taking_typing() {
    OPENING.store(0, Ordering::Relaxed);
}

/// The File Explorer window a panel is opening in, while the foreground is that window or the
/// bar and the last key taken for it is recent.
fn opening(foreground: HWND) -> Option<isize> {
    let window = OPENING.load(Ordering::Relaxed);
    let fresh = now().saturating_sub(OPENING_AT.load(Ordering::Relaxed)) < OPENING_FOR;
    let foreground = foreground.0 as isize;
    (window != 0 && fresh && (foreground == window || foreground == BAR.load(Ordering::Relaxed)))
        .then_some(window)
}

/// What this key press types and the File Explorer window it types into, when the keyboard is in
/// that window's file list and no Ctrl, Alt or Win key is held: visible text only, which opens
/// the panel. While a panel opens for a window, every key typed there or in the bar that the
/// panel uses: any text, Backspace, Esc and the arrows, and Enter while File Explorer is still in
/// front (in the panel, Enter is the panel's own). The text comes from the Explorer
/// thread's keyboard layout, so a Khmer layout types Khmer. Called from the keyboard hook: quick
/// user32 calls only, and the non-Explorer case returns after the first two.
fn typed(vk: u32, scan: u32) -> Option<(isize, Typing)> {
    unsafe {
        let foreground = GetForegroundWindow();
        let opening = opening(foreground);
        if opening.is_none() && class_name(foreground) != "CabinetWClass" {
            return None;
        }
        let held = |key: VIRTUAL_KEY| GetAsyncKeyState(key.0 as i32) < 0;
        // Enter, or Ctrl+Enter, typed in the File Explorer window the panel is opening in.
        if opening == Some(foreground.0 as isize)
            && vk == VK_RETURN.0 as u32
            && ![VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(held)
            && keyboard_in(foreground) != Focus::Control
        {
            OPENING_AT.store(now(), Ordering::Relaxed);
            return Some((
                foreground.0 as isize,
                Typing::Enter {
                    select: held(VK_CONTROL),
                    // The key state is still from before this press: down for an auto-repeat.
                    repeat: held(VK_RETURN),
                },
            ));
        }
        if [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(held) {
            skipped(Skip::Modifier, foreground);
            return None;
        }
        let window = match opening {
            // The user moved the keyboard to the address bar, the search box or the like.
            Some(window)
                if window == foreground.0 as isize && keyboard_in(foreground) == Focus::Control =>
            {
                return None
            }
            // Explorer's focus may read as the bar's or as none while the panel takes it.
            Some(window) => window,
            None if keyboard_in(foreground) == Focus::FileList => foreground.0 as isize,
            None => {
                skipped(Skip::Focus, foreground);
                return None;
            }
        };
        if opening.is_some() {
            let key = match VIRTUAL_KEY(vk as u16) {
                VK_BACK => Some(Typing::Backspace),
                // In the panel Enter is its own.
                VK_RETURN => return None,
                VK_ESCAPE => Some(Typing::Escape),
                VK_UP => Some(Typing::Up),
                VK_DOWN => Some(Typing::Down),
                _ => None,
            };
            if let Some(key) = key {
                OPENING_AT.store(now(), Ordering::Relaxed);
                return Some((window, key));
            }
        }
        let thread = GetWindowThreadProcessId(hwnd(window), None);
        let Some(text) = key_text(vk, scan, thread) else {
            skipped(Skip::NoText, foreground);
            return None;
        };
        if opening.is_some() {
            if !type_search::joins_search(&text) {
                return None;
            }
            OPENING_AT.store(now(), Ordering::Relaxed);
        } else {
            if !type_search::starts_search(&text) {
                skipped(Skip::NotSearch, foreground);
                return None;
            }
            take_typing_for(window);
        }
        Some((window, Typing::Text(text)))
    }
}

/// Where a File Explorer window's thread has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    /// Its file list, with no menu or move under way.
    FileList,
    /// Another of its controls, or a menu or move under way.
    Control,
    /// No window of it.
    Outside,
}

fn keyboard_in(window: HWND) -> Focus {
    unsafe {
        let thread = GetWindowThreadProcessId(window, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(thread, &mut info).is_err() {
            return Focus::Outside;
        }
        let busy = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE | GUI_INMOVESIZE;
        let focus = info.hwndFocus;
        if (info.flags & busy).0 != 0 {
            return Focus::Control;
        }
        if focus.is_invalid() || !IsChild(window, focus).as_bool() {
            return Focus::Outside;
        }
        let parent = GetAncestor(focus, GA_PARENT);
        if type_search::in_file_list("CabinetWClass", &class_name(focus), &class_name(parent)) {
            Focus::FileList
        } else {
            Focus::Control
        }
    }
}

/// The text this key types in this thread's keyboard layout, with Shift and Caps Lock as they
/// are now.
fn key_text(vk: u32, scan: u32, thread: u32) -> Option<String> {
    if vk == VK_PACKET.0 as u32 {
        // Input injected as Unicode carries its character in the scan code.
        return Some(String::from_utf16_lossy(&[scan as u16]));
    }
    unsafe {
        let mut keys = [0u8; 256];
        if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
            keys[VK_SHIFT.0 as usize] = 0x80;
        }
        if GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 {
            keys[VK_CAPITAL.0 as usize] = 1;
        }
        let mut buffer = [0u16; 8];
        // Flag 4 leaves the keyboard state alone, so a dead key still composes in Explorer.
        let len = ToUnicodeEx(vk, scan, &keys, &mut buffer, 4, Some(GetKeyboardLayout(thread)));
        (len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

pub fn on_events(events: impl Fn(BarEvent) + Send + Sync + 'static) {
    let _ = EVENTS.set(Box::new(events));
}

/// Out-of-context WinEvent hooks for foreground changes, and shows, moves and closes of the
/// watched window. Call on a thread that pumps messages: the callbacks arrive through its message loop.
pub fn install_hooks() {
    unsafe {
        for event in [
            EVENT_SYSTEM_FOREGROUND,
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_HIDE,
        ] {
            let hook = SetWinEventHook(event, event, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT);
            if hook.is_invalid() {
                kbach_search::debug::log(&format!("explorer bar: WinEvent hook {event} failed"));
            }
        }
    }
    kbach_search::debug::log("explorer bar: WinEvent hooks installed");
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
        EVENT_OBJECT_SHOW | EVENT_OBJECT_LOCATIONCHANGE => send(BarEvent::Moved),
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

/// The window still exists, shown or not. An Open dialog takes the foreground a few hundred
/// milliseconds before it is shown, and a hidden window may be shown again.
pub fn alive(window: isize) -> bool {
    unsafe { IsWindow(Some(hwnd(window))) }.as_bool()
}

/// The window exists, is shown and is not minimised: it can take the keyboard back.
pub fn restored(window: isize) -> bool {
    let window = hwnd(window);
    unsafe {
        IsWindow(Some(window)).as_bool()
            && IsWindowVisible(window).as_bool()
            && !IsIconic(window).as_bool()
    }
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

/// The dialog's file name box: the Edit with control ID 1148 (Open dialogs), 1001 (Save
/// dialogs) or 1152 (older dialogs). Save dialogs keep it several levels down, inside their
/// DirectUI host, so every descendant is searched. Other controls reuse 1001, such as the address
/// bar's toolbar, so only an Edit counts. ComboBoxes also create Edit 1001; Run hosts such a
/// ComboBox directly in its dialog.
fn file_name_box(dialog: HWND) -> Option<HWND> {
    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> windows::core::BOOL {
        let (dialog, found) = unsafe { &mut *(search.0 as *mut (HWND, Option<HWND>)) };
        let named = match unsafe { GetDlgCtrlID(window) } {
            1148 | 1152 => true,
            1001 => *dialog != unsafe { GetAncestor(GetAncestor(window, GA_PARENT), GA_PARENT) },
            _ => false,
        };
        if named && class_name(window) == "Edit" {
            *found = Some(window);
            return false.into();
        }
        true.into()
    }
    let mut search = (dialog, None);
    unsafe {
        let _ = EnumChildWindows(
            Some(dialog),
            Some(visit),
            LPARAM(&mut search as *mut (HWND, Option<HWND>) as isize),
        );
    }
    search.1
}

/// The folder an Open/Save dialog shows, read from its address breadcrumb (`Address: D:\Assets`,
/// the prefix localized). None when the text is not an absolute path to an existing folder.
pub fn dialog_folder(dialog: isize) -> Option<String> {
    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> windows::core::BOOL {
        let found = unsafe { &mut *(search.0 as *mut Option<HWND>) };
        if class_name(window) == "Breadcrumb Parent" {
            *found = Some(window);
            return false.into();
        }
        true.into()
    }
    let mut breadcrumb = None;
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd(dialog)),
            Some(visit),
            LPARAM(&mut breadcrumb as *mut Option<HWND> as isize),
        );
    }
    let toolbar =
        unsafe { FindWindowExW(Some(breadcrumb?), None, w!("ToolbarWindow32"), None) }.ok()?;
    let mut buffer = [0u16; 1024];
    let len = unsafe { GetWindowTextW(toolbar, &mut buffer) };
    let text = String::from_utf16_lossy(&buffer[..len.max(0) as usize]);
    let (_, path) = text.split_once(": ")?;
    let path = std::path::Path::new(path.trim());
    (path.is_absolute() && path.is_dir()).then(|| path.to_string_lossy().into_owned())
}

/// This process's bar window. Found once, then kept: Slint keeps the one window for the run.
pub fn bar_window() -> Option<isize> {
    let kept = BAR.load(Ordering::Relaxed);
    if kept != 0 && unsafe { IsWindow(Some(hwnd(kept))) }.as_bool() {
        return Some(kept);
    }
    let me = unsafe { GetCurrentProcessId() };
    let mut after = None;
    loop {
        let window = unsafe { FindWindowExW(None, after, None, w!("kbach-search bar")) }.ok()?;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == me {
            BAR.store(window.0 as isize, Ordering::Relaxed);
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

fn edges(rect: RECT) -> Edges {
    Edges {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// The window's visible frame (physical px).
pub fn frame_edges(window: isize) -> Edges {
    edges(frame(hwnd(window)))
}

/// The work area of the window's monitor, or `fallback` when Windows has none.
fn work_area(window: HWND, fallback: RECT) -> RECT {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        info.rcWork
    } else {
        fallback
    }
}

/// Keeps the bar a tool window with no taskbar button. winit rewrites the whole extended style
/// from its own flags whenever one of them changes, which puts `WS_EX_APPWINDOW` (a taskbar
/// button, even for an owned window) back and drops `WS_EX_TOOLWINDOW`, so every style change
/// is filtered on its way in. Call once, on the UI thread, before the bar is first docked.
pub fn keep_off_taskbar(bar: isize) {
    unsafe extern "system" fn filter(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if message == WM_STYLECHANGING && wparam.0 as i32 == GWL_EXSTYLE.0 {
            let change = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
            change.styleNew = (change.styleNew | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0;
        }
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }
    let bar = hwnd(bar);
    unsafe {
        if !SetWindowSubclass(bar, Some(filter), 1, 0).as_bool() {
            kbach_search::debug::log("bar: could not filter its window style");
        }
        let style = GetWindowLongPtrW(bar, GWL_EXSTYLE);
        SetWindowLongPtrW(bar, GWL_EXSTYLE, style);
    }
}

/// Makes the bar owned by the target, so it follows the target's z-order and hides when the
/// target minimises.
fn own_by(bar: HWND, target: HWND) {
    unsafe {
        SetWindowLongPtrW(bar, GWLP_HWNDPARENT, target.0 as isize);
    }
}

/// Shows the type-to-search panel, `width` by `height` physical px, inside the bottom-right
/// corner of the Explorer window's frame, `margin` px from its right and bottom edges. Returns
/// false, showing nothing, when that window is minimised or hidden.
pub fn place_panel(bar: isize, target: isize, width: i32, height: i32, margin: i32) -> bool {
    let (bar, target) = (hwnd(bar), hwnd(target));
    unsafe {
        if IsIconic(target).as_bool() || !IsWindowVisible(target).as_bool() {
            return false;
        }
        let frame = frame(target);
        let work = work_area(target, frame);
        let (x, y) = type_search::panel_origin(edges(frame), edges(work), width, height, margin);
        own_by(bar, target);
        let _ = SetWindowPos(
            bar,
            Some(HWND_TOP),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        true
    }
}

/// Brings this process's window to the front with the keyboard. It joins the foreground thread's
/// input for the call, as the launcher's summon does, since Windows refuses a plain
/// `SetForegroundWindow` from a process the user is not typing into.
pub fn activate(window: isize) -> bool {
    let window = hwnd(window);
    unsafe {
        let theirs = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let mine = GetCurrentThreadId();
        let attached = theirs != 0 && theirs != mine && AttachThreadInput(mine, theirs, true).as_bool();
        let _ = BringWindowToTop(window);
        let activated = SetForegroundWindow(window).as_bool();
        if attached {
            let _ = AttachThreadInput(mine, theirs, false);
        }
        activated
    }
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
        let work = work_area(target, frame);
        let x = (frame.left + (frame.right - frame.left - width) / 2)
            .clamp(work.left, (work.right - width).max(work.left));
        let row = kbach_search::bar::row_y(frame.bottom, row_height, work.top, work.bottom);
        let side =
            kbach_search::bar::list_side(row, row_height, list_height, work.top, work.bottom);
        own_by(bar, target);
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
            kbach_search::debug::log(&format!(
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
    drop_taskbar_button(bar);
}

/// Removes any taskbar button for the hidden bar. When the dialog that owns the bar closes, the
/// taskbar can add a button for the bar and keep it after the bar hides, showing the bar's last
/// frame until the app quits.
fn drop_taskbar_button(bar: HWND) {
    let dropped = unsafe { CoCreateInstance::<_, ITaskbarList>(&TaskbarList, None, CLSCTX_ALL) }
        .and_then(|taskbar| unsafe {
            taskbar.HrInit()?;
            taskbar.DeleteTab(bar)
        });
    if let Err(e) = dropped {
        kbach_search::debug::log(&format!(
            "bar: could not drop its taskbar button: {}",
            describe(&e)
        ));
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

/// The tab window behind an Explorer browser.
fn tab_window(browser: &IWebBrowser2) -> Option<HWND> {
    let provider: IServiceProvider = browser.cast().ok()?;
    let shell: IShellBrowser = unsafe { provider.QueryService(&SID_STopLevelBrowser) }.ok()?;
    unsafe { shell.GetWindow() }.ok()
}

/// The browser of this File Explorer window's active tab. Windows 11 tabs share one top-level
/// window, whose first `ShellTabWindowClass` child is the active tab. When no tab matches it,
/// the window's first tab, and the log says so.
fn browser(target: isize) -> Option<IWebBrowser2> {
    let active =
        unsafe { FindWindowExW(Some(hwnd(target)), None, w!("ShellTabWindowClass"), PCWSTR::null()) }
            .ok();
    let mut first = None;
    let mut tabs = 0;
    for browser in shell_windows() {
        if browser_window(&browser) != target {
            continue;
        }
        tabs += 1;
        if active.is_some() && tab_window(&browser) == active {
            return Some(browser);
        }
        first.get_or_insert(browser);
    }
    if first.is_some() && (active.is_some() || tabs > 1) {
        kbach_search::debug::log(&format!(
            "bar: no tab of window {target:#x} matched its active tab ({}), using the first of {tabs}",
            if active.is_some() { "found" } else { "no ShellTabWindowClass" }
        ));
    }
    first
}

/// The folder this File Explorer window shows, or None for a location with no file path, such
/// as This PC.
pub fn folder(target: isize) -> Option<String> {
    let url = unsafe { browser(target)?.LocationURL() }.ok()?.to_string();
    kbach_search::bar::file_url_to_path(&url)
}

fn same_folder(a: &str, b: &str) -> bool {
    let key = |p: &str| {
        kbach_search::display_path(p)
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    key(a) == key(b)
}

/// Selects this file in the Explorer window's active tab, through `IShellFolderViewDual`, when
/// the tab shows the file's folder. False while it shows another folder or is still loading.
pub fn select(target: isize, path: &str) -> bool {
    let file = std::path::Path::new(path);
    let (Some(parent), Some(name)) = (file.parent(), file.file_name()) else {
        return false;
    };
    let Some(browser) = browser(target) else {
        return false;
    };
    let select = || -> windows::core::Result<bool> {
        let view: IShellFolderViewDual = unsafe { browser.Document()? }.cast()?;
        let folder = unsafe { view.Folder()? };
        let shown = unsafe { folder.cast::<Folder2>()?.Self_()?.Path()? }.to_string();
        if !same_folder(&shown, &parent.to_string_lossy()) {
            return Ok(false);
        }
        let item = unsafe { folder.ParseName(&BSTR::from(name.to_string_lossy().as_ref()))? };
        let flags = SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0;
        unsafe { view.SelectItem(&VARIANT::from(item.cast::<IDispatch>()?), flags)? };
        Ok(true)
    };
    select().unwrap_or(false)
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

/// Navigates this File Explorer window's active tab to a folder: `IWebBrowser2::Navigate2`, or
/// `IShellBrowser::BrowseObject` on the same tab when that fails. Logs each step that fails, with
/// its HRESULT.
pub fn navigate(target: isize, path: &str) -> bool {
    let path = kbach_search::display_path(path);
    let Some(browser) = browser(target) else {
        kbach_search::debug::log(&format!(
            "bar: navigate: no File Explorer tab belongs to window {target:#x}"
        ));
        return false;
    };
    // The call crosses into Explorer's process, whose marshaler takes every optional argument as
    // a pointer it must read: a null one fails with RPC_X_NULL_REF_POINTER (0x800706F4) and the
    // window never moves. Each points at an empty VARIANT instead.
    let empty = VARIANT::default();
    let url = VARIANT::from(path.as_str());
    let navigated = unsafe {
        browser.Navigate2(&url, Some(&empty), Some(&empty), Some(&empty), Some(&empty))
    };
    let Err(error) = navigated else {
        return true;
    };
    kbach_search::debug::log(&format!("bar: navigate: Navigate2 failed: {}", describe(&error)));
    match browse_object(&browser, &path) {
        Ok(()) => {
            kbach_search::debug::log("bar: navigate: IShellBrowser::BrowseObject went through instead");
            true
        }
        Err(error) => {
            kbach_search::debug::log(&format!("bar: navigate: {error}"));
            false
        }
    }
}

/// `IShellBrowser::BrowseObject` on the tab behind this browser, with the folder's ID list from
/// `SHParseDisplayName`. The error names the step that failed.
fn browse_object(browser: &IWebBrowser2, path: &str) -> Result<(), String> {
    fn step(name: &'static str) -> impl Fn(windows::core::Error) -> String {
        move |error| format!("{name} failed: {}", describe(&error))
    }
    let provider: IServiceProvider = browser.cast().map_err(step("IServiceProvider"))?;
    let shell: IShellBrowser = unsafe { provider.QueryService(&SID_STopLevelBrowser) }
        .map_err(step("QueryService(SID_STopLevelBrowser)"))?;
    let mut pidl = std::ptr::null_mut();
    unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut pidl, 0, None) }
        .map_err(step("SHParseDisplayName"))?;
    let browsed = unsafe { shell.BrowseObject(pidl, SBSP_SAMEBROWSER | SBSP_ABSOLUTE) };
    unsafe { ILFree(Some(pidl)) };
    browsed.map_err(step("BrowseObject"))
}

/// An error for the log: its message and HRESULT.
fn describe(error: &windows::core::Error) -> String {
    format!("{} ({:#010x})", error.message(), error.code().0 as u32)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn window(class: PCWSTR, style: u32, parent: Option<HWND>, id: isize) -> HWND {
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                None,
                WINDOW_STYLE(style) | if parent.is_some() { WS_CHILD } else { WS_POPUP },
                0,
                0,
                300,
                200,
                parent,
                Some(HMENU(id as *mut _)),
                None,
                None,
            )
        }
        .unwrap()
    }

    fn dialog() -> HWND {
        window(w!("#32770"), 0, None, 0)
    }

    fn file_name_combo(parent: HWND, id: isize) -> HWND {
        window(w!("ComboBox"), CBS_DROPDOWN as u32, Some(parent), id)
    }

    fn classified(dialog: HWND) -> Option<Target> {
        let target = classify(dialog.0 as isize);
        unsafe { DestroyWindow(dialog) }.unwrap();
        target
    }

    #[test]
    fn run_dialog_is_not_a_file_dialog() {
        // Run: its command line is a dropdown ComboBox, ID 12298, right in the dialog.
        let run = dialog();
        file_name_combo(run, 12298);
        assert_eq!(classified(run), None);
    }

    #[test]
    fn save_dialog_is_a_file_dialog() {
        let save = dialog();
        let direct_ui_host = window(w!("Static"), 0, Some(save), 0);
        file_name_combo(direct_ui_host, 0);
        assert_eq!(classified(save), Some(Target::Dialog));
    }

    unsafe extern "system" fn plain(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(window, msg, w, l) }
    }

    fn folder_of(address: &str) -> Option<String> {
        for class in [w!("Breadcrumb Parent"), w!("ToolbarWindow32")] {
            let registered = WNDCLASSW {
                lpfnWndProc: Some(plain),
                lpszClassName: class,
                ..Default::default()
            };
            unsafe { RegisterClassW(&registered) };
        }
        let open = dialog();
        let parent = window(w!("Breadcrumb Parent"), 0, Some(open), 0);
        let toolbar = window(w!("ToolbarWindow32"), 0, Some(parent), 0);
        let text = HSTRING::from(address);
        unsafe { SetWindowTextW(toolbar, &text) }.unwrap();
        let folder = dialog_folder(open.0 as isize);
        unsafe { DestroyWindow(open) }.unwrap();
        folder
    }

    #[test]
    fn dialog_folder_reads_the_address_breadcrumb() {
        let temp = std::env::temp_dir();
        let shown = temp.to_string_lossy().into_owned();
        assert_eq!(folder_of(&format!("Address: {shown}")), Some(shown.clone()));
        assert_eq!(folder_of(&format!("Adresse: {shown}")), Some(shown));
    }

    #[test]
    fn dialog_folder_ignores_what_is_not_a_folder_path() {
        assert_eq!(folder_of("Address: Desktop"), None);
        assert_eq!(folder_of("Address: C:\\no\\such\\kbach\\folder"), None);
        assert_eq!(folder_of("Desktop"), None);
    }

    /// Run by hand while a real Open dialog is up: prints each dialog's folder.
    #[test]
    #[ignore]
    fn live_dialog_folder() {
        unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> windows::core::BOOL {
            let found = unsafe { &mut *(found.0 as *mut Vec<isize>) };
            if class_name(window) == "#32770" {
                found.push(window.0 as isize);
            }
            true.into()
        }
        let mut dialogs = vec![];
        unsafe { EnumWindows(Some(visit), LPARAM(&mut dialogs as *mut Vec<isize> as isize)) }
            .unwrap();
        for dialog in dialogs {
            println!("dialog {dialog:#x}: {:?}", dialog_folder(dialog));
        }
    }

    #[test]
    fn open_dialog_is_a_file_dialog() {
        let open = dialog();
        window(w!("Edit"), 0, Some(open), 1148);
        assert_eq!(classified(open), Some(Target::Dialog));
    }
}
