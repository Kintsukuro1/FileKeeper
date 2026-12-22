//! Icono de bandeja Windows. La API y el watcher siguen en el proceso principal;
//! este hilo solo abre la UI, pausa/reanuda y permite salir.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[cfg(windows)]
mod windows_tray {
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
        ShellExecuteW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetMessageW, IDI_APPLICATION, LoadIconW, MF_SEPARATOR,
        MF_STRING, MSG, PostQuitMessage, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_DESTROY,
        WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
    };

    const TRAY_ID: u32 = 1;
    const TRAY_MESSAGE: u32 = WM_APP + 1;
    const MENU_OPEN: usize = 1;
    const MENU_PAUSE: usize = 2;
    const MENU_QUIT: usize = 3;

    struct TrayState {
        port: u16,
        data_dir: PathBuf,
        shutdown: Arc<AtomicBool>,
    }

    static STATE: OnceLock<Mutex<TrayState>> = OnceLock::new();

    pub fn spawn(port: u16, data_dir: PathBuf, shutdown: Arc<AtomicBool>) -> Result<(), String> {
        let state = TrayState {
            port,
            data_dir,
            shutdown,
        };
        STATE
            .set(Mutex::new(state))
            .map_err(|_| "el tray ya está inicializado".to_string())?;
        std::thread::spawn(move || {
            if let Err(error) = run()
                && let Some(state) = STATE.get()
            {
                let state = state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                crate::core::logging::append(&state.data_dir, "error", &format!("tray: {error}"));
            }
        });
        Ok(())
    }

    fn run() -> Result<(), String> {
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class_name = wide("FileKeeperTrayWindow");
        let title = wide("FileKeeper");
        let mut class: WNDCLASSW = unsafe { std::mem::zeroed() };
        class.lpfnWndProc = Some(wndproc);
        class.hInstance = instance;
        class.lpszClassName = class_name.as_ptr();
        unsafe {
            RegisterClassW(&class);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err("no se pudo crear la ventana del tray".into());
        }

        let mut icon: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        icon.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        icon.hWnd = hwnd;
        icon.uID = TRAY_ID;
        icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        icon.uCallbackMessage = TRAY_MESSAGE;
        icon.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
        copy_wide(&mut icon.szTip, "FileKeeper — Descargas");
        if unsafe { Shell_NotifyIconW(NIM_ADD, &icon) } == 0 {
            return Err("Shell_NotifyIconW no agregó el icono".into());
        }

        let mut message: MSG = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
            if result <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &icon);
            DestroyWindow(hwnd);
        }
        Ok(())
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == TRAY_MESSAGE {
            let event = (lparam as u32) & 0xffff;
            match event {
                WM_LBUTTONUP => open_ui_from_state(),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            return 0;
        }
        if message == WM_DESTROY {
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn show_menu(hwnd: HWND) {
        let Some(state) = STATE.get() else {
            return;
        };
        let state = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let paused = crate::modules::downloads::watcher::paused_path(&state.data_dir).exists();
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return;
        }
        let open = wide("Abrir FileKeeper");
        let pause = wide(if paused {
            "Reanudar watcher"
        } else {
            "Pausar watcher"
        });
        let quit = wide("Salir");
        unsafe {
            AppendMenuW(menu, MF_STRING, MENU_OPEN, open.as_ptr());
            AppendMenuW(menu, MF_STRING, MENU_PAUSE, pause.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());
        }
        let mut point = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut point);
            SetForegroundWindow(hwnd);
        }
        let command = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                std::ptr::null(),
            )
        };
        unsafe { DestroyMenu(menu) };
        match command as usize {
            MENU_OPEN => open_ui(state.port),
            MENU_PAUSE => {
                let _ = crate::modules::downloads::watcher::set_paused(&state.data_dir, !paused);
            }
            MENU_QUIT => {
                state.shutdown.store(true, Ordering::Relaxed);
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
    }

    fn open_ui_from_state() {
        let Some(state) = STATE.get() else {
            return;
        };
        let port = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .port;
        open_ui(port);
    }

    pub fn open_ui(port: u16) {
        let url = format!("http://127.0.0.1:{port}/");
        if let Some(browser) = app_browser()
            && std::process::Command::new(&browser)
                .arg(format!("--app={url}"))
                .arg("--window-size=1280,900")
                .spawn()
                .is_ok()
        {
            return;
        }
        let url = wide(&url);
        let operation = wide("open");
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    fn app_browser() -> Option<PathBuf> {
        let mut roots = Vec::new();
        for key in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Ok(value) = std::env::var(key) {
                roots.push(PathBuf::from(value));
            }
        }
        for root in roots {
            for relative in [
                r"Microsoft\Edge\Application\msedge.exe",
                r"Google\Chrome\Application\chrome.exe",
            ] {
                let candidate = root.join(relative);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn copy_wide(target: &mut [u16], value: &str) {
        let encoded = wide(value);
        let length = encoded.len().min(target.len());
        target[..length].copy_from_slice(&encoded[..length]);
        if length == target.len() {
            target[length - 1] = 0;
        }
    }
}

#[cfg(windows)]
pub fn spawn(port: u16, data_dir: PathBuf, shutdown: Arc<AtomicBool>) -> Result<(), String> {
    windows_tray::spawn(port, data_dir, shutdown)
}

#[cfg(windows)]
pub fn open_ui(port: u16) {
    windows_tray::open_ui(port);
}

#[cfg(not(windows))]
pub fn open_ui(_port: u16) {}

#[cfg(not(windows))]
pub fn spawn(_port: u16, _data_dir: PathBuf, _shutdown: Arc<AtomicBool>) -> Result<(), String> {
    Err("el tray solo está implementado en Windows".into())
}
