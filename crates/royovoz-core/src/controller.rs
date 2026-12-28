use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationPhase {
    Idle,
    /// Hotkey is currently held down; if released before `tap_threshold`, switches to continuous toggle.
    ListeningPendingGesture,
    /// Continuous listening (started by a short tap); next tap or Esc stops.
    ListeningContinuous,
    /// Push-to-talk listening (held past `tap_threshold`); releasing stops.
    ListeningHold,
}

impl DictationPhase {
    pub fn is_listening(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerEvent {
    HotkeyDown,
    HotkeyUp,
    CancelEsc,
    TrayToggle,
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControllerAction {
    None,
    StartListening,
    /// Stop listening cleanly and flush final transcript.
    StopListening { cancelled: bool },
}

/// Implements the dual hotkey interaction:
/// - Short tap (< `tap_threshold_ms`) toggles continuous listening on/off.
/// - Long hold (>= `tap_threshold_ms`) listens while held and stops on release.
/// - `Esc` stops immediately while listening.
pub struct DictationController {
    phase: DictationPhase,
    hotkey_down_at: Option<Instant>,
    tap_threshold: Duration,
    session_started_at: Option<Instant>,
}

impl DictationController {
    pub fn new(tap_threshold_ms: u64) -> Self {
        Self {
            phase: DictationPhase::Idle,
            hotkey_down_at: None,
            tap_threshold: Duration::from_millis(tap_threshold_ms.clamp(120, 1200)),
            session_started_at: None,
        }
    }

    pub fn set_tap_threshold_ms(&mut self, ms: u64) {
        self.tap_threshold = Duration::from_millis(ms.clamp(120, 1200));
    }

    pub fn phase(&self) -> DictationPhase {
        self.phase
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.session_started_at
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0)
    }

    pub fn handle(&mut self, event: TriggerEvent, now: Instant) -> ControllerAction {
        match event {
            TriggerEvent::HotkeyDown => match self.phase {
                DictationPhase::Idle => {
                    self.phase = DictationPhase::ListeningPendingGesture;
                    self.hotkey_down_at = Some(now);
                    self.session_started_at = Some(now);
                    ControllerAction::StartListening
                }
                DictationPhase::ListeningContinuous => {
                    // Second press stops continuous mode immediately.
                    self.phase = DictationPhase::Idle;
                    self.hotkey_down_at = None;
                    ControllerAction::StopListening { cancelled: false }
                }
                DictationPhase::ListeningPendingGesture | DictationPhase::ListeningHold => {
                    // Key repeat while held — ignore.
                    ControllerAction::None
                }
            },
            TriggerEvent::Tick => {
                if self.phase == DictationPhase::ListeningPendingGesture
                    && let Some(t0) = self.hotkey_down_at
                    && now.saturating_duration_since(t0) >= self.tap_threshold
                {
                    self.phase = DictationPhase::ListeningHold;
                }
                ControllerAction::None
            }
            TriggerEvent::HotkeyUp => match self.phase {
                DictationPhase::ListeningPendingGesture | DictationPhase::ListeningHold => {
                    // Always evaluate tap vs hold using the PHYSICAL down/up timestamps so any
                    // audio-device startup delay can never turn a quick tap into a false PTT release.
                    let held = self
                        .hotkey_down_at
                        .map(|t0| now.saturating_duration_since(t0))
                        .unwrap_or(Duration::ZERO);
                    self.hotkey_down_at = None;
                    if held >= self.tap_threshold {
                        self.phase = DictationPhase::Idle;
                        ControllerAction::StopListening { cancelled: false }
                    } else {
                        // Short tap -> stay in continuous listening mode.
                        self.phase = DictationPhase::ListeningContinuous;
                        ControllerAction::None
                    }
                }
                DictationPhase::Idle | DictationPhase::ListeningContinuous => {
                    self.hotkey_down_at = None;
                    ControllerAction::None
                }
            },
            TriggerEvent::CancelEsc => {
                if self.phase.is_listening() {
                    self.phase = DictationPhase::Idle;
                    self.hotkey_down_at = None;
                    ControllerAction::StopListening { cancelled: true }
                } else {
                    ControllerAction::None
                }
            }
            TriggerEvent::TrayToggle => {
                if self.phase.is_listening() {
                    self.phase = DictationPhase::Idle;
                    self.hotkey_down_at = None;
                    ControllerAction::StopListening { cancelled: false }
                } else {
                    self.phase = DictationPhase::ListeningContinuous;
                    self.hotkey_down_at = None;
                    self.session_started_at = Some(now);
                    ControllerAction::StartListening
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_tap_toggles_continuous_and_second_tap_stops() {
        let mut c = DictationController::new(300);
        let t0 = Instant::now();
        assert_eq!(c.handle(TriggerEvent::HotkeyDown, t0), ControllerAction::StartListening);
        assert_eq!(c.handle(TriggerEvent::HotkeyUp, t0 + Duration::from_millis(120)), ControllerAction::None);
        assert_eq!(c.phase(), DictationPhase::ListeningContinuous);

        // Second tap stops
        assert_eq!(
            c.handle(TriggerEvent::HotkeyDown, t0 + Duration::from_secs(2)),
            ControllerAction::StopListening { cancelled: false }
        );
        assert_eq!(c.handle(TriggerEvent::HotkeyUp, t0 + Duration::from_millis(2100)), ControllerAction::None);
        assert_eq!(c.phase(), DictationPhase::Idle);
    }

    #[test]
    fn long_hold_acts_as_push_to_talk() {
        let mut c = DictationController::new(300);
        let t0 = Instant::now();
        assert_eq!(c.handle(TriggerEvent::HotkeyDown, t0), ControllerAction::StartListening);
        c.handle(TriggerEvent::Tick, t0 + Duration::from_millis(450));
        assert_eq!(c.phase(), DictationPhase::ListeningHold);
        assert_eq!(
            c.handle(TriggerEvent::HotkeyUp, t0 + Duration::from_millis(900)),
            ControllerAction::StopListening { cancelled: false }
        );
        assert_eq!(c.phase(), DictationPhase::Idle);
    }

    #[test]
    fn delayed_processing_does_not_turn_short_tap_into_hold() {
        let mut c = DictationController::new(300);
        let t0 = Instant::now();
        assert_eq!(c.handle(TriggerEvent::HotkeyDown, t0), ControllerAction::StartListening);
        // Simulate main loop blocked 600ms opening WASAPI microphone; Tick advances phase to Hold
        c.handle(TriggerEvent::Tick, t0 + Duration::from_millis(600));
        assert_eq!(c.phase(), DictationPhase::ListeningHold);
        // Physical release happened at 95ms -> MUST stay in Continuous listening!
        assert_eq!(
            c.handle(TriggerEvent::HotkeyUp, t0 + Duration::from_millis(95)),
            ControllerAction::None
        );
        assert_eq!(c.phase(), DictationPhase::ListeningContinuous);
    }

    #[test]
    fn esc_cancels_any_listening_phase() {
        let mut c = DictationController::new(300);
        let t0 = Instant::now();
        c.handle(TriggerEvent::HotkeyDown, t0);
        c.handle(TriggerEvent::HotkeyUp, t0 + Duration::from_millis(80));
        assert_eq!(
            c.handle(TriggerEvent::CancelEsc, t0 + Duration::from_millis(500)),
            ControllerAction::StopListening { cancelled: true }
        );
        assert_eq!(c.phase(), DictationPhase::Idle);
    }
}
