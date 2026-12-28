use eframe::egui;
use royovoz_core::audio::list_microphones;
use royovoz_core::engine_registry::available_engines;
use royovoz_core::{
    AppConfig, DictionaryEntry, HistoryEntry, HistoryStats, HotkeySpec, ModelManager, Storage,
    StreamingMode,
};
use royovoz_win::{ReloadSignal, autostart};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTab {
    History,
    Dictionary,
    Settings,
    Models,
}

impl PanelTab {
    pub fn from_arg(arg: &str) -> Self {
        match arg.to_ascii_lowercase().as_str() {
            "dictionary" | "diccionario" => Self::Dictionary,
            "settings" | "config" | "configuracion" => Self::Settings,
            "models" | "modelos" => Self::Models,
            _ => Self::History,
        }
    }
}

struct DownloadProgress {
    running: bool,
    label: String,
    downloaded: u64,
    total: Option<u64>,
    done: bool,
    error: Option<String>,
}

impl Default for DownloadProgress {
    fn default() -> Self {
        Self {
            running: false,
            label: String::new(),
            downloaded: 0,
            total: None,
            done: false,
            error: None,
        }
    }
}

pub fn run_panel(initial_tab: PanelTab) -> anyhow::Result<()> {
    let icon_rgba = crate::icon::generate_icon_rgba(64);
    let viewport = egui::ViewportBuilder::default()
        .with_title("RoyoVoz — Dictado por voz")
        .with_inner_size([860.0, 620.0])
        .with_min_inner_size([680.0, 480.0])
        .with_icon(Arc::new(egui::IconData {
            rgba: icon_rgba,
            width: 64,
            height: 64,
        }));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "RoyoVoz",
        options,
        Box::new(move |cc| {
            configure_theme(&cc.egui_ctx);
            Ok(Box::new(PanelApp::new(initial_tab)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Error abriendo panel UI: {e}"))
}

fn configure_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = egui::Color32::from_rgb(13, 13, 16);
    visuals.panel_fill = egui::Color32::from_rgb(13, 13, 16);
    visuals.faint_bg_color = egui::Color32::from_rgb(20, 20, 25);
    visuals.extreme_bg_color = egui::Color32::from_rgb(9, 9, 11);
    visuals.selection.bg_fill = egui::Color32::from_rgb(245, 245, 248);
    visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(10, 10, 12));
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(26, 26, 32);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(38, 38, 46);
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(52, 52, 62);
    ctx.set_visuals(visuals);
}

struct PanelApp {
    tab: PanelTab,
    cfg: AppConfig,
    storage: Storage,
    reload_signal: ReloadSignal,

    // History state
    search: String,
    history: Vec<HistoryEntry>,
    stats: HistoryStats,

    // Dictionary state
    dictionary: Vec<DictionaryEntry>,
    new_spoken: String,
    new_replacement: String,
    new_notes: String,

    // Settings state
    microphones: Vec<String>,
    toast: Option<(String, std::time::Instant)>,

    // Models download state
    download: Arc<Mutex<DownloadProgress>>,
}

impl PanelApp {
    fn new(tab: PanelTab) -> Self {
        let mut cfg = AppConfig::load();
        cfg.autostart = autostart::is_enabled();
        let storage = Storage::open(&AppConfig::db_path())
            .unwrap_or_else(|_| Storage::open_in_memory().expect("in-memory sqlite"));
        let history = storage.list_history("", 200).unwrap_or_default();
        let stats = storage.history_stats().unwrap_or_default();
        let dictionary = storage.list_dictionary().unwrap_or_default();
        let microphones = list_microphones();

        Self {
            tab,
            cfg,
            storage,
            reload_signal: ReloadSignal::open_or_create(),
            search: String::new(),
            history,
            stats,
            dictionary,
            new_spoken: String::new(),
            new_replacement: String::new(),
            new_notes: String::new(),
            microphones,
            toast: None,
            download: Arc::new(Mutex::new(DownloadProgress::default())),
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), std::time::Instant::now()));
    }

    fn refresh_history(&mut self) {
        self.history = self.storage.list_history(&self.search, 300).unwrap_or_default();
        self.stats = self.storage.history_stats().unwrap_or_default();
    }

    fn refresh_dictionary(&mut self) {
        self.dictionary = self.storage.list_dictionary().unwrap_or_default();
    }

    fn save_config(&mut self) {
        if let Err(e) = autostart::set_enabled(self.cfg.autostart) {
            self.set_toast(format!("Aviso inicio automático: {e}"));
        }
        match self.cfg.save() {
            Ok(()) => {
                self.reload_signal.notify();
                self.set_toast("Configuración guardada y aplicada en vivo.");
            }
            Err(e) => self.set_toast(format!("Error guardando configuración: {e}")),
        }
    }

    fn copy_text(&mut self, text: &str, msg: &str) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
            Ok(()) => self.set_toast(msg),
            Err(e) => self.set_toast(format!("No se pudo copiar: {e}")),
        }
    }

    fn start_model_download(&mut self) {
        let dir = self.cfg.resolved_models_dir();
        let prog = Arc::clone(&self.download);
        {
            if let Ok(mut g) = prog.lock() {
                if g.running {
                    return;
                }
                g.running = true;
                g.done = false;
                g.error = None;
                g.downloaded = 0;
                g.total = None;
                g.label = "Conectando…".to_string();
            }
        }
        let reload = ReloadSignal::open_or_create();
        thread::spawn(move || {
            let mm = ModelManager::new(dir);
            let p2 = Arc::clone(&prog);
            let res = mm.download_missing(move |label, dl, total| {
                if let Ok(mut g) = p2.lock() {
                    g.label = label.to_string();
                    g.downloaded = dl;
                    g.total = total;
                }
            });
            if let Ok(mut g) = prog.lock() {
                g.running = false;
                match res {
                    Ok(()) => {
                        g.done = true;
                        g.label = "Modelos listos".to_string();
                        reload.notify();
                    }
                    Err(e) => {
                        g.error = Some(e.to_string());
                    }
                }
            }
        });
    }
}

