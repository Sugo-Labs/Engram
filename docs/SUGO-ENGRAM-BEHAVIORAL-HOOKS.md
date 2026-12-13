# SUGO Engram — Behavioral Hooks (OBSOLETO)

> ⚠️ **Documento OBSOLETO.** Describía el protocolo viejo de *behavioral hooks*: doble
> `recall` de arranque (`"Core settings, SLE DNA..."` + recall técnico), embebedor
> `e5-large` y una migración prevista a "Hard Hooks / middleware en puerto 3030".
> Nada de eso es ya vigente.

**Fuente canónica del protocolo de arranque y de los reflejos:**

- [`docs/universal-agent-rules.md`](./universal-agent-rules.md) — semilla del carril PULL (reglas de arranque, agnóstica de cliente).
- [`recursos/adn.json`](../recursos/adn.json) — los reflejos del genoma (adn-021 arranque, adn-022 recall-antes-de-buscar, etc.). El instalador los vuelca a `AGENTS.md` / `GEMINI.md` desde ahí (fuente única, sin drift).

**Arranque vigente:** primera línea = token «🧠 Arrancado y listo» → `get_adn(kind:'reference')` + `get_preferences()` (PULL del genoma; los reflejos ya llegan por su canal). `recall` es **discrecional**, no parte del arranque.

*Conservado solo como nota histórica del protocolo anterior.*
