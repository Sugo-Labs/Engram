# Contrato IPC: demonio de Engram y clientes locales (v1)

> **Estado: congelado.** Gobierna el demonio (`engram demonio`), el cliente de la tubería (servidor MCP `engram mcp`, hooks `engram hook`, órdenes de consola, puente de la extensión de VS Code) y todos los consumidores. Cambiarlo exige tocar ESTE documento primero.

---

## 1. Canal de transporte

Una tubería con nombre o un socket Unix, según el sistema (el mismo contrato en los tres):

| SO | Endpoint |
|----|----------|
| Windows | named pipe `\\.\pipe\sugo-engram-<hash>` |
| macOS / Linux | Unix domain socket `<runtimeDir>/sugo-engram-<hash>.sock` con `chmod 0600` |

- `<hash>` = primeros 12 hex de SHA-256 de `<usuario>|<ruta absoluta de la base resuelta>` (en Windows, la ruta en minúsculas). Aísla instancias por usuario y por corpus: dos bases distintas = dos demonios que no se pisan.
- `<runtimeDir>` = la primera que sirva de esta lista: `$XDG_RUNTIME_DIR`, si es una carpeta de verdad, tuya y cerrada a los demás; en macOS, `$TMPDIR/sugo-engram`, si `$TMPDIR` cumple lo mismo; `run/` junto a la base; y, solo si la ruta no cabe en un socket (104 bytes en macOS, 108 en Linux), `/tmp/sugo-engram-<uid>`. La carpeta se crea `0700`. Si la que toca la ocupa un enlace, un fichero u otra cuenta, es un error que dice cómo quitarla: no se prueba con la siguiente, porque cliente y demonio acabarían en sitios distintos.
- **Convivencia con la 5.0 y la 5.1** (macOS y Linux): aquellas versiones buscaban en `$XDG_RUNTIME_DIR` y, si no servía, en `sugo-engram/` dentro de la carpeta temporal. Si ese sitio es otro, el demonio deja allí un enlace a su socket mientras escucha, para que lo encuentren el programa viejo que está actualizando y los clientes que sigan abiertos. El cliente mira allí solo si en su sitio no hay nada, y solo vale un socket de verdad en una carpeta tuya y cerrada (`0700`).
- La resolución del extremo vive en **un único módulo** (`motor::tuberia::extremo`): servidor y cliente piden el extremo y la ruta del token a las mismas funciones. Nada de recalcular el hash en dos sitios.
- **Single-instance**: el enlace al extremo ES el candado. Si el extremo está ocupado y el ocupante prueba conocer el token, ya hay demonio: el arrancante sale con código 0 y mensaje «ya corriendo». En Unix, si el fichero `.sock` existe pero nadie contesta, es un socket huérfano de un fallo propio: se borra y se reintenta el enlace una vez.
- **PROHIBIDO TCP** para este canal, incluso en el bucle local. El REST del panel es pieza aparte (`127.0.0.1`, opcional, con su propia sesión) y no forma parte de este contrato.

## 2. Framing

**NDJSON**: cada mensaje es UN objeto JSON serializado en una línea terminada en `\n`. Sin `\n` literales dentro (JSON.stringify ya los escapa). UTF-8.

- Petición: `{"id": <int>, "method": "<string>", "params": <object>}`
- Respuesta: `{"id": <int>, "result": <any>}` o `{"id": <int>, "error": {"code": "<string>", "message": "<string>"}}`
- `id` lo asigna el cliente (entero creciente por conexión); el demonio lo devuelve tal cual. Las respuestas PUEDEN llegar desordenadas (el cliente correla por `id`).
- Petición/respuesta es pull: el servidor solo responde a lo que se le pide. La ÚNICA excepción son los mensajes empujados de la enmienda 2026-11-27 (abajo). Sin streaming: toda respuesta es un JSON completo.
- **Mensaje EMPUJADO (enmienda 2026-11-27)**: objeto NDJSON `{"method": "<string>", "params": <object>}` SIN `id`, enviado por el servidor sin petición previa. No es respuesta de nada, así que no se correla. Un cliente que no los espera los descarta (un objeto con `method` y sin `id` nunca se confunde con una respuesta). Es ADITIVO: `proto` sigue en `1`. Los únicos empujes definidos son los de §4.4.
- **Límite de línea: 32 MiB** por mensaje (defensivo; un recall grande son decenas de KB). Línea mayor ⇒ el demonio cierra la conexión.
- Línea no-JSON o sin `id`/`method` ⇒ `{"id": null, "error": {"code": "bad_request", ...}}` y se cierra la conexión.