impl eframe::App for PanelApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("royovoz_header").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(
                    egui::RichText::new("RoyoVoz")
                        .strong()
                        .size(20.0)
                        .color(egui::Color32::WHITE),
                );
                ui.label(
                    egui::RichText::new("hablar es escribir")
                        .weak()
                        .size(13.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (badge_text, badge_color) = if self.cfg.private_mode {
                        ("Privado".to_string(), egui::Color32::from_rgb(245, 190, 90))
                    } else {
                        (self.cfg.hotkey.display_label(), egui::Color32::from_rgb(210, 210, 220))
                    };
                    ui.label(egui::RichText::new(badge_text).color(badge_color).small());
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (PanelTab::History, "Historial"),
                    (PanelTab::Dictionary, "Diccionario"),
                    (PanelTab::Settings, "Configuración"),
                    (PanelTab::Models, "Modelos"),
                ] {
                    let selected = self.tab == tab;
                    let btn = egui::Button::new(
                        egui::RichText::new(label)
                            .color(if selected {
                                egui::Color32::from_rgb(10, 10, 12)
                            } else {
                                egui::Color32::from_rgb(215, 215, 222)
                            })
                            .strong(),
                    )
                    .fill(if selected {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_rgb(26, 26, 32)
                    });
                    if ui.add(btn).clicked() {
                        self.tab = tab;
                        if tab == PanelTab::History {
                            self.refresh_history();
                        } else if tab == PanelTab::Dictionary {
                            self.refresh_dictionary();
                        }
                    }
                }
            });
            ui.add_space(6.0);
        });

        if let Some((msg, t0)) = self.toast.clone() {
            if t0.elapsed().as_secs_f32() < 3.5 {
                egui::Panel::bottom("royovoz_toast").show(ui, |ui| {
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(msg).color(egui::Color32::from_rgb(160, 230, 180)).small());
                    ui.add_space(2.0);
                });
            } else {
                self.toast = None;
            }
        }

        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            PanelTab::History => self.draw_history(ui),
            PanelTab::Dictionary => self.draw_dictionary(ui),
            PanelTab::Settings => self.draw_settings(ui),
            PanelTab::Models => self.draw_models(ui),
        });
    }
}

