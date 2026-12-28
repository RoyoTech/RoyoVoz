# Arquitectura de RoyoVoz

> **RoyoVoz: hablar es escribir.**

## 1. Propósito (II) y restricciones (POI)

RoyoVoz es una alternativa libre, nativa, ligera y privada a Wispr Flow para Windows 11, escrita íntegramente en Rust:

- Atajo global configurable (`Ctrl + Espacio` por defecto):
  - **Pulsación breve** (`< 300 ms`): activa/desactiva escucha continua.
  - **Pulsación prolongada** (`>= 300 ms`): push-to-talk (escucha mientras se mantiene pulsado).
  - **`Esc`**: detiene el dictado inmediatamente.
- **Streaming progresivo** mientras el usuario habla, con pausas prolongadas permitidas.
- **Cero reescritura LLM** sin autorización expresa del usuario.
- **Cero envío/ejecución automática**: saltos de línea se convierten en espacio durante la inserción en vivo.
- **Indicador flotante minimalista**: ~3 cm × 0,5 cm (escalado físicamente por DPI del monitor activo), negro con esquinas redondeadas y ondas blancas reactivas al micrófono real, sin texto/botones/logos/cronómetros, oculto en reposo y sin robar foco (`WS_EX_NOACTIVATE`).
- **Privacidad**: SQLite local (100 dictados configurables), modo privado, sin guardar audio por defecto, 100% offline tras descargar el modelo.

## 2. Auditoría de motores ASR y alternativas open source

| Alternativa | Licencia | Tamaño | Streaming | Español (FLEURS WER) | Veredicto |
|---|---|---|---|---|---|
| **TinyASR** (`dkaraush/tinyasr` v0.1.0 en crates.io) | GPL-3.0-or-later | **30.7 MiB** (`en-es-it-pt.tzf.gz`) | **Nativo** (Zipformer2 + 2da pasada + Silero VAD + EOU) | **5.74%** (CV17: 8.95%) | **Adoptado como motor por defecto** (`engine-tinyasr`; diccionario determinista activo y bias `ContextGraph` listo para habilitarse en `tinyasr >= 0.2`) |
| `whisper-rs` (`whisper.cpp`) | MIT | 78–1500 MiB | Solo por ventanas (no nativo) | Base 10.7% / Small 3.3% / Turbo 3.2% | Candidato futuro opcional como motor intercambiable |
| `transcribe-rs` / `Handy` | MIT | Depende del backend | Batch por defecto en Windows | Depende del modelo | Buena referencia de UX/portapapeles; no aporta streaming ligero en español como TinyASR |
| `Apple Dictation` / `MLKit` | Propietarios | 50–540 MiB | No aplicables a Windows | 7.60% / 7.44% | Superados por TinyASR en precisión/peso y no portables |

**Decisión de licencia:** RoyoVoz adopta **GPL-3.0-or-later**, plenamente compatible con TinyASR (`GPL-3.0-or-later`), Silero VAD (`MIT`) y todas las dependencias Rust (`MIT` / `Apache-2.0`).

## 3. Mapa de capacidades adaptativas (ACA)

```
crates/
├── royovoz-core/     # Contratos estables y lógica agnóstica de plataforma
│   ├── engine.rs          -> Traits `AsrEngine` y `AsrSession` (intercambiables)
│   ├── engine_tinyasr.rs  -> Adaptador TinyASR (detrás de feature `engine-tinyasr`)
│   ├── engine_mock.rs     -> Motor determinista para pruebas unitarias y E2E
│   ├── engine_registry.rs -> Selección del motor por configuración (`tinyasr`, `mock`)
│   ├── audio.rs           -> Captura cpal (16 kHz mono) + niveles de onda en tiempo real
│   ├── models.rs          -> Gestión y descarga de modelos (`%LOCALAPPDATA%\RoyoVoz\models`)
│   ├── postprocess.rs     -> Diccionario determinista + limpieza segura + guard de saltos de línea
│   ├── diff.rs            -> Diff Unicode por prefijo común más largo (LCP) para correcciones seguras
│   ├── storage.rs         -> SQLite (historial, fijados, búsqueda, exportación, recuperación, diccionario)
│   ├── config.rs          -> Configuración JSON en `%APPDATA%\RoyoVoz\config.json`
│   └── controller.rs      -> Máquina de estados (Idle / Listening / Stopping) y lógica tap/hold
├── royovoz-win/      # Integración nativa Windows 11 (sin WebView2, sin Electron)
│   ├── hotkey.rs          -> `WH_KEYBOARD_LL`: Ctrl+Espacio (tap/hold), Esc, detección de escritura manual
│   ├── injector.rs        -> `HWND` lock + `KEYEVENTF_UNICODE` + `VK_BACK` acotado + guard de ventana
│   ├── overlay.rs         -> Ventana layered ARGB (~30 mm × 5 mm), `WS_EX_NOACTIVATE`, 60 fps reales
│   ├── tray.rs            -> `Shell_NotifyIconW` + menú contextual nativo
│   ├── sound.rs           -> Tonos PCM sintetizados opcionales (`PlaySoundW`)
│   ├── autostart.rs       -> `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
│   ├── ipc.rs             -> Mutex de instancia única + eventos nombrados para recarga en vivo
│   └── window_info.rs     -> HWND activo, ejecutable destino, título, monitor y DPI físico
└── royovoz-app/      # Ejecutable único `royovoz.exe`
    ├── main.rs            -> Modo demonio (bajo consumo), `--panel` (UI bajo demanda), `--bench`
    ├── panel.rs           -> UI minimalista en `egui` (se cierra al 100% liberando RAM/GPU)
    ├── icon.rs            -> Icono procedural minimalista de RoyoVoz
    └── bench.rs           -> Arnés de benchmarks reales (latencia, RTF, CPU, RAM, seguridad diff)
```

## 4. Invariantes de seguridad de inserción

1. **Bloqueo de ventana (`target_hwnd`)**: antes de cada lote de corrección o inserción se verifica `GetForegroundWindow() == target_hwnd`. Si el usuario cambió de ventana, RoyoVoz **no envía teclas** a la nueva ventana y marca el dictado como recuperable en el historial.
2. **Protección de escritura manual**: el hook `WH_KEYBOARD_LL` ignora eventos inyectados (`LLKHF_INJECTED`) y detecta teclas físicas de edición o navegación durante el dictado. Si el usuario escribe o mueve el cursor, el búfer de reconciliación se ancla (`freeze`) para **nunca borrar texto manual**.
3. **Retrocesos acotados**: `VK_BACK` solo puede retroceder dentro del fragmento *abierto* (no consolidado) que RoyoVoz insertó.
4. **Sin auto-envío**: `\r` y `\n` se transforman en espacios durante la inserción en vivo.
5. **Reconstrucción separada de UI**: el demonio en reposo no carga OpenGL ni WebView2. El panel `egui` corre como subproceso bajo demanda (`royovoz.exe --panel`) y libera el 100% de su memoria al cerrarse.