## 3. Handshake de autenticación - MUTUO (challenge-response, el token NUNCA viaja)

> **Cambio de diseño 2026-07-09 (revisión de seguridad, hallazgos C1/C2):** el handshake
> ANTERIOR era unilateral (el cliente enviaba el token en claro y solo miraba `ok:true`),
> lo que permitía a un proceso que ocupara el endpoint (squatting del pipe/socket, nombre
> derivable) hacer **MITM**: cosechar el token, exfiltrar el corpus e inyectar contexto al
> LLM. Se sustituye por **autenticación MUTUA**: ambos extremos prueban conocer el token sin
> enviarlo jamás. `proto` sigue en `1` (nada shipeado aún); este documento es la fuente.

1. Al arrancar, el demonio genera 32 bytes aleatorios (hex) = **token** y los escribe en `data/daemon.token` (junto a la BD, `0600` REAL en Unix; abierto con flag `wx`/`O_EXCL` sin seguir symlinks - se borra antes si existía). Perímetro: quien puede leer el token puede leer la BD directamente ⇒ cero secretos nuevos. El token es el **secreto compartido del HMAC**, NO se transmite.
2. **El SERVIDOR saluda primero** al aceptar la conexión: `{"id": 0, "method": "server_hello", "params": {"nonce_s": "<hex 32B>", "version": "<semver>", "proto": 1}}`. `nonce_s` es fresco por conexión (anti-replay).
3. El cliente genera `nonce_c` (32B) y responde: `{"id": 0, "method": "auth", "params": {"nonce_c": "<hex>", "client": "<mcp|hook|cli|rest|test>", "pid": <int>, "proof_c": "<hex>"}}` donde `proof_c = HMAC-SHA256(token, "engram-client|" + nonce_s + "|" + nonce_c)`. **El token NO se envía.**
4. El servidor verifica `proof_c` con `timingSafeEqual`. Si cuadra → `{"id": 0, "result": {"ok": true, "proof_s": "<hex>"}}` con `proof_s = HMAC-SHA256(token, "engram-server|" + nonce_s + "|" + nonce_c)`. Si no → `{"error": {"code": "unauthorized"}}` y cierre.
5. **El cliente verifica `proof_s` (timingSafeEqual) ANTES de enviar NADA sensible** (ningún `tool.call`/`hook.event`/`admin.*` antes del OK mutuo). Si `proof_s` no cuadra, el otro extremo es un IMPOSTOR que no conoce el token → aborta con `unauthorized` sin filtrar información. Esto cierra C1: un squatter no puede producir `proof_s`.
6. Timeout de handshake: 5 s sin completar el intercambio ⇒ cierre. Cualquier método que no sea `auth` antes de completar el handshake ⇒ `unauthorized` + cierre.
7. `proto` es la versión de ESTE contrato. El cliente rechaza `proto` mayor del que conoce; el servidor rechaza un `proof_c` con formato de otro `proto`. Ambos vienen del mismo repo.
8. **Detección de huérfano vs demonio vivo** (single-instance, §1) usa este MISMO challenge: el demonio que arranca y ve el endpoint ocupado hace de cliente contra el ocupante; si obtiene un `proof_s` VÁLIDO con su token ⇒ es un demonio legítimo suyo (vivo) ⇒ `YA_CORRIENDO`. Si el ocupante no prueba el token ⇒ NO es nuestro demonio ⇒ NO borrar su socket (podría ser ajeno/hostil) y salir con error claro; solo un ECONNREFUSED/ausencia de respuesta ⇒ huérfano de un crash propio ⇒ unlink + reintento. NUNCA se escribe el token al sondear.

## 4. Métodos

