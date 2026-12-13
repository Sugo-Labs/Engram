# Guía de pruebas: SUGO Engram

## Pruebas disponibles

La suite completa del motor y del ejecutable corre con:

```bash
cargo test --workspace
```

Antes de integrar, la integración continua exige además formato y avisos limpios:

```bash
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
```

Las pruebas lentas están marcadas `#[ignore]` con el motivo anotado: las que cargan los modelos reales (necesitan `ENGRAM_PRUEBAS_GGUF` y `ENGRAM_PRUEBAS_GGUF_RERANKER`), las exhaustivas de matemáticas (minutos con todos los hilos) y las mediciones. Se lanzan a mano y por separado, mirando el motivo de cada una, por ejemplo `cargo test --release --test demonio_modelos -- --ignored`.

Para una sola prueba: `cargo test -p engram --test paridad_mcp`. Las pruebas se aíslan del entorno del dueño (carpetas temporales y variables de entorno propias): no tocan tu instalación.

El núcleo de conexión de la extensión de VS Code (`extension/core`) es un paquete de JavaScript y se prueba con el ejecutable de Node, que es lo correcto para ese paquete:

```bash
node --test extension/core/test/*.test.js
```

(Es lo único de este repositorio que sigue requiriendo Node, y solo para desarrollar la extensión.)

---

## Dónde viven las pruebas

| Dónde | Qué prueba |
|-------|-----------|
| `motor/src/**` (módulos `tests`) | Unitarias de cada pieza del motor, junto a su código |
| `motor/tests/` | Integración del motor: almacén, recall, demonio, Colmena, catálogo, modelos |
| `engram/tests/` | El ejecutable de extremo a extremo: órdenes de consola, instalador, actualizador, servidor MCP (`paridad_mcp`), hooks (`paridad_hooks`), demonio |
| `engram/tests/vectores/` | Vectores de entrada y salida de los hooks y del servidor MCP |
| `extension/core/test/` | Núcleo de conexión de la extensión de VS Code |

---

## Cómo extender las pruebas

- Una prueba nueva va **junto al código que prueba** (módulo `tests` del fichero) si es unitaria, o en `motor/tests/` o `engram/tests/` si atraviesa varias piezas.
- Un hook nuevo añade sus casos en `engram/tests/vectores/<nombre>.json` (ver la tabla `HOOKS` en `motor/src/hooks/mod.rs`).
- Una variable de entorno nueva se cataloga en `recursos/env-catalog.json`.
- Una prueba no debe depender de tu corpus ni de tu red: crea su propia base temporal.

---

## Qué comprobar a mano

Para verificar una instalación real, no el código, mira [../TESTING.md](../TESTING.md): `engram verificar`, `engram doctor`, `engram evaluar` y la prueba de conexión desde el chat.
