use crate::config::AppConfig;
use crate::engine::{AsrEngine, AsrEvent, AsrSession, EngineDescriptor, SessionConfig};
use crate::models::ModelManager;
use crate::postprocess::join_words;
use anyhow::{Result, anyhow};
use std::path::Path;
use tinyasr::{Event, Files, Models, Options, Session, Word};

pub struct TinyAsrEngine {
    models: Models,
    languages: Vec<String>,
}

impl TinyAsrEngine {
    pub fn load_from_config(cfg: &AppConfig) -> Result<Self> {
        let dir = cfg.resolved_models_dir();
        let manager = ModelManager::new(dir);
        let status = manager.status();
        if !status.ready() {
            return Err(anyhow!(
                "Los modelos de TinyASR no están completos en {}. Ejecuta la descarga desde Configuración o `royovoz.exe --download-models`.",
                manager.dir().display()
            ));
        }
        Self::load_from_paths(
            &manager.asr_path(),
            &manager.vad_path(),
            cfg.enable_paragraph_formatter
                .then(|| manager.para_path())
                .filter(|p| p.exists())
                .as_deref(),
            cfg.resolved_threads(),
        )
    }

    pub fn load_from_paths(
        asr_path: &Path,
        vad_path: &Path,
        para_path: Option<&Path>,
        threads: usize,
    ) -> Result<Self> {
        let asr_bytes = std::fs::read(asr_path)
            .map_err(|e| anyhow!("No se pudo leer modelo ASR {}: {e}", asr_path.display()))?;
        let vad_bytes = std::fs::read(vad_path)
            .map_err(|e| anyhow!("No se pudo leer Silero VAD {}: {e}", vad_path.display()))?;
        let mut models = Models::load(Files {
            asr: &asr_bytes,
            vad: &vad_bytes,
        })
        .map_err(|e| anyhow!("Error cargando modelos TinyASR: {e}"))?;
        drop(asr_bytes);
        drop(vad_bytes);

        if let Some(pp) = para_path
            && pp.exists()
        {
            let para_bytes = std::fs::read(pp)
                .map_err(|e| anyhow!("No se pudo leer tinypar {}: {e}", pp.display()))?;
            models
                .set_para(Some(&para_bytes))
                .map_err(|e| anyhow!("Error cargando tinypar: {e}"))?;
        }
        models.set_threads(threads.max(1));
        let languages = models.langs().into_iter().map(ToString::to_string).collect();
        Ok(Self { models, languages })
    }
}

impl AsrEngine for TinyAsrEngine {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "tinyasr",
            display_name: "TinyASR 0.1 (INT4 local streaming)",
            license: "GPL-3.0-or-later",
            supports_streaming: true,
            supports_context_biasing: false,
            supported_languages: self.languages.clone(),
        }
    }

    fn create_session(&self, cfg: SessionConfig) -> Result<Box<dyn AsrSession + '_>> {
        if !self.languages.is_empty()
            && !self
                .languages
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&cfg.language))
        {
            return Err(anyhow!(
                "El modelo cargado no incluye el idioma '{}'. Disponibles: {}",
                cfg.language,
                self.languages.join(", ")
            ));
        }

        let opts = Options {
            start_lang: cfg.language.clone(),
            clock: None,
            decode_rtf: 0.1,
            beam: cfg.beam_width.clamp(1, 8),
            low_cpu: cfg.low_cpu,
        };
        let lang_ref = cfg.language.as_str();
        let session = Session::new(&self.models, &[lang_ref], opts);

        Ok(Box::new(TinyAsrSession {
            session,
            lang: cfg.language,
        }))
    }
}

struct TinyAsrSession<'m> {
    session: Session<'m>,
    lang: String,
}

impl AsrSession for TinyAsrSession<'_> {
    fn language(&self) -> &str {
        &self.lang
    }

    fn push_audio(&mut self, samples_16k: &[f32]) -> Result<Vec<AsrEvent>> {
        Ok(map_events(self.session.push(samples_16k)))
    }

    fn finish(&mut self) -> Result<Vec<AsrEvent>> {
        Ok(map_events(self.session.finish()))
    }
}

fn format_words(words: &[Word]) -> String {
    join_words(words.iter().map(|w| (w.text.as_str(), w.join)))
}

fn map_events(events: Vec<Event>) -> Vec<AsrEvent> {
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        match ev {
            Event::Commit(words) => {
                let text = format_words(&words);
                if !text.is_empty() {
                    out.push(AsrEvent::Commit(text));
                }
            }
            Event::Replace(words) => {
                let text = format_words(&words);
                if !text.is_empty() {
                    out.push(AsrEvent::ReplaceAll(text));
                }
            }
            Event::Partial { open, tail } => {
                out.push(AsrEvent::Partial {
                    open: format_words(&open),
                    tail: format_words(&tail),
                });
            }
            Event::Language(_) => {}
            Event::Eou { at, p } => {
                out.push(AsrEvent::EndOfTurn {
                    at_s: at.max(0.0) as u32,
                    probability_pct: (p.clamp(0.0, 1.0) * 100.0).round() as u8,
                });
            }
        }
    }
    out
}