### 4.1 `tool.call` - las tools MCP (superficie principal)

```
params:  { name: "<tool MCP>", args: <object>, session_id: "<string>", client_scope?: <string|null>,
           client_cwd?: "<string>", client_id?: "<string>" }
result:  <objeto de respuesta MCP>
         (shape { content: [...], isError? } - el cliente stdio lo reenvía VERBATIM)
```

- `name` ∈ las tools registradas en el catálogo `recursos/herramientas.json` (hoy 17: recall, remember, forget, list_memories, supersede, unsupersede, correct, stats, health, repair, mark_useful, propose_reflection, get_preferences, get_adn, set_preference, pending, handoff; desde la 5.1.0 no existen `edit_preference` ni `delete_preference`: retocar y retirar son operaciones del plan de `set_preference`). **La lista y los schemas de `args` NO se duplican aquí**: la fuente es `recursos/herramientas.json` (DRY). El demonio expone además el array con `admin.tools` (abajo) para que el cliente MCP sirva `ListTools` sin copia local.
- `name` desconocida ⇒ `error.code = "unknown_tool"`.
- `engram_reload` (herramienta de la recarga en caliente de Node) se contesta como `admin.reload`; ver ese método.

**`client_scope` (OPCIONAL en `tool.call`, desde la 4.10):** el `project_scope` del WORKSPACE del proceso llamante - `string` (nombre del proyecto) o `null` («sin proyecto», p.ej. una sesión abierta desde el home). Lo resuelve el CLIENTE (env `ENGRAM_PROJECT_SCOPE`; si no, el nombre de la carpeta de trabajo), una vez por proceso, y viaja en cada llamada. El demonio lo guarda por `session_id` y los handlers que resuelven `project_scope` por defecto (handoff, pending, el estampado de `remember`) lo usan como valor por defecto; un `project_scope` explícito en `args` sigue mandando sobre él.

- **Por qué el cliente y no el demonio**: el demonio corre con su carpeta de instalación como directorio de trabajo, así que la heurística del nombre de la carpeta de trabajo resolvería «Engram» para CUALQUIER workspace (un `handoff get` sin scope desde otro workspace devolvería el handoff del motor). Solo el proceso llamante conoce el workspace real: los clientes MCP arrancan el stdio con `cwd = raíz del workspace`.
- **Campo AUSENTE** (cliente antiguo): el demonio NO aplica la heurística de la carpeta de trabajo. Respeta `ENGRAM_PROJECT_SCOPE` si está fijada en su entorno y, si no, resuelve `null` («sin proyecto»). Un null honesto es preferible a estampar «Engram» a todo el mundo.
- **Compatibilidad bidireccional**: un demonio antiguo IGNORA el campo (los parámetros desconocidos no rompen nada) y un cliente antiguo simplemente no lo manda. Ninguna combinación falla.

**`client_cwd` y `client_id` (OPCIONALES en `tool.call`, desde la 5.2.0):** la carpeta de trabajo del proceso llamante y el programa que lo lanzó (el `clientInfo.name` de su `initialize`). Los usa `pending`: la carpeta, para enseñar los pendientes que caen cerca y apuntar dónde nació cada uno; el programa, para decir quién lo apuntó y quién lo cerró, salvo que la llamada traiga `generated_by_client`. El demonio normaliza el nombre a kebab-case e ignora los valores que no son texto, los demasiado largos y las carpetas de red. **Ausentes**: `pending` se limita al proyecto y no sabe quién apunta. Un demonio anterior los ignora.

**`session_id` (obligatorio en `tool.call`):** identifica la SESIÓN del cliente El cliente MCP genera uno por proceso, al arrancar. El demonio mantiene por `session_id` el estado de la sesión (Sparks ya servidos para el render escalonado, cabecera ya mostrada) y el presupuesto anti-cascada del auto-supersede. **Purga: TTL 24 h desde el último uso** (sweep perezoso al tocar sesiones). Estado volátil: se pierde al reiniciar el demonio (aceptado).

### 4.2 `hook.event` - hooks de IDE (one-shot)