impl PanelApp {
    fn draw_history(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Buscar por texto o aplicación…")
                    .desired_width(300.0),
            );
            if resp.changed() {
                self.refresh_history();
            }
            if ui.button("Actualizar").clicked() {
                self.refresh_history();
            }
            if ui.button("Exportar JSON").clicked() {
                let path = AppConfig::local_data_dir()
                    .join(format!("history_export_{}.json", chrono::Utc::now().format("%Y%m%d_%H%M%S")));
                match self.storage.export_history_json(&path) {
                    Ok(n) => self.set_toast(format!("Exportados {n} dictados a {}", path.display())),
                    Err(e) => self.set_toast(format!("Error exportando JSON: {e}")),
                }
            }
            if ui.button("Exportar TXT").clicked() {
                let path = AppConfig::local_data_dir()
                    .join(format!("history_export_{}.txt", chrono::Utc::now().format("%Y%m%d_%H%M%S")));
                match self.storage.export_history_txt(&path) {
                    Ok(n) => self.set_toast(format!("Exportados {n} dictados a {}", path.display())),
                    Err(e) => self.set_toast(format!("Error exportando TXT: {e}")),
                }
            }
            if ui.button("Limpiar no fijados").clicked() {
                let _ = self.storage.clear_unpinned_history();
                self.refresh_history();
                self.set_toast("Historial no fijado eliminado.");
            }
        });

        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "{} dictados · {} fijados · {} por recuperar · {:.1} min dictados",
                self.stats.total_entries,
                self.stats.pinned_entries,
                self.stats.recovery_entries,
                self.stats.total_duration_ms as f64 / 60_000.0
            ))
            .weak()
            .small(),
        );
        ui.separator();

        if self.history.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(
                        "Aún no hay dictados guardados.\nPulsa Ctrl + Espacio en cualquier aplicación para empezar.",
                    )
                    .weak(),
                );
            });
            return;
        }

        let entries = self.history.clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for e in entries {
                egui::Frame::group(ui.style())
                    .fill(if e.needs_recovery {
                        egui::Color32::from_rgb(44, 30, 18)
                    } else {
                        egui::Color32::from_rgb(20, 20, 25)
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if e.pinned {
                                ui.label(egui::RichText::new("FIJADO").color(egui::Color32::from_rgb(255, 220, 120)).small().strong());
                            }
                            if e.needs_recovery {
                                ui.label(egui::RichText::new("RECUPERAR").color(egui::Color32::from_rgb(255, 165, 90)).small().strong());
                            }
                            if e.cancelled {
                                ui.label(egui::RichText::new("DETENIDO ESC").weak().small());
                            }
                            let meta = format!(
                                "{} · {} · {:.1}s · {}",
                                &e.created_at.chars().take(19).collect::<String>().replace('T', " "),
                                if e.target_app.is_empty() { "App desconocida" } else { &e.target_app },
                                e.duration_ms as f64 / 1000.0,
                                e.engine
                            );
                            ui.label(egui::RichText::new(meta).weak().small());

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Eliminar").clicked() {
                                    let _ = self.storage.delete_history(e.id);
                                    self.refresh_history();
                                }
                                let pin_lbl = if e.pinned { "Desfijar" } else { "Fijar" };
                                if ui.small_button(pin_lbl).clicked() {
                                    let _ = self.storage.toggle_pin(e.id);
                                    self.refresh_history();
                                }
                                if ui.small_button("Copiar").clicked() {
                                    if e.needs_recovery {
                                        let _ = self.storage.clear_recovery(e.id);
                                        self.refresh_history();
                                    }
                                    self.copy_text(&e.text, "Dictado copiado al portapapeles.");
                                }
                            });
                        });
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(&e.text).color(egui::Color32::from_rgb(242, 242, 246)));
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn draw_dictionary(&mut self, ui: &mut egui::Ui) {
        ui.label(
            egui::RichText::new(
                "Añade nombres propios, siglas y vocabulario técnico. RoyoVoz los usa como sesgo contextual en TinyASR y reemplazo determinista exacto.",
            )
            .weak(),
        );
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.new_spoken)
                    .hint_text("Cómo suena / variante (ej. open code)")
                    .desired_width(210.0),
            );
            ui.label("->");
            ui.add(
                egui::TextEdit::singleline(&mut self.new_replacement)
                    .hint_text("Texto exacto (ej. OpenCode)")
                    .desired_width(190.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.new_notes)
                    .hint_text("Nota opcional")
                    .desired_width(160.0),
            );
            if ui.button("Añadir").clicked() {
                match self.storage.upsert_dictionary(
                    &self.new_spoken,
                    &self.new_replacement,
                    &self.new_notes,
                    true,
                ) {
                    Ok(_) => {
                        self.new_spoken.clear();
                        self.new_replacement.clear();
                        self.new_notes.clear();
                        self.refresh_dictionary();
                        self.reload_signal.notify();
                        self.set_toast("Término guardado en el diccionario.");
                    }
                    Err(e) => self.set_toast(format!("No se pudo guardar: {e}")),
                }
            }
        });
        ui.separator();

        let entries = self.dictionary.clone();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for d in entries {
                ui.horizontal(|ui| {
                    let mut enabled = d.enabled;
                    if ui.checkbox(&mut enabled, "").changed() {
                        let _ = self.storage.toggle_dictionary(d.id);
                        self.refresh_dictionary();
                        self.reload_signal.notify();
                    }
                    ui.label(egui::RichText::new(&d.spoken).weak());
                    ui.label("->");
                    ui.label(egui::RichText::new(&d.replacement).strong().color(egui::Color32::WHITE));
                    if !d.notes.is_empty() {
                        ui.label(egui::RichText::new(format!("({})", d.notes)).weak().small());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Eliminar").clicked() {
                            let _ = self.storage.delete_dictionary(d.id);
                            self.refresh_dictionary();
                            self.reload_signal.notify();
                        }
                    });
                });
                ui.add_space(3.0);
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Motor e idioma (ACA intercambiable)");
            ui.add_space(4.0);
            let engines = available_engines();
            egui::ComboBox::from_label("Motor de reconocimiento")
                .selected_text(self.cfg.engine.clone())
                .show_ui(ui, |ui| {
                    for eng in &engines {
                        ui.selectable_value(&mut self.cfg.engine, eng.id.to_string(), eng.label);
                    }
                });
            egui::ComboBox::from_label("Idioma")
                .selected_text(self.cfg.language.clone())
                .show_ui(ui, |ui| {
                    for (code, name) in [
                        ("es", "Español (es)"),
                        ("en", "Inglés (en)"),
                        ("pt", "Portugués (pt)"),
                        ("it", "Italiano (it)"),
                    ] {
                        ui.selectable_value(&mut self.cfg.language, code.to_string(), name);
                    }
                });
            egui::ComboBox::from_label("Modo de inserción")
                .selected_text(match self.cfg.streaming_mode {
                    StreamingMode::Progressive => "Progresivo en tiempo real",
                    StreamingMode::Sentence => "Por frase consolidada",
                    StreamingMode::OnStop => "Al detener el dictado",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.cfg.streaming_mode,
                        StreamingMode::Progressive,
                        "Progresivo en tiempo real (estilo Wispr Flow)",
                    );
                    ui.selectable_value(
                        &mut self.cfg.streaming_mode,
                        StreamingMode::Sentence,
                        "Por frase consolidada (mínimo parpadeo)",
                    );
                    ui.selectable_value(
                        &mut self.cfg.streaming_mode,
                        StreamingMode::OnStop,
                        "Al detener el dictado",
                    );
                });

            ui.add_space(10.0);
            ui.heading("Micrófono y rendimiento");
            let current_mic = self
                .cfg
                .microphone
                .clone()
                .unwrap_or_else(|| "Predeterminado del sistema".to_string());
            egui::ComboBox::from_label("Micrófono")
                .selected_text(current_mic)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cfg.microphone, None, "Predeterminado del sistema");
                    for m in &self.microphones {
                        ui.selectable_value(&mut self.cfg.microphone, Some(m.clone()), m);
                    }
                });
            ui.add(egui::Slider::new(&mut self.cfg.beam_width, 1..=6).text("Precisión 2da pasada (beam)"));
            ui.add(egui::Slider::new(&mut self.cfg.asr_threads, 0..=8).text("Hilos CPU (0 = auto)"));
            ui.checkbox(&mut self.cfg.low_cpu, "Modo bajo consumo de CPU");
            ui.checkbox(
                &mut self.cfg.enable_paragraph_formatter,
                "Formateo de párrafos y puntuación final (tinypar)",
            );
            ui.checkbox(
                &mut self.cfg.dictionary_context_biasing,
                "Bias contextual del diccionario dentro de TinyASR",
            );

            ui.add_space(10.0);
            ui.heading("Atajo global");
            ui.horizontal(|ui| {
                ui.label(format!("Actual: {}", self.cfg.hotkey.display_label()));
                if ui.button("Ctrl + Espacio").clicked() {
                    self.cfg.hotkey = HotkeySpec::default();
                }
                if ui.button("Ctrl + Shift + Espacio").clicked() {
                    self.cfg.hotkey = HotkeySpec {
                        ctrl: true,
                        alt: false,
                        shift: true,
                        win: false,
                        vk: 0x20,
                    };
                }
                if ui.button("Alt + Espacio").clicked() {
                    self.cfg.hotkey = HotkeySpec {
                        ctrl: false,
                        alt: true,
                        shift: false,
                        win: false,
                        vk: 0x20,
                    };
                }
            });
            ui.add(
                egui::Slider::new(&mut self.cfg.tap_threshold_ms, 150..=700)
                    .text("Umbral toque corto / prolongado (ms)"),
            );

            ui.add_space(10.0);
            ui.heading("Seguridad, privacidad e interfaz");
            ui.checkbox(
                &mut self.cfg.replace_newlines_with_space,
                "Evitar envíos accidentales (reemplazar saltos de línea por espacio en vivo)",
            );
            ui.checkbox(&mut self.cfg.sound_cues, "Sonidos sutiles de inicio y término");
            ui.checkbox(
                &mut self.cfg.private_mode,
                "Modo privado (no guardar dictados en historial SQLite)",
            );
            ui.checkbox(&mut self.cfg.autostart, "Iniciar RoyoVoz automáticamente con Windows");
            ui.add(
                egui::Slider::new(&mut self.cfg.history_limit, 20..=1000)
                    .text("Máximo de dictados no fijados en historial"),
            );

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.button(egui::RichText::new("Guardar y aplicar").strong()).clicked() {
                    self.save_config();
                }
                if ui.button("Actualizar micrófonos").clicked() {
                    self.microphones = list_microphones();
                }
            });
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(format!(
                    "Config: {} | SQLite: {}",
                    AppConfig::config_path().display(),
                    AppConfig::db_path().display()
                ))
                .weak()
                .small(),
            );
        });
    }

    fn draw_models(&mut self, ui: &mut egui::Ui) {
        let mm = ModelManager::new(self.cfg.resolved_models_dir());
        let st = mm.status();
        ui.heading("Modelos locales de TinyASR");
        ui.label(egui::RichText::new(format!("Carpeta: {}", st.dir.display())).weak());
        ui.add_space(8.0);

        let row = |ui: &mut egui::Ui, name: &str, ok: bool, bytes: u64, desc: &str| {
            ui.horizontal(|ui| {
                let (badge, color) = if ok {
                    ("OK", egui::Color32::from_rgb(130, 230, 150))
                } else {
                    ("FALTA", egui::Color32::from_rgb(255, 130, 110))
                };
                ui.label(egui::RichText::new(badge).color(color).strong());
                ui.label(egui::RichText::new(name).strong());
                ui.label(egui::RichText::new(format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))).weak());
                ui.label(egui::RichText::new(format!("— {desc}")).weak().small());
            });
        };

        row(ui, "en-es-it-pt.tzf", st.asr_present, st.asr_bytes, "Modelo INT4 español/inglés/portugués/italiano");
        row(ui, "silero_vad.onnx", st.vad_present, st.vad_bytes, "Detección de actividad vocal Silero VAD");
        row(ui, "tinypar.tpar", st.para_present, st.para_bytes, "Formateo de párrafos opcional");
        ui.add_space(10.0);

        let dl_state = self.download.lock().map(|g| (g.running, g.label.clone(), g.downloaded, g.total, g.done, g.error.clone())).unwrap_or((false, String::new(), 0, None, false, None));
        if dl_state.0 {
            ui.label(format!("Descargando {}…", dl_state.1));
            let frac = match dl_state.3 {
                Some(t) if t > 0 => (dl_state.2 as f32 / t as f32).clamp(0.0, 1.0),
                _ => 0.0,
            };
            ui.add(egui::ProgressBar::new(frac).show_percentage());
            ui.ctx().request_repaint();
        } else {
            if !st.ready() || !st.para_present {
                if ui.button("Descargar modelos faltantes (~35 MiB)").clicked() {
                    self.start_model_download();
                }
            } else {
                ui.label(egui::RichText::new("Todos los modelos están listos para uso 100% offline.").color(egui::Color32::from_rgb(130, 230, 150)));
            }
            if let Some(err) = dl_state.5 {
                ui.label(egui::RichText::new(format!("Error: {err}")).color(egui::Color32::from_rgb(255, 120, 110)));
            }
        }

        ui.add_space(14.0);
        ui.separator();
        ui.label(
            egui::RichText::new(
                "RoyoVoz no almacena grabaciones de audio, no envía telemetría y no reescribe tus dictados con LLMs.",
            )
            .weak()
            .small(),
        );
    }
}
