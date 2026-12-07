//! Native summon hook and single-instance lifetime.
use kbach_search::{Gesture, KeyEvent, SummonDetector};
use std::{
    sync::{Mutex, OnceLock},
    time::Instant,
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
static DETECTOR: OnceLock<Mutex<SummonDetector>> = OnceLock::new();
static EVENTS: OnceLock<Box<dyn Fn(Summon) + Send + Sync>> = OnceLock::new();
/// Double Ctrl toggles the launcher; starting the executable again only shows it.
#[derive(Clone, Copy)]
pub enum Summon {
    Toggle,
    Show,
}
unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let key = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let ctrl = [
            VK_CONTROL.0 as u32,
            VK_LCONTROL.0 as u32,
            VK_RCONTROL.0 as u32,
        ]
        .contains(&key.vkCode);
        let up = wparam.0 == WM_KEYUP as usize || wparam.0 == WM_SYSKEYUP as usize;
        let event = if !ctrl {
            KeyEvent::Other
        } else if up {
            KeyEvent::CtrlUp
        // The hook runs before the key state updates: this is Ctrl's state before this press.
        } else if GetAsyncKeyState(VK_CONTROL.0 as i32) < 0 {
            KeyEvent::CtrlRepeat
        } else {
            KeyEvent::CtrlDown
        };
        let gesture = DETECTOR
            .get()
            .and_then(|d| d.lock().ok())
            .map(|mut d| d.on_key(event, Instant::now()));
        let injected = key.flags.contains(LLKHF_INJECTED);
        // Whether the hook sees keys typed into this process's own windows (the panel, the
        // launcher) is still open; these lines answer it without recording any key.
        let mine = own_foreground();
        if mine && !SAW_OWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log_soon("keyboard hook: saw a key while a kbach-search window was in front".into());
        }
        match gesture {
            Some(Gesture::Summon) => {
                if let Some(tx) = EVENTS.get() {
                    tx(Summon::Toggle);
                }
            }
            Some(Gesture::Tap) => log_soon(format!(
                "summon: Ctrl tap{}{}",
                if injected { " (injected)" } else { "" },
                if mine {
                    " while kbach-search is in front"
                } else {
                    ""
                }
            )),
            // Says when another key ate a double Ctrl: between the two presses, or a synthetic
            // one during the first press (typed Ctrl shortcuts are not logged). Never which key.
            Some(Gesture::Cancelled { between }) if between || injected => log_soon(format!(
                "summon: double Ctrl cut short by another key's {}{} {}",
                if up { "release" } else { "press" },
                if injected { " (injected)" } else { "" },
                if between {
                    "between the presses"
                } else {
                    "during the first press"
                },
            )),
            _ => {}
        }
        // A key typed into a File Explorer folder opens the type-to-search panel instead.
        if wparam.0 == WM_KEYDOWN as usize && super::explorer::take_key(key.vkCode, key.scanCode) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}
/// Set once the hook has seen a key while one of this process's windows was in front.
static SAW_OWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The foreground window belongs to this process.
fn own_foreground() -> bool {
    own(unsafe { GetForegroundWindow() })
}
/// Logs from another thread: the keyboard hook must return quickly.
fn log_soon(message: String) {
    kbach_search::debug::spawn("hook-log", move || kbach_search::debug::log(&message));
}
/// Whether this process runs as administrator. Input a non-elevated process injects is dropped
/// while an elevated window is in front, so it never reaches the keyboard hook then.
fn elevated() -> bool {
    use windows::Win32::Security::*;
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.is_ok() && elevation.TokenIsElevated != 0
    }
}
pub fn start(tx: impl Fn(Summon) + Send + Sync + 'static) -> anyhow::Result<Instance> {
    // The running instance shows itself through Slint. Showing its window from here with
    // ShowWindow left Slint believing it hidden: never painted, and close could not hide it.
    let show = unsafe { CreateEventW(None, false, false, w!("Local\\kbach-search-show"))? };
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\kbach-search-instance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetEvent(show);
        }
        std::process::exit(0);
    }
    let _ = EVENTS.set(Box::new(tx));
    let raw = show.0 as isize;
    kbach_search::debug::spawn("show-event", move || loop {
        if unsafe { WaitForSingleObject(HANDLE(raw as *mut _), INFINITE) } != WAIT_OBJECT_0 {
            kbach_search::debug::log("show event wait failed");
            break;
        }
        if let Some(tx) = EVENTS.get() {
            tx(Summon::Show);
        }
    });
    let _ = DETECTOR.set(Mutex::new(SummonDetector::default()));
    let (ready, installed) = std::sync::mpsc::sync_channel(1);
    kbach_search::debug::spawn("keyboard-hook", move || unsafe {
        let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None);
        let hook = module.and_then(|module| {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)
        });
        match hook {
            Ok(hook) => {
                kbach_search::debug::log(&format!(
                    "summon: keyboard hook installed, elevated={}",
                    elevated()
                ));
                // The Explorer bar's WinEvent hooks share this thread's message loop.
                super::explorer::install_hooks();
                let _ = ready.send(Ok(()));
                let mut msg = MSG::default();
                loop {
                    let result = GetMessageW(&mut msg, None, 0, 0).0;
                    if result == -1 {
                        kbach_search::debug::log(&format!(
                            "summon message loop: {}",
                            windows::core::Error::from_win32()
                        ));
                        break;
                    }
                    if result == 0 {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = UnhookWindowsHookEx(hook);
            }
            Err(e) => {
                kbach_search::debug::log(&format!("keyboard hook: {e}"));
                let _ = ready.send(Err(anyhow::anyhow!("keyboard hook: {e}")));
            }
        }
    });
    let hook_available = match installed.recv() {
        Ok(Ok(())) => true,
        result => {
            kbach_search::debug::log(&format!("summon unavailable; use the tray: {result:?}"));
            false
        }
    };
    Ok(Instance {
        mutex,
        show,
        summon_available: hook_available,
    })
}
pub fn dark() -> bool {
    use windows::Win32::System::Registry::*;
    let mut value = 1u32;
    let mut size = 4;
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        );
    }
    value == 0
}