```
params:  { hook: "<nombre>", payload: <JSON que el hook leyó de stdin>, session_id?: "<string>",
           client_id?: "<string>", client_surface?: "<string>", client_scope?: "<string>|null" }
result:  { output: <JSON que el bin debe emitir por stdout>, exitCode?: <int, default 0> }
```

- `hook` ∈ `{ "user-prompt", "session-start", "subagent-start", "post-model-switch", "toque-limite", "antigravity-session", "antigravity-pre", "guardas", "tras-commit", "cierre-turno" }` (`guardas` es el freno de escritura y la guarda de turno de las capas de preferencias: recibe el evento de `PreToolUse`, `PostToolUse` o `SubagentStop` recortado y devuelve la denegación o texto vacío; `toque-limite`, del toque en el hombro, programa en el reloj del demonio el despertar por límite de uso y recibe el `client_scope` del canal). Es un conjunto cerrado; ampliable sin romper el contrato.
- La LÓGICA de cada hook se ejecuta DENTRO del demonio; `engram hook <nombre>` queda en: leer stdin → `hook.event` → imprimir `result.output` → salir con `result.exitCode`.
- `tras-commit` y `cierre-turno` (desde la 5.2.0) sirven los pendientes. El hook manda lo que ha visto y el demonio contesta el texto para el modelo, o texto vacío. Quien los pide no arranca el demonio si está parado. Los nombres de los campos viven en `motor/src/pendientes/avisos.rs`.
  - `tras-commit`: `{ session_id, cwd, mensaje, en_subagente }`. `mensaje` es el del commit, hasta 1.500 caracteres. Compara con los pendientes por parecido, así que sin el modelo cargado contesta vacío.
  - `cierre-turno`: `{ session_id, cwd, nombrados, final_de_la_prosa, commits, hizo_algo, tocados, empezo }`. `nombrados` y `tocados` son listas de ids; `empezo`, ms epoch o `null`. Contesta la orden de decir la lista (si no consta que se dijera) o la pregunta por los que lo hecho puede haber cumplido; nunca las dos.
- `engram_sin_persona: true` en el payload de `antigravity-pre` (desde la 5.2.0): la conversación la abrió un programa y no hay a quién decirle los pendientes.
- `session_id`: los payloads de Claude Code ya traen `session_id` - el bin lo extrae y lo pasa si existe (mismo espacio de claves que `tool.call`: un recall del hook comparte dedup con el MCP de esa sesión SOLO si los ids coinciden; si no coinciden, no pasa nada - dedup por-cliente como hoy).
- La medida del turno para el registro del canario (`user-prompt`) no retrasa la respuesta: el demonio la encola y la hace después, con el instante de ese turno. Con la cola llena se descarta la nueva y se cuenta en `admin.status.turn_log`. Los turnos que escribe el cliente y no el usuario (informes de subagentes, avisos de tareas) no se miden.
- `hook` desconocido ⇒ `error.code = "unknown_hook"`.

**`client_id` / `client_surface` (OPCIONALES en `hook.event`, desde la 4.15):** la IDENTIDAD del cliente que ejecuta el hook - `client_id` normalizado en kebab-case (`claude-code`, `antigravity`, `vscode`, `cursor`) y, cuando un mismo backend tiene varias superficies, cuál de ellas (`cli` | `app` | `ide` en Antigravity; en Claude Code, el valor de `CLAUDE_CODE_ENTRYPOINT`, con el que el demonio reconoce las sesiones lanzadas por un programa, `sdk-*`). Los DECLARA el adaptador del hook, que es quien lo sabe con certeza, y el demonio los reenvía al runner sin opinar; de ahí llegan a `sessions` (`client_id`, `client_surface`).

