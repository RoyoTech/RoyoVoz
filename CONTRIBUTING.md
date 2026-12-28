# Contribuir a RoyoVoz

¡Gracias por tu interés en mejorar **RoyoVoz**!

## Principios del proyecto

1. **Privacidad por defecto**: sin telemetría, sin audio persistido por defecto, sin llamadas en la nube no autorizadas.
2. **Intención preservada**: nunca reescribir el texto del usuario con un LLM sin consentimiento explícito.
3. **Seguridad al insertar**: jamás enviar `Enter` automático ni modificar texto escrito manualmente o de otras ventanas.
4. **Capacidades intercambiables (ACA)**: todo motor de reconocimiento debe implementar `AsrEngine` / `AsrSession` en `crates/royovoz-core/src/engine.rs`.
5. **Licencia**: todas las contribuciones se aceptan bajo **GPL-3.0-or-later**.

## Desarrollo local en Windows

Requisitos:
- Rust stable (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools (Desktop development with C++)
- Windows 10/11 SDK

```powershell
# Compilar y ejecutar pruebas
cargo test --workspace

# Compilar en modo release
cargo build --release --workspace

# Ejecutar benchmarks en tu PC
.\target\release\royovoz.exe --bench
```

## Flujo de Pull Requests

1. Abre un issue describiendo el problema o mejora.
2. Crea una rama desde `main`.
3. Asegúrate de que `cargo test --workspace` y `cargo clippy --workspace` pasen sin errores.
4. Nunca incluyas modelos (`.tzf`, `.onnx`, `.tpar`), bases de datos (`.db`), audios ni archivos de configuración personal en tus commits.
5. Describe cómo verificaste el cambio en Windows real (apps probadas, comportamiento del atajo, uso de RAM/CPU si aplica).
