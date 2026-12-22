# Adaptador de hooks nativos de VS Code Agent

Cierra el **memory-in-the-loop** en VS Code (y clientes compatibles con su modelo de
*Agent hooks*, Preview 2026) **inyectando contexto de verdad** vía `additionalContext`,
sin depender de que el modelo se acuerde de invocar `recall`. Es el equivalente nativo
del hook `UserPromptSubmit` de Claude Code.

## Por qué este adaptador y no el middleware

VS Code expone las DOS capacidades que necesita SLE: **(A)** eventos de ciclo de vida y
**(B)** inyección determinista (`hookSpecificOutput.additionalContext`). Cuando un cliente
tiene ambas, el adaptador correcto es un **hook nativo fino** (este), no el middleware
HTTP + extensión (`vscode-miura-bridge`), que se reserva para clientes SIN hooks nativos
o con streams pasivos (p. ej. Antigravity).

Este adaptador NO reimplementa nada: `engram hook vscode` despacha por `hookEventName` a
los mismos eventos que usan los hooks de Claude Code, servidos por el demonio.

## Instalación

1. Copia `hooks.example.json` a una ubicación que VS Code lea (según tu versión/cliente):
   - **Workspace**: `.github/hooks/miura.json`
   - **Usuario**: `~/.copilot/hooks` o `~/.claude/settings.json` (clave `hooks`)
   - **Custom agent**: campo `hooks` en el frontmatter de `.agent.md`
2. Sustituye `<raíz de Engram>` en los dos comandos por la carpeta de tu instalación (la
   orden es `"<raíz de Engram>/bin/engram" hook vscode`; en Windows, `bin/engram.exe`): es
   exactamente la que escribe `engram instalar`.
3. Reinicia / recarga el agente. En el primer turno verás los reflejos del ADN (SessionStart)
   y, en cada prompt, la hora y, cuando toca, los hábitos y los pendientes: la lista del proyecto en el
   primero y los vencidos a su hora (UserPromptSubmit). El corpus no se inyecta: el agente lo consulta con `recall`.

## Contrato (referencia)

- **stdin** (UserPromptSubmit): `{ hookEventName, prompt, cwd, sessionId, ... }`
- **stdin** (SessionStart): `{ hookEventName, source, cwd, sessionId, ... }`
- **stdout** (inyección): `{ "hookSpecificOutput": { "hookEventName": "...", "additionalContext": "..." } }`
- Sin contexto relevante → emite `{}` (no inyecta). Cualquier fallo → `{}` y salida limpia
  (fail-safe: nunca bloquea al agente).

Fuente del contrato: <https://code.visualstudio.com/docs/agent-customization/hooks>