- **Por qué el adaptador y no el demonio** (misma causa raíz que `client_scope`, y un incidente propio): el demonio deducía el cliente con `detectIDE` sobre SU entorno, que incluye el `.env` del repo. Con una credencial de la API de Gemini catalogada allí, **todo** runner servido por IPC se etiquetaba `antigravity`. Como la clave de sesión es `(client_id, ide_session_id)`, la misma ventana acababa en DOS filas -una del hook de arranque (`claude-code`/`startup`), otra de los turnos (`antigravity`/`synthetic`)- y la telemetría por sesión quedaba partida.
- **Campo AUSENTE**: el runner deja que el handler derive el cliente como último recurso (heurística de entorno), que es el comportamiento anterior a 4.15.0 menos la rama de Antigravity, retirada por lo anterior.
- **Compatibilidad bidireccional**: un demonio previo ignora los campos (params desconocidos no rompen el dispatch) y un bin previo simplemente no los manda. Ninguna combinación falla.

### 4.3 `admin.*` - gestión

| Método | params | result |
|--------|--------|--------|
| `admin.ping` | `{}` | `{ pong: true, ts: <ms> }` |
| `admin.status` | `{}` | `{ version, proto, pid, uptime_ms, db_path, sessions, embedder, hive, http, unload_idle, turn_log }`. `pid` permite a `engram servicio stop` la parada dura en Windows si el cierre limpio no responde. `embedder` lleva metadatos reales de disco y entorno, calculados SIN cargar el modelo (`loaded`, `backend`, `model`, `quant`, `dim`, `gguf`, `gguf_bytes`, `runtime`, `device`), más el estado del reranker. `hive` es el estado del enlace con la Colmena; `http` dice si el panel está activo y su puerto; `unload_idle` informa de la descarga por cero clientes (`enabled`, `grace_min`, `armed`); `turn_log` cuenta las medidas de los turnos desde el arranque (`pending`, `recorded`, `dropped` por cola llena o por cierre, `failed`). Añadir campos es compatible (§8) |
| `admin.tools` | `{}` | `{ tools: <catálogo de herramientas, forma MCP> }`, para que el cliente MCP sirva `ListTools` sin copia local |
| `admin.snapshot` | `{ recent_limit?: <int=10>, project_scope?: <string\|null> }` | Datos ESTRUCTURADOS para la interfaz (panel y extensión): estadísticas, topics completos, Sparks recientes, pendientes, preferencias, handoff y los contadores de la Colmena (`share`, `hive_activity`). No es el texto humano de las herramientas MCP: así las superficies enseñan lo mismo |
| `admin.list` | `{ topic?, limit?: <int=50>, offset?: <int=0>, visibility?: "team"\|"private" }` | `{ sparks: [...] }`: lista paginada de Sparks (con `hive_serves`), opcionalmente de un `topic` exacto; `"(sin topic)"` = los que no lo tienen |
| `admin.share` | `{ ids: <int[]>, visibility: "team"\|"private" }` | `{ changed: <n> }`: comparte con la Colmena o devuelve a privado; vale también con la Colmena apagada y solo toca memorias (no handoffs ni preferencias) |
| `admin.serves` | `{ spark_id: <int> }` | `{ serves: [{ ask_id, to_owner, to_peer, served_at }] }`: entregas federadas de un Spark, la más reciente primero |
| `admin.spark` | `{ id: <int> }` | `{ spark: {...} }`: la fila COMPLETA de un Spark por su número (38 campos, `visibility` incluida), o `{ spark: null }` si no existe (o si `id` no es un entero >= 1). Es lo que lee el panel de detalle de la extensión |
| `admin.pendientes` | `{}` | `{ proyectos: [{ nombre: <string\|null>, pendientes: [{ id, titulo, detalle, espera: "asistente"\|"usuario", vence, vencido, pospuesto_hasta, veces_dicho, creado, cambiado, origen, apuntado_por, condicion, esperando_a: { id, titulo }\|null }] }], cerrados: [{ id, titulo, detalle, proyecto, como: "hecho"\|"descartado", prueba, cerrado_por, cerrado_en }] }` (fechas en ms; lo que no hay, `null`). Los sin proyecto van al final. Son los mismos datos que `GET /api/pendientes`. Las acciones van por `tool.call` de `pending` (extensión) o `POST /api/pendientes` (panel). Sin gemelo en Node |
| `admin.grafo` | `{ carpetas?: <string[]> }` | El mapa del corpus: `{ revision, nodos: [[id, x, y, z, importancia, proyecto]], textos: [[trigger, topic]], proyectos: [{ nombre, n, encendido }], relaciones: { parecido, hermanas, juntas }, caja: [minX, minY, minZ, maxX, maxY, maxZ], recortado, incidencias }`. `carpetas` (como mucho 16 rutas absolutas de 1.024 caracteres) solo decide qué proyectos van `encendido`. PUEDE ESCRIBIR: si la `revision` (huella del grafo) cambió, coloca los Sparks y guarda las posiciones en la clave `mapa_posiciones` de `corpus_meta` antes de responder; con la huella sin cambios es una lectura. Los índices de las relaciones son posiciones en `nodos` y solo valen para esa `revision`. `incidencias` son contadores acumulados desde que arrancó el demonio |
| `admin.grafoEntidad` | `{ revision: <string> }` | `{ revision, entidad: [[i, j, peso]] }`: los pares por entidad compartida del mapa de esa `revision`; si ya no es la vigente, `{ caducado: true }` y el cliente recarga el mapa. Va aparte porque pesa tanto como el resto |
| `admin.preferenciasAplicar` | `{ plan: [<operación>...], origen: "panel" \| "extension", revision?: <int>, resumen?: <string> }` | `{ revision: <int> }` con la revisión nueva. PUERTA HUMANA de las preferencias (spec de las capas, 7.4): aplica el mismo plan que `set_preference` (crear, retocar, mover, fundir, partir, retirar, ordenar, crear/retocar/retirar capa, restaurar) por el mismo dueño (validación, cuentas, instantánea) pero sin repaso ni propuesta, y la revisión queda con su `origen`. Con `revision` se exige que sea la vigente (si no, `bad_request` con «vuelve a leer»); sin ella se aplica sobre la vigente en la misma transacción. `origen` distinto de `panel` o `extension` (por ejemplo `modelo`) o un plan que el conjunto rechaza (id inexistente, duplicado, tope de capa) es `bad_request`. Regenera el espejo de preferencias. Sin gemelo en Node |
| `admin.panelVale` | `{}` | `{ vale: "<64 hexadecimales>" }`: un vale para abrir el panel UNA vez, que caduca a los 2 minutos. El panel lo cambia por su sesión en `POST /api/sesion`; la llave de `daemon.token` no abre el REST. Con el panel apagado es `internal`. Un demonio anterior no conoce el método (`bad_request`) y hay que reiniciarlo. Sin gemelo en Node |
| `admin.env` | `{}` | `{ vars, grupos, envPath }`: el catálogo de configuración (`recursos/env-catalog.json`) con el estado real de cada variable (valor del `.env`, valor en memoria del demonio, origen, si queda un reinicio pendiente). Las sensibles viajan enmascaradas |
| `admin.envSet` | `{ key, value?: <string\|number\|boolean\|null> }` | `{ success: true, var }`: escribe la clave en el `.env` (conserva comentarios, escritura atómica) y devuelve la fila releída. `value` nulo o ausente retira el ajuste. Valida contra el catálogo ANTES de tocar disco: clave desconocida o valor fuera de tipo o rango es `bad_request`; secreto o variable de nivel `motor` es `forbidden`. No cambia el proceso en marcha: el cambio se aplica al reiniciar el demonio |
| `admin.colmena.preguntar` / `admin.colmena.avalar` / `admin.colmena.reconectar` | ver `engram colmena` | Lo que la consola de la Colmena le pide al enlace único del demonio: preguntar, avalar una entrega recibida y releer la identidad tras un alta o una baja |
| `admin.reload` | `{ reason?: "<string>" }` | `{ reloaded: false, message }`. No hay recarga en caliente: un demonio nuevo se consigue reiniciándolo (`engram servicio restart`). El método existe solo por compatibilidad con clientes antiguos |
| `admin.shutdown` | `{ reason?: "<string>" }` | `{ ok: true }`: responde y luego hace el cierre limpio (el mismo que ante SIGTERM). Lo usan `engram servicio stop` y los pasos que necesitan la base libre |
| `admin.version` | `{}` | `{ version, proto, node }` (`node` es un campo heredado que lleva `rust-<versión>`) |

