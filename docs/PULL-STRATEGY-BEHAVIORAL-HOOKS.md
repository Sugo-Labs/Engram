# Estrategia PULL: Memory-in-the-Loop sin inyección de cliente (resumen + redirección)

El **concepto sigue vigente**: en clientes que **no** inyectan contexto automáticamente
(Cursor, Cline, Ollama…, o Antigravity sin sus hooks cableados), la memoria funciona en
modo **PULL** — el agente invoca las tools él mismo, guiado por los reflejos del genoma. En
Claude Code y en Antigravity con hooks, en cambio, el hook `SessionStart` hace el **PUSH**
(inyecta los reflejos; en Antigravity, solo si su fichero de reglas no los trae ya). Mismo bloque en ambos
carriles, sin drift, porque sale de una sola fuente.

> ⚠️ El **protocolo concreto** que este documento describía (doble `recall` de arranque,
> `threshold` 0.78, embebedor `e5-large`, middleware en puerto 3030) está **OBSOLETO**.

**Fuente canónica única:**

- [`docs/universal-agent-rules.md`](./universal-agent-rules.md) — reglas de arranque del carril PULL (agnósticas de cliente).
- [`recursos/adn.json`](../recursos/adn.json) — los reflejos del genoma, volcados a `AGENTS.md` / `GEMINI.md` por el instalador.

**Arranque vigente:** token «🧠 Arrancado y listo» → `get_adn(kind:'reference')` + `get_preferences()`; `recall` discrecional.

*Conservado como redirección; el detalle del PUSH vs PULL por cliente vive en [`docs/MODELS-IDES-MATRIX.md`](./MODELS-IDES-MATRIX.md).*
