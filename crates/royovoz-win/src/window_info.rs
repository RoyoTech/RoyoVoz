use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};

#[derive(Debug, Clone)]
pub struct WindowSnapshot {
    pub hwnd: isize,
    pub process_name: String,
    pub window_title: String,
    pub work_area: (i32, i32, i32, i32), // left, top, right, bottom
    pub dpi: u32,
}

impl Default for WindowSnapshot {
    fn default() -> Self {
        Self {
            hwnd: 0,
            process_name: String::new(),
            window_title: String::new(),
            work_area: (0, 0, 1920, 1032),
            dpi: 96,
        }
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn is_foreground(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe { GetForegroundWindow() as isize == hwnd }
}

pub fn capture_foreground() -> WindowSnapshot {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return WindowSnapshot::default();
        }
        let window_title = read_window_title(hwnd);
        let process_name = read_process_name(hwnd);
        let (work_area, dpi) = monitor_geometry(hwnd);
        WindowSnapshot {
            hwnd: hwnd as isize,
            process_name,
            window_title,
            work_area,
            dpi,
        }
    }
}

/// Computes the exact pixel rectangle for a physical `width_mm × height_mm` capsule
/// horizontally centered immediately above the taskbar on the monitor containing `hwnd`.
pub fn pill_rect_for_window(hwnd: isize, width_mm: f32, height_mm: f32, bottom_margin_mm: f32) -> (i32, i32, i32, i32) {
    unsafe {
        let h = if hwnd != 0 {
            hwnd as *mut core::ffi::c_void
        } else {
            GetForegroundWindow()
        };
        let ((left, _top, right, bottom), dpi) = monitor_geometry(h);
        let scale = dpi as f32 / 25.4;
        let w = (width_mm * scale).round().max(96.0) as i32;
        let ht = (height_mm * scale).round().max(16.0) as i32;
        let margin = (bottom_margin_mm * scale).round().max(6.0) as i32;

        let x = left + ((right - left) - w) / 2;
        let y = bottom - ht - margin;
        (x, y, w, ht)
    }
}

unsafe fn monitor_geometry(hwnd: *mut core::ffi::c_void) -> ((i32, i32, i32, i32), u32) {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = core::mem::zeroed();
        info.cbSize = core::mem::size_of::<MONITORINFO>() as u32;
        let ok = GetMonitorInfoW(hmon, &mut info);
        let r: RECT = if ok != 0 {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            }
        };
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) != 0 || dpi_x < 72 {
            dpi_x = 96;
        }
        ((r.left, r.top, r.right, r.bottom), dpi_x)
    }
}

unsafe fn read_window_title(hwnd: *mut core::ffi::c_void) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if got <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

unsafe fn read_process_name(hwnd: *mut core::ffi::c_void) -> String {
    unsafe {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return String::new();
        }
        let proc_h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_h.is_null() {
            return String::new();
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_h, 0, buf.as_mut_ptr(), &mut size);
        windows_sys::Win32::Foundation::CloseHandle(proc_h);
        if ok == 0 || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&full)
            .to_string()
    }
}