### 4.4 `oido.registrar`, `oido.toque`, `oido.despedir` y `oido.despedida` - toque en el hombro (enmiendas 2026-11-27 y 2026-12-16)

Un «oído» es el proceso de larga vida de una sesión de IDE (hook con `asyncRewake`): se conecta, se registra y se queda dormido; cuando vence un toque el demonio le EMPUJA `oido.toque` y el oído termina con código 2, lo que despierta a la sesión.

```
oido.registrar   params: { session_id: "<string no vacío>", client_scope?: "<string>|null" }
                 result: { estado: "registrado" | "duplicado", scope: <string|null> }
oido.toque       (empujado, sin id)  { "method": "oido.toque", "params": { texto: "<string>", pendingId: <id> } }
oido.despedir    params: { session_id: "<string no vacío>" }
                 result: { despedido: <bool> }
oido.despedida   (empujado, sin id)  { "method": "oido.despedida", "params": {} }
```

- `scope` es el `client_scope` que manda el oído (el mismo que el cliente envía en `tool.call`, calculado en el proceso del oído): el demonio NO lo deduce, para que no pueda discrepar del `project_scope` con que el cliente crea las pendientes. Ausente o vacío ⇒ `null` («sin proyecto»).
- `duplicado`: ya hay un oído vivo con ese `session_id`; no se guarda nada y el solicitante debe terminar sin despertar a nadie. `session_id` vacío o no string ⇒ `bad_request`.
- `oido.toque` se envía una sola vez por la conexión del oído y lo da de baja: el oído termina al recibirlo.
- **Conexión pasiva**: tras un `registrado` la conexión pasa a PASIVA. Sigue autenticada y recibe empujes, pero NO cuenta como cliente para la descarga de modelos por cero-clientes (un oído por sesión abierta, conectado horas, impediría para siempre liberar los GGUF). Las conexiones normales no cambian. Siguen contando contra el tope de 64 conexiones.
- Al cerrarse el socket el oído se da de baja.
- `oido.despedir` (solo Rust, enmienda 2026-12-16) lo pide el hook de fin de sesión: el demonio empuja `oido.despedida` al oído de EXACTAMENTE esa sesión (nunca al del proyecto, que sería de otra sesión viva) y lo da de baja; el oído termina con código 0, sin escribir nada. `despedido: false` si la sesión no tenía oído. Quien lo pide no arranca el demonio si no está.
- El oído también termina con código 0, por su cuenta, si muere cualquiera de los procesos que lo lanzaron (el cliente y su intérprete de órdenes): sin eso, un cliente que se cierra sin avisar dejaba al oído vivo para siempre.

