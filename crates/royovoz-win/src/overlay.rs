use crate::window_info::{pill_rect_for_window, wide};
use royovoz_core::audio::{AudioLevels, WAVE_BARS};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, HWND_TOPMOST, MA_NOACTIVATE,
    MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOSIZE, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow,
    WM_MOUSEACTIVATE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

// Requested physical dimensions: ~3 cm × 0.5 cm.
const PILL_WIDTH_MM: f32 = 30.0;
const PILL_HEIGHT_MM: f32 = 5.2;
const PILL_BOTTOM_MARGIN_MM: f32 = 2.6;

struct OverlayControl {
    visible: AtomicBool,
    target_hwnd: AtomicIsize,
    stop: AtomicBool,
    wake_lock: Mutex<()>,
    wake_cv: Condvar,
}

/// Ultra-minimalist floating black pill indicator with live white waveform bars.
///
/// - Physical size ~3 cm × 0.5 cm scaled to the active monitor DPI.
/// - Zero text, buttons, logos, or timers.
/// - Hidden when idle (0 CPU).
/// - Never steals focus (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT`).
pub struct PillOverlay {
    ctrl: Arc<OverlayControl>,
    join: Option<thread::JoinHandle<()>>,
}

impl PillOverlay {
    pub fn start(levels: Arc<AudioLevels>) -> anyhow::Result<Self> {
        let ctrl = Arc::new(OverlayControl {
            visible: AtomicBool::new(false),
            target_hwnd: AtomicIsize::new(0),
            stop: AtomicBool::new(false),
            wake_lock: Mutex::new(()),
            wake_cv: Condvar::new(),
        });
        let c = Arc::clone(&ctrl);
        let join = thread::Builder::new()
            .name("royovoz-overlay".to_string())
            .spawn(move || run_overlay_loop(c, levels))?;

        Ok(Self {
            ctrl,
            join: Some(join),
        })
    }

    pub fn show(&self, target_hwnd: isize) {
        self.ctrl.target_hwnd.store(target_hwnd, Ordering::Relaxed);
        self.ctrl.visible.store(true, Ordering::Relaxed);
        self.ctrl.wake_cv.notify_all();
    }

    pub fn hide(&self) {
        self.ctrl.visible.store(false, Ordering::Relaxed);
        self.ctrl.wake_cv.notify_all();
    }
}

impl Drop for PillOverlay {
    fn drop(&mut self) {
        self.ctrl.stop.store(true, Ordering::Relaxed);
        self.ctrl.wake_cv.notify_all();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn run_overlay_loop(ctrl: Arc<OverlayControl>, levels: Arc<AudioLevels>) {
    unsafe {
        let hinst = GetModuleHandleW(core::ptr::null());
        let class_name = wide("RoyoVozPillOverlay");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(overlay_wnd_proc),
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

        let ex_style = WS_EX_LAYERED
            | WS_EX_TOOLWINDOW
            | WS_EX_TOPMOST
            | WS_EX_NOACTIVATE
            | WS_EX_TRANSPARENT;

        let (x0, y0, w0, h0) = pill_rect_for_window(0, PILL_WIDTH_MM, PILL_HEIGHT_MM, PILL_BOTTOM_MARGIN_MM);
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            x0,
            y0,
            w0,
            h0,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            hinst,
            core::ptr::null(),
        );
        if hwnd.is_null() {
            log::error!("Failed to create pill overlay window");
            return;
        }

        let mut is_shown = false;
        let mut opacity = 0.0f32;
        let mut smooth_bars = [0.0f32; WAVE_BARS];
        let mut last_tick = Instant::now();

        while !ctrl.stop.load(Ordering::Relaxed) {
            let mut msg: MSG = core::mem::zeroed();
            while PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let want_visible = ctrl.visible.load(Ordering::Relaxed);
            if !want_visible && opacity <= 0.01 {
                if is_shown {
                    ShowWindow(hwnd, SW_HIDE);
                    is_shown = false;
                }
                if let Ok(guard) = ctrl.wake_lock.lock() {
                    let _ = ctrl.wake_cv.wait_timeout(guard, Duration::from_millis(250));
                }
                last_tick = Instant::now();
                continue;
            }

            let dt = last_tick.elapsed().as_secs_f32().clamp(0.001, 0.1);
            last_tick = Instant::now();

            // Crisp fast fade in/out (~110ms)
            let target_op = if want_visible { 1.0 } else { 0.0 };
            let speed = if want_visible { 11.0 } else { 10.0 };
            opacity += (target_op - opacity) * (dt * speed).clamp(0.0, 1.0);
            if want_visible && opacity > 0.98 {
                opacity = 1.0;
            }
            if !want_visible && opacity < 0.02 {
                opacity = 0.0;
            }

            let target_hwnd = ctrl.target_hwnd.load(Ordering::Relaxed);
            let (x, y, w, h) =
                pill_rect_for_window(target_hwnd, PILL_WIDTH_MM, PILL_HEIGHT_MM, PILL_BOTTOM_MARGIN_MM);

            if !is_shown {
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                is_shown = true;
            } else {
                SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE);
            }

            let live = levels.snapshot();
            for i in 0..WAVE_BARS {
                let target = live[i];
                let a = if target > smooth_bars[i] { 0.52 } else { 0.25 };
                smooth_bars[i] += (target - smooth_bars[i]) * a;
            }

            let pixels = render_pill_rgba(w as usize, h as usize, &smooth_bars, opacity);
            present_layered(hwnd, x, y, w, h, &pixels);

            thread::sleep(Duration::from_millis(16)); // ~60 fps while listening
        }

        DestroyWindow(hwnd);
    }
}

