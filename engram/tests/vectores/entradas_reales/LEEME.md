# Entradas reales de hooks de Claude Code

Entradas estándar que Claude Code 2.1.311 entrega a un hook, capturadas el 2026-12-18.
Un fichero por caso, en una sola línea y sin salto final, tal como llega.

- `pretooluse-write-*` / `posttooluse-write-*`: herramienta Write.
- `pretooluse-edit-*` / `posttooluse-edit-*`: herramienta Edit.
- `*-mcp-engram-*`: herramienta MCP `mcp__engram__list_memories` (solo lectura).
- `subagent-stop.json`: evento SubagentStop.
- Sufijo `principal`: sesión principal. Sufijo `subagente`: dentro de un subagente (traen `agent_id` y `agent_type`).

## Cómo se capturó

Sesión hija `claude -p` con modelo Haiku, solo los ajustes de proyecto (`--setting-sources project`)
y solo el servidor MCP de engram (`--strict-mcp-config`), en una carpeta desechable con hooks
PreToolUse, PostToolUse y SubagentStop que volcaban la entrada estándar con `cat`.
La hija creaba y editaba un fichero, llamaba a la herramienta de engram y lanzaba un subagente que hacía lo mismo.

## Saneado

- Carpeta personal a `C:\Users\usuario` (y `C:/Users/usuario`, `C--Users-usuario`).
- Identificadores de sesión, prompt, agente, tool_use y carpeta de sesión a valores ficticios del mismo formato, coherentes entre ficheros.
- El texto de `tool_response` de engram se sustituye por una memoria ficticia, con la misma estructura.
- Nombres de campo, tipos y forma intactos.
