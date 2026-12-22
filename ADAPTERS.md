# Adaptadores: traducción de eventos por cliente

Este documento explica el **reparto de responsabilidades** entre el adaptador (lo que lanza cada cliente), el demonio (la lógica) y el núcleo (base de datos y algoritmos). El contrato exacto de cada evento (entrada, salida, cerrojos, opt-outs) está en [docs/HOOK-CONFIG-PROTOCOL.md](docs/HOOK-CONFIG-PROTOCOL.md); en última instancia, manda el código de [`motor/src/hooks/`](motor/src/hooks/).

## Contenido

1. [Motivación](#motivación)
2. [Arquitectura](#arquitectura)
3. [Eventos canónicos](#eventos-canónicos)
4. [Cada cliente](#cada-cliente)
5. [Principios de diseño](#principios-de-diseño)
6. [Añadir un cliente nuevo](#añadir-un-cliente-nuevo)
7. [Problemas frecuentes](#problemas-frecuentes)

---

## Motivación

Si cada cliente llevara su propia copia de la lógica (parseo, ADN, preferencias, recall, cerrojos, formato), un fallo en una regla habría que arreglarlo en N sitios y dos clientes distintos acabarían colisionando en los cerrojos y los registros. La solución es separar:

- **Adaptador**: solo traduce el protocolo del cliente (su entrada y su salida). Sin lógica de negocio.
- **Lógica del evento**: agnóstica del cliente; corre en el demonio y la comparten todos los clientes.
- **Núcleo**: base de datos, modelos y algoritmos de recall; no cambia por añadir un cliente.

---

## Arquitectura

```text
1. El cliente dispara un evento nativo
   (Claude Code "UserPromptSubmit", Antigravity "PreInvocation", ...)
        │
        ▼
2. ADAPTADOR: `engram hook <nombre>`
   - lee la entrada estándar en el formato nativo del cliente
   - se la pasa al demonio
   - escribe en la salida estándar, en el formato nativo, lo que el demonio devuelve
   (nunca contiene lógica de negocio; si el demonio no responde, calla y sale con 0)
        │
        ▼
3. DEMONIO (`engram demonio`): lógica del evento, agnóstica del cliente
   - sesiones, taps, arranque, bloque de turno, cosecha
        │
        ▼
4. NÚCLEO: recall (embebedor, KNN, reranker) y base SQLite
```

Un hook jamás rompe al cliente: ante cualquier fallo interno calla (o avisa por la salida de errores) y sale con 0. El único código distinto de 0 es el de un nombre de hook desconocido, que es un error de quien invoca, no del cliente. Algunos hooks (por ejemplo `stop`) no necesitan ni demonio ni base de datos.

### Formato de salida por cliente

El adaptador emite en el formato nativo del cliente:

- **Claude Code**: `{ "decision": "block", "reason": "..." }` para forzar el turno de cierre; `{ "hookSpecificOutput": { "hookEventName": "...", "additionalContext": "..." } }` para inyectar contexto; `{}` para no hacer nada.
- **Antigravity**: `{ "injectSteps": [{ "systemMessage": { "systemMessage": "..." } }] }` (arranque), `{ "injectSteps": [{ "ephemeralMessage": "..." }] }` (turno). Su `Stop` nunca pide continuar: responde siempre `{}`.
- **VS Code**: `{ "hookSpecificOutput": { "hookEventName": "...", "additionalContext": "..." } }`.

---

## Eventos canónicos

### 1. Arranque de sesión

- **Cuándo**: la primera invocación de la sesión (una sola vez por sesión).
- **Qué hace**: inyecta los reflejos del ADN, las preferencias del usuario, las pendientes, el handoff vivo y los avisos de arranque que quepan.
- **Garantía**: el primer turno inyecta el arranque; los siguientes no lo repiten (se deduplica contra la tabla de sesiones, y se vuelve a sembrar tras una compactación).
- **Hooks**: `session-start` (Claude Code), `antigravity-session` (Antigravity), `vscode` (VS Code).

### 2. Envío de un prompt

- **Cuándo**: el usuario envía un prompt, en CADA turno.
- **Qué hace**: consciencia temporal, taps (recall antes de investigar, captura en caliente), canario y bloque de turno. La memoria no se vuelca entera: el agente decide cuándo hacer `recall` vía MCP, lo que evita el «recall spam».
- **Hooks**: `user-prompt` (Claude Code), `antigravity-pre` (Antigravity), `vscode` (VS Code).

### 3. Cierre de turno

- **Cuándo**: el agente termina de generar una respuesta.
- **Qué hace**: decide si hay materia para un turno extra de mantenimiento interno (`mark_useful` y `remember`) y, si la hay, bloquea el cierre para que el agente la evalúe en silencio. Un turno estéril cierra libre. Solo lo hace Claude Code.
- **Hooks**: `stop` (Claude Code) y `antigravity-stop` (Antigravity), que NO bloquea nunca: su host rechaza la respuesta vacía y cada continuación forzada costaría una invocación completa del modelo, así que solo anota una línea de telemetría en el registro del canario y cierra libre.
- **Anti-bucle**: sin él, evaluar siempre forzaría otra continuación que forzaría otra evaluación, sin fin. Claude Code manda `stop_hook_active: true` en la continuación forzada, y entonces el cierre es libre. Tampoco evalúa dos veces lo mismo: tras bloquear, guarda por sesión la huella del turno y sus señales de lección, y un cierre con la misma huella (por ejemplo, el que llega solo porque un subagente entregó su informe) sale libre. La sonda de lección lee solo lo que el asistente escribe como respuesta: ni el texto del usuario ni los encargos a subagentes. Además hay un cerrojo de frecuencia por máquina (ventana de 600 s por defecto, `ENGRAM_STOP_HOOK_INTERVAL_SECS`) que solo saltan los bloques urgentes (lección sin capturar o despedida del usuario).

---

## Cada cliente

El cableado lo escribe `engram instalar --apply`. Los contratos completos están en [docs/HOOK-CONFIG-PROTOCOL.md](docs/HOOK-CONFIG-PROTOCOL.md).

### Claude Code

| Propiedad | Valor |
|-----------|-------|
| Mecanismo | Hooks en `~/.claude/settings.json` |
| Entrada | JSON por la entrada estándar |
| Salida | JSON por la salida estándar, que el cliente inyecta como contexto |
| Ciclo de vida | Cada evento es un proceso nuevo |
| Eventos | 11, más `StopFailure` y un segundo hook en `Stop` con el toque en el hombro (tabla en el protocolo) |

Cada comando es `"<raíz>/bin/engram" hook <nombre>` con su propio timeout (por ejemplo 30 s para `session-start`, 15 s para `user-prompt`, 5 s para los taps de herramienta). `engram statusline` es la línea de estado de coste de contexto.

### Antigravity

| Propiedad | Valor |
|-----------|-------|
| Superficies | CLI, app de escritorio 2.x e IDE o extensión de VS Code, sobre un mismo backend |
| Eventos cableados | `SessionStart`, `PreInvocation`, `PostToolUse`, `Stop` |
| Mecanismo | `~/.gemini/config/hooks.json`, compartido por las tres superficies |
| Entrada | JSON camelCase por la entrada estándar |
| Salida | UN solo JSON por la salida estándar |
| Sesión | Por `conversationId` |

`PostToolUse` no puede inyectar: deja el toque en un buzón efímero y lo recoge el `PreInvocation` siguiente. `PostInvocation` no se cablea a propósito (dispararía por cada llamada al modelo). Reciben lo mismo con cualquier modelo del selector, Gemini o Claude. Detalle y reglas para tocar estos adaptadores en el protocolo.

### VS Code (Agent hooks, Preview)

Un solo comando, `engram hook vscode`, atiende `SessionStart` y `UserPromptSubmit` con la misma lógica que Claude Code. Plantilla de cableado en `extensions/vscode-hooks/hooks.example.json`.

### Cursor y otros clientes MCP

Sin hooks nativos: carril PULL. El agente invoca `recall()`, `get_adn()` y `get_preferences()` por MCP (`engram mcp`). Ver [docs/MODELS-IDES-MATRIX.md](docs/MODELS-IDES-MATRIX.md).

---

## Principios de diseño

1. **Fail-safe: nunca bloquear al usuario.** Un hook que falla calla y sale con 0; sin transcript analizable el `Stop` asume que hay materia (mejor pecar de seguro), pero un fallo interno no rompe el turno.
2. **Plazo propio.** El hook se impone un tiempo máximo menor que el del cliente, para que la respuesta la emitamos nosotros y no un proceso muerto a media frase.
3. **Una sola respuesta.** Un solo JSON por la salida estándar y salida inmediata; dos objetos rompen el contrato con el cliente.
4. **Sin lógica en el adaptador.** Si algo necesita más que traducir, es una regla del demonio con un solo dueño.
5. **Estado en disco, no en memoria.** Cada hook es un proceso nuevo; lo único que comparten son los cerrojos y buzones efímeros (en la carpeta temporal, con nombre derivado de una clave lógica) y el demonio.

---

## Añadir un cliente nuevo

1. **Documenta su protocolo nativo**: eventos disponibles, formato de entrada y de salida, cómo inyecta contexto y qué hace con los códigos de salida.
2. **Escribe la cáscara y la lógica en Rust**, en `motor/src/hooks/`: una función `fn(&mut Contexto, &str) -> Resultado` apoyada en el esqueleto común (vacío o no JSON dan `{}`, un error interno da aviso y `{}`), y una fila en la tabla `HOOKS` de `motor/src/hooks/mod.rs`. La lógica del evento se sirve desde el demonio; no la repitas en el adaptador.
3. **Registra el cableado** en el instalador (`motor/src/instalador/`), de forma idempotente: reinstalar no debe duplicar entradas ni tocar hooks de otras herramientas.
4. **Añade sus pruebas** (`engram/tests/vectores/<nombre>.json`) y pásalas con `cargo test --workspace`.
5. **Regla de oro**: el adaptador no tiene lógica de negocio. Solo traduce.

---

## Problemas frecuentes

### El hook no se ejecuta

1. Comprueba el cableado: `engram verificar` y la herramienta `health`.
2. Reinicia el cliente: carga los hooks al arrancar.
3. Mira el comando que escribió el instalador en la configuración del cliente (`~/.claude/settings.json` o `~/.gemini/config/hooks.json`): debe apuntar a tu `bin/engram`. En Antigravity, una instalación en una ruta con espacios no se puede cablear (el host no admite comillas en el comando).

### El hook falla en silencio

Ejecútalo a mano con una entrada de ejemplo y mira la salida de errores:

```bash
echo '{"hook_event_name":"UserPromptSubmit","prompt":"hola"}' | engram hook user-prompt
echo $?   # debe ser 0 siempre, salvo nombre de hook desconocido
```

Un nombre desconocido sale con 1 y lista los hooks disponibles. Si el demonio no responde, el hook calla con un aviso por la salida de errores: comprueba `engram servicio status` y `data/daemon.log`.

### No inyecta nada

- ¿Es el primer turno? El arranque se inyecta una sola vez por sesión.
- ¿Responde el demonio? `engram servicio status`.
- ¿Está `ENGRAM_DAEMON=0`? Apaga todo el circuito.
- ¿Hay memorias? `engram almacen estado`.

### Varios clientes a la vez

Varios clientes comparten el mismo demonio, que es el único dueño de la base: no hay carreras de escritura entre ellos.
