//! Native summon hook and single-instance lifetime.
use kbach_search::{KeyEvent, SummonDetector};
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
        let event = if !ctrl {
            KeyEvent::Other
        } else if wparam.0 == WM_KEYUP as usize || wparam.0 == WM_SYSKEYUP as usize {
            KeyEvent::CtrlUp
        } else {
            KeyEvent::CtrlDown
        };
        if let Some(d) = DETECTOR.get() {
            if let Ok(mut d) = d.lock() {
                if d.on_key(event, Instant::now()) {
                    if let Some(tx) = EVENTS.get() {
                        tx(Summon::Toggle);
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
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
    std::thread::spawn(move || loop {
        if unsafe { WaitForSingleObject(HANDLE(raw as *mut _), INFINITE) } != WAIT_OBJECT_0 {
            super::log("show event wait failed");
            break;
        }
        if let Some(tx) = EVENTS.get() {
            tx(Summon::Show);
        }
    });
    let _ = DETECTOR.set(Mutex::new(SummonDetector::default()));
    let (ready, installed) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || unsafe {
        let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None);
        let hook = module.and_then(|module| {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), Some(module.into()), 0)
        });
        match hook {
            Ok(hook) => {
                super::log("summon: keyboard hook installed");
                let _ = ready.send(Ok(()));
                let mut msg = MSG::default();
                loop {
                    let result = GetMessageW(&mut msg, None, 0, 0).0;
                    if result == -1 {
                        super::log(&format!(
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
                super::log(&format!("keyboard hook: {e}"));
                let _ = ready.send(Err(anyhow::anyhow!("keyboard hook: {e}")));
            }
        }
    });
    let hook_available = match installed.recv() {
        Ok(Ok(())) => true,
        result => {
            super::log(&format!("summon unavailable; use the tray: {result:?}"));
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
    let mut pixels = vec![0u8; 32 * 32 * 4];
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[35, 71, 197, 255]);
    }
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
                let foreground_thread = GetWindowThreadProcessId(foreground, None);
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
                super::log(&format!(
                    "summon: activation={activated}, foreground={}",
                    GetForegroundWindow() == window
                ));
            }
        } else {
            super::log("summon: native window not found");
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
/// This process's launcher window. Matching the title alone also finds an Explorer window open on
/// a folder named kbach-search.
fn launcher_window() -> Option<HWND> {
    let me = unsafe { GetCurrentProcessId() };
    let mut after = None;
    loop {
        let window = unsafe { FindWindowExW(None, after, None, w!("kbach-search")) }.ok()?;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid == me {
            return Some(window);
        }
        after = Some(window);
    }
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
    use windows::{
        core::PCWSTR,
        Win32::{Storage::FileSystem::FILE_ATTRIBUTE_NORMAL, UI::Shell::*},
    };
    let name: Vec<u16> = format!("file.{ext}").encode_utf16().chain([0]).collect();
    let mut info = SHFILEINFOW::default();
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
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
