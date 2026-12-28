pub mod audio;
pub mod config;
pub mod controller;
pub mod diff;
pub mod engine;
pub mod engine_mock;
pub mod engine_registry;
#[cfg(feature = "engine-tinyasr")]
pub mod engine_tinyasr;
pub mod models;
pub mod postprocess;
pub mod storage;

pub use config::{AppConfig, HotkeySpec, StreamingMode};
pub use controller::{DictationController, DictationPhase, TriggerEvent};
pub use diff::{TextEdit, compute_safe_edit};
pub use engine::{AsrEngine, AsrEvent, AsrSession, EngineDescriptor, EngineFactory};
pub use models::{ModelManager, ModelStatus};
pub use storage::{DictionaryEntry, HistoryEntry, HistoryStats, Storage};
