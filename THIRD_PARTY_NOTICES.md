# Avisos de terceros / Third-Party Notices

RoyoVoz se distribuye bajo la licencia **GNU General Public License v3.0 o posterior (GPL-3.0-or-later)**.

## Componentes principales y atribución

### 1. TinyASR
- **Autor / Repositorio:** `dkaraush/tinyasr` — https://github.com/dkaraush/tinyasr
- **Modelos:** `TelegramMessenger/TinyASR` — https://huggingface.co/TelegramMessenger/TinyASR
- **Licencia:** GNU General Public License v3.0 or later (GPL-3.0-or-later)
- **Uso en RoyoVoz:** Motor de reconocimiento de voz local por defecto (streaming + segunda pasada de contexto completo, cuantización INT4, cabezal de fin de turno y bias contextual `ContextGraph` para el diccionario personalizado).
- **Datos de entrenamiento de los modelos upstream:** YODAS v3 (ESPnet, CC BY 3.0) y colaboraciones documentadas en la ficha oficial de `TelegramMessenger/TinyASR`.
- **Nota:** Los pesos de los modelos NO se incluyen en el código fuente del repositorio; se descargan localmente en `%LOCALAPPDATA%\RoyoVoz\models\` durante la configuración inicial (o mediante el instalador).

### 2. Silero VAD
- **Autor / Repositorio:** `snakers4/silero-vad` — https://github.com/snakers4/silero-vad
- **Licencia:** MIT
- **Uso en RoyoVoz:** Detección de actividad vocal integrada a través de TinyASR (`silero_vad.onnx`).

### 3. Referencias arquitectónicas auditadas (sin copia literal)
- **`cjpais/Handy`** (MIT) — https://github.com/cjpais/Handy: referencia sobre manejo serializado de portapapeles y UX de dictado offline en Windows.
- **`abdtriedcoding/wispr-local`**: referencia sobre dictado offline con `cpal` en Windows.
- **`optiummusic/Whisper-Real-Time-Transcription`**: referencia sobre pipeline de dos pasadas (vista previa rápida + segunda pasada de mayor precisión).

### 4. Bibliotecas Rust (todas compatibles con GPL-3.0-or-later)
| Crate | Licencia | Uso |
|---|---|---|
| `cpal` | Apache-2.0 | Captura de audio desde micrófonos Windows (WASAPI) |
| `rusqlite` (bundled SQLite) | MIT (SQLite: dominio público) | Persistencia local de historial y diccionario |
| `windows-sys` | MIT OR Apache-2.0 | API nativa de Windows 11 (hook, SendInput, overlay, tray, DPI, registro) |
| `eframe` / `egui` | MIT OR Apache-2.0 | Panel de configuración, historial y diccionario (se lanza bajo demanda) |
| `serde` / `serde_json` | MIT OR Apache-2.0 | Configuración persistente y exportación |
| `ureq` / `flate2` | MIT OR Apache-2.0 | Descarga inicial y descompresión `.gz` de modelos locales |
| `arboard` | MIT OR Apache-2.0 | Portapapeles (copiar dictados y respaldo opcional de inserción) |
| `chrono` | MIT OR Apache-2.0 | Fechas y marcas de tiempo |
| `dirs` | MIT OR Apache-2.0 | Rutas estándar Windows (`%APPDATA%`, `%LOCALAPPDATA%`) |
| `anyhow` / `thiserror` / `log` | MIT OR Apache-2.0 | Errores y diagnóstico |
