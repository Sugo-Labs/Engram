# Protocolo agnóstico de configuración para los hooks de SUGO Engram

**Versión del protocolo:** 1.0

---

## Resumen

Todos los hooks (Claude Code, VS Code, Antigravity, etc.) comparten **una sola capa de configuración**. Ningún adaptador lee variables de entorno por su cuenta ni inventa las suyas: el ejecutable `engram` resuelve los parámetros desde un único catálogo de datos (`recursos/hook-config.json`, incrustado en el ejecutable) y la lógica de cada hook corre dentro del demonio.

Beneficios:

- Todos los adaptadores se comportan igual (sin divergencias entre clientes).
- Un único sitio donde cambiar defaults y documentar parámetros.
- Un tercero puede escribir un adaptador sin leer código disperso.
- Auditoría sencilla: cada parámetro tiene su variable de entorno, tipo, rango y motivo.

---

## Cómo funciona un adaptador

Un adaptador es solo la **cáscara** que el cliente lanza: lee el JSON que el cliente le da por la entrada estándar, se lo pasa al demonio y escribe en la salida estándar lo que el demonio devuelve.

```text
cliente (Claude Code, VS Code, Antigravity...)
   └─ engram hook <nombre>   (lee stdin, habla con el demonio, escribe stdout)
         └─ demonio          (recall, taps, sesiones; resuelve la configuración)
```

- El instalador escribe en la configuración de cada cliente el comando `"<raíz>/bin/engram" hook <nombre>` (`engram.exe` en Windows). `engram hook` sin nombre válido sale con 1 y lista los hooks disponibles.
- La lógica de cada evento vive en el demonio, no en el adaptador: así Claude Code, VS Code y Antigravity reciben el mismo ranking determinista.
- Si el demonio no responde, el hook calla con un aviso por la salida de errores y sale con 0: nunca bloquea al agente (ver [DAEMON.md](DAEMON.md)).
- `ENGRAM_DAEMON=0` apaga todo este circuito.

Para un cliente nuevo con hooks propios: escribe en su configuración un comando que ejecute `engram hook <nombre>` con el evento que corresponda, y respeta el formato de entrada y salida que ese cliente exige. Un cliente sin hooks usa el carril PULL (servidor MCP `engram mcp`; ver [MODELS-IDES-MATRIX.md](MODELS-IDES-MATRIX.md)).

---

## Parámetros del protocolo

Cada parámetro está declarado en `recursos/hook-config.json` con:

- **Nombre canónico** (por ejemplo `top_k`).
- **Variable de entorno** (por ejemplo `MCP_MEMORY_HOOK_TOP_K`).
- **Tipo** (int, float, string, boolean), **default**, **rango** o valores admitidos.
- **Descripción** y **motivo** del default.

Un valor fuera de rango o de tipo se rechaza con un mensaje claro en lugar de aplicarse a medias.

Cómo sobrescribir uno:

```bash
# En el .env de la raíz de la instalación:
MCP_MEMORY_HOOK_THRESHOLD=0.80

# O como variable de entorno del demonio:
export MCP_MEMORY_HOOK_THRESHOLD=0.80
```

Los cambios se aplican al reiniciar el demonio (`engram servicio restart`). El panel (pestaña *Config*) y los «Ajustes del motor» de la extensión de VS Code muestran el catálogo con el valor real de cada variable.

### Matriz de parámetros

