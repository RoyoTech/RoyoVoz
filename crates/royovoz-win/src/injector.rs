use crate::window_info::is_foreground;
use royovoz_core::compute_safe_edit;
use std::time::Duration;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
    VK_BACK,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyResult {
    /// Text was updated cleanly in the target window.
    Applied,
    /// Nothing needed to change.
    NoChange,
    /// Ctrl/Alt/Win is physically held down (e.g., push-to-talk); defer keystrokes so they never trigger shortcuts!
    DeferredModifiers,
    /// User switched to another window — no keystrokes sent! Caller should flag recovery.
    WindowSwitched,
    /// SendInput failed (e.g., UIPI privilege mismatch on elevated window).
    InjectionFailed,
}

/// Safe per-session text injector bound strictly to the window active when dictation began.
///
/// Invariants:
/// 1. Never injects into any window other than `target_hwnd`.
/// 2. Never backspaces across committed sentences or past a manual user edit.
/// 3. Never sends Enter/newlines when `strip_newlines` is true (prevents auto-send/execute).
pub struct SessionInjector {
    target_hwnd: isize,
    /// Exact open (uncommitted) text RoyoVoz currently has inserted at the cursor.
    emitted_open: String,
    /// Maximum characters RoyoVoz is allowed to backspace (reset to 0 on manual intervention or commit).
    safe_backspace_budget: usize,
    /// Remember if user switched windows so we stay halted for this session.
    pub window_switched: bool,
    /// Remember if manual edit occurred during this session.
    pub manual_intervention: bool,
    /// Remember if any SendInput call returned fewer events than expected.
    pub injection_failed: bool,
    backspace_delay: Duration,
    strip_newlines: bool,
}

impl SessionInjector {
    pub fn new(target_hwnd: isize, backspace_delay_ms: u64, strip_newlines: bool) -> Self {
        Self {
            target_hwnd,
            emitted_open: String::new(),
            safe_backspace_budget: 0,
            window_switched: false,
            manual_intervention: false,
            injection_failed: false,
            backspace_delay: Duration::from_millis(backspace_delay_ms.min(15)),
            strip_newlines,
        }
    }

    /// Called when the user physically types or moves the cursor during active dictation.
    /// Freezes the reconciliation buffer so RoyoVoz NEVER deletes the user's manual text.
    pub fn mark_manual_intervention(&mut self) {
        self.manual_intervention = true;
        self.emitted_open.clear();
        self.safe_backspace_budget = 0;
    }

    /// Locks the current open text into the immutable committed history (never backspaced again).
    pub fn lock_committed(&mut self, committed_segment: &str) -> ApplyResult {
        let res = self.apply_open(committed_segment);
        if res == ApplyResult::Applied || res == ApplyResult::NoChange {
            self.emitted_open.clear();
            self.safe_backspace_budget = 0;
        }
        res
    }

    /// Adds a trailing space separator between committed segments safely.
    pub fn emit_separator_space(&mut self) -> ApplyResult {
        if self.window_switched {
            return ApplyResult::WindowSwitched;
        }
        if crate::HotkeyListener::are_shortcut_modifiers_down() {
            return ApplyResult::DeferredModifiers;
        }
        if !is_foreground(self.target_hwnd) {
            self.window_switched = true;
            return ApplyResult::WindowSwitched;
        }
        if send_unicode_str(" ") {
            ApplyResult::Applied
        } else {
            self.injection_failed = true;
            ApplyResult::InjectionFailed
        }
    }

    /// Reconciles the open (mutable) text segment cleanly using bounded Unicode LCP diffing.
    pub fn apply_open(&mut self, desired_raw: &str) -> ApplyResult {
        if self.window_switched {
            return ApplyResult::WindowSwitched;
        }
        if crate::HotkeyListener::are_shortcut_modifiers_down() {
            return ApplyResult::DeferredModifiers;
        }
        if !is_foreground(self.target_hwnd) {
            self.window_switched = true;
            return ApplyResult::WindowSwitched;
        }

        let desired = if self.strip_newlines {
            desired_raw.replace(['\r', '\n'], " ")
        } else {
            desired_raw.to_string()
        };

        let edit = compute_safe_edit(&self.emitted_open, &desired, self.safe_backspace_budget);
        if edit.is_empty() {
            return ApplyResult::NoChange;
        }

        if edit.backspaces > 0 {
            if !send_backspaces(edit.backspaces, self.backspace_delay) {
                self.injection_failed = true;
                return ApplyResult::InjectionFailed;
            }
        }

        // Re-check foreground window right after backspaces before inserting replacement text.
        if !edit.insert.is_empty() {
            if !is_foreground(self.target_hwnd) {
                self.window_switched = true;
                return ApplyResult::WindowSwitched;
            }
            if !send_unicode_str(&edit.insert) {
                self.injection_failed = true;
                return ApplyResult::InjectionFailed;
            }
        }

        self.emitted_open = desired;
        self.safe_backspace_budget = self.emitted_open.chars().count();
        ApplyResult::Applied
    }
}

fn send_backspaces(count: usize, delay: Duration) -> bool {
    if count == 0 {
        return true;
    }
    for _ in 0..count {
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_BACK,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), core::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return false;
        }
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    true
}

/// Inserts text directly via UTF-16 `KEYEVENTF_UNICODE` events (no clipboard pollution, no Enter).
pub fn send_unicode_str(text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    if utf16.is_empty() {
        return true;
    }
    // Chunk to stay well within SendInput internal queue limits while preserving order.
    for chunk in utf16.chunks(64) {
        let mut inputs = Vec::with_capacity(chunk.len() * 2);
        for &unit in chunk {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), core::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return false;
        }
    }
    true
}
