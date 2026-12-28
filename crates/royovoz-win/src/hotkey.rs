use royovoz_core::HotkeySpec;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    Down,
    Up,
    CancelEsc,
    /// User pressed a physical editing/navigation key during active dictation.
    ManualKeyIntervention,
}

struct HookShared {
    spec: Mutex<HotkeySpec>,
    tx: Mutex<mpsc::Sender<HotkeyEvent>>,
    listening: AtomicBool,
    combo_active: AtomicBool,
    suppress_trigger_up: AtomicBool,
}

static HOOK_STATE: OnceLock<Arc<HookShared>> = OnceLock::new();
static HOOK_HANDLE: AtomicU32 = AtomicU32::new(0);

pub struct HotkeyListener {
    shared: Arc<HookShared>,
    thread_id: u32,
    join: Option<thread::JoinHandle<()>>,
}

impl HotkeyListener {
    pub fn start(initial_spec: HotkeySpec, tx: mpsc::Sender<HotkeyEvent>) -> anyhow::Result<Self> {
        let shared = Arc::new(HookShared {
            spec: Mutex::new(initial_spec),
            tx: Mutex::new(tx),
            listening: AtomicBool::new(false),
            combo_active: AtomicBool::new(false),
            suppress_trigger_up: AtomicBool::new(false),
        });
        let _ = HOOK_STATE.set(Arc::clone(&shared));

        let (tid_tx, tid_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let handle = thread::Builder::new()
            .name("royovoz-hotkey".to_string())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                let hook: HHOOK = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), core::ptr::null_mut(), 0);
                if hook.is_null() {
                    let _ = tid_tx.send(Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".into()));
                    return;
                }
                HOOK_HANDLE.store(hook as usize as u32, Ordering::Relaxed);
                let _ = tid_tx.send(Ok(tid));

                let mut msg: MSG = core::mem::zeroed();
                while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                UnhookWindowsHookEx(hook);
            })?;

        let thread_id = tid_rx
            .recv()
            .map_err(|_| anyhow::anyhow!("hotkey thread died during init"))?
            .map_err(|e| anyhow::anyhow!(e))?;

        Ok(Self {
            shared,
            thread_id,
            join: Some(handle),
        })
    }

    pub fn set_listening(&self, active: bool) {
        self.shared.listening.store(active, Ordering::Relaxed);
    }

    pub fn update_spec(&self, spec: HotkeySpec) {
        if let Ok(mut guard) = self.shared.spec.lock() {
            *guard = spec;
        }
    }
}

impl Drop for HotkeyListener {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk as u16,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LWIN
            | VK_RWIN
    )
}

fn modifiers_match(spec: &HotkeySpec) -> bool {
    let ctrl = is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
    let alt = is_vk_down(VK_MENU) || is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU);
    let shift = is_vk_down(VK_SHIFT) || is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT);
    let win = is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN);
    ctrl == spec.ctrl && alt == spec.alt && shift == spec.shift && win == spec.win
}

fn is_intervention_key(vk: u32) -> bool {
    if is_modifier_vk(vk) {
        return false;
    }
    let v = vk as u16;
    if matches!(
        v,
        VK_BACK
            | VK_DELETE
            | VK_RETURN
            | VK_TAB
            | VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
    ) {
        return true;
    }
    // Printable ASCII / letters / digits / space / OEM punctuation
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xE2)
}

fn send_event(shared: &HookShared, ev: HotkeyEvent) {
    if let Ok(tx) = shared.tx.lock() {
        let _ = tx.send(ev);
    }
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code < 0 || lparam == 0 {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        }
        let Some(shared) = HOOK_STATE.get() else {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        };

        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        // CRITICAL: ignore our own SendInput keystrokes completely so they never recurse or trigger intervention!
        if (kb.flags & LLKHF_INJECTED) != 0 {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        }

        let is_down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
        let is_up = wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP;
        let vk = kb.vkCode;

        let spec = match shared.spec.lock() {
            Ok(g) => g.clone(),
            Err(_) => return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam),
        };

        // Esc cancels active dictation cleanly without affecting other dialogs.
        if is_down && vk == VK_ESCAPE as u32 && shared.listening.load(Ordering::Relaxed) {
            shared.combo_active.store(false, Ordering::Relaxed);
            send_event(shared, HotkeyEvent::CancelEsc);
            return 1;
        }

        // Trigger key pressed with exact modifiers -> start/toggle dictation and swallow the Space keystroke.
        if vk == spec.vk {
            if is_down {
                if shared.combo_active.load(Ordering::Relaxed) {
                    // Key auto-repeat while held -> swallow silently so no spaces leak.
                    return 1;
                }
                if modifiers_match(&spec) {
                    shared.combo_active.store(true, Ordering::Relaxed);
                    shared.suppress_trigger_up.store(true, Ordering::Relaxed);
                    send_event(shared, HotkeyEvent::Down);
                    return 1;
                }
            } else if is_up && shared.suppress_trigger_up.swap(false, Ordering::Relaxed) {
                if shared.combo_active.swap(false, Ordering::Relaxed) {
                    send_event(shared, HotkeyEvent::Up);
                }
                return 1;
            }
        }

        // Releasing a required modifier while combo is held also ends push-to-talk cleanly.
        if is_up && shared.combo_active.load(Ordering::Relaxed) {
            let released_needed_mod = (spec.ctrl && matches!(vk as u16, VK_CONTROL | VK_LCONTROL | VK_RCONTROL))
                || (spec.alt && matches!(vk as u16, VK_MENU | VK_LMENU | VK_RMENU))
                || (spec.shift && matches!(vk as u16, VK_SHIFT | VK_LSHIFT | VK_RSHIFT))
                || (spec.win && matches!(vk as u16, VK_LWIN | VK_RWIN));
            if released_needed_mod {
                shared.combo_active.store(false, Ordering::Relaxed);
                send_event(shared, HotkeyEvent::Up);
            }
        }

        // Detect manual typing/navigation by the user while dictation is active so corrections never delete it.
        if is_down && shared.listening.load(Ordering::Relaxed) && is_intervention_key(vk) {
            send_event(shared, HotkeyEvent::ManualKeyIntervention);
        }

        CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam)
    }
}
