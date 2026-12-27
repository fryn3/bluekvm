//! Windows console attachment, taskbar grouping, single instance handling and window events.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, GetClientRect, GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW,
    WM_SIZING, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WNDPROC,
};
use windows::core::w;

use crate::app::{Drag, keep_aspect};

/// Keep the AppUserModelID in sync with install.ps1.
const APP_ID: windows::core::PCWSTR = w!("bluekvm");

/// Attach to a parent console for terminal output while keeping shortcut launches console-free.
pub fn attach_console() {
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Set taskbar identity before creating the window.
pub fn prepare_process() {
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(APP_ID) };
}

/// Activate the existing viewer to avoid competing for the capture device.
pub fn show_running() -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::{
        CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };
    use windows::core::BOOL;
    // Use a per-session mutex so other Windows sessions remain independent.
    let Ok(mutex) = (unsafe { CreateMutexW(None, false, w!(r"Local\bluekvm-window")) }) else { return false };
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        // Keep the mutex handle until process exit.
        return false;
    }
    let _ = unsafe { CloseHandle(mutex) };
    let Ok(me) = std::env::current_exe() else { return true };
    // Find a window owned by the same executable path.
    struct Search {
        me: std::path::PathBuf,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, search: LPARAM) -> BOOL {
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == std::process::id() || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return true.into();
        }
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
            return true.into();
        };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let named = unsafe {
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut len)
        };
        let _ = unsafe { CloseHandle(process) };
        if named.is_ok() && search.me == std::path::Path::new(&String::from_utf16_lossy(&path[..len as usize])) {
            search.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut search = Search { me, found: None };
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize)) };
    match search.found {
        Some(hwnd) => unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        },
        // The other process may still be starting or already shutting down.
        None => log::info!("bluekvm window not available yet"),
    }
    true
}

/// Return the Windows computer name advertised to the Mac.
pub fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into())
}

/// Use the hexadecimal Windows error code when system text is unavailable.
pub fn error_text(e: &windows::core::Error) -> String {
    let message = e.message();
    let message = message.trim_end_matches(['\r', '\n', '.']);
    if message.is_empty() { format!("{:#010X}", e.code().0) } else { format!("{message} ({:#010X})", e.code().0) }
}

/// Maximum content dimensions and extra space outside the video aspect ratio.
#[derive(Clone, Copy)]
struct Sizing {
    content: (u32, u32),
    largest: (u32, u32),
    extra: (i32, i32),
}

/// Let SDL process messages after inspecting resizing and session changes.
static ORIGINAL: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    // The main thread owns the window and its messages.
    static SIZING: Cell<Option<Sizing>> = const { Cell::new(None) };
}

/// Constrain the proposed bounds as Windows sends WM_SIZING during a drag.
pub fn keep_aspect_while_sizing(hwnd: isize, content: (u32, u32), largest: (u32, u32), extra: (i32, i32)) {
    SIZING.with(|s| s.set(Some(Sizing { content, largest, extra })));
    subclass(hwnd);
}

/// Native handle for the SDL window.
pub fn hwnd(window: &sdl3::video::Window) -> Option<isize> {
    use wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Subclass the SDL window procedure once.
pub fn subclass(hwnd: isize) {
    if ORIGINAL.load(Ordering::Acquire) != 0 {
        return; // Prevent recursion if the procedure is already installed.
    }
    let hwnd = HWND(hwnd as _);
    unsafe {
        ORIGINAL.store(GetWindowLongPtrW(hwnd, GWLP_WNDPROC), Ordering::Release);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, window_proc as *const () as isize);
    }
}

/// Update bounds when source or header dimensions change.
pub fn set_aspect(content: (u32, u32), extra: (i32, i32)) {
    SIZING.with(|s| {
        if let Some(sizing) = s.get() {
            s.set(Some(Sizing { content, extra, ..sizing }));
        }
    });
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // WNDPROC is a nullable function pointer the size of isize.
    let original = unsafe { std::mem::transmute::<isize, WNDPROC>(ORIGINAL.load(Ordering::Acquire)) };
    let result = unsafe {
        match original {
            Some(_) => CallWindowProcW(original, hwnd, msg, wparam, lparam),
            None => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    };
    crate::lock::message(msg, wparam.0);
    if msg == WM_SIZING
        && lparam.0 != 0
        && let Some(sizing) = SIZING.with(Cell::get)
    {
        resize(hwnd, wparam.0 as u32, unsafe { &mut *(lparam.0 as *mut RECT) }, &sizing);
        return LRESULT(1);
    }
    result
}

fn resize(hwnd: HWND, edge: u32, r: &mut RECT, s: &Sizing) {
    // Account for any non-client frame before applying the video aspect ratio.
    let (mut window, mut client) = (RECT::default(), RECT::default());
    unsafe {
        if GetWindowRect(hwnd, &mut window).is_err() || GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
    }
    let fw = window.right - window.left - client.right;
    let fh = window.bottom - window.top - client.bottom;
    let mode = match edge {
        WMSZ_LEFT | WMSZ_RIGHT => Drag::Width,
        WMSZ_TOP | WMSZ_BOTTOM => Drag::Height,
        _ => Drag::Corner,
    };
    let size = (r.right - r.left - fw, r.bottom - r.top - fh);
    let (w, h) = keep_aspect(mode, size, s.content, s.largest, s.extra);
    let (w, h) = (w + fw, h + fh);
    // Keep the opposite edge fixed while dragging.
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        r.left = r.right - w;
    } else {
        r.right = r.left + w;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        r.top = r.bottom - h;
    } else {
        r.bottom = r.top + h;
    }
}
