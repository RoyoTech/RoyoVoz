use anyhow::{Result, anyhow};
use royovoz_core::engine::{AsrEvent, SessionConfig};
use royovoz_core::postprocess::{PostProcessOptions, postprocess_text};
use royovoz_core::{AppConfig, ModelManager, Storage, compute_safe_edit, engine_registry};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Instant;

/// Returns current process Working Set (RAM) in MiB using Win32 `GetProcessMemoryInfo`.
pub fn current_ram_mib() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS = core::mem::zeroed();
        pmc.cb = core::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

/// Runs a comprehensive benchmark directly on the real PC hardware and prints JSON/Markdown-friendly metrics.
pub fn run_benchmarks(cfg: &AppConfig) -> Result<()> {
    println!("=== RoyoVoz — Benchmark real en PC ===");
    println!("Motor configurado: {}", cfg.engine);
    println!("Idioma: {}", cfg.language);
    println!("Hilos resueltos: {}", cfg.resolved_threads());
    println!("Beam full-context: {}", cfg.beam_width);

    let ram_before = current_ram_mib();
    println!("RAM inicial proceso: {:.2} MiB", ram_before);

    let mm = ModelManager::new(cfg.resolved_models_dir());
    let st = mm.status();
    println!(
        "Modelos en {}: ready={} ({:.2} MiB total)",
        st.dir.display(),
        st.ready(),
        st.total_bytes() as f64 / (1024.0 * 1024.0)
    );

    let t_load = Instant::now();
    let engine = engine_registry::build_engine(cfg)?;
    let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    let desc = engine.descriptor();
    let ram_after_load = current_ram_mib();

    println!(
        "Carga del motor '{}' ({}): {:.1} ms",
        desc.id, desc.license, load_ms
    );
    println!(
        "RAM tras cargar modelo: {:.2} MiB (delta +{:.2} MiB)",
        ram_after_load,
        ram_after_load - ram_before
    );
    println!("Idiomas soportados: {:?}", desc.supported_languages);

    // 1. Streaming throughput & latency on 10s of synthetic low-level silence + voiced tone
    let chunk_size = 640usize; // 40 ms @ 16 kHz
    let total_seconds = 10usize;
    let total_samples = total_seconds * 16_000;
    let mut audio = vec![0.0f32; total_samples];
    for (i, s) in audio.iter_mut().enumerate() {
        let t = i as f32 / 16_000.0;
        // Alternate speech-like harmonic bursts and pauses so VAD executes actively
        let gate = if (t % 2.0) < 1.2 { 1.0 } else { 0.0 };
        *s = gate * 0.08 * ((2.0 * std::f32::consts::PI * 190.0 * t).sin()
            + 0.4 * (2.0 * std::f32::consts::PI * 380.0 * t).sin());
    }

    let mut session = engine.create_session(SessionConfig {
        language: cfg.language.clone(),
        beam_width: cfg.beam_width,
        low_cpu: cfg.low_cpu,
        context_phrases: vec![
            "RoyoVoz".to_string(),
            "OpenCode".to_string(),
            "Codex".to_string(),
            "PostgreSQL".to_string(),
        ],
        context_score: cfg.context_bias_score,
    })?;

    let t_stream = Instant::now();
    let mut max_chunk_ms = 0.0f64;
    let mut chunk_count = 0usize;
    let mut events_total = 0usize;
    for chunk in audio.chunks(chunk_size) {
        let tc = Instant::now();
        let evs = session.push_audio(chunk)?;
        let elapsed_ms = tc.elapsed().as_secs_f64() * 1000.0;
        if elapsed_ms > max_chunk_ms {
            max_chunk_ms = elapsed_ms;
        }
        chunk_count += 1;
        events_total += evs.len();
    }
    let stream_ms = t_stream.elapsed().as_secs_f64() * 1000.0;

    let t_finish = Instant::now();
    let final_evs = session.finish()?;
    let finish_ms = t_finish.elapsed().as_secs_f64() * 1000.0;
    events_total += final_evs.len();

    let total_infer_s = (stream_ms + finish_ms) / 1000.0;
    let rtf = total_infer_s / total_seconds as f64;
    let realtime_factor = if total_infer_s > 0.0 {
        total_seconds as f64 / total_infer_s
    } else {
        0.0
    };
    let ram_peak = current_ram_mib();

    println!(
        "Streaming 10s ({} chunks de 40 ms): total={:.1} ms, avg/chunk={:.2} ms, max/chunk={:.2} ms",
        chunk_count,
        stream_ms,
        stream_ms / chunk_count as f64,
        max_chunk_ms
    );
    println!("Finalización 2da pasada: {:.1} ms", finish_ms);
    println!("RTF: {:.4} ({:.1}× tiempo real)", rtf, realtime_factor);
    println!("Eventos emitidos: {}", events_total);
    println!("RAM después de sesión: {:.2} MiB", ram_peak);

    // 2. Verify SQLite history + dictionary round-trip in memory
    let t_db = Instant::now();
    let store = Storage::open_in_memory()?;
    store.upsert_dictionary("open code", "OpenCode", "CLI", true)?;
    store.upsert_dictionary("royo voz", "RoyoVoz", "App", true)?;
    let dict = store.list_dictionary()?;
    let cleaned = postprocess_text(
        "abre royo voz y open code\nlisto ?",
        &dict,
        &PostProcessOptions::default(),
    );
    assert_eq!(cleaned, "abre RoyoVoz y OpenCode listo?");
    assert_eq!(compute_safe_edit("hola", "hola mundo", 0).insert, " mundo");
    assert_eq!(compute_safe_edit("hola", "otro", 0).backspaces, 0);
    println!(
        "Autocomprobación seguridad diff/diccionario/SQLite: OK ({:.2} ms)",
        t_db.elapsed().as_secs_f64() * 1000.0
    );

    // 3. Test swappability (switching to Mock engine cleanly)
    let mut mock_cfg = cfg.clone();
    mock_cfg.engine = "mock".to_string();
    let mock_engine = engine_registry::build_engine(&mock_cfg)?;
    let mut mock_sess = mock_engine.create_session(SessionConfig::default())?;
    let mut mock_out = String::new();
    for ev in mock_sess.push_audio(&vec![0.0f32; 16_000 * 3])? {
        if let AsrEvent::Partial { open, .. } = ev {
            mock_out = open;
        }
    }
    for ev in mock_sess.finish()? {
        if let AsrEvent::Commit(t) = ev {
            mock_out = t;
        }
    }
    println!(
        "Sustitución de motor (ACA -> mock): OK -> \"{mock_out}\""
    );

    Ok(())
}

