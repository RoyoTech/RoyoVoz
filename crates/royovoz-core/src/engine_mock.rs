use crate::engine::{AsrEngine, AsrEvent, AsrSession, EngineDescriptor, SessionConfig};
use anyhow::Result;

/// Deterministic mock ASR engine used in tests, CI, and UI smoke checks without loading models.
pub struct MockAsrEngine {
    scripted_text: String,
}

impl MockAsrEngine {
    pub fn new(scripted_text: impl Into<String>) -> Self {
        Self {
            scripted_text: scripted_text.into(),
        }
    }
}

impl Default for MockAsrEngine {
    fn default() -> Self {
        Self::new("Hola, esta es una prueba de dictado con RoyoVoz.")
    }
}

impl AsrEngine for MockAsrEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "mock",
            display_name: "Mock Engine (pruebas / diagnóstico)",
            license: "GPL-3.0-or-later",
            supports_streaming: true,
            supports_context_biasing: false,
            supported_languages: vec!["es".to_string(), "en".to_string()],
        }
    }

    fn create_session(&self, cfg: SessionConfig) -> Result<Box<dyn AsrSession + '_>> {
        let words: Vec<String> = self
            .scripted_text
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        Ok(Box::new(MockSession {
            lang: cfg.language,
            words,
            emitted_idx: 0,
            total_samples: 0,
        }))
    }
}

struct MockSession {
    lang: String,
    words: Vec<String>,
    emitted_idx: usize,
    total_samples: usize,
}

impl AsrSession for MockSession {
    fn language(&self) -> &str {
        &self.lang
    }

    fn push_audio(&mut self, samples_16k: &[f32]) -> Result<Vec<AsrEvent>> {
        self.total_samples += samples_16k.len();
        let target_words = (self.total_samples / 6400).min(self.words.len());
        if target_words > self.emitted_idx {
            self.emitted_idx = target_words;
            let partial = self.words[..self.emitted_idx].join(" ");
            return Ok(vec![AsrEvent::Partial {
                open: partial,
                tail: String::new(),
            }]);
        }
        Ok(Vec::new())
    }

    fn finish(&mut self) -> Result<Vec<AsrEvent>> {
        let full = self.words.join(" ");
        if full.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![AsrEvent::Commit(full)])
    }
}