| Parámetro | Variable de entorno | Default | Tipo | Rango | Grupo |
|-----------|---------------------|---------|------|-------|-------|
| `top_k` | `MCP_MEMORY_HOOK_TOP_K` | 10 | int | [1, 50] | Recall |
| `threshold` | `MCP_MEMORY_HOOK_THRESHOLD` | 0.78 | float | [0, 1] | Recall |
| `order_by` | `MCP_MEMORY_HOOK_ORDER_BY` | similarity | string | {similarity, created_at_desc, created_at_asc, updated_at_desc} | Recall |
| `use_weights` | `MCP_MEMORY_HOOK_USE_WEIGHTS` | true | boolean | - | Score combinado |
| `use_dynamic_threshold` | `MCP_MEMORY_HOOK_DYNAMIC_THRESHOLD` | true | boolean | - | Score combinado |
| `strong_n` | `MCP_MEMORY_HOOK_STRONG_N` | 3 | int | [1, 10] | Score dinámico |
| `strong_thr` | `MCP_MEMORY_HOOK_STRONG_THR` | 0.85 | float | [0, 1] | Score dinámico |
| `noise_thr` | `MCP_MEMORY_HOOK_NOISE_THR` | 0.8 | float | [0, 1] | Score dinámico |
| `fresh_days` | `MCP_MEMORY_HOOK_FRESH_DAYS` | 30 | int | [1, 365] | Línea temporal |
| `stale_days` | `MCP_MEMORY_HOOK_STALE_DAYS` | 180 | int | [1, 3650] | Línea temporal |
| `refine_sim_delta` | `MCP_MEMORY_HOOK_REFINE_SIM_DELTA` | 0.05 | float | [0, 0.5] | Refinamiento |
| `refine_days_min` | `MCP_MEMORY_HOOK_REFINE_DAYS_MIN` | 1 | int | [1, 30] | Refinamiento |
| `tiebreak_score_delta` | `MCP_MEMORY_HOOK_TIEBREAK_SCORE_DELTA` | 0.01 | float | [0, 0.1] | Desempate |
| `topic_boost` | `MCP_MEMORY_HOOK_TOPIC_BOOST` | true | boolean | - | Topic boost |
| `topic_boost_delta` | `MCP_MEMORY_HOOK_TOPIC_BOOST_DELTA` | 0.04 | float | [0, 0.2] | Topic boost |
| `topic_boost_min_len` | `MCP_MEMORY_HOOK_TOPIC_BOOST_MIN_LEN` | 4 | int | [1, 10] | Topic boost |
| `topic_boost_max_df_ratio` | `MCP_MEMORY_HOOK_TOPIC_BOOST_MAX_DF_RATIO` | 0.25 | float | [0, 1] | Topic boost |
| `topic_boost_min_matches` | `MCP_MEMORY_HOOK_TOPIC_BOOST_MIN_MATCHES` | 1 | int | [1, 5] | Topic boost |
| `use_dual` | `MCP_MEMORY_HOOK_DUAL` | false | boolean | - | Dual |
| `dual_lesson_weight` | `MCP_MEMORY_HOOK_DUAL_LESSON_WEIGHT` | 0.4 | float | [0, 1] | Dual |
| `use_rrf` | `MCP_MEMORY_HOOK_RRF` | false | boolean | - | RRF |
| `expand_entities` | `MCP_MEMORY_HOOK_EXPAND_ENTITIES` | false | boolean | - | Grafo |
| `surface_superseded` | `MCP_MEMORY_HOOK_SURFACE_SUPERSEDED` | false | boolean | - | Auditoría |
| `hook_target_bytes` | `MCP_MEMORY_HOOK_TARGET_BYTES` | 9000 | int | [1000, 50000] | Render |

---

## Eventos cableados en Claude Code

El instalador (`engram instalar --apply`) cabla **11 eventos** en `~/.claude/settings.json` (más `StopFailure` y un segundo hook en `Stop` cuando el toque en el hombro está activo). Todos se lanzan con el ejecutable: `"<raíz>/bin/engram" hook <nombre>`. La salud del cableado se audita con la herramienta `health` y con `engram verificar`.