/// Renders a crisp anti-aliased black capsule with subtle edge definition and white rounded waveform bars.
/// Output format: premultiplied BGRA (Win32 `UpdateLayeredWindow` standard).
fn render_pill_rgba(w: usize, h: usize, bars: &[f32; WAVE_BARS], opacity: f32) -> Vec<u8> {
    let mut buf = vec![0u8; w * h * 4];
    let wf = w as f32;
    let hf = h as f32;
    let radius = hf * 0.5;
    let half_w = wf * 0.5;
    let half_h = hf * 0.5;

    // Precompute white bar geometry inside the capsule with generous horizontal breathing room.
    let pad_x = wf * 0.14;
    let usable_w = (wf - pad_x * 2.0).max(1.0);
    let slot = usable_w / WAVE_BARS as f32;
    let bar_w = (slot * 0.42).clamp(1.6, 3.4);
    let max_bar_h = hf * 0.62;
    let min_bar_h = (hf * 0.15).max(2.0);

    for py in 0..h {
        let y = py as f32 + 0.5;
        let dy_center = (y - half_h).abs();

        for px in 0..w {
            let x = px as f32 + 0.5;
            let dx_center = (x - half_w).abs();

            // Signed distance to rounded capsule
            let qx = (dx_center - (half_w - radius)).max(0.0);
            let qy = (dy_center - (half_h - radius)).max(0.0);
            let dist = (qx * qx + qy * qy).sqrt() - radius + 0.6;
            let pill_alpha = (0.5 - dist).clamp(0.0, 1.0);
            if pill_alpha <= 0.0 {
                continue;
            }

            // Deep obsidian black fill + delicate hairline border so the pill stays legible on dark taskbars.
            let border = ((dist + 1.05).clamp(0.0, 1.0)) * ((0.2 - dist).clamp(0.0, 1.0));
            let base_bg = 10.0; // #0A0A0C
            let mut r = base_bg + border * 58.0;
            let mut g = base_bg + border * 58.0;
            let mut b = (base_bg + 2.0) + border * 64.0;
            let mut a = pill_alpha * 0.96 * opacity;

            // Draw symmetric rounded white audio bars
            let rel_x = x - pad_x;
            if rel_x >= 0.0 && rel_x < usable_w {
                let idx = (rel_x / slot) as usize;
                if idx < WAVE_BARS {
                    let bar_cx = pad_x + (idx as f32 + 0.5) * slot;
                    let amp = bars[idx].clamp(0.0, 1.0);
                    let bh = min_bar_h + (max_bar_h - min_bar_h) * amp;
                    let bar_hw = bar_w * 0.5;
                    let bar_hh = bh * 0.5;
                    let bx = (x - bar_cx).abs();
                    let by = (y - half_h).abs();

                    // Rounded vertical bar SDF
                    let br = bar_hw;
                    let bqx = (bx - (bar_hw - br)).max(0.0);
                    let bqy = (by - (bar_hh - br)).max(0.0);
                    let bdist = (bqx * bqx + bqy * bqy).sqrt() - br;
                    let bar_cov = (0.5 - bdist).clamp(0.0, 1.0);
                    if bar_cov > 0.0 {
                        let bright = 0.88 + 0.12 * amp;
                        let white = 255.0 * bright;
                        r = r * (1.0 - bar_cov) + white * bar_cov;
                        g = g * (1.0 - bar_cov) + white * bar_cov;
                        b = b * (1.0 - bar_cov) + white * bar_cov;
                        a = a.max(bar_cov * opacity);
                    }
                }
            }

            // Premultiply BGRA for UpdateLayeredWindow
            let idx = (py * w + px) * 4;
            let af = a.clamp(0.0, 1.0);
            buf[idx] = (b * af).round().clamp(0.0, 255.0) as u8;
            buf[idx + 1] = (g * af).round().clamp(0.0, 255.0) as u8;
            buf[idx + 2] = (r * af).round().clamp(0.0, 255.0) as u8;
            buf[idx + 3] = (af * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

unsafe fn present_layered(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, bgra: &[u8]) {
    unsafe {
        let screen_dc = GetDC(core::ptr::null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);

        let mut bmi: BITMAPINFO = core::mem::zeroed();
        bmi.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down DIB
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let hbm = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, core::ptr::null_mut(), 0);
        if !hbm.is_null() && !bits.is_null() {
            core::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
            let old = SelectObject(mem_dc, hbm);
            let mut pt_dst = POINT { x, y };
            let mut pt_src = POINT { x: 0, y: 0 };
            let mut size = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                &mut pt_dst,
                &mut size,
                mem_dc,
                &mut pt_src,
                0 as COLORREF,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(mem_dc, old);
            DeleteObject(hbm);
        }
        DeleteDC(mem_dc);
        ReleaseDC(core::ptr::null_mut(), screen_dc);
    }
}
