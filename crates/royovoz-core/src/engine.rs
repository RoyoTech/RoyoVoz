use anyhow::Result;

/// Immutable metadata describing an ASR engine implementation.
#[derive(Debug, Clone)]
pub struct EngineDescriptor {
    pub id: &'static str,
    pub display_name: &'static str,
    pub license: &'static str,
    pub supports_streaming: bool,
    pub supports_context_biasing: bool,
    pub supported_languages: Vec<String>,
}

/// Events emitted by an active streaming ASR session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsrEvent {
    /// Finalized text segment that will not change (emitted at pauses / end-of-turn / finish).
    Commit(String),
    /// Replaces ALL previously committed text (e.g., paragraph/punctuation pass at finish).
    ReplaceAll(String),
    /// Uncommitted progressive preview replacing the previous partial (`open` + `tail`).
    Partial {
        /// Stabilized full-context re-decode of the current open sentence.
        open: String,
        /// Newest greedy streaming tail after `open`.
        tail: String,
    },
    /// Optional diagnostic end-of-turn signal `(timestamp_s, probability)`.
    EndOfTurn { at_s: u32, probability_pct: u8 },
}

/// Configuration passed when creating a streaming session.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub language: String,
    pub beam_width: usize,
    pub low_cpu: bool,
    /// Optional custom vocabulary terms to bias recognition inside the engine.
    pub context_phrases: Vec<String>,
    pub context_score: f32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            language: "es".to_string(),
            beam_width: 4,
            low_cpu: false,
            context_phrases: Vec::new(),
            context_score: 1.3,
        }
    }
}

/// A live recognition session consuming mono 16 kHz `f32` PCM samples in `[-1.0, 1.0]`.
pub trait AsrSession {
    fn language(&self) -> &str;
    fn push_audio(&mut self, samples_16k: &[f32]) -> Result<Vec<AsrEvent>>;
    fn finish(&mut self) -> Result<Vec<AsrEvent>>;
}

/// Swappable ASR engine contract (ACA).
///
/// The core dictation pipeline depends exclusively on this trait, never on TinyASR or any specific provider.
pub trait AsrEngine: Send + Sync {
    fn descriptor(&self) -> EngineDescriptor;
    fn create_session(&self, cfg: SessionConfig) -> Result<Box<dyn AsrSession + '_>>;
}

/// Factory closure signature for registering additional engines (e.g., whisper-cpp, Parakeet, custom).
pub type EngineFactory = Box<dyn Fn() -> Result<Box<dyn AsrEngine>> + Send + Sync>;
