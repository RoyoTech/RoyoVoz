# RoyoVoz

**Hablar es escribir.**

[![Descargar para Windows (Todo incluido)](https://img.shields.io/badge/Descargar_Windows_x64-RoyoVoz_v0.2.2_(39_MB_Todo_incluido)-000000?style=for-the-badge&logo=windows11&logoColor=white)](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/RoyoVoz-Setup-x64-v0.2.2.exe)
[![Binario Portable](https://img.shields.io/badge/Binario_Portable-royovoz.exe-24292F?style=for-the-badge)](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/royovoz.exe)

**Clic directo (descarga e instala todo listo, incluso sin Internet):** [RoyoVoz-Setup-x64-v0.2.2.exe](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/RoyoVoz-Setup-x64-v0.2.2.exe) · [royovoz.exe](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/royovoz.exe) · [SHA256SUMS.txt](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/SHA256SUMS.txt) · [Releases](https://github.com/RoyoTech/RoyoVoz/releases/latest)

RoyoVoz es una aplicación nativa para **Windows 11**, ligera, privada, gratuita y **100% desarrollada en Rust**, pensada para dictar por voz directamente en cualquier aplicación del PC: **Pi, Codex, OpenCode, Windows Terminal, WhatsApp, navegadores y editores**.

Una alternativa abierta y respetuosa de tu privacidad frente a Wispr Flow y sustancialmente mejor que `Windows + H`.

<p align="center">
  <img src="docs/royovoz-como-funciona.png" alt="Cómo funciona RoyoVoz en 3 pasos sencillos: instala una vez, pulsa Ctrl + Espacio, habla y se escribe solo" width="100%" />
</p>

## Mucho más que Ctrl + Espacio

<p align="center">
  <img src="docs/royovoz-panel-completo.png" alt="Las 4 pestañas de RoyoVoz: Historial, Diccionario, Configuración y Modelos locales" width="100%" />
</p>

| Pestaña | Para qué sirve |
|---|---|
| **Historial** | Conserva tus últimos 100 dictados (configurable) en SQLite local. Permite buscar por texto o aplicación, copiar, fijar los importantes, eliminar, exportar a JSON/TXT y **recuperar** el texto si cambiaste de ventana mientras hablabas. |
| **Diccionario** | Añade nombres propios, marcas, siglas y vocabulario técnico (por ejemplo `royo voz` → `RoyoVoz`, `open code` → `OpenCode`) para que siempre se escriban exactos. |
| **Configuración** | Elige motor ASR intercambiable, idioma (`es`/`en`/`pt`/`it`), modo de inserción (progresivo, por frase o al detener), micrófono, atajo global, sonidos sutiles, **modo privado** (sin historial), protección anti-`Enter` e inicio automático con Windows. |
| **Modelos** | Muestra el estado de los modelos locales (`en-es-it-pt.tzf`, `silero_vad.onnx`, `tinypar.tpar`). Ya vienen incluidos en el instalador para funcionar 100 % sin Internet. |

---

## Características principales

- **Atajo global inteligente** (`Ctrl + Espacio` por defecto, configurable):
  - **Pulsación breve** (`< 300 ms`): activa/desactiva la escucha continua.
  - **Pulsación prolongada** (`>= 300 ms`): *push-to-talk* (escucha mientras mantienes las teclas y detiene al soltar).
  - **`Esc`**: detiene el dictado en cualquier momento.
- **Transcripción progresiva en tiempo real**: el texto aparece mientras hablas, con pausas prolongadas permitidas, puntuación y mayúsculas.
- **Motor local y privado (`TinyASR` INT4)**:
  - Solo **~35 MiB** de descarga (`en-es-it-pt.tzf`), **~45–50 MiB** en RAM, 100% offline tras la descarga inicial.
  - Español (5.74% WER en FLEURS, 8.95% en Common Voice 17), inglés, portugués e italiano.
  - Silero VAD y cabezal de fin de turno integrados.
  - **Sesgo contextual (`ContextGraph`)**: tu diccionario personalizado mejora el reconocimiento de nombres, siglas y vocabulario técnico directamente dentro del decodificador.
- **Arquitectura modular e intercambiable (ACA)**: TinyASR es un adaptador sustituible detrás de los traits `AsrEngine` / `AsrSession`.
- **Respeto absoluto por tu intención y seguridad**:
  - **Nunca reescribe** tus instrucciones con un LLM sin tu permiso.
  - **Nunca envía mensajes ni ejecuta comandos** automáticamente (saltos de línea convertidos a espacio en inserción en vivo).
  - **No borra texto escrito manualmente**: detecta pulsaciones físicas durante el dictado y ancla el búfer de corrección.
  - **No inserta en otra ventana**: si cambias de app mientras dictas, detiene la inserción y marca el texto para recuperarlo desde el historial.
- **Indicador flotante minimalista**:
  - Aproximadamente **3 cm × 0,5 cm** (escalado físicamente por DPI del monitor activo).
  - Cápsula negra con esquinas redondeadas y **ondas blancas reactivas al micrófono real**.
  - Sin textos, botones, logotipos ni cronómetros.
  - Invisible cuando no escucha y **nunca roba el foco** (`WS_EX_NOACTIVATE`).
- **Bandeja del sistema + Panel bajo demanda**:
  - Demonio nativo Win32 ultraligero (sin WebView2, sin Electron).
  - El panel de Historial / Diccionario / Configuración / Modelos (`egui`) solo se ejecuta cuando lo abres y libera toda su memoria al cerrarlo.
- **Historial y diccionario en SQLite local**:
  - Conserva los últimos 100 dictados (configurable); los fijados nunca se borran.
  - Búsqueda, copia, eliminación, fijado, exportación JSON/TXT y recuperación ante fallos.
  - Modo privado que desactiva el registro del historial.
  - **No almacena grabaciones de audio por defecto.**

---

## Instalación (1 clic, todo incluido)

1. Descarga [`RoyoVoz-Setup-x64-v0.2.2.exe`](https://github.com/RoyoTech/RoyoVoz/releases/download/v0.2.2/RoyoVoz-Setup-x64-v0.2.2.exe).
2. Haz doble clic y pulsa **Siguiente → Instalar → Finalizar**.
   - No requiere permisos de administrador.
   - **Ya incluye el modelo de voz** (español, inglés, portugués e italiano): no hay que descargar nada más.
   - Crea el icono en el Escritorio y deja **RoyoVoz siempre activo con Windows** para que **`Ctrl + Espacio`** funcione siempre.
3. Si usas el binario portable (`royovoz.exe`) sin instalador, también puedes descargar los modelos desde la pestaña **Modelos** o con:

```powershell
royovoz.exe --download-models
```

---

## Compilar desde código fuente

Requisitos:
- Windows 10/11 (x64)
- Rust stable (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools (Desktop development with C++)
- Windows 10/11 SDK

```powershell
git clone https://github.com/RoyoTech/RoyoVoz.git
cd RoyoVoz
cargo test --workspace
cargo build --release --workspace
```

El binario queda en `target\release\royovoz.exe`.

### Comandos útiles

```powershell
.\target\release\royovoz.exe                     # Inicia el demonio en la bandeja del sistema
.\target\release\royovoz.exe --panel=history     # Abre el historial
.\target\release\royovoz.exe --panel=dictionary  # Abre el diccionario personalizado
.\target\release\royovoz.exe --panel=settings    # Abre la configuración
.\target\release\royovoz.exe --download-models   # Descarga/verifica los modelos locales
.\target\release\royovoz.exe --bench             # Ejecuta benchmarks reales en tu PC
.\target\release\royovoz.exe --transcribe a.wav  # Transcribe un WAV mono 16 kHz
```

---

## Documentación

- [Arquitectura y auditoría de motores](docs/ARCHITECTURE.md)
- [Benchmarks reales en PC](docs/BENCHMARKS.md)
- [Avisos de terceros y licencias](THIRD_PARTY_NOTICES.md)
- [Guía de contribución](CONTRIBUTING.md)

---

## Licencia

**GNU General Public License v3.0 o posterior (`GPL-3.0-or-later`)** — ver [LICENSE](LICENSE).

RoyoVoz es software libre: puedes estudiarlo, modificarlo, compilarlo y redistribuirlo libremente conforme a la GPL-3.0+. Sin suscripciones, sin telemetría, sin funciones bloqueadas tras pagos.