## 5. Errores

`error.code` es un string estable (el `message` es humano, no se parsea):

| code | Significado |
|------|-------------|
| `unauthorized` | token inválido / método antes de `auth` |
| `bad_request` | JSON malformado, falta `method`/`params` requeridos; petición inválida de un método (p. ej. `admin.envSet` con clave no catalogada o valor fuera de rango) |
| `forbidden` | la petición es válida pero la POLÍTICA del servidor la prohíbe: hoy solo `admin.envSet` sobre un secreto o sobre una variable de nivel `motor`. Se distingue de `bad_request` porque no es un bug del cliente: el `message` es el texto que la UI enseña al usuario |
| `unknown_tool` / `unknown_hook` | nombre no registrado |
| `tool_error` | el handler lanzó - `message` lleva el detalle. (Ojo: los handlers MCP ya envuelven sus errores en `result.isError`; `tool_error` es solo para fallos FUERA del dispatch.) |
| `overloaded` | el demonio rechaza por presión (v1: no se emite; reservado) |
| `shutting_down` | llegó durante un cierre limpio |
| `internal` | cualquier otro fallo del demonio |

`base_ocupada` es local, como `sin_daemon`: el demonio que lanzó el cliente salió con el código 3 porque otro demonio ya tiene esa base (otra ruta, otro usuario, u otro sistema con Windows y WSL).