/// Transcribes a PCM 16-bit mono WAV file using RoyoVoz's configured engine (16 kHz preferred).
pub fn transcribe_wav(cfg: &AppConfig, wav_path: &Path) -> Result<()> {
    let (samples, sr) = read_wav_mono_f32(wav_path)?;
    if sr != 16_000 {
        return Err(anyhow!(
            "El archivo WAV debe estar a 16000 Hz (actual: {sr} Hz)"
        ));
    }
    let duration_s = samples.len() as f64 / 16_000.0;
    let engine = engine_registry::build_engine(cfg)?;
    let mut sess = engine.create_session(SessionConfig {
        language: cfg.language.clone(),
        beam_width: cfg.beam_width,
        low_cpu: cfg.low_cpu,
        context_phrases: vec![],
        context_score: cfg.context_bias_score,
    })?;

    let t0 = Instant::now();
    let mut committed = Vec::new();
    let mut replaced: Option<String> = None;
    for chunk in samples.chunks(640) {
        for ev in sess.push_audio(chunk)? {
            match ev {
                AsrEvent::Commit(t) => committed.push(t),
                AsrEvent::ReplaceAll(t) => replaced = Some(t),
                _ => {}
            }
        }
    }
    for ev in sess.finish()? {
        match ev {
            AsrEvent::Commit(t) => committed.push(t),
            AsrEvent::ReplaceAll(t) => replaced = Some(t),
            _ => {}
        }
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let final_text = replaced.unwrap_or_else(|| committed.join(" "));
    println!(
        "Archivo: {} ({:.2}s) | Motor: {} | Tiempo: {:.1} ms ({:.1}× RT)",
        wav_path.display(),
        duration_s,
        engine.descriptor().id,
        elapsed_ms,
        if elapsed_ms > 0.0 {
            duration_s * 1000.0 / elapsed_ms
        } else {
            0.0
        }
    );
    println!("{final_text}");
    Ok(())
}

fn read_wav_mono_f32(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut data = Vec::new();
    File::open(path)?.read_to_end(&mut data)?;
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(anyhow!("Archivo WAV inválido"));
    }
    let mut pos = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = 16_000u32;
    let mut bits_per_sample = 16u16;
    let mut audio_format = 1u16;
    let mut samples = Vec::new();

    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into()?) as usize;
        pos += 8;
        let end = (pos + size).min(data.len());
        if id == b"fmt " && size >= 16 {
            audio_format = u16::from_le_bytes(data[pos..pos + 2].try_into()?);
            channels = u16::from_le_bytes(data[pos + 2..pos + 4].try_into()?);
            sample_rate = u32::from_le_bytes(data[pos + 4..pos + 8].try_into()?);
            bits_per_sample = u16::from_le_bytes(data[pos + 14..pos + 16].try_into()?);
        } else if id == b"data" {
            let chunk = &data[pos..end];
            if audio_format == 1 && bits_per_sample == 16 && channels >= 1 {
                let ch = channels as usize;
                let frame_bytes = 2 * ch;
                for frame in chunk.chunks_exact(frame_bytes) {
                    let mut sum = 0.0f32;
                    for c in 0..ch {
                        let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
                        sum += s as f32 / i16::MAX as f32;
                    }
                    samples.push((sum / ch as f32).clamp(-1.0, 1.0));
                }
            } else if audio_format == 3 && bits_per_sample == 32 && channels >= 1 {
                let ch = channels as usize;
                let frame_bytes = 4 * ch;
                for frame in chunk.chunks_exact(frame_bytes) {
                    let mut sum = 0.0f32;
                    for c in 0..ch {
                        let s = f32::from_le_bytes(frame[c * 4..c * 4 + 4].try_into()?);
                        sum += s;
                    }
                    samples.push((sum / ch as f32).clamp(-1.0, 1.0));
                }
            } else {
                return Err(anyhow!(
                    "Formato WAV no soportado (fmt={audio_format}, bits={bits_per_sample})"
                ));
            }
        }
        pos = end + (size % 2);
    }
    Ok((samples, sample_rate))
}
