# Preferencias por capas

Referencia para quien mantiene el motor o integra un cliente. La explicación en llano está en el [README](../README.md#preferencias-por-capas).

## Qué hay

Las preferencias son filas de `memories` con `type='preference'` y viven en la base de datos, como todo lo demás: copiar la base a otro equipo se lleva capas, reglas e historial. No hay ficheros por capa ni enganches por proyecto.

- **Capa base** (implícita, `capa` NULL): cómo se quiere que se trabaje. Se carga siempre.
- **Capas por tema**: un registro cerrado en la tabla `capas`. Nombre `[a-z0-9-]` de 1 a 32 caracteres y distinto de `base`; `cuando` es una línea de hasta 200 caracteres que dice cuándo cargarla; `ficheros` es una lista de hasta 32 patrones (`*`, `**`, `?`, sin distinguir mayúsculas, sobre la ruta con `/`). Con `ficheros` vacío la capa no tiene freno. Crear una capa es una operación explícita del plan.
- **Orden**: dentro de cada capa, por `orden` ascendente con los NULL al final y, a igualdad, por `id`. Tocar una preferencia sin cambiarla no altera ningún render.
- **Tope**: 40.000 caracteres por capa (más 48 por entrada de sobrecoste de formato). Por encima, Claude Code desvía la respuesta de una herramienta a un fichero y el modelo no la lee; una capa que ya estaba por encima se lee en partes y se puede reducir, pero no ampliar. Un plan que dejaría una capa por encima se rechaza diciendo cuál; `engram verificar` avisa de una capa al 90 % del tope.

## Esquema 3 y copia previa

La migración 3 (Engram 5.1.0) es aditiva e idempotente y corre sola al abrir la base:

- `capas`: el registro.
- `memories.capa` y `memories.orden`: dos columnas que solo usan las preferencias (NULL = base, al final).
- `preferencias_revisiones`: una fila por revisión con `creada_en`, `origen` (`modelo`, `panel`, `extension`, `restauracion`), `resumen`, `cuentas` (JSON) e `instantanea` (JSON con el conjunto completo tal como queda tras aplicar, capas incluidas). La revisión vigente es el máximo de esta tabla. La revisión 0 se crea sola con el estado previo al primer cambio.
- `preferencias_propuestas`: la propuesta viva de cada sesión MCP.
- `marcas_de_hook`: qué ha cargado cada contexto (ver más abajo).

Todas las preferencias existentes quedan en la base, sin capa, con su texto: nadie nota nada hasta que reclasifica.

Sube el esquema de 2 a 3, y un ejecutable 5.0.0 se niega a abrir una base en esquema 3. Por eso, antes de migrar, el motor hace una copia previa verificada en `pre-5.1.0/`, junto a la base. Volver atrás es el camino general del actualizador (`engram actualizar --volver`): restaura esa copia y pierde lo escrito desde que se hizo.

## Plan, revisión y cuentas

Un **plan** es una lista de operaciones, todo o nada, que lleva el conjunto de una revisión a la siguiente. Se aplica dentro de una transacción propia con una comprobación interna: lo simulado y lo aplicado tienen que coincidir. Operaciones (cada una, un objeto con `op`):

- `crear` {capa, trigger, lesson, orden?}
- `retocar` {id, trigger?, lesson?, motivo}
- `mover` {id, capa}
- `fundir` {ids, en: {capa, trigger, lesson}, motivo}
- `partir` {id, en: [{capa, trigger, lesson}...], motivo}
- `retirar` {id, motivo}
- `ordenar` {capa, ids}
- `crear_capa` {nombre, cuando, ficheros}, `retocar_capa` {nombre, cuando?, ficheros?}, `retirar_capa` {nombre} (solo con la capa vacía)
- `restaurar` {revision}: va sola en el plan y deja el conjunto, capas incluidas, como estaba en esa revisión, como revisión nueva con origen `restauracion`.

Validación: ids y capas existentes, textos no vacíos, cada id en una sola operación, ninguna capa por encima del tope. Un campo desconocido o un tipo equivocado da un error que nombra la operación y el campo.

Una preferencia solo puede desaparecer por `fundir`, `partir` o `retirar`, y las tres dejan en las **cuentas** de la revisión su destino (fundida en, partida en, retirada) y su motivo. No hay borrado en silencio. Los números de preferencia no cambian al retocar.

## Dos puertas de escritura

**Modelo: `set_preference`, en dos pasos.**

1. Proponer: `{ plan, revision, resumen? }`. El motor rechaza si `revision` no es la vigente (otra sesión guardó: hay que volver a leer) o si la sesión no ha leído en modo repaso TODAS las capas en esa revisión (nombra las que faltan y, de una capa leída a medias, qué partes). Si pasa, valida y simula el plan sin aplicarlo, guarda la propuesta y devuelve el «antes y después» compuesto por el motor (de una entrada que cambia, solo las frases quitadas y añadidas; las nuevas y las retiradas, enteras; de las fundidas o partidas, las frases que no pasan literales a ningún destino; avisa sin rechazar de un «Cuándo» de más de 25 palabras o un cuerpo de más de 900 caracteres), más un `token` y la orden de enseñarlo literal al usuario y esperar.
2. Confirmar: `{ confirmar: "<token>" }`. Aplica si la propuesta existe, no ha caducado y la revisión sigue siendo la suya; devuelve la revisión nueva y regenera el espejo.

La llamada antigua `{ trigger, lesson }` no escribe nada: responde con el procedimiento. `edit_preference` y `delete_preference` ya no existen; retocar y retirar son operaciones del plan. El catálogo es de 17 herramientas.

**Propuestas.** Hay una viva por sesión MCP (una nueva sustituye a la anterior), caduca a las 24 horas y confirmar la consume. Dos propuestas sobre la misma revisión: la segunda en confirmar se rechaza y pide volver a leer.

**Repaso obligatorio.** `get_preferences(capa: "<nombre>", repaso: true)` antepone la revisión vigente, la lista de capas con su número de entradas y tamaño, y las instrucciones del repaso (`recursos/repaso-preferencias.md`, el mismo texto para cualquier cliente). Anota en memoria, por sesión MCP, qué capas (y qué partes de cada una) se han leído y en qué revisión; una capa cuenta como leída cuando se han leído todas sus partes; si otra sesión guarda un cambio, las anotaciones anteriores dejan de valer. Vive en el lado de las herramientas y no en `marcas_de_hook` porque el manejador MCP solo conoce el identificador de su proceso, no el `session_id` de los hooks.

**Humana: `admin.preferenciasAplicar`.** Método del demonio para el panel y la extensión de VS Code (ver [daemon-ipc.md](daemon-ipc.md)). Acepta el mismo plan, pasa por el mismo dueño (validación, cuentas, instantánea) y no exige repaso ni propuesta: quien pulsa «borrar» sobre una fila que está viendo ya ha decidido. La revisión queda con origen `panel` o `extension`. Las rutas REST de preferencias del panel (`POST /mcp/set_preference`, `/mcp/edit_preference` y `/mcp/delete_preference`) siguen existiendo como adaptadores finos de esa puerta: cada una construye un plan de una operación.

## Lectura

`get_preferences` devuelve markdown con cada entrada con su `#id`:

- Sin parámetros: capa base más el índice de las demás. Es lo que cargan al arrancar los clientes sin espejo.
- `capa`: esa capa entera (`base` incluida).
- `capa` con `repaso: true`: modo repaso, descrito arriba.
- `historial: true`: últimas revisiones (número, fecha, origen y resumen). No se combina con `capa`.
- `parte: <n>`: la parte `n` de una lectura que no cabe en una respuesta. Ninguna respuesta pasa de 40.000 caracteres, cabecera del repaso incluida: lo que no cabe se corta entre preferencias completas y cada parte dice la llamada exacta que pide la siguiente. Una lectura que cabe sale entera, sin nada añadido.

El espejo (`~/.claude/engram-preferences.md`), el carril en línea del hook de prompt y el arranque de subagentes usan el mismo render: capa base más el bloque «Capas bajo demanda», una línea por capa con su nombre, número de entradas, cuándo cargarla, la llamada exacta y, si tiene patrones, el aviso de que tiene freno. Con el registro de capas vacío el bloque no aparece.

## Freno y guardas

Todo lo que depende de qué ha cargado el modelo se resuelve en el lado de los hooks, que sí traen `session_id` y, dentro de un peón, `agent_id`. Claude Code reparte el mismo `session_id` entre la sesión principal y sus peones, así que el contexto de las marcas es el par (`session_id`, `agent_id` o `principal`): un peón no hereda lo que cargó la sesión principal y al revés.

El proceso del hook no abre la base: reenvía al demonio el evento recortado (evento `guardas`) y el demonio lee el registro y las marcas con el almacén que ya tiene abierto. Si el demonio no está, el hook no lo arranca y deja pasar.

- **Marcar la carga.** `PostToolUse` de `get_preferences` con `capa`: anota la marca de capa cargada para el contexto.
- **Freno.** `PreToolUse` de `Write`, `Edit`, `MultiEdit` y `NotebookEdit` (la ruta sale de `file_path`, o de `notebook_path` en los cuadernos): el registro dice qué capas delata la ruta y, si alguna no está marcada en ese contexto, la herramienta se deniega con el motivo (fichero, capa que falta y la llamada exacta para cargarla). Tras cargarla, la misma escritura pasa. Solo se vigilan las herramientas de escritura: lo escrito desde la terminal (redirecciones, `sed`) no entra.
- **Guarda de turno.** `PreToolUse` de `set_preference`: con `plan` anota el turno (`prompt_id`); con `confirmar` deniega si es el mismo turno en que se propuso. Es una red, no una prueba: garantiza que proponer y confirmar no ocurren en el mismo turno, no que haya contestado una persona. Dentro de un peón el turno es el del principal que lo lanzó.
- **Borrado de marcas.** `SessionStart` con origen `compact` o `clear` borra las de la sesión (el modelo ha olvidado lo cargado); `SubagentStop` borra las de ese peón; el cierre del demonio poda las más antiguas que la inactividad de las sesiones.
- **Fallo abierto.** Cualquier error interno (base ilegible, entrada malformada, límite de pasos de un patrón) deja pasar la herramienta y suma a un contador. Un Engram roto no bloquea el trabajo.
- **Interruptor.** `ENGRAM_FRENO_CAPAS=0` apaga el freno y la guarda de turno (no el marcado). Con el registro de capas vacío o sin patrones tampoco se deniega nada.

**Salud.** `engram verificar` (y la herramienta `health`) muestra «Freno de capas de preferencias» solo si ha denegado algo (informativo) o ha fallado (aviso), con los dos contadores del demonio. También comprueba que el matcher instalado en `settings.json` cubre las herramientas vigiladas en `PreToolUse` y `PostToolUse`: una instalación 5.0.0 o un `settings.json` editado a mano conserva el matcher viejo y Claude Code ni lanzaría el hook para un `Write`.

**Cableado.** El instalador une al matcher de cada evento, sin repetidos, los patrones de los reflejos del ADN y las herramientas de las guardas. Actualizar desde 5.0.0 deja el freno cableado sin pasos manuales, igual que una instalación limpia.

**Qué clientes lo admiten.** El freno solo actúa en clientes cuyo perfil (`recursos/perfiles-cliente.json`) declara `PreToolUse` como `PUSH`: hoy, Claude Code. En Antigravity, VS Code y Cursor, y en cualquier cliente MCP sin hooks, funcionan el índice y la carga por nombre, pero nada deniega una escritura.

## Documentos relacionados

- [daemon-ipc.md](daemon-ipc.md): contrato del demonio, con `admin.preferenciasAplicar` y la lista de herramientas.
- [HOOK-CONFIG-PROTOCOL.md](HOOK-CONFIG-PROTOCOL.md): eventos cableados.
- [universal-agent-rules.md](universal-agent-rules.md): reglas de arranque del carril PULL.