pub fn registered_install_dir() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Registry::*;
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\KbachSearch");
    let value = w!("InstallLocation");
    let mut size = 0u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let mut text = vec![0u16; (size as usize).div_ceil(2)];
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        (len > 0).then(|| std::ffi::OsString::from_wide(&text[..len]).into())
    }
}

pub fn tray() -> anyhow::Result<(tray_icon::TrayIcon, Vec<tray_icon::menu::MenuId>)> {
    use tray_icon::{
        menu::{Menu, MenuItem},
        Icon, TrayIconBuilder,
    };
    let menu = Menu::new();
    let mut ids = Vec::new();
    for label in ["Open", "Settings", "Reindex", "Quit"] {
        let item = MenuItem::new(label, true, None);
        ids.push(item.id().clone());
        menu.append(&item)?;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(include_bytes!("../../assets/icon-32.png")));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0u8; 32 * 32 * 4];
    let frame = reader.next_frame(&mut pixels)?;
    anyhow::ensure!(
        (frame.width, frame.height, frame.color_type) == (32, 32, png::ColorType::Rgba),
        "tray icon must be a 32x32 RGBA png"
    );
    let icon = Icon::from_rgba(pixels, 32, 32)?;
    Ok((
        TrayIconBuilder::new()
            .with_tooltip("kbach-search")
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()?,
        ids,
    ))
}
pub fn autostart(enabled: bool) -> anyhow::Result<()> {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .ok()?;
        let result = if enabled {
            let value: Vec<u16> =
                format!("\"{}\" --background", std::env::current_exe()?.display())
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
            let bytes = std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len() * 2);
            RegSetValueExW(key, w!("kbach-search"), Some(0), REG_SZ, Some(bytes)).ok()
        } else {
            let result = RegDeleteValueW(key, w!("kbach-search"));
            if result == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                result.ok()
            }
        };
        let _ = RegCloseKey(key);
        result?;
    }
    Ok(())
}

