#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bench;
mod icon;
mod panel;

use anyhow::Result;
use royovoz_core::audio::{AudioLevels, MicCapture};
use royovoz_core::controller::ControllerAction;
use royovoz_core::engine::{AsrEngine, AsrEvent, SessionConfig};
use royovoz_core::postprocess::{PostProcessOptions, postprocess_text};
use royovoz_core::storage::NewHistoryEntry;
use royovoz_core::{
    AppConfig, DictationController, DictionaryEntry, ModelManager, Storage, StreamingMode,
    TriggerEvent, engine_registry,
};
use royovoz_win::{
    ApplyResult, HotkeyEvent, HotkeyListener, InstanceGuard, PillOverlay, ReloadSignal,
    SessionInjector, SoundCue, TrayAction, TrayController, TrayState, WindowSnapshot,
    autostart, capture_foreground, sound,
};
use std::fs::{OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

struct FileLogger {
    file: Mutex<Option<std::fs::File>>,
}

static FILE_LOGGER: OnceLock<FileLogger> = OnceLock::new();

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Ok(mut guard) = self.file.lock()
            && let Some(f) = guard.as_mut()
        {
            let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
            let _ = writeln!(f, "[{ts}] {:<5} {}", record.level(), record.args());
            let _ = f.flush();
        }
    }

    fn flush(&self) {
        if let Ok(mut guard) = self.file.lock()
            && let Some(f) = guard.as_mut()
        {
            let _ = f.flush();
        }
    }
}

fn init_logger() {
    let dir = AppConfig::local_data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("royovoz.log");
    let file = OpenOptions::new().create(true).append(true).open(&path).ok();
    let logger = FILE_LOGGER.get_or_init(|| FileLogger {
        file: Mutex::new(file),
    });
    let _ = log::set_logger(logger);
    log::set_max_level(log::LevelFilter::Info);
    log::info!("=== RoyoVoz v{} starting (args: {:?}) ===", env!("CARGO_PKG_VERSION"), std::env::args().collect::<Vec<_>>());
}

fn enable_per_monitor_dpi() {
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn spawn_panel_child(tab_arg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg(format!("--panel={tab_arg}"))
            .spawn();
    }
}

