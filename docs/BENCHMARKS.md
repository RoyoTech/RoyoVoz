# Benchmarks reales de RoyoVoz en PC

Mediciones ejecutadas directamente sobre hardware real con el binario compilado en `--release` (`target\release\royovoz.exe`).

## Entorno de prueba

- **SO:** Microsoft Windows 11 Home Single Language (Build 26200, x64)
- **CPU:** AMD Ryzen 7 7730U with Radeon Graphics (16 hilos lógicos)
- **RAM:** 15,4 GiB
- **Rust:** `1.97.1` (`stable-x86_64-pc-windows-msvc`, MSVC `14.44.35207`)
- **Motor:** `tinyasr 0.1.0` (`en-es-it-pt.tzf` + `silero_vad.onnx` + `tinypar.tpar`)
- **Configuración:** `language = "es"`, `threads = 4`, `beam_width = 4`

## Resultados de rendimiento y huella

| Métrica | Valor medido |
|---|---|
| Tamaño del ejecutable (`royovoz.exe`) | **16,24 MB** |
| Tamaño del instalador (`RoyoVoz-Setup-x64-v0.1.0.exe`, LZMA2) | **7,49 MB** |
| Tamaño de modelos en disco (descomprimidos) | **38,09 MiB** (`en-es-it-pt.tzf` 35,2 MiB + `silero_vad.onnx` 2,1 MiB + `tinypar.tpar` 0,77 MiB) |
| RAM inicial del proceso (sin modelo) | **11,93 MiB** |
| Tiempo de carga del modelo desde disco | **238,1 ms** |
| RAM con modelo cargado en memoria | **65,75 MiB** (delta +53,82 MiB) |
| RAM tras sesión completa de streaming + 2da pasada | **71,78 MiB** |
| **RAM en vivo del demonio en reposo** (modelo + VAD + tray + overlay + hook + SQLite) | **67,10 MiB** (7 hilos, `0,203 s` CPU de arranque) |
| Streaming 10 s (250 bloques de 40 ms) | total **345,9 ms** · media **1,38 ms/bloque** · pico **27,86 ms/bloque** |
| Finalización de 2da pasada (contexto completo) | **128,4 ms** |
| Factor tiempo real (RTF) en prueba de streaming | **0,0474 (21,1× tiempo real)** |
| Autocomprobación diff/diccionario/SQLite | **OK (2,18 ms)** |
| Sustitución de motor (ACA → `mock`) | **OK** |

## Pruebas de transcripción con audio real (16 kHz mono WAV)

Clips sintetizados localmente mediante voces nativas de Windows (`System.Speech.Synthesis`, sin usar Internet):

| Clip | Voz | Duración | Tiempo total (inc. carga) | Velocidad | Texto esperado | Salida de TinyASR |
|---|---|---|---|---|---|---|
| `test_es_latam.wav` | `Microsoft Sabina` (`es-MX`) | 8,82 s | 2685,2 ms | **3,3× RT** | *"Hola, necesito que revises el repositorio en Rust, arregles el error de compilación y ejecutes todas las pruebas antes de hacer commit."* | *"Hola, necesito que revises el repositorio en Rust. Arreglés el error de compilación y ejecutes todas las pruebas antes de hacer Kemet."* |
| `test_es_pausa.wav` | `Microsoft Helena` (`es-ES`) | 8,88 s | 1644,1 ms | **5,4× RT** | *"Buenas tardes. ¿Podemos revisar el informe mañana temprano? Quiero confirmar que todo funciona bien sin conexión a internet."* | *"Buenas tardes. Podemos revisar el informe mañana temprano. Quiero confirmar que todo funciona bien sin conexión a internet."* |
| `test_en_tech.wav` *(con `language=es` forzado)* | `Microsoft Zira` (`en-US`) | 8,03 s | 2628,8 ms | **3,1× RT** | *"Please inspect the Rust workspace, run all unit tests, and verify memory usage stays below sixty megabytes."* | *"Run all unit tests, and verify Memory un Usags below 60 megabytes."* |

### Observaciones honestas

- **Excelente precisión en español** incluso con voces robóticas TTS (100% de las palabras en `test_es_pausa.wav` y reconocimiento correcto de **`Rust`** en `test_es_latam.wav`).
- Los términos técnicos en inglés pronunciados en español (como `commit` -> `Kemet`) demuestran por qué el diccionario personalizado y el futuro sesgo contextual (`tinyasr >= 0.2`) son clave.
- En el test `test_en_tech.wav` se dejó deliberadamente `language = "es"` para comprobar comportamiento cruzado; para inglés se recomienda cambiar `language = "en"` en Configuración.
- El test con voz humana real (español chileno), apps interactivas (Pi, OpenCode, Codex, WhatsApp, Chrome) y comportamiento físico del atajo `Ctrl + Espacio` requiere validación manual interactiva del propietario.
- **Reproducibilidad:** ejecuta `.\target\release\royovoz.exe --bench` y `.\target\release\royovoz.exe --transcribe <archivo.wav>`.
