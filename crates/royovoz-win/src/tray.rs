use crate::window_info::wide;
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HICON, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TrackPopupMenu, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_ENDSESSION,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSW,
};

const WM_TRAY_CALLBACK: u32 = WM_APP + 42;
const WM_TRAY_UPDATE: u32 = WM_APP + 43;
const WM_TRAY_BALLOON: u32 = WM_APP + 44;

const IDM_TOGGLE_DICTATION: usize = 1001;
const IDM_OPEN_HISTORY: usize = 1002;
const IDM_OPEN_DICTIONARY: usize = 1003;
const IDM_OPEN_SETTINGS: usize = 1004;
const IDM_TOGGLE_PRIVATE: usize = 1005;
const IDM_TOGGLE_AUTOSTART: usize = 1006;
const IDM_EXIT: usize = 1007;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleDictation,
    OpenHistory,
    OpenDictionary,
    OpenSettings,
    TogglePrivateMode,
    ToggleAutostart,
    Exit,
}

#[derive(Debug, Clone)]
pub struct TrayState {
    pub listening: bool,
    pub private_mode: bool,
    pub autostart: bool,
    pub hotkey_label: String,
    pub status_hint: String,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            listening: false,
            private_mode: false,
            autostart: false,
            hotkey_label: "Ctrl + Espacio".to_string(),
            status_hint: "Listo".to_string(),
        }
    }
}

struct TrayShared {
    tx: Mutex<mpsc::Sender<TrayAction>>,
    state: Mutex<TrayState>,
    balloon: Mutex<Option<(String, String, bool)>>,
    hwnd: Mutex<isize>,
    icon_rgba: Vec<u8>,
    icon_size: usize,
}

static TRAY_SHARED: OnceLock<TrayShared> = OnceLock::new();

pub struct TrayController {
    join: Option<thread::JoinHandle<()>>,
}

impl TrayController {
    pub fn start(
        initial_state: TrayState,
        icon_rgba: Vec<u8>,
        icon_size: usize,
        tx: mpsc::Sender<TrayAction>,
    ) -> anyhow::Result<Self> {
        let _ = TRAY_SHARED.set(TrayShared {
            tx: Mutex::new(tx),
            state: Mutex::new(initial_state),
            balloon: Mutex::new(None),
            hwnd: Mutex::new(0),
            icon_rgba,
            icon_size,
        });

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let join = thread::Builder::new()
            .name("royovoz-tray".to_string())
            .spawn(move || unsafe {
                let hinst = GetModuleHandleW(core::ptr::null());
                let class_name = wide("RoyoVozTrayWindow");
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(tray_wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinst,
                    hIcon: core::ptr::null_mut(),
                    hCursor: core::ptr::null_mut(),
                    hbrBackground: core::ptr::null_mut(),
                    lpszMenuName: core::ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                };
                RegisterClassW(&wc);

                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    wide("RoyoVoz").as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                    hinst,
                    core::ptr::null(),
                );
                if hwnd.is_null() {
                    let _ = ready_tx.send(Err("Failed to create tray message window".into()));
                    return;
                }

                let hicon = if let Some(s) = TRAY_SHARED.get() {
                    if let Ok(mut h) = s.hwnd.lock() {
                        *h = hwnd as isize;
                    }
                    create_icon_from_rgba(&s.icon_rgba, s.icon_size)
                } else {
                    core::ptr::null_mut()
                };

                let mut nid: NOTIFYICONDATAW = core::mem::zeroed();
                nid.cbSize = core::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                nid.uCallbackMessage = WM_TRAY_CALLBACK;
                nid.hIcon = hicon;
                write_tooltip(&mut nid, &tooltip_text());
                Shell_NotifyIconW(NIM_ADD, &nid);

                let _ = ready_tx.send(Ok(()));

                let mut msg: MSG = core::mem::zeroed();
                while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_TRAY_UPDATE {
                        write_tooltip(&mut nid, &tooltip_text());
                        nid.uFlags = NIF_TIP;
                        Shell_NotifyIconW(NIM_MODIFY, &nid);
                        continue;
                    }
                    if msg.message == WM_TRAY_BALLOON {
                        if let Some((title, body, is_warn)) = TRAY_SHARED
                            .get()
                            .and_then(|s| s.balloon.lock().ok().and_then(|mut g| g.take()))
                        {
                            write_balloon(&mut nid, &title, &body, is_warn);
                            Shell_NotifyIconW(NIM_MODIFY, &nid);
                        }
                        continue;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                Shell_NotifyIconW(NIM_DELETE, &nid);
                if !hicon.is_null() {
                    DestroyIcon(hicon);
                }
                DestroyWindow(hwnd);
            })?;

        ready_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("tray thread died"))?
            .map_err(|e| anyhow::anyhow!(e))?;

