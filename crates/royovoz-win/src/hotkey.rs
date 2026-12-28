use royovoz_core::HotkeySpec;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::Instant;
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
    WM_APP, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const WM_REINSTALL_HOOK: u32 = WM_APP + 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyEvent {
    Down(Instant),
    Up(Instant),
    CancelEsc(Instant),
    /// User pressed a physical editing/navigation key during active dictation.
    ManualKeyIntervention,
}

struct HookShared {
    spec: Mutex<HotkeySpec>,
    tx: Mutex<mpsc::Sender<HotkeyEvent>>,
    listening: AtomicBool,
    combo_active: AtomicBool,
    suppress_trigger_up: AtomicBool,
    // Hint flags only — always reconciled with GetAsyncKeyState so missed WM_KEYUP
    // (Win+L, Ctrl+Alt+Del, UAC, sleep/resume) can NEVER jam Ctrl+Space permanently!
    lctrl: AtomicBool,
    rctrl: AtomicBool,
    lalt: AtomicBool,
    ralt: AtomicBool,
    lshift: AtomicBool,
    rshift: AtomicBool,
    lwin: AtomicBool,
    rwin: AtomicBool,
}

static HOOK_STATE: OnceLock<Arc<HookShared>> = OnceLock::new();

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
            lctrl: AtomicBool::new(false),
            rctrl: AtomicBool::new(false),
            lalt: AtomicBool::new(false),
            ralt: AtomicBool::new(false),
            lshift: AtomicBool::new(false),
            rshift: AtomicBool::new(false),
            lwin: AtomicBool::new(false),
            rwin: AtomicBool::new(false),
        });
        let _ = HOOK_STATE.set(Arc::clone(&shared));

        let (tid_tx, tid_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let handle = thread::Builder::new()
            .name("royovoz-hotkey".to_string())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                let mut hook: HHOOK = SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(ll_keyboard_proc),
                    core::ptr::null_mut(),
                    0,
                );
                if hook.is_null() {
                    let _ = tid_tx.send(Err("SetWindowsHookExW(WH_KEYBOARD_LL) failed".into()));
                    return;
                }
                log::info!("WH_KEYBOARD_LL hook installed on thread {tid}");
                let _ = tid_tx.send(Ok(tid));

                let mut msg: MSG = core::mem::zeroed();
                while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_REINSTALL_HOOK {
                        if !hook.is_null() {
                            UnhookWindowsHookEx(hook);
                        }
                        if let Some(s) = HOOK_STATE.get() {
                            reset_modifier_state(s);
                            s.combo_active.store(false, Ordering::Relaxed);
                            s.suppress_trigger_up.store(false, Ordering::Relaxed);
                        }
                        hook = SetWindowsHookExW(
                            WH_KEYBOARD_LL,
                            Some(ll_keyboard_proc),
                            core::ptr::null_mut(),
                            0,
                        );
                        continue;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if !hook.is_null() {
                    UnhookWindowsHookEx(hook);
                }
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

    /// Reinstalls the low-level keyboard hook cleanly and clears any stale modifier flags
    /// (recovers automatically if Windows evicted the hook after sleep/UAC/lock-screen/timeout).
    pub fn reinstall_hook(&self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_REINSTALL_HOOK, 0, 0);
        }
    }

    /// True if Ctrl, Alt, or Win are physically held down right now (defer SendInput while held!).
    /// Uses `GetAsyncKeyState` directly so a missed `WM_KEYUP` can never freeze output forever.
    pub fn are_shortcut_modifiers_down() -> bool {
        is_vk_down(VK_CONTROL)
            || is_vk_down(VK_LCONTROL)
            || is_vk_down(VK_RCONTROL)
            || is_vk_down(VK_MENU)
            || is_vk_down(VK_LMENU)
            || is_vk_down(VK_RMENU)
            || is_vk_down(VK_LWIN)
            || is_vk_down(VK_RWIN)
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

fn reset_modifier_state(shared: &HookShared) {
    shared.lctrl.store(false, Ordering::Relaxed);
    shared.rctrl.store(false, Ordering::Relaxed);
    shared.lalt.store(false, Ordering::Relaxed);
    shared.ralt.store(false, Ordering::Relaxed);
    shared.lshift.store(false, Ordering::Relaxed);
    shared.rshift.store(false, Ordering::Relaxed);
    shared.lwin.store(false, Ordering::Relaxed);
    shared.rwin.store(false, Ordering::Relaxed);
}

fn update_modifier_state(shared: &HookShared, vk: u32, is_down: bool) {
    match vk as u16 {
        VK_LCONTROL => shared.lctrl.store(is_down, Ordering::Relaxed),
        VK_RCONTROL => shared.rctrl.store(is_down, Ordering::Relaxed),
        VK_CONTROL => {
            shared.lctrl.store(is_down, Ordering::Relaxed);
            shared.rctrl.store(is_down, Ordering::Relaxed);
        }
        VK_LMENU => shared.lalt.store(is_down, Ordering::Relaxed),
        VK_RMENU => shared.ralt.store(is_down, Ordering::Relaxed),
        VK_MENU => {
            shared.lalt.store(is_down, Ordering::Relaxed);
            shared.ralt.store(is_down, Ordering::Relaxed);
        }
        VK_LSHIFT => shared.lshift.store(is_down, Ordering::Relaxed),
        VK_RSHIFT => shared.rshift.store(is_down, Ordering::Relaxed),
        VK_SHIFT => {
            shared.lshift.store(is_down, Ordering::Relaxed);
            shared.rshift.store(is_down, Ordering::Relaxed);
        }
        VK_LWIN => shared.lwin.store(is_down, Ordering::Relaxed),
        VK_RWIN => shared.rwin.store(is_down, Ordering::Relaxed),
        _ => {}
    }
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

/// Checks modifiers using `GetAsyncKeyState` as ground truth so a missed `WM_KEYUP`
/// (from Win+L, UAC, Ctrl+Alt+Del, or sleep/resume) can NEVER leave a modifier stuck.
fn modifiers_match(shared: &HookShared, spec: &HotkeySpec) -> bool {
    let real_ctrl = is_vk_down(VK_CONTROL) || is_vk_down(VK_LCONTROL) || is_vk_down(VK_RCONTROL);
    let real_alt = is_vk_down(VK_MENU) || is_vk_down(VK_LMENU) || is_vk_down(VK_RMENU);
    let real_shift = is_vk_down(VK_SHIFT) || is_vk_down(VK_LSHIFT) || is_vk_down(VK_RSHIFT);
    let real_win = is_vk_down(VK_LWIN) || is_vk_down(VK_RWIN);

    // Self-heal stale tracked flags immediately if OS reports the modifier is physically UP.
    if !real_ctrl {
        shared.lctrl.store(false, Ordering::Relaxed);
        shared.rctrl.store(false, Ordering::Relaxed);
    }
    if !real_alt {
        shared.lalt.store(false, Ordering::Relaxed);
        shared.ralt.store(false, Ordering::Relaxed);
    }
    if !real_shift {
        shared.lshift.store(false, Ordering::Relaxed);
        shared.rshift.store(false, Ordering::Relaxed);
    }
    if !real_win {
        shared.lwin.store(false, Ordering::Relaxed);
        shared.rwin.store(false, Ordering::Relaxed);
    }

    let ctrl = real_ctrl || shared.lctrl.load(Ordering::Relaxed) || shared.rctrl.load(Ordering::Relaxed);
    let alt = real_alt || shared.lalt.load(Ordering::Relaxed) || shared.ralt.load(Ordering::Relaxed);
    let shift = real_shift || shared.lshift.load(Ordering::Relaxed) || shared.rshift.load(Ordering::Relaxed);
    let win = real_win || shared.lwin.load(Ordering::Relaxed) || shared.rwin.load(Ordering::Relaxed);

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
    matches!(vk, 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xE2)
}

#[inline]
fn send_event(shared: &HookShared, ev: HotkeyEvent) {
    if let Ok(tx) = shared.tx.try_lock() {
        let _ = tx.send(ev);
    }
}

/// Low-level keyboard hook callback.
/// CRITICAL: ZERO disk I/O, ZERO logging, ZERO blocking locks inside this function!
/// Windows silently evicts any `WH_KEYBOARD_LL` hook that exceeds `LowLevelHooksTimeout` (~200-300 ms).
unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code < 0 || lparam == 0 {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        }
        let Some(shared) = HOOK_STATE.get() else {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        };

        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        if (kb.flags & LLKHF_INJECTED) != 0 {
            return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam);
        }

        let is_down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
        let is_up = wparam as u32 == WM_KEYUP || wparam as u32 == WM_SYSKEYUP;
        let vk = kb.vkCode;

        if is_down || is_up {
            update_modifier_state(shared, vk, is_down);
        }

        let spec = match shared.spec.try_lock() {
            Ok(g) => g.clone(),
            Err(_) => return CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam),
        };

        if is_down && vk == VK_ESCAPE as u32 && shared.listening.load(Ordering::Relaxed) {
            shared.combo_active.store(false, Ordering::Relaxed);
            send_event(shared, HotkeyEvent::CancelEsc(Instant::now()));
            return 1;
        }

        if vk == spec.vk {
            if is_down {
                if shared.combo_active.load(Ordering::Relaxed) {
                    return 1;
                }
                if modifiers_match(shared, &spec) {
                    shared.combo_active.store(true, Ordering::Relaxed);
                    shared.suppress_trigger_up.store(true, Ordering::Relaxed);
                    send_event(shared, HotkeyEvent::Down(Instant::now()));
                    return 1;
                }
            } else if is_up && shared.suppress_trigger_up.swap(false, Ordering::Relaxed) {
                if shared.combo_active.swap(false, Ordering::Relaxed) {
                    send_event(shared, HotkeyEvent::Up(Instant::now()));
                }
                return 1;
            }
        }

        if is_up && shared.combo_active.load(Ordering::Relaxed) {
            let released_needed_mod =
                (spec.ctrl && matches!(vk as u16, VK_CONTROL | VK_LCONTROL | VK_RCONTROL))
                    || (spec.alt && matches!(vk as u16, VK_MENU | VK_LMENU | VK_RMENU))
                    || (spec.shift && matches!(vk as u16, VK_SHIFT | VK_LSHIFT | VK_RSHIFT))
                    || (spec.win && matches!(vk as u16, VK_LWIN | VK_RWIN));
            if released_needed_mod {
                shared.combo_active.store(false, Ordering::Relaxed);
                send_event(shared, HotkeyEvent::Up(Instant::now()));
            }
        }

        if is_down
            && shared.listening.load(Ordering::Relaxed)
            && !shared.combo_active.load(Ordering::Relaxed)
            && is_intervention_key(vk)
        {
            send_event(shared, HotkeyEvent::ManualKeyIntervention);
        }

        CallNextHookEx(core::ptr::null_mut(), code, wparam, lparam)
    }
}
