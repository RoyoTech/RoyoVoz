use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// How RoyoVoz inserts recognized text into the target application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamingMode {
    /// Progressively emits committed + open + live tail with safe bounded LCP reconciliation.
    Progressive,
    /// Emits text only once TinyASR finalizes each sentence (less flicker in picky TUIs).
    Sentence,
    /// Inserts the full text only when dictation ends.
    OnStop,
}

impl Default for StreamingMode {
    fn default() -> Self {
        Self::Progressive
    }
}

/// Configurable global hotkey combination. Default: Ctrl + Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows virtual-key code (e.g., 0x20 for VK_SPACE).
    pub vk: u32,
}

impl Default for HotkeySpec {
    fn default() -> Self {
        Self {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            vk: 0x20, // VK_SPACE
        }
    }
}

impl HotkeySpec {
    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        let key_name = match self.vk {
            0x20 => "Espacio".to_string(),
            0x09 => "Tab".to_string(),
            0x13 => "Pausa".to_string(),
            0xC0 => "~".to_string(),
            0x70..=0x7B => format!("F{}", self.vk - 0x6F),
            b @ 0x30..=0x39 => (b as u8 as char).to_string(),
            b @ 0x41..=0x5A => (b as u8 as char).to_string(),
            other => format!("VK_{other:02X}"),
        };
        parts.push(&key_name);
        parts.join(" + ")
    }
}

/// User configuration persisted at `%APPDATA%\RoyoVoz\config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Selected ASR engine ID (`"tinyasr"`, `"mock"`, etc.). Swappable without rebuilding core.
    pub engine: String,
    /// Language code passed to the ASR engine (`"es"`, `"en"`, `"pt"`, `"it"`).
    pub language: String,
    /// Number of CPU threads for ASR inference (0 = auto based on logical cores, capped at 4).
    pub asr_threads: usize,
    /// Beam width for full-context second pass (1 = greedy fastest, 4 = balanced best).
    pub beam_width: usize,
    /// Enable low-CPU mode for laptops/older machines.
    pub low_cpu: bool,
    /// Enable optional `tinypar` paragraph/punctuation formatting at finish.
    pub enable_paragraph_formatter: bool,
    /// Global hotkey specification.
    pub hotkey: HotkeySpec,
    /// Threshold (ms) distinguishing short tap (toggle) from long hold (push-to-talk).
    pub tap_threshold_ms: u64,
    /// Streaming insertion strategy.
    pub streaming_mode: StreamingMode,
    /// Minimum milliseconds between progressive UI/text updates to avoid flooding TUIs.
    pub update_debounce_ms: u64,
    /// Delay (ms) between consecutive `VK_BACK` events during live correction.
    pub backspace_delay_ms: u64,
    /// Never send raw Enter/newline during live injection (prevents accidental submit/execute).
    pub replace_newlines_with_space: bool,
    /// Selected microphone device name (`None` = system default input device).
    pub microphone: Option<String>,
    /// Optional start/stop audio cues.
    pub sound_cues: bool,
    /// Privacy mode: disables saving dictations to SQLite history.
    pub private_mode: bool,
    /// Max non-pinned entries retained in SQLite history.
    pub history_limit: usize,
    /// Automatically start RoyoVoz when signing in to Windows.
    pub autostart: bool,
    /// Allow context biasing of custom dictionary phrases inside TinyASR.
    pub dictionary_context_biasing: bool,
    /// Context biasing weight (TinyASR default: 1.3).
    pub context_bias_score: f32,
    /// Optional custom path to models directory (`None` = `%LOCALAPPDATA%\RoyoVoz\models`).
    pub models_dir: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            engine: "tinyasr".to_string(),
            language: "es".to_string(),
            asr_threads: 0,
            beam_width: 4,
            low_cpu: false,
            enable_paragraph_formatter: true,
            hotkey: HotkeySpec::default(),
            tap_threshold_ms: 300,
            streaming_mode: StreamingMode::Progressive,
            update_debounce_ms: 40,
            backspace_delay_ms: 1,
            replace_newlines_with_space: true,
            microphone: None,
            sound_cues: true,
            private_mode: false,
            history_limit: 100,
            autostart: false,
            dictionary_context_biasing: true,
            context_bias_score: 1.3,
            models_dir: None,
        }
    }
}

impl AppConfig {
    /// Directory for roaming configuration (`%APPDATA%\RoyoVoz`).
    pub fn config_dir() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("RoyoVoz")
    }

    /// Directory for local data like SQLite history (`%LOCALAPPDATA%\RoyoVoz`).
    pub fn local_data_dir() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("RoyoVoz")
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.json")
    }

    pub fn db_path() -> PathBuf {
        Self::local_data_dir().join("royovoz.db")
    }

    pub fn resolved_models_dir(&self) -> PathBuf {
        if let Some(ref custom) = self.models_dir
            && !custom.trim().is_empty()
        {
            return PathBuf::from(custom.trim());
        }
        Self::local_data_dir().join("models")
    }

    pub fn resolved_threads(&self) -> usize {
        if self.asr_threads > 0 {
            return self.asr_threads.clamp(1, 16);
        }
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        // TinyASR saturates fast and uses minimal RAM with 2..=4 threads on desktop CPUs.
        (cores / 2).clamp(1, 4)
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        Self::load_from(&path)
    }

    pub fn load_from(path: &std::path::Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str::<Self>(&raw).unwrap_or_else(|e| {
                log::warn!("Invalid config at {}: {e}; using defaults", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating config dir {}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes())
            .with_context(|| format!("writing temp config {}", tmp.display()))?;
        fs::rename(&tmp, path)
            .with_context(|| format!("replacing config {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_label_default_is_ctrl_espacio() {
        assert_eq!(HotkeySpec::default().display_label(), "Ctrl + Espacio");
    }

    #[test]
    fn config_round_trip() {
        let dir = std::env::temp_dir().join("royovoz_test_cfg");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        let mut cfg = AppConfig::default();
        cfg.history_limit = 250;
        cfg.private_mode = true;
        cfg.language = "en".to_string();
        cfg.save_to(&path).unwrap();

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.history_limit, 250);
        assert!(loaded.private_mode);
        assert_eq!(loaded.language, "en");
        let _ = fs::remove_dir_all(&dir);
    }
}