pub fn position() {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        if let Some(window) = launcher_window() {
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let mut rect = RECT::default();
                let _ = GetWindowRect(window, &mut rect);
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                let area = info.rcWork;
                let _ = SetWindowPos(
                    window,
                    Some(HWND_TOPMOST),
                    area.left + (area.right - area.left - width) / 2,
                    area.top + (area.bottom - area.top - height) / 2,
                    width,
                    height,
                    SWP_SHOWWINDOW,
                );
                let foreground = GetForegroundWindow();
                if !own(foreground) {
                    PREVIOUS.store(foreground.0 as isize, std::sync::atomic::Ordering::Relaxed);
                }
                let activated = activate(window);
                kbach_search::debug::log(&format!(
                    "summon: activation={activated}, foreground={}",
                    GetForegroundWindow() == window
                ));
            }
        } else {
            kbach_search::debug::log("summon: native window not found");
        }
    }
}
/// The window that was in front when the launcher last came up, unless it was one of ours.
static PREVIOUS: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn own(window: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid != 0 && pid == unsafe { GetCurrentProcessId() }
}
/// Gives the keyboard back to the window that was in front when the launcher came up, such as
/// the File Explorer window the user was in, while it is still there and not minimised. Call it
/// before hiding the launcher: while the launcher is in front, Windows lets it hand the keyboard
/// on, and once hidden, Windows would pick a window itself.
pub fn return_to_previous() {
    let previous = HWND(PREVIOUS.swap(0, std::sync::atomic::Ordering::Relaxed) as *mut _);
    unsafe {
        if previous.is_invalid()
            || !IsWindow(Some(previous)).as_bool()
            || !IsWindowVisible(previous).as_bool()
            || IsIconic(previous).as_bool()
            || own(previous)
        {
            return;
        }
        if !SetForegroundWindow(previous).as_bool() {
            kbach_search::debug::log("launcher: could not give the keyboard back to the window it came up over");
        }
    }
}
/// Moves the launcher so a window `width` physical pixels wide is centred on its monitor, keeping
/// its top edge. Slint applies the new width itself; the position is right before or after it.
pub fn recentre(width: i32) {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let Some(window) = launcher_window() else {
            return;
        };
        let mut rect = RECT::default();
        if GetWindowRect(window, &mut rect).is_err() {
            return;
        }
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            let area = info.rcWork;
            let _ = SetWindowPos(
                window,
                None,
                area.left + (area.right - area.left - width) / 2,
                rect.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
pub fn focused() -> bool {
    launcher_window().is_some_and(|w| w == unsafe { GetForegroundWindow() })
}
/// This process's launcher window.
fn launcher_window() -> Option<HWND> {
    own_window(w!("kbach-search"))
}
/// This process's window with this title. Matching the title alone also finds, say, an Explorer
/// window open on a folder named kbach-search.
fn own_window(title: windows::core::PCWSTR) -> Option<HWND> {
    let me = unsafe { GetCurrentProcessId() };
    let mut after = None;
    loop {
        let window = unsafe { FindWindowExW(None, after, None, title) }.ok()?;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == me {
            return Some(window);
        }
        after = Some(window);
    }
}

/// Centres this process's window `title` on the monitor under the pointer and brings it to the
/// front. Returns false when that window does not exist (yet).
pub fn centre(title: &str) -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let Some(window) = own_window(windows::core::PCWSTR(title.as_ptr())) else {
        return false;
    };
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut rect = RECT::default();
        if GetMonitorInfoW(monitor, &mut info).as_bool() && GetWindowRect(window, &mut rect).is_ok() {
            let area = info.rcWork;
            let _ = SetWindowPos(
                window,
                None,
                area.left + (area.right - area.left - (rect.right - rect.left)) / 2,
                area.top + (area.bottom - area.top - (rect.bottom - rect.top)) / 2,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER,
            );
        }
        activate(window);
    }
    true
}

/// Shows `window` and makes it the foreground window. Windows refuses a plain SetForegroundWindow
/// from a background process, so this borrows the foreground thread's input state for the call.
fn activate(window: HWND) -> bool {
    unsafe {
        let foreground_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let current_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0
            && foreground_thread != current_thread
            && AttachThreadInput(current_thread, foreground_thread, true).as_bool();
        let _ = ShowWindow(window, SW_SHOW);
        let _ = BringWindowToTop(window);
        let activated = SetForegroundWindow(window).as_bool();
        if attached {
            let _ = AttachThreadInput(current_thread, foreground_thread, false);
        }
        activated
    }
}

/// Draws the title bar of this process's window `title` light or dark to match the app's theme
/// instead of Windows' own. Returns false when that window does not exist (yet).
pub fn frame_theme(title: &str, dark: bool) -> bool {
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let Some(window) = own_window(windows::core::PCWSTR(title.as_ptr())) else {
        return false;
    };
    let value = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&value as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
    true
}

pub fn volume_size(path: &std::path::Path) -> u64 {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut total = 0;
    unsafe {
        let _ = windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            windows::core::PCWSTR(wide.as_ptr()),
            None,
            Some(&mut total),
            None,
        );
    }
    total
}

pub struct Instance {
    mutex: HANDLE,
    show: HANDLE,
    pub summon_available: bool,
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.mutex);
            let _ = CloseHandle(self.show);
        }
    }
}

/// The icon Explorer shows for files with this extension: the registered app's, such as Excel's for
/// `.xlsx`. Asked by extension only, so no file is opened. 32×32 straight-alpha RGBA.
pub fn extension_icon(ext: &str) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    shell_icon(&format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL)
}

