pub mod autostart;
pub mod hotkey;
pub mod injector;
pub mod ipc;
pub mod overlay;
pub mod sound;
pub mod tray;
pub mod window_info;

pub use hotkey::{HotkeyEvent, HotkeyListener};
pub use injector::{ApplyResult, SessionInjector};
pub use ipc::{InstanceGuard, ReloadSignal};
pub use overlay::PillOverlay;
pub use sound::SoundCue;
pub use tray::{TrayAction, TrayController, TrayState};
pub use window_info::{WindowSnapshot, capture_foreground, is_foreground, pill_rect_for_window};