Regla del cliente: `unauthorized`/`bad_request` ⇒ bug, no reintentar. Auto-reintento (UNA reconexión, política §6) SOLO cuando consta que el demonio NO ejecutó la llamada: fallo al conectar/escribir (`sin_daemon`/`base_ocupada`/`sin_conexion`) o rechazo explícito `shutting_down`. **Conexión caída con la llamada EN VUELO ⇒ NO se auto-reintenta** (entrega ambigua: el demonio pudo ejecutar una mutación no idempotente -`remember`, `mark_useful`- justo antes de morir; re-dispararla a ciegas duplicaría). Igual que `timeout`: se propaga y decide el llamador. La llamada SIGUIENTE de la misma conexión sí se auto-cura (`sin_conexion` → reconectar). Resto ⇒ propagar.

## 6. Cliente: descubrimiento y auto-arranque

Algoritmo del cliente de la tubería (`motor::tuberia::cliente`), común al servidor MCP, los hooks y las órdenes de consola:

1. Calcular el extremo y leer el token → conectar y autenticar (timeout de conexión 1 s).
2. Si no hay demonio: **auto-arranque**, lanzando desligado, sin ventana ni entrada/salida, `<raíz>/bin/engram demonio`, y reintentos de conexión con espera creciente (100 ms × 1,5, tope total **3 s**; el demonio contesta el saludo ANTES de precalentar los modelos, así que 3 s sobran).
3. Si sigue sin responder: no hay modo directo. El hook calla y sale con 0 con una línea de aviso por la salida de errores, y `engram mcp` sigue vivo devolviendo `isError` hasta que el demonio vuelva.
4. Timeout por llamada (tras conectar): **30 s** por defecto; el primer `tool.call` o `hook.event` que necesite un modelo tolera la carga perezosa (~10-20 s la primera vez), con **60 s**.
5. Conexión caída a mitad de sesión: una reconexión transparente (pasos 1-2) conservando `session_id`; si falla, el comportamiento del paso 3. Los intentos de conexión simultáneos de un mismo cliente comparten uno solo en vuelo, y un socket nunca se descarta sin rechazar antes sus peticiones pendientes (ninguna llamada queda colgada hasta su timeout).

**Orden destructiva de esquema** (`engram almacen migrar`, `reindexar`, `reparar`, `engram actualizar`): necesitan la base libre. Si hay demonio vivo le piden `admin.shutdown` (o piden parar el servicio) antes de tocarla.

## 7. Ciclo de vida del demonio

- Arranque: enlazar el extremo (candado) → escribir el token → abrir la base (con las migraciones) → aceptar conexiones. Los modelos se cargan **de forma perezosa** (en la primera petición que los necesita) salvo `ENGRAM_WARMUP=1` (precalentamiento en segundo plano tras el enlace, sin bloquear el saludo).
- Colmena: con `ENGRAM_HIVE=1` y una identidad dada de alta, el demonio mantiene el enlace con el relé en segundo plano y reconecta con espera creciente y aleatoria. Sin esa activación, cero red saliente.
- Cierre limpio (SIGINT, SIGTERM o `admin.shutdown`): dejar de aceptar, responder `shutting_down` a lo pendiente, hacer la limpieza de la base, borrar el token y (en Unix) el `.sock`, salir con 0.
- Fallo inesperado: se anota en `data/daemon.log` y el proceso sale con error; lo relanza el supervisor del sistema (LaunchAgent, systemd) o el siguiente cliente que lo necesite.
- Registro: salida de errores y `data/daemon.log` (rotación simple a 5 MiB, una generación `.1`).

## 8. Compatibilidad y versionado

- `proto: 1`. Añadir métodos o campos de resultado es compatible y no sube `proto`. Cambiar formas o semántica existentes exige subir `proto` y actualizar este documento.
- `ENGRAM_DAEMON=0` desactiva TODO el circuito: el cliente no contacta con el demonio (`engram mcp` y los hooks callan o devuelven un error claro; no existe modo directo). `ENGRAM_WARMUP` precalienta los modelos y `ENGRAM_HTTP` activa el REST local del panel dentro del demonio.
- Invariante: `engram mcp` jamás escucha en ningún puerto; el único que escucha es el demonio (tubería local) y, si se activa, el REST en `127.0.0.1`.