        Ok(Self { join: Some(join) })
    }

    pub fn update_state(&self, state: TrayState) {
        if let Some(shared) = TRAY_SHARED.get() {
            if let Ok(mut g) = shared.state.lock() {
                *g = state;
            }
            if let Ok(h) = shared.hwnd.lock()
                && *h != 0
            {
                unsafe {
                    PostMessageW(*h as HWND, WM_TRAY_UPDATE, 0, 0);
                }
            }
        }
    }

    pub fn notify(&self, title: &str, message: &str, is_warning: bool) {
        if let Some(shared) = TRAY_SHARED.get() {
            if let Ok(mut b) = shared.balloon.lock() {
                *b = Some((title.to_string(), message.to_string(), is_warning));
            }
            if let Ok(h) = shared.hwnd.lock()
                && *h != 0
            {
                unsafe {
                    PostMessageW(*h as HWND, WM_TRAY_BALLOON, 0, 0);
                }
            }
        }
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        if let Some(shared) = TRAY_SHARED.get()
            && let Ok(h) = shared.hwnd.lock()
            && *h != 0
        {
            unsafe {
                PostMessageW(*h as HWND, WM_CLOSE, 0, 0);
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn tooltip_text() -> String {
    let Some(shared) = TRAY_SHARED.get() else {
        return "RoyoVoz".to_string();
    };
    let Ok(s) = shared.state.lock() else {
        return "RoyoVoz".to_string();
    };
    if s.listening {
        format!("RoyoVoz — Escuchando ({})", s.hotkey_label)
    } else if s.private_mode {
        "RoyoVoz — Modo privado".to_string()
    } else {
        format!("RoyoVoz — {} ({})", s.status_hint, s.hotkey_label)
    }
}

fn write_tooltip(nid: &mut NOTIFYICONDATAW, text: &str) {
    nid.szTip.fill(0);
    for (dst, ch) in nid.szTip.iter_mut().take(127).zip(text.encode_utf16()) {
        *dst = ch;
    }
}

fn write_balloon(nid: &mut NOTIFYICONDATAW, title: &str, body: &str, is_warning: bool) {
    nid.uFlags = NIF_INFO;
    nid.szInfoTitle.fill(0);
    for (dst, ch) in nid.szInfoTitle.iter_mut().take(63).zip(title.encode_utf16()) {
        *dst = ch;
    }
    nid.szInfo.fill(0);
    for (dst, ch) in nid.szInfo.iter_mut().take(255).zip(body.encode_utf16()) {
        *dst = ch;
    }
    nid.dwInfoFlags = if is_warning { NIIF_WARNING } else { NIIF_INFO };
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY_CALLBACK => {
                let ev = lparam as u32;
                if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                    show_context_menu(hwnd);
                } else if ev == WM_LBUTTONDBLCLK {
                    emit(TrayAction::OpenHistory);
                }
                0
            }
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if wparam != 0 {
                    emit(TrayAction::Exit);
                    PostQuitMessage(0);
                }
                0
            }
            WM_CLOSE => {
                // If closed externally (e.g., Windows Restart Manager during installer upgrade), exit the daemon cleanly.
                emit(TrayAction::Exit);
                PostQuitMessage(0);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let state = TRAY_SHARED
            .get()
            .and_then(|s| s.state.lock().ok().map(|g| g.clone()))
            .unwrap_or_default();

        let toggle_label = if state.listening {
            format!("Detener dictado ({})", state.hotkey_label)
        } else {
            format!("Iniciar dictado ({})", state.hotkey_label)
        };

        AppendMenuW(menu, MF_STRING, IDM_TOGGLE_DICTATION, wide(&toggle_label).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());
        AppendMenuW(menu, MF_STRING, IDM_OPEN_HISTORY, wide("Historial de dictados…").as_ptr());
        AppendMenuW(menu, MF_STRING, IDM_OPEN_DICTIONARY, wide("Diccionario personalizado…").as_ptr());
        AppendMenuW(menu, MF_STRING, IDM_OPEN_SETTINGS, wide("Configuración…").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());

        let priv_flags = MF_STRING | if state.private_mode { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(menu, priv_flags, IDM_TOGGLE_PRIVATE, wide("Modo privado (sin historial)").as_ptr());

        let auto_flags = MF_STRING | if state.autostart { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(menu, auto_flags, IDM_TOGGLE_AUTOSTART, wide("Iniciar con Windows").as_ptr());

        AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());
        AppendMenuW(menu, MF_STRING, IDM_EXIT, wide("Salir de RoyoVoz").as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            core::ptr::null(),
        ) as usize;
        DestroyMenu(menu);

        let action = match cmd {
            IDM_TOGGLE_DICTATION => Some(TrayAction::ToggleDictation),
            IDM_OPEN_HISTORY => Some(TrayAction::OpenHistory),
            IDM_OPEN_DICTIONARY => Some(TrayAction::OpenDictionary),
            IDM_OPEN_SETTINGS => Some(TrayAction::OpenSettings),
            IDM_TOGGLE_PRIVATE => Some(TrayAction::TogglePrivateMode),
            IDM_TOGGLE_AUTOSTART => Some(TrayAction::ToggleAutostart),
            IDM_EXIT => Some(TrayAction::Exit),
            _ => None,
        };
        if let Some(a) = action {
            emit(a);
        }
    }
}

fn emit(action: TrayAction) {
    if let Some(shared) = TRAY_SHARED.get()
        && let Ok(tx) = shared.tx.lock()
    {
        let _ = tx.send(action);
    }
}

unsafe fn create_icon_from_rgba(rgba: &[u8], size: usize) -> HICON {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject, GetDC, ReleaseDC,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    if rgba.len() < size * size * 4 || size == 0 {
        return core::ptr::null_mut();
    }
    unsafe {
        let mut bmi: BITMAPINFO = core::mem::zeroed();
        bmi.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size as i32;
        bmi.bmiHeader.biHeight = -(size as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let hdc = GetDC(core::ptr::null_mut());
        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let hbm_color = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, core::ptr::null_mut(), 0);
        ReleaseDC(core::ptr::null_mut(), hdc);
        if hbm_color.is_null() || bits.is_null() {
            return core::ptr::null_mut();
        }
        // Convert RGBA -> BGRA
        let dst = core::slice::from_raw_parts_mut(bits as *mut u8, size * size * 4);
        for i in 0..(size * size) {
            dst[i * 4] = rgba[i * 4 + 2];
            dst[i * 4 + 1] = rgba[i * 4 + 1];
            dst[i * 4 + 2] = rgba[i * 4];
            dst[i * 4 + 3] = rgba[i * 4 + 3];
        }
        let mask_bytes = vec![0u8; size * size / 8 + size];
        let hbm_mask = CreateBitmap(size as i32, size as i32, 1, 1, mask_bytes.as_ptr() as *const _);
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(hbm_color);
        DeleteObject(hbm_mask);
        icon
    }
}