/// Explorer's folder icon, asked without touching any folder.
pub fn folder_icon() -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
    shell_icon("folder", FILE_ATTRIBUTE_DIRECTORY)
}

fn shell_icon(
    name: &str,
    attributes: windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    use windows::{core::PCWSTR, Win32::UI::Shell::*};
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            attributes,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if found == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let pixels = icon_pixels(info.hIcon);
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    pixels
}

/// COM for this worker thread (shell links, Explorer windows).
pub fn com_init() {
    use windows::Win32::System::Com::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

/// Files and folders Windows lists under Recent whose shortcut changed after `since` (Unix
/// seconds), the newest 200, resolved with `IShellLinkW` without opening the target. Needs
/// `com_init` on this thread.
pub fn windows_recent(since: i64) -> Vec<kbach_search::history::Visit> {
    use kbach_search::history::{unix, Kind, Origin, Visit};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{System::Com::*, UI::Shell::*},
    };
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return vec![];
    };
    let dir = std::path::PathBuf::from(appdata).join("Microsoft\\Windows\\Recent");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut links: Vec<(std::path::PathBuf, i64)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            {
                return None;
            }
            let when = unix(entry.metadata().ok()?.modified().ok()?);
            (when > since).then_some((path, when))
        })
        .collect();
    links.sort_by(|a, b| b.1.cmp(&a.1));
    links.truncate(200);
    let Ok(link) =
        (unsafe { CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) })
    else {
        return vec![];
    };
    let Ok(file) = link.cast::<IPersistFile>() else {
        return vec![];
    };
    links
        .into_iter()
        .filter_map(|(shortcut, when)| {
            let wide: Vec<u16> = shortcut
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect();
            let mut target = [0u16; 1024];
            unsafe {
                file.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
                link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
            }
            let len = target.iter().position(|&c| c == 0).unwrap_or(0);
            if len == 0 {
                return None;
            }
            let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&target[..len]));
            let meta = std::fs::metadata(&path).ok()?;
            Some(Visit {
                path,
                kind: if meta.is_dir() {
                    Kind::Folder
                } else {
                    Kind::File
                },
                origin: Origin::WindowsRecent,
                last: when,
                count: 1,
            })
        })
        .collect()
}

/// The Downloads and Desktop folders, wherever the person moved them.
pub fn downloads_and_desktop() -> [Option<std::path::PathBuf>; 2] {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads};
    [known_folder(&FOLDERID_Downloads), known_folder(&FOLDERID_Desktop)]
}

/// The user's Documents, Desktop and Downloads folders, as the first-run window offers them.
pub fn document_folders() -> Vec<(&'static str, std::path::PathBuf)> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
    [
        ("Documents", &FOLDERID_Documents),
        ("Desktop", &FOLDERID_Desktop),
        ("Downloads", &FOLDERID_Downloads),
    ]
    .into_iter()
    .filter_map(|(name, id)| Some((name, known_folder(id)?)))
    .collect()
}

fn known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let out = path.to_string().ok().map(std::path::PathBuf::from);
        CoTaskMemFree(Some(path.0 as *const _));
        out
    }
}

fn icon_pixels(icon: HICON) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    use windows::Win32::Graphics::Gdi::*;
    let mut parts = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut parts) }.ok()?;
    let mut bitmap = BITMAP::default();
    let read = unsafe {
        GetObjectW(
            parts.hbmColor.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bitmap as *mut BITMAP as *mut _),
        )
    };
    let (w, h) = (bitmap.bmWidth, bitmap.bmHeight);
    let mut bgra = vec![0u8; (w.max(0) * h.max(0) * 4) as usize];
    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = unsafe { CreateCompatibleDC(None) };
    let lines = if read == 0 || w <= 0 || h <= 0 {
        0
    } else {
        unsafe {
            GetDIBits(
                dc,
                parts.hbmColor,
                0,
                h as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut format,
                DIB_RGB_COLORS,
            )
        }
    };
    unsafe {
        let _ = DeleteDC(dc);
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
    }
    if lines == 0 {
        return None;
    }
    // Old 24-bit icons carry no alpha at all; show them opaque rather than invisible.
    let (pixels, _) = bgra.as_chunks::<4>();
    let has_alpha = pixels.iter().any(|p| p[3] != 0);
    let mut out = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w as u32, h as u32);
    for (dst, src) in out.make_mut_slice().iter_mut().zip(pixels) {
        *dst = slint::Rgba8Pixel {
            r: src[2],
            g: src[1],
            b: src[0],
            a: if has_alpha { src[3] } else { 255 },
        };
    }
    Some(out)
}
