# SUGO Engram: inicio rápido

**Tiempo:** 5-15 minutos (la mayor parte es la descarga única de los modelos).
**Requisitos:** ninguno más que el ejecutable `engram`. Sin Node, sin npm, sin compiladores.

---

## Paso 1: instalar

### Con la extensión de VS Code (recomendado)

Instala la extensión **SUGO Engram** y pulsa **«Instalar SUGO Engram…»** en la vista *Estado*. La extensión lleva el motor dentro y abre una terminal a la vista con la instalación.

### Con el ejecutable suelto

Descarga el ejecutable de tu plataforma desde la página de Releases y, desde una terminal:

```bash
engram instalar --ruta-por-defecto      # imprime la carpeta que sugiere para tu sistema
engram instalar --en <carpeta> --apply  # crea la instalación, cablea los clientes y prepara el modelo
```

Sin `--apply` solo se enseña el plan y no se escribe nada. Con `--en`, el ejecutable se copia a `<carpeta>/bin/`, cablea los clientes que encuentra, crea la base de datos y descarga el modelo (`--sin-modelo` lo salta; después se puede bajar con `engram preparar`). Repetirla no rompe nada.

Si vienes de una instalación 4.x (cualquier versión), `engram instalar --en` la detecta y te pregunta si traslada tu corpus, tus modelos y tu configuración a la instalación nueva sin escribir en la de Node (`--trasladar`, `--trasladar-desde <carpeta>` y `--sin-trasladar` responden de antemano). Si respondes que no, puedes hacerlo después a mano con `engram relevo --desde <carpeta de la 4.x>` (más `--en <carpeta de la 5.0>` si no está en la ruta por defecto) mientras la instalación nueva siga sin memorias; mira `engram relevo --help`. El traslado copia y no escribe en la carpeta de la 4.x, que es tu vuelta atrás; lo único que cambia en ella es lo que su propio demonio hace al cerrarse, como en cualquier apagado: tus clientes quedan apuntando a la 5.0 y el instalador deja una copia `.bak-<fecha>` de cada configuración que cambia; la vuelta a la 4.x está explicada en la sección «Volver a la 4.x» del [README](../README.md). **Cierra todos tus clientes (Claude Code, Antigravity, Cursor, VS Code…) antes de trasladar**: si queda alguno de la 4.x abierto, `engram relevo --apply` no empieza (sale con código 3); si ya los has cerrado y quedan procesos huérfanos, repite con `--cerrar-clientes`. Para ver antes el plan completo del traslado, ejecuta `engram relevo` sin `--apply`. Una 4.x no se actualiza a la 5.0 con `npm run upgrade` (falla, sin romper nada): el paso es descargar el ejecutable de la 5.0. Códigos de salida y casos especiales, en el README («Si vienes de la 4.x»).

---

## Paso 2: según tu cliente

Tras instalar, **reinicia tu cliente** para que cargue los hooks y el servidor MCP nuevos.

### Claude Code

El instalador cablea los hooks y la línea de estado en `~/.claude/settings.json` y registra el servidor MCP. Abre Claude Code y escribe un mensaje: la memoria entra sola (carril PUSH).

### Antigravity

El instalador cablea los hooks nativos en `~/.gemini/config/hooks.json` (`SessionStart`, `PreInvocation`, `PostToolUse` y `Stop`), comunes a sus superficies (CLI, app de escritorio e IDE). Abre Antigravity y escribe un mensaje. Sin esos hooks cableados, el cliente cae al carril PULL por MCP.

### VS Code (Agent hooks, Preview)

`engram preparar-vscode` registra el servidor MCP en `<raíz>/.vscode/settings.json` (con copia previa). Para la inyección determinista, toma como base la plantilla `extensions/vscode-hooks/hooks.example.json`, ponla donde tu VS Code lea hooks y sustituye su comando por `<carpeta>/bin/engram hook vscode`.

### Cursor, Gemini CLI y cualquier cliente MCP

Son clientes de carril PULL: añade el servidor a su fichero de configuración MCP, con la ruta absoluta de tu instalación:

```jsonc
{
  "mcpServers": {
    "engram": {
      "command": "RUTA_ABSOLUTA/<carpeta>/bin/engram",   // engram.exe en Windows
      "args": ["mcp"]
    }
  }
}
```

No hace falta bloque `env`: Engram no necesita secretos.

---

## Paso 3: comprobar que funciona

```bash
engram verificar     # autodiagnóstico: veredicto verde o rojo (sale con error si un cliente sigue arrancando la 4.x)
engram doctor        # versión, modelo, GPU, dispositivo y estado del corpus
```

Y desde el cliente, pregunta algo que dependa de memoria previa:

```
¿Cuál fue la última decisión arquitectónica que tomamos?
```

Si funciona, el asistente responde con lo que recuerda de sesiones anteriores. Si no, mira el apartado de problemas.

---

## Resumen por cliente

| Cliente | Carril | Qué hay que hacer |
|---------|--------|-------------------|
| Claude Code | PUSH | `engram instalar --en <carpeta> --apply` y reiniciar |
| Antigravity | PUSH | `engram instalar --en <carpeta> --apply` y reiniciar |
| VS Code | PUSH | `engram instalar --en <carpeta> --apply` + `engram preparar-vscode` + plantilla de hooks |
| Cursor, Gemini CLI, otros MCP | PULL | `engram instalar --en <carpeta> --apply` + registrar `bin/engram mcp` a mano |

---

## Resolución de problemas

### El instalador no detecta mi cliente

```bash
engram instalar --detectar --verbose   # qué cliente cree que es y por qué
```

Si tu cliente no aparece, mira la matriz de [MODELS-IDES-MATRIX.md](MODELS-IDES-MATRIX.md) y las reglas de arranque del carril PULL en [universal-agent-rules.md](universal-agent-rules.md).

### El asistente no recuerda nada

1. ¿La instalación está sana? `engram verificar` y `engram doctor`.
2. ¿Responde el demonio? `engram servicio status`. Si no, el siguiente cliente que lo necesite lo levanta; también puedes arrancarlo con `engram servicio start`.
3. ¿Hay memorias en el corpus? `engram almacen estado` (esquema, tamaños y memorias) o `engram buscar "algo que sepas que guardaste"`.
4. Reinicia tu cliente: es él quien lanza `bin/engram mcp` y los hooks.
5. Si sigue sin entrar nada, lee [MCP-TROUBLESHOOTING.md](MCP-TROUBLESHOOTING.md).

### Quiero deshacerlo

`engram desinstalar` enseña qué quitaría y `engram desinstalar --apply` lo hace, tocando solo lo nuestro. Tus datos no se borran salvo con `--borrar-datos`, que antes te enseña qué se pierde y te pide escribir «borrar» (sin terminal, añade `--confirmo-borrar-datos`).

---

## Documentación

| Recurso | Para qué |
|---------|----------|
| [MODELS-IDES-MATRIX.md](MODELS-IDES-MATRIX.md) | Qué carril usa cada cliente |
| [universal-agent-rules.md](universal-agent-rules.md) | Reglas de arranque (carril PULL) |
| [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md) | Parámetros avanzados de los hooks |
| [DAEMON.md](DAEMON.md) | El demonio como servicio por usuario |
| [../README.md](../README.md) | Visión general de Engram |
