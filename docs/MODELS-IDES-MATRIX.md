# Matriz: clientes × carril de memoria en SUGO Engram

**Propósito:** referencia rápida de qué carril (PUSH por hooks / PULL vía MCP) usa cada cliente, dónde se cablea y qué inyecta al arranque. Protocolo y parámetros completos: [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md) (no se duplican aquí).

---

## 📊 Matriz

| Cliente | Carril | Se cablea en | Qué inyecta |
| --- | --- | --- | --- |
| **Claude Code** | PUSH | `~/.claude/settings.json` (hooks), vía `engram instalar --apply` | Reflejos del ADN, puntero a las preferencias (las generales entran por el espejo que importa `CLAUDE.md`), handoff y avisos en `SessionStart`; hora, hábitos y pendientes (la lista en el primer mensaje, los parecidos después) en `UserPromptSubmit` (`engram hook user-prompt`), sin recall; pendientes que un commit puede haber cumplido en `PostToolUse` y al acabar el turno en `Stop`; freno de escritura de las capas en `PreToolUse` (ver [PREFERENCIAS-CAPAS.md](PREFERENCIAS-CAPAS.md)) |
| **Antigravity** (app 2.x · fork «Antigravity IDE» 1.107 · extensión VS Code `google.google-antigravity` 1.3.0) con Gemini 3.7/3.8 | PUSH oficial (desde 4.14.0) | `~/.gemini/config/hooks.json`, hooks nativos `SessionStart`, `PreInvocation`, `PostToolUse` y `Stop` (`engram hook antigravity-*`); backend compartido `agy` | Arranque (preferencias generales e índice de capas + avisos + handoff; reflejos solo si el fichero de reglas no los trae) una vez por conversación como `systemMessage` persistente; bloque de turno en la primera llamada de cada turno, con los pendientes en el primer mensaje; toques tras una tool y nota de pendientes tras un commit, por buzón; cierre en `Stop`, que no puede pedir nada: aquí no hay recordatorio de pendientes al acabar el turno. Igual con Gemini que con Claude en el selector |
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

## Si vienes de la 4.x: qué clientes cambia el traslado

`engram relevo` (o el traslado que ofrece `engram instalar --en`) cambia solo las entradas que apuntaban a la 4.x trasladada, con una copia `.bak-<fecha>` al lado de cada fichero:

- **Los cambia solo:** Claude Code (avisos y servidor MCP de usuario, y los `.mcp.json` y avisos de los proyectos que Claude Code conoce), Antigravity, Cursor (`~/.cursor/mcp.json`) y Gemini CLI (`~/.gemini/settings.json`).
- **Solo los detecta** y te da el fragmento exacto para pegar: Claude Desktop, Windsurf, VS Code (el fichero `mcp.json` de usuario) y Codex.
- Una entrada de Claude Code de ámbito local se quita con `claude mcp remove engram --scope local`, ejecutado en esa carpeta.

Si al terminar queda algún cliente usando la 4.x, el traslado lo lista y sale con código 1. Más detalle en el README, sección «Si vienes de la 4.x».

## Cablear a mano un cliente que el instalador no toca

En una instalación limpia, el instalador cablea por completo Claude Code (hooks, línea de estado y servidor MCP) y los hooks de Antigravity; el servidor MCP de Antigravity (`~/.gemini/config/mcp_config.json`), Cursor, Gemini CLI, Claude Desktop, Windsurf, VS Code y Codex los registras tú (el instalador solo te enseña qué hacer, y para VS Code `engram preparar-vscode` lo hace por ti). Registra el servidor en el fichero MCP de tu cliente con la ruta completa del ejecutable instalado (`<carpeta>/bin/engram`, `engram.exe` en Windows; la orden `engram` no queda en el PATH) y reinicia el cliente:

```jsonc
{
  "mcpServers": {          // VS Code usa la clave "servers"; Codex no usa JSON sino [mcp_servers.engram] en su config.toml
    "engram": {
      "command": "RUTA_ABSOLUTA/<carpeta>/bin/engram",
      "args": ["mcp"]
    }
  }
}
```

Después, `engram verificar` comprueba la instalación. Para los clientes de carril PULL, el instalador genera además un `AGENTS.md` con las reglas de cuándo invocar `recall()`.

## 📚 Referencias

- [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md) - protocolo agnóstico de configuración (parámetros, defaults, cómo escribir un adaptador nuevo).
- [docs/DAEMON.md](DAEMON.md) - el demonio como servicio por usuario.
- [docs/daemon-ipc.md](daemon-ipc.md) - contrato IPC del demonio.
- `engram instalar --detectar` - autodetección de cliente y capacidades.