| Evento | Orden | Timeout | Qué aporta |
|--------|-------|---------|------------|
| `SessionStart` | `engram hook session-start` | 30 s | Reflejos del ADN (salvo en `resume`, que ya los lleva) y handoff; si el handoff no cabe entero, una línea con su resumen (ver «Traspaso») |
| `UserPromptSubmit` | `engram hook user-prompt` | 15 s | Consciencia temporal, taps, canario, el handoff que no cupo en el arranque y pendientes: la lista en el primer mensaje y, después, los que se parezcan a lo que se pide (ver «Pendientes») |
| `PreToolUse` | `engram hook pretooluse` | 5 s | Tap «recall antes de investigar» y guardas de las capas de preferencias: freno de escritura y guarda de turno (matcher: el del ADN más las herramientas vigiladas) |
| `PostToolUse` | `engram hook posttooluse` | 5 s | Tap de captura en caliente y marca de la capa cargada tras `get_preferences(capa)`. Con `Bash` y `PowerShell`, solo mira si la orden guardó un commit |
| `PostToolUseFailure` | `engram hook posttoolusefailure` | 5 s | Tap «¿hemos visto este error?» |
| `Stop` | `engram hook stop` | 10 s | Pendientes sin decir o quizá cumplidos y, si no hay nada de eso, termómetro de utilidad y cosecha del turno |
| `Stop` (2.º hook, toque) | `engram hook oido` | 86400 s, `asyncRewake` | Oído: espera en segundo plano y despierta la sesión (toque en el hombro) |
| `StopFailure` (toque) | `engram hook stopfailure` | 10 s, matcher `rate_limit` | Anota la hora de reposición del límite de uso |
| `SubagentStart` | `engram hook subagent-start` | 20 s | Petición de aprendizajes candidatos y preferencias si el agente no carga CLAUDE.md |
| `SubagentStop` | `engram hook subagent-stop` | 10 s | Libera las marcas de capas del peón y anota el cierre (no inyecta) |
| `SessionEnd` | `engram hook session-end` | 10 s | Despedida del oído de la sesión |
| `PreCompact` | `engram hook precompact` | 10 s | Telemetría de compactación e instrucciones al resumidor |
| `PostModelSwitch` | `engram hook postmodelswitch` | 10 s | Modelo real de la sesión |

La línea de estado de coste de contexto de Claude Code es `engram statusline`.

### Traspaso

El handoff del proyecto llega siempre al modelo sin que tenga que pedirlo:

| Momento | Qué recibe el modelo |
|---|---|
| `SessionStart`, si cabe bajo el tope de 9.800 caracteres | El handoff entero |
| `SessionStart`, si no cabe | `🔄 Traspaso de la sesión anterior: «<resumen>» · entero con el próximo mensaje del usuario (o handoff get)`. Si tampoco cabe esa línea o el evento no dice qué sesión es, una más corta que remite a `handoff get` |
| Siguiente mensaje del usuario | El handoff entero, una vez, antes de los pendientes |

- Vale para cualquier `source`, también `compact` y `resume`, y para un mensaje de menos de 5 caracteres.
- Entre el anuncio y la entrega solo se guarda una marca de la sesión con el proyecto, no el texto: llega el handoff vigente, y si se borró o caducó no se dice nada. Cada arranque pone o quita la marca.
- Es contexto de trabajo: llega también a las sesiones lanzadas por un programa y con `ENGRAM_PENDIENTES_DISABLE=1`. No se gasta en un turno que escribe el propio cliente (el aviso de una tarea en segundo plano, el mensaje de otra sesión).
- Si el arranque viaja en el mismo mensaje y no caben los dos, espera al siguiente, como los pendientes. Hora, toque, handoff de tamaño máximo y bloque de pendientes suman unos 8.000 de los 9.800.

### Pendientes

El arranque ya no los lleva: se dicen con el primer mensaje, que es cuando hay un usuario al otro lado y un turno en el que contestarle.

| Momento | Qué recibe el modelo |
|---|---|
| Primer mensaje de la sesión | Los que hay que decirle al usuario, las notas con condición que comprueba el modelo y el resto de los títulos para que los reconozca. Si hoy no toca ninguno, solo esos títulos |
| Primer mensaje tras compactar | La misma lista como contexto, sin volver a decirla. Si se compactó antes de que constara que la dijo, se da otra vez para decirla |
| Mensajes siguientes | Los que se parecen a lo que se pide, si no se han señalado ya |
| Tras un commit | Hasta 3 que se parecen a su mensaje, para que compruebe si alguno queda cumplido |
| Al acabar el turno | Los que le faltan por decir, si no consta que dijera al menos la mitad; o la pregunta por hasta 2 que lo hecho puede haber cumplido |

- El motor nunca cierra un pendiente: señala y pregunta.
- No se dicen a un subagente ni en una sesión lanzada por un programa (`claude -p` y los SDK, que se declaran `sdk-*` en `CLAUDE_CODE_ENTRYPOINT`). Al acabar el turno no se le pide nada, ni de los pendientes ni la evaluación interna: esa segunda respuesta sustituiría a la que espera el programa.
- Un commit no cuenta si la salida de la orden dice que no se guardó (`nothing to commit`, `fatal:`...), aunque el código de salida sea 0. Antigravity no da la salida: allí solo se descarta si el evento trae `error`.
- El repaso de los atrasados se ofrece como mucho cada 30 días en cada proyecto, y `pending review` empieza por ellos.
- El parecido solo se mide con el modelo ya cargado; el hook no espera a que cargue.
- `ENGRAM_PENDIENTES_DISABLE=1` apaga los cinco momentos. La herramienta `pending` sigue igual.