fn main() {
    enable_per_monitor_dpi();
    init_logger();
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a == "--diag") {
        run_diagnostics();
        return;
    }

    if let Some(arg) = args.iter().find(|a| a.starts_with("--panel")) {
        let tab = arg
            .split_once('=')
            .map(|(_, v)| v)
            .unwrap_or("history");
        if let Err(e) = panel::run_panel(panel::PanelTab::from_arg(tab)) {
            eprintln!("Panel error: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    if args.iter().any(|a| a == "--download-models") {
        let cfg = AppConfig::load();
        let mm = ModelManager::new(cfg.resolved_models_dir());
        println!("Descargando modelos en {}…", mm.dir().display());
        if let Err(e) = mm.download_missing(|label, dl, total| {
            let pct = total
                .map(|t| format!(" ({:.0}%)", (dl as f64 / t as f64) * 100.0))
                .unwrap_or_default();
            println!("  {label}: {:.1} MiB{pct}", dl as f64 / (1024.0 * 1024.0));
        }) {
            eprintln!("Error descargando modelos: {e:#}");
            std::process::exit(1);
        }
        println!("Modelos listos.");
        return;
    }

    if args.iter().any(|a| a == "--bench") {
        let cfg = AppConfig::load();
        if let Err(e) = bench::run_benchmarks(&cfg) {
            eprintln!("Benchmark error: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--transcribe") {
        let Some(path_str) = args.get(pos + 1) else {
            eprintln!("Uso: royovoz.exe --transcribe <archivo.wav>");
            std::process::exit(2);
        };
        let cfg = AppConfig::load();
        if let Err(e) = bench::transcribe_wav(&cfg, &PathBuf::from(path_str)) {
            eprintln!("Error transcribiendo: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--write-icon") {
        let Some(path_str) = args.get(pos + 1) else {
            eprintln!("Uso: royovoz.exe --write-icon <archivo.ico>");
            std::process::exit(2);
        };
        if let Err(e) = icon::write_ico_file(&PathBuf::from(path_str)) {
            eprintln!("Error generando icono: {e:#}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = run_daemon() {
        eprintln!("RoyoVoz error: {e:#}");
        std::process::exit(1);
    }
}

struct ActiveSession {
    stop_flag: Arc<AtomicBool>,
    manual_flag: Arc<AtomicBool>,
    join: thread::JoinHandle<()>,
}

fn build_tray_state(cfg: &AppConfig, listening: bool, status_hint: &str) -> TrayState {
    TrayState {
        listening,
        private_mode: cfg.private_mode,
        autostart: autostart::is_enabled(),
        hotkey_label: cfg.hotkey.display_label(),
        status_hint: status_hint.to_string(),
    }
}

fn load_engine_safe(cfg: &AppConfig) -> Option<Arc<Box<dyn AsrEngine>>> {
    match engine_registry::build_engine(cfg) {
        Ok(eng) => Some(Arc::new(eng)),
        Err(e) => {
            log::error!("Failed to load ASR engine '{}': {e:#}", cfg.engine);
            None
        }
    }
}

fn run_daemon() -> Result<()> {
    let guard = InstanceGuard::acquire();
    if !guard.is_primary {
        // Another instance is already running -> open its History/Control panel cleanly.
        spawn_panel_child("history");
        return Ok(());
    }

    let mut cfg = AppConfig::load();
    let storage = Arc::new(Mutex::new(Storage::open(&AppConfig::db_path())?));
    let reload_signal = ReloadSignal::open_or_create();
    let levels = Arc::new(AudioLevels::default());

    let mut engine = load_engine_safe(&cfg);
    if engine.is_none() && cfg.engine == "tinyasr" {
        // First run without models: open the Models downloader tab automatically so UX is seamless.
        spawn_panel_child("models");
    }

    let status_hint = if engine.is_some() {
        "Listo"
    } else {
        "Faltan modelos"
    };

    let overlay = PillOverlay::start(Arc::clone(&levels))?;
    let (hk_tx, hk_rx) = mpsc::channel::<HotkeyEvent>();
    let hotkey = HotkeyListener::start(cfg.hotkey.clone(), hk_tx)?;

    let (tray_tx, tray_rx) = mpsc::channel::<TrayAction>();
    let icon_rgba = icon::generate_icon_rgba(32);
    let tray = TrayController::start(
        build_tray_state(&cfg, false, status_hint),
        icon_rgba,
        32,
        tray_tx,
    )?;
    if engine.is_some() {
        tray.notify(
            "RoyoVoz está listo",
            &format!("Pulsa {} para dictar (toque = continuo, mantener = PTT, Esc = detener).", cfg.hotkey.display_label()),
            false,
        );
    } else {
        tray.notify(
            "RoyoVoz — faltan modelos",
            "Descarga los modelos locales desde la ventana de Modelos (~35 MiB).",
            true,
        );
    }

    let mut controller = DictationController::new(cfg.tap_threshold_ms);
    let mut active: Option<ActiveSession> = None;
    let cancelled_flag = Arc::new(AtomicBool::new(false));
    let mut last_hook_refresh = Instant::now();

    let stop_active_session = |active_opt: &mut Option<ActiveSession>,
                               cancelled: bool,
                               hotkey: &HotkeyListener,
                               overlay: &PillOverlay,
                               tray: &TrayController,
                               cfg: &AppConfig,
                               eng_ready: bool| {
        if let Some(sess) = active_opt.take() {
            cancelled_flag.store(cancelled, Ordering::Relaxed);
            sess.stop_flag.store(true, Ordering::Relaxed);
            hotkey.set_listening(false);
            overlay.hide();
            sound::play_cue(
                if cancelled { SoundCue::Cancel } else { SoundCue::Stop },
                cfg.sound_cues,
            );
            // Wait briefly on a join so finalization flushes safely into history.
            let _ = sess.join.join();
            let hint = if eng_ready { "Listo" } else { "Faltan modelos" };
            tray.update_state(build_tray_state(cfg, false, hint));
        }
    };

    loop {
        // 1. Live config/dictionary reload signal from --panel child process
        if reload_signal.poll_triggered() {
            let new_cfg = AppConfig::load();
            let need_engine_reload = new_cfg.engine != cfg.engine
                || new_cfg.asr_threads != cfg.asr_threads
                || new_cfg.enable_paragraph_formatter != cfg.enable_paragraph_formatter
                || new_cfg.models_dir != cfg.models_dir
                || engine.is_none();

            hotkey.update_spec(new_cfg.hotkey.clone());
            hotkey.reinstall_hook();
            last_hook_refresh = Instant::now();
            controller.set_tap_threshold_ms(new_cfg.tap_threshold_ms);
            cfg = new_cfg;

            if need_engine_reload && active.is_none() {
                engine = load_engine_safe(&cfg);
            }
            let hint = if engine.is_some() { "Listo" } else { "Faltan modelos" };
            tray.update_state(build_tray_state(&cfg, active.is_some(), hint));
        }

        // 2. Process hotkey events using exact physical hook timestamps (logging happens HERE, never in the hook!)
        while let Ok(ev) = hk_rx.try_recv() {
            let action = match ev {
                HotkeyEvent::Down(at) => {
                    log::info!("Hotkey DOWN ({})", cfg.hotkey.display_label());
                    controller.handle(TriggerEvent::HotkeyDown, at)
                }
                HotkeyEvent::Up(at) => {
                    let act = controller.handle(TriggerEvent::HotkeyUp, at);
                    log::info!(
                        "Hotkey UP processed -> phase={:?} action={:?}",
                        controller.phase(),
                        act
                    );
                    act
                }
                HotkeyEvent::CancelEsc(at) => {
                    log::info!("Esc pressed -> CancelEsc");
                    controller.handle(TriggerEvent::CancelEsc, at)
                }
                HotkeyEvent::ManualKeyIntervention => {
                    if let Some(ref sess) = active {
                        sess.manual_flag.store(true, Ordering::Relaxed);
                    }
                    ControllerAction::None
                }
            };
            match action {
                ControllerAction::StartListening => {
                    start_session(
                        &cfg,
                        &engine,
                        &storage,
                        &levels,
                        &overlay,
                        &hotkey,
                        &tray,
                        &mut active,
                        &cancelled_flag,
                    );
                }
                ControllerAction::StopListening { cancelled } => {
                    stop_active_session(
                        &mut active,
                        cancelled,
                        &hotkey,
                        &overlay,
                        &tray,
                        &cfg,
                        engine.is_some(),
                    );
                }
                ControllerAction::None => {}
            }
        }

        // 3. Process tray menu actions
        while let Ok(action) = tray_rx.try_recv() {
            match action {
                TrayAction::ToggleDictation => {
                    match controller.handle(TriggerEvent::TrayToggle, Instant::now()) {
                        ControllerAction::StartListening => {
                            start_session(
                                &cfg,
                                &engine,
                                &storage,
                                &levels,
                                &overlay,
                                &hotkey,
                                &tray,
                                &mut active,
                                &cancelled_flag,
                            );
                        }
                        ControllerAction::StopListening { cancelled } => {
                            stop_active_session(
                                &mut active,
                                cancelled,
                                &hotkey,
                                &overlay,
                                &tray,
                                &cfg,
                                engine.is_some(),
                            );
                        }
                        ControllerAction::None => {}
                    }
                }
                TrayAction::OpenHistory => spawn_panel_child("history"),
                TrayAction::OpenDictionary => spawn_panel_child("dictionary"),
                TrayAction::OpenSettings => spawn_panel_child("settings"),
                TrayAction::TogglePrivateMode => {
                    cfg.private_mode = !cfg.private_mode;
                    let _ = cfg.save();
                    let hint = if engine.is_some() { "Listo" } else { "Faltan modelos" };
                    tray.update_state(build_tray_state(&cfg, active.is_some(), hint));
                }
                TrayAction::ToggleAutostart => {
                    let next = !autostart::is_enabled();
                    if autostart::set_enabled(next).is_ok() {
                        cfg.autostart = next;
                        let _ = cfg.save();
                    }
                    let hint = if engine.is_some() { "Listo" } else { "Faltan modelos" };
                    tray.update_state(build_tray_state(&cfg, active.is_some(), hint));
                }
                TrayAction::Exit => {
                    stop_active_session(
                        &mut active,
                        true,
                        &hotkey,
                        &overlay,
                        &tray,
                        &cfg,
                        engine.is_some(),
                    );
                    return Ok(());
                }
            }
        }

        // 4. Advance tap-vs-hold gesture clock
        let _ = controller.handle(TriggerEvent::Tick, Instant::now());
        // 5. Self-healing watchdog: silently refresh WH_KEYBOARD_LL every 60s when idle so Windows
        // can never leave RoyoVoz deaf after lock-screen, UAC, sleep/resume, or timeout eviction.
        if active.is_none() && last_hook_refresh.elapsed() >= Duration::from_secs(60) {
            hotkey.reinstall_hook();
            last_hook_refresh = Instant::now();
        }
        thread::sleep(Duration::from_millis(12));
    }
}

#[allow(clippy::too_many_arguments)]
fn start_session(
    cfg: &AppConfig,
    engine: &Option<Arc<Box<dyn AsrEngine>>>,
    storage: &Arc<Mutex<Storage>>,
    levels: &Arc<AudioLevels>,
    overlay: &PillOverlay,
    hotkey: &HotkeyListener,
    tray: &TrayController,
    active: &mut Option<ActiveSession>,
    cancelled_flag: &Arc<AtomicBool>,
) {
    if active.is_some() {
        return;
    }
    let Some(eng) = engine.as_ref().map(Arc::clone) else {
        spawn_panel_child("models");
        return;
    };

    let target = capture_foreground();
    let dictionary: Vec<DictionaryEntry> = storage
        .lock()
        .ok()
        .and_then(|s| s.list_dictionary().ok())
        .unwrap_or_default();

    let stop_flag = Arc::new(AtomicBool::new(false));
    let manual_flag = Arc::new(AtomicBool::new(false));
    cancelled_flag.store(false, Ordering::Relaxed);

    // Show pill & play start sound IMMEDIATELY (<1 ms) — never stall main loop waiting on WASAPI!
    overlay.show(target.hwnd);
    hotkey.set_listening(true);
    sound::play_cue(SoundCue::Start, cfg.sound_cues);
    tray.update_state(build_tray_state(cfg, true, "Escuchando"));

    let cfg_clone = cfg.clone();
    let store_clone = Arc::clone(storage);
    let levels_c = Arc::clone(levels);
    let stop_c = Arc::clone(&stop_flag);
    let manual_c = Arc::clone(&manual_flag);
    let cancel_c = Arc::clone(cancelled_flag);

    let join = thread::Builder::new()
        .name("royovoz-session".to_string())
        .spawn(move || {
            let mic = match MicCapture::start(cfg_clone.microphone.as_deref(), levels_c) {
                Ok(m) => m,
                Err(e) => {
                    log::error!("Microphone start failed: {e:#}");
                    return;
                }
            };
            log::info!(
                "Session started: target='{}' ({}) hwnd=0x{:x} mic='{}' ({}Hz)",
                target.process_name,
                target.window_title,
                target.hwnd,
                mic.device_name,
                mic.input_sample_rate
            );
            run_dictation_worker(
                eng,
                mic,
                target,
                cfg_clone,
                dictionary,
                store_clone,
                stop_c,
                manual_c,
                cancel_c,
            );
        })
        .expect("spawn dictation worker");

    *active = Some(ActiveSession {
        stop_flag,
        manual_flag,
        join,
    });
}

#[allow(clippy::too_many_arguments)]
fn run_dictation_worker(
    engine: Arc<Box<dyn AsrEngine>>,
    mic: MicCapture,
    target: WindowSnapshot,
    cfg: AppConfig,
    dictionary: Vec<DictionaryEntry>,
    storage: Arc<Mutex<Storage>>,
    stop_flag: Arc<AtomicBool>,
    manual_flag: Arc<AtomicBool>,
    cancelled_flag: Arc<AtomicBool>,
) {
    let t_start = Instant::now();
    let context_phrases: Vec<String> = if cfg.dictionary_context_biasing {
        dictionary
            .iter()
            .filter(|d| d.enabled)
            .map(|d| d.replacement.clone())
            .collect()
    } else {
        Vec::new()
    };

    let mut session = match engine.create_session(SessionConfig {
        language: cfg.language.clone(),
        beam_width: cfg.beam_width,
        low_cpu: cfg.low_cpu,
        context_phrases,
        context_score: cfg.context_bias_score,
    }) {
        Ok(s) => s,
        Err(e) => {
            log::error!("Failed creating ASR session: {e:#}");
            mic.stop();
            return;
        }
    };

    let mut injector = SessionInjector::new(
        target.hwnd,
        cfg.backspace_delay_ms,
        cfg.replace_newlines_with_space,
    );
    let pp_opts = PostProcessOptions {
        strip_newlines: cfg.replace_newlines_with_space,
        collapse_spaces: true,
    };

    let mut committed_segments: Vec<String> = Vec::new();
    let mut final_override: Option<String> = None;
    let mut last_partial = String::new();
    let mut pending_partial: Option<String> = None;
    let mut pending_commits: Vec<String> = Vec::new();
    let mut last_ui_emit = Instant::now() - Duration::from_secs(1);
    let debounce = Duration::from_millis(cfg.update_debounce_ms.max(10));

    let flush_pending = |pending_commits: &mut Vec<String>,
                         pending_partial: &mut Option<String>,
                         injector: &mut SessionInjector,
                         is_finish: bool| {
        if !matches!(
            cfg.streaming_mode,
            StreamingMode::Progressive | StreamingMode::Sentence
        ) {
            return;
        }
        while let Some(seg) = pending_commits.first().cloned() {
            let res = injector.lock_committed(&seg);
            if res == ApplyResult::DeferredModifiers {
                return;
            }
            pending_commits.remove(0);
            if !is_finish && res != ApplyResult::WindowSwitched {
                let _ = injector.emit_separator_space();
            }
            if res == ApplyResult::WindowSwitched {
                pending_commits.clear();
                *pending_partial = None;
                return;
            }
        }
        if cfg.streaming_mode == StreamingMode::Progressive
            && let Some(part) = pending_partial.clone()
        {
            let res = injector.apply_open(&part);
            if res != ApplyResult::DeferredModifiers {
                *pending_partial = None;
            }
        }
    };

    let handle_events = |events: Vec<AsrEvent>,
                         committed_segments: &mut Vec<String>,
                         final_override: &mut Option<String>,
                         last_partial: &mut String,
                         pending_commits: &mut Vec<String>,
                         pending_partial: &mut Option<String>,
                         injector: &mut SessionInjector,
                         last_ui_emit: &mut Instant,
                         is_finish: bool| {
        for ev in events {
            match ev {
                AsrEvent::Commit(raw) => {
                    let seg = postprocess_text(&raw, &dictionary, &pp_opts);
                    if seg.is_empty() {
                        continue;
                    }
                    log::info!("ASR Commit: \"{seg}\"");
                    pending_commits.push(seg.clone());
                    *pending_partial = None;
                    committed_segments.push(seg);
                    last_partial.clear();
                    flush_pending(pending_commits, pending_partial, injector, is_finish);
                }
                AsrEvent::ReplaceAll(raw) => {
                    let clean = postprocess_text(&raw, &dictionary, &pp_opts);
                    if !clean.is_empty() {
                        *final_override = Some(clean);
                    }
                }
                AsrEvent::Partial { open, tail } => {
                    let joined = match (open.trim(), tail.trim()) {
                        ("", "") => String::new(),
                        (o, "") => o.to_string(),
                        ("", t) => t.to_string(),
                        (o, t) => format!("{o} {t}"),
                    };
                    let clean = postprocess_text(&joined, &dictionary, &pp_opts);
                    if clean != *last_partial {
                        *last_partial = clean.clone();
                        if cfg.streaming_mode == StreamingMode::Progressive {
                            *pending_partial = Some(clean);
                            if is_finish || last_ui_emit.elapsed() >= debounce {
                                flush_pending(pending_commits, pending_partial, injector, is_finish);
                                *last_ui_emit = Instant::now();
                            }
                        }
                    }
                }
                AsrEvent::EndOfTurn { .. } => {}
            }
        }
    };

    while !stop_flag.load(Ordering::Relaxed) {
        if manual_flag.swap(false, Ordering::Relaxed) {
            injector.mark_manual_intervention();
        }
        // Retry any text deferred while Ctrl/Alt/Win was physically held down.
        if !pending_commits.is_empty() || pending_partial.is_some() {
            flush_pending(&mut pending_commits, &mut pending_partial, &mut injector, false);
        }
        let samples = mic.drain_samples();
        if !samples.is_empty()
            && let Ok(evs) = session.push_audio(&samples)
        {
            handle_events(
                evs,
                &mut committed_segments,
                &mut final_override,
                &mut last_partial,
                &mut pending_commits,
                &mut pending_partial,
                &mut injector,
                &mut last_ui_emit,
                false,
            );
        }
        thread::sleep(Duration::from_millis(30));
    }

    // Drain tail audio and finalize session cleanly (skip heavy finish if Esc cancelled immediately).
    let tail_samples = mic.drain_samples();
    mic.stop();

    let cancelled = cancelled_flag.load(Ordering::Relaxed);
    if !cancelled {
        if !tail_samples.is_empty()
            && let Ok(evs) = session.push_audio(&tail_samples)
        {
            handle_events(
                evs,
                &mut committed_segments,
                &mut final_override,
                &mut last_partial,
                &mut pending_commits,
                &mut pending_partial,
                &mut injector,
                &mut last_ui_emit,
                true,
            );
        }
        if let Ok(evs) = session.finish() {
            handle_events(
                evs,
                &mut committed_segments,
                &mut final_override,
                &mut last_partial,
                &mut pending_commits,
                &mut pending_partial,
                &mut injector,
                &mut last_ui_emit,
                true,
            );
        }
        // Wait briefly (up to 150ms) for Ctrl/Alt release after push-to-talk so deferred text flushes cleanly!
        let wait_start = Instant::now();
        while (!pending_commits.is_empty() || pending_partial.is_some())
            && wait_start.elapsed() < Duration::from_millis(250)
        {
            flush_pending(&mut pending_commits, &mut pending_partial, &mut injector, true);
            if !pending_commits.is_empty() || pending_partial.is_some() {
                thread::sleep(Duration::from_millis(15));
            }
        }
    }

    let final_text = final_override
        .unwrap_or_else(|| committed_segments.join(" "))
        .trim()
        .to_string();

    if cfg.streaming_mode == StreamingMode::OnStop && !cancelled && !final_text.is_empty() {
        let _ = injector.lock_committed(&final_text);
    }

    let duration_ms = t_start.elapsed().as_millis() as u64;
    let needs_recovery = injector.window_switched || injector.injection_failed;
    log::info!(
        "Session finished: duration={}ms cancelled={} switched={} inj_failed={} chars={} text=\"{}\"",
        duration_ms,
        cancelled,
        injector.window_switched,
        injector.injection_failed,
        final_text.chars().count(),
        final_text
    );

    if !final_text.is_empty() && !cfg.private_mode {
        if let Ok(store) = storage.lock() {
            let _ = store.add_history(
                &NewHistoryEntry {
                    text: final_text,
                    duration_ms,
                    target_app: target.process_name,
                    window_title: target.window_title,
                    engine: engine.descriptor().id.to_string(),
                    language: cfg.language,
                    needs_recovery,
                    cancelled,
                },
                cfg.history_limit,
            );
        }
    }
}

fn run_diagnostics() {
    println!("=== RoyoVoz v{} — Diagnóstico del PC ===", env!("CARGO_PKG_VERSION"));
    let cfg = AppConfig::load();
    println!("Config: engine={} lang={} hotkey={}", cfg.engine, cfg.language, cfg.hotkey.display_label());
    let mics = royovoz_core::audio::list_microphones();
    println!("Micrófonos detectados ({}): {:?}", mics.len(), mics);
    let levels = Arc::new(AudioLevels::default());
    match MicCapture::start(cfg.microphone.as_deref(), Arc::clone(&levels)) {
        Ok(mic) => {
            println!("Micrófono abierto: '{}' ({} Hz)", mic.device_name, mic.input_sample_rate);
            thread::sleep(Duration::from_millis(800));
            let samples = mic.drain_samples();
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let rms = if samples.is_empty() {
                0.0
            } else {
                (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
            };
            println!("Audio 800ms: {} muestras (16kHz), peak={:.4}, rms={:.4}", samples.len(), peak, rms);
            mic.stop();
        }
        Err(e) => println!("ERROR abriendo micrófono: {e:#}"),
    }
    let rect = royovoz_win::pill_rect_for_window(0, 30.0, 5.2, 2.6);
    println!("Pill rect en monitor activo: {:?}", rect);
    let mm = ModelManager::new(cfg.resolved_models_dir());
    let st = mm.status();
    println!("Modelos: dir={} ready={} total={:.2} MiB", st.dir.display(), st.ready(), st.total_bytes() as f64 / (1024.0 * 1024.0));
    println!("Log: {}", AppConfig::local_data_dir().join("royovoz.log").display());
}
