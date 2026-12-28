use crate::config::AppConfig;
use crate::engine::AsrEngine;
use crate::engine_mock::MockAsrEngine;
#[cfg(feature = "engine-tinyasr")]
use crate::engine_tinyasr::TinyAsrEngine;
use anyhow::{Result, anyhow};

/// Metadata about engines available in this build for UI selection.
#[derive(Debug, Clone)]
pub struct AvailableEngine {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

pub fn available_engines() -> Vec<AvailableEngine> {
    let mut list = Vec::new();
    #[cfg(feature = "engine-tinyasr")]
    list.push(AvailableEngine {
        id: "tinyasr",
        label: "TinyASR (local, INT4, streaming)",
        description: "Motor principal: ~35 MiB, español/inglés/portugués/italiano, Silero VAD y bias de diccionario.",
    });
    list.push(AvailableEngine {
        id: "mock",
        label: "Mock (diagnóstico sin modelo)",
        description: "Motor simulado determinista para pruebas de integración y verificación sin descargar pesos.",
    });
    list
}

/// Builds the configured ASR engine without coupling the core pipeline to any concrete implementation.
pub fn build_engine(cfg: &AppConfig) -> Result<Box<dyn AsrEngine>> {
    match cfg.engine.trim().to_ascii_lowercase().as_str() {
        #[cfg(feature = "engine-tinyasr")]
        "tinyasr" | "" => Ok(Box::new(TinyAsrEngine::load_from_config(cfg)?)),
        "mock" => Ok(Box::new(MockAsrEngine::default())),
        other => Err(anyhow!(
            "Motor ASR desconocido o no compilado: '{other}'. Opciones disponibles: {}",
            available_engines()
                .iter()
                .map(|e| e.id)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}