### Eventos que NO se cablean, y por qué

- **`PostCompact`**: tras compactar, el cliente dispara además `SessionStart` con `source: 'compact'`, y el arranque ya fuerza ahí la resiembra del genoma. Cablear `PostCompact` duplicaría el bloque de arranque entero justo en el contexto recién compactado, que es donde menos espacio sobra.
- **`PreModelSwitch`**: puede **vetar** el cambio de modelo (un hook que agote su timeout lo bloquea) y no aporta ningún dato que `PostModelSwitch` no traiga ya. Meter un punto de fallo capaz de dejar al usuario sin cambiar de modelo, a cambio de cero información, no compensa.

### Contrato de los eventos recientes

**`SubagentStop`**: cierre del subagente. No inyecta nada.

- Entrada: `{ session_id, prompt_id, transcript_path, cwd, permission_mode, hook_event_name:'SubagentStop', agent_id, agent_type, last_assistant_message, stop_reason }`. `stop_reason` es uno de `end_turn`, `max_tokens`, `tool_use`, `stop_sequence`, `user_cancel`.
- Salida: siempre `{}`. Cualquier `additionalContext` al cerrar hace que el subagente responda otra vez, y esa segunda respuesta sustituye al informe que recibe quien lo encargó.
- Efectos: libera las marcas de capas de preferencias del peón y anota la línea `subagent_stop` en el canario.
- La petición de aprendizajes candidatos viaja en el arranque (`SubagentStart`); su interruptor, `ENGRAM_SUBAGENT_STOP_DISABLE=1`, conserva el nombre de cuando iba al cierre.

**`PostModelSwitch`**: modelo real de la sesión.

- Entrada: `{ session_id, prompt_id, transcript_path, cwd, permission_mode, hook_event_name:'PostModelSwitch', from_model, to_model }`. Ambos modelos llegan en su nombre canónico, ya normalizado por el cliente.
- Salida: siempre `{}` (es observacional, no inyecta nada). El efecto es anotar el modelo en la sesión, creando la fila si el evento llega antes que la sesión.
- Opt-out: `ENGRAM_MODEL_SWITCH_HOOK_DISABLE=1`.

**`SessionStart` y `source`**: `startup`, `resume`, `clear`, `compact` o `fork`. `fork` no necesita rama propia: trae un `session_id` nuevo, así que se crea la fila de sesión y se deriva el arranque igual que en `resume`.

