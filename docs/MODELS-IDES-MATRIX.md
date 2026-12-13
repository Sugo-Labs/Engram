# Matriz: clientes × carril de memoria en SUGO Engram

**Propósito:** referencia rápida de qué carril (PUSH por hooks / PULL vía MCP) usa cada cliente, dónde se cablea y qué inyecta al arranque. Protocolo y parámetros completos: [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md) (no se duplican aquí).

---

## 📊 Matriz

| Cliente | Carril | Se cablea en | Qué inyecta |
| --- | --- | --- | --- |
| **Claude Code** | PUSH | `~/.claude/settings.json` (hooks), vía `engram instalar --apply` | ADN + preferencias en `SessionStart`; recall inline en `UserPromptSubmit` (`engram hook user-prompt`) |
| **Antigravity** (app 2.x · fork «Antigravity IDE» 1.107 · extensión VS Code `google.google-antigravity` 1.3.0) con Gemini 3.7/3.8 | PUSH oficial (desde 4.14.0) | `~/.gemini/config/hooks.json`, hooks nativos `SessionStart`, `PreInvocation`, `PostToolUse` y `Stop` (`engram hook antigravity-*`); backend compartido `agy` | Arranque (preferencias completas + avisos + pendientes + handoff; reflejos solo si el fichero de reglas no los trae) una vez por conversación como `systemMessage` persistente; bloque de turno en la primera llamada de cada turno; toques tras una tool por buzón; cierre en `Stop`. Igual con Gemini que con Claude en el selector |
| **Antigravity** sin `hooks.json` cableado | PULL de respaldo | El propio `get_adn` (MCP) | El agente decide invocar `get_adn()`/`recall()` explícitamente; ver `docs/HOOK-CONFIG-PROTOCOL.md` |
| **VS Code Agent hooks** (nativos, Preview) | PUSH | `.vscode/hooks.json` (ver plantilla en `extensions/vscode-hooks/hooks.example.json`), comando `engram hook vscode` | `additionalContext` en `SessionStart`/`UserPromptSubmit`, misma lógica que Claude Code, servida por el demonio |
| **Cursor** (1.7+) | PULL puro | Servidor MCP y `AGENTS.md` (lo genera el instalador) | Sin hook propio: la memoria se usa vía MCP explícito (`recall()`/`get_adn()`) |
| **Cualquier cliente MCP agnóstico** | PULL puro | Servidor MCP (`engram mcp`, relé hacia el demonio) | Nada automático; el agente invoca `recall()`/`get_adn()`/`get_preferences()` bajo demanda |

---

## Notas

- **PUSH** = inyección determinista de contexto por el propio hook (el modelo no tiene que acordarse de nada). **PULL** = el agente decide cuándo invocar las tools MCP.
- El demonio (`engram demonio`, compartido por todos los clientes por una tubería local) nunca abre TCP para el canal MCP; `engram mcp` habla por entrada y salida estándar. Ver [daemon-ipc.md](daemon-ipc.md).
- Modelos vigentes: Claude 5 (Fable/Opus/Sonnet) en Claude Code; Gemini 3.7/3.8 en Antigravity.
- Detección de cliente y capacidades: `engram instalar --detectar`.
- Instalador: `engram instalar --apply` genera y fusiona la config de hooks del cliente detectado sin pisar lo existente.

## 📚 Referencias

- [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md) - protocolo agnóstico de configuración (parámetros, defaults, cómo escribir un adaptador nuevo).
- [docs/DAEMON.md](DAEMON.md) - el demonio como servicio por usuario.
- [docs/daemon-ipc.md](daemon-ipc.md) - contrato IPC del demonio.
- `engram instalar --detectar` - autodetección de cliente y capacidades.