**`SubagentStart`**: añade siempre, como primer bloque, la petición de cosecha (una sección «## Aprendizajes candidatos» al final del informe; el que encarga decide el `remember`) y no consulta el corpus. Además, un subagente que arranca sin CLAUDE.md se queda sin el espejo de preferencias (los integrados `Explore` y `Plan` lo omiten por diseño; cualquier definición puede omitirlo con `omitClaudeMd`). `ENGRAM_SUBAGENT_PREFS` decide qué hacer: `auto` (por defecto: en línea si cabe bajo el tope de 10.000 caracteres por evento, puntero a `get_preferences()` si no), `inline`, `pointer` u `off`.

---

## VS Code (Agent hooks)

VS Code expone eventos de ciclo de vida e inyección determinista (`hookSpecificOutput.additionalContext`), así que el adaptador correcto es un hook nativo fino: el comando `engram hook vscode`, que sirve dos eventos (`SessionStart` y `UserPromptSubmit`) con la misma lógica que Claude Code, servida por el demonio.

- **stdin** (`UserPromptSubmit`): `{ hookEventName, prompt, cwd, sessionId, ... }`. **stdin** (`SessionStart`): `{ hookEventName, source, cwd, sessionId, ... }`.
- **stdout** (inyección): `{ "hookSpecificOutput": { "hookEventName": "...", "additionalContext": "..." } }`. Sin contexto relevante emite `{}`; cualquier fallo, `{}` y salida limpia (nunca bloquea al agente).
- La plantilla de cableado está en `extensions/vscode-hooks/hooks.example.json`; el comando debe apuntar a `<carpeta>/bin/engram hook vscode`.

---

## Antigravity

Antigravity no encaja en el molde «un evento = un adaptador» de Claude Code, así que su contrato se documenta aquí completo. **Fuente:** la documentación embebida del propio IDE (skill `agy-customizations`, `docs/hooks.md`).

**Tres superficies, un backend, una configuración.** El producto se usa desde tres sitios que comparten el mismo motor (`agy`) y **el mismo** `~/.gemini/config/hooks.json`:

| Superficie | Qué es | Directorio de `transcriptPath` |
|---|---|---|
| `cli` | CLI de Antigravity | `antigravity-cli/` |
| `app` | App de escritorio 2.x y extensión de VS Code `google.google-antigravity` | `antigravity/` |
| `ide` | Fork de VS Code «Antigravity IDE» | `antigravity-ide/` |

Cablear una vez las cubre las tres. Como el payload no trae un campo que diga cuál es, la superficie se deriva del directorio de `transcriptPath` o `artifactDirectoryPath` y se persiste en la sesión.

**Configuración** (`~/.gemini/config/hooks.json`, la escribe `engram instalar --apply` reemplazando el bloque `engram-bootloader` entero, por lo que es idempotente):

```json
{
  "engram-bootloader": {
    "SessionStart":  [{ "type": "command", "command": ".../bin/engram hook antigravity-session", "timeout": 8 }],
    "PreInvocation": [{ "type": "command", "command": ".../bin/engram hook antigravity-pre", "timeout": 8 }],
    "PostToolUse":   [{ "matcher": "*", "hooks": [{ "type": "command", "command": ".../bin/engram hook antigravity-tool", "timeout": 5 }] }],
    "Stop":          [{ "type": "command", "command": ".../bin/engram hook antigravity-stop", "timeout": 6 }]
  }
}
```

Dos detalles del formato: los eventos de herramienta (`PostToolUse`) van **agrupados** con `matcher`, y el resto como lista plana de handlers (el host ignora la forma equivocada); y la ruta va **sin comillas**, porque el host tokeniza por espacios y pasaría las comillas literales al programa. Por eso una instalación en una ruta con espacios no se puede cablear en Antigravity: el instalador lo avisa y no lo da por cableado.

**Eventos y equivalencias con Claude Code:**

| Evento Antigravity | Orden | Gemelo en Claude Code | Salida |
|---|---|---|---|
| `SessionStart` | `antigravity-session` | `SessionStart` | `{injectSteps:[{systemMessage:{systemMessage}}]}` una vez por conversación; `{}` si ya hubo arranque |
| `PreInvocation`, 1.ª llamada del turno (`invocationNum` ausente o 0) | `antigravity-pre` | `UserPromptSubmit` | `{injectSteps:[{ephemeralMessage}]}` con el bloque de turno, precedido del arranque en `systemMessage` si toca plan B o resiembra. Lleva los pendientes del primer mensaje, como en Claude Code |
| `PreInvocation`, llamadas siguientes (`invocationNum` >= 1) | `antigravity-pre` | (entrega lo que Claude Code inyecta en `PostToolUse`) | `{injectSteps:[{ephemeralMessage}]}` si hay toque en el buzón; si no, `{}` |
| `PostToolUse` | `antigravity-tool` | `PostToolUse` / `PostToolUseFailure` | siempre `{}`; el toque, o la nota tras un commit, se deja en el buzón |
| `Stop` | `antigravity-stop` | `Stop` | siempre `{}` (cierre libre); anota una línea `antigravity_stop` (conversación y razón) en el registro del canario |
| `PostInvocation` | sin adaptador (**no cableado**) | (ninguno) | dispararía por cada llamada al modelo |
| `PreToolUse` | (ninguno) | `PreToolUse` | sin adaptador: su contrato decide permisos, no inyecta contexto |

Cómo encajan:

- **Arranque persistente.** `systemMessage` se queda en la conversación entre turnos; `ephemeralMessage` se descarta al acabar el turno. Por eso el arranque va como sistema, una sola vez (deduplicado contra la tabla de sesiones), y el bloque de turno como efímero. Si alguna superficie no dispara `SessionStart`, `PreInvocation` siembra el mismo arranque en la primera llamada de la conversación (plan B), con la misma deduplicación: los dos caminos nunca suman dos arranques. El arranque no tiene aquí tope de tamaño, así que lleva siempre el handoff entero y el bloque de turno no lo repite. Si `initialNumSteps` baja de un turno al siguiente (el host resumió o recortó la conversación), se vuelve a sembrar.
- **Buzón de toques.** `PostToolUse` no puede inyectar: decide el toque (fallo de la herramienta, lectura de una fuente o commit recién guardado que se parece a un pendiente) y lo escribe en un fichero efímero por conversación; el `PreInvocation` que corre justo después lo recoge, lo borra y lo inyecta.
- **Cierre.** `Stop` no bloquea nunca, sea cual sea la razón de terminación: este host rechaza la respuesta vacía, así que obligar a continuar costaría una invocación completa del modelo por turno, y su transcript no tiene el formato que analiza la sonda. Solo anota en el registro del canario una línea por cierre (`type: "antigravity_stop"`, `session_id`, `reason`) y responde `{}`. Quien mida el termómetro de utilidad lo hace a posteriori sobre ese registro.
- **Pendientes.** Hay lista en el primer mensaje, parecidos en los siguientes y nota tras un commit. No hay recordatorio al acabar el turno, porque `Stop` no puede pedir nada. A una conversación abierta por un programa (`SYSTEM_SDK` al comienzo del transcript: así empiezan los subagentes) no se le dan; una lanzada con `agy -p` desde otro programa no se distingue de la de una persona.
- **Sin veto por modelo.** Gemini y Claude reciben lo mismo; los reflejos del ADN se omiten del arranque para todos solo si el fichero de reglas (`~/.gemini/GEMINI.md` o el `AGENTS.md` del workspace) ya los trae.

**Campos del payload** (entrada estándar, JSON en camelCase). Comunes a todos los eventos: `conversationId`, `workspacePaths`, `transcriptPath`, `artifactDirectoryPath`, `modelName`, `lastUserInput`. Propios: `invocationNum` e `initialNumSteps` (PreInvocation), `toolCall`, `stepIdx` y `error` (PostToolUse), `executionNum`, `terminationReason` y `fullyIdle` (Stop).

**Tres reglas que no se pueden olvidar al tocar estos adaptadores:**

1. **UN solo JSON por la salida estándar.** Dos objetos rompen el contrato y el host ignora el segundo (o, peor, el primero): cada rama emite una vez y retorna.
2. **El workspace viene en `workspacePaths`, no del directorio de trabajo.** El contrato fija el directorio de trabajo del proceso en la carpeta de `hooks.json`, así que caer al directorio actual asigna pendientes y handoff a un proyecto fantasma.
3. **Los contadores empiezan en 0 y el payload omite los ceros.** El host serializa en protojson, que no envía los campos con valor por defecto: `invocationNum` ausente es 0, la primera llamada del turno. Ante cualquier campo numérico o enumerado ausente, decide qué significa su valor por defecto antes de usarlo: `initialNumSteps` ausente se ignora (ningún turno real empieza con 0 pasos) y un `terminationReason` ausente no es un cierre normal.

---

## Cambios en el protocolo

Cuando se añade o modifica un parámetro:

1. Editar `recursos/hook-config.json` (nombre, variable, tipo, default, rango, descripción y motivo). Es la fuente única: el ejecutable la incrusta.
2. Catalogar la variable en `recursos/env-catalog.json` (una prueba exige que todas estén catalogadas).
3. Actualizar la matriz de este documento.
4. Si el parámetro lo consume un hook nuevo, añadir el evento al demonio y su fila a la tabla de eventos de arriba.

---

## Antipatrones

- **No inventes configuración propia en un adaptador** (variables `MY_CUSTOM_*` con sus defaults): todo parámetro del recall de los hooks se declara en el catálogo común, para que Claude Code, VS Code y Antigravity no diverjan.
- **No dupliques la lógica del hook en la cáscara**: la cáscara solo reenvía; la regla vive en el demonio.

---

## Referencias

- Catálogo de parámetros: [`recursos/hook-config.json`](../recursos/hook-config.json).
- Hooks del ejecutable: [`motor/src/hooks/`](../motor/src/hooks/).
- Contrato con el demonio: [daemon-ipc.md](daemon-ipc.md).
- Matriz de clientes: [MODELS-IDES-MATRIX.md](MODELS-IDES-MATRIX.md).
