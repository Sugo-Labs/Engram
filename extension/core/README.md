# @sugo/engram-client-core

Paquete de **conexión** que usa la extensión de VS Code / Codium para hablar con el
motor **SUGO Engram** (el demonio, `engram demonio`).

## Qué es (y qué NO es)

Principio arquitectónico **inviolable**: *cero duplicación del contrato de la tubería*. Este core
**no** reimplementa el transporte (marco NDJSON, saludo mutuo, reintentos, auto-arranque) **ni** abre la BD
**ni** importa código del motor. El contrato lo posee el cliente de Rust
(`motor/src/tuberia/`) y el core lo usa lanzando `<raíz>/bin/engram puente` como proceso hijo
persistente y pasándole una petición JSON por línea. **El protocolo de líneas está documentado en un
solo sitio: la cabecera de `motor/src/puente/mod.rs`** (campos `id`, `metodo`, `params`, `arrancar`,
`tiempo_ms`; respuestas `resultado` / `error{codigo,mensaje}`); aquí solo se usa. Si el contrato
evoluciona, el core lo hereda del ejecutable instalado, nunca de una copia rancia.

Una **instalación válida** es la que tiene `<raíz>/bin/engram[.exe]`. Todo lo que lanza el core (el
puente, `doctor --json`, `servicio status --json`, `actualizar …`) se lanza desde `ejecutable.js`: único sitio que sabe
cómo se arranca el ejecutable y el ÚNICO de la extensión que importa `child_process` (VS Code lanza por el núcleo o por una
terminal propia de la ventana).

La extensión se escribe contra la **API congelada** de abajo. El contrato solo se
**amplía**, nunca se rompe.

## API

```js
import { EngramCore, ErrorInstalacion, detectarInstalacion } from '@sugo/engram-client-core';

// Detección de un install válido (ENGRAM_HOME → ganchos de ~/.claude → propio repositorio).
const root = await detectarInstalacion(); // ?string

const core = new EngramCore({ projectRoot, dbPath, env, pollIntervalMs = 15000 });
                                   // dbPath → MCP_MEMORY_DB del hijo; env = variables extra del hijo (aislamiento en pruebas).
await core.init();                 // resuelve root y comprueba bin/engram[.exe]. Idempotente. Lanza ErrorInstalacion.
                                   // No lanza procesos: el puente se lanza en la primera llamada y se relanza si muere.

core.instalado;                    // boolean
core.projectRoot;                  // ?string
core.ejecutable;                   // ?string - ruta de bin/engram[.exe] (para las terminales de la extensión)
core.estado;                       // último snapshot { instalado, daemonVivo, status?, error?, ts }

await core.refrescarEstado();      // admin.status con arrancar:false (SIN auto-arranque) → snapshot.
                                   // Daemon caído NO es error (daemonVivo:false).
                                   // Emite 'estado' siempre, 'cambio' si difiere.
core.iniciarPolling();             // setInterval unref'd sin solapes.
core.pararPolling();

await core.ensureDaemon();         // admin.ping con arrancar:true → boolean
await core.stopDaemon();           // admin.shutdown (sin arrancar) → boolean
await core.admin(metodo, params);  // admin.* crudo (con o sin prefijo 'admin.'), con auto-arranque.
                                   // Rechaza con ErrorDaemon{code} (sin_daemon, forbidden, bad_request, puente_caido…).
                                   // El .env se escribe con core.admin('envSet', {key, value}): el escritor es del motor.
await core.tool(name, args, { timeoutMs }); // tool.call con session_id propio → { isError, text, data }
await core.snapshot({ recentLimit, projectScope }); // datos estructurados para la UI (admin.snapshot)
await core.listar({ topic, limit, offset }); // Sparks paginados (admin.list) → array (cada stub trae hive_serves). Carga perezosa por topic.
await core.share(ids, visibility);           // compartir/retirar de la Colmena (admin.share) → nº changed
await core.serves(sparkId);                  // entregas federadas de un Spark (admin.serves) → [{ ask_id, to_owner, to_peer, served_at }]
await core.doctor();               // engram doctor --json → diagnóstico normalizado (ver formas.js)
await core.serviceStatus();        // engram servicio status --json → { instalado, activo, detalle, daemon, log } (ver formas.js)
await core.urlPanel();             // engram panel --json → dirección que abre el panel una sola vez (#vale=…); pide una por apertura
await core.comprobarMotor();         // engram actualizar --comprobar --json → { estado, instalada, nueva, motivo } (ver formas.js)
await core.actualizarMotor({ onLinea, recuperar }); // engram actualizar --si --json SIN terminal (con recuperar: --recuperar --si --json); onLinea recibe cada hito `· …` en vivo
                                   // → desenlace normalizado (ver abajo). Nunca rechaza. El llamador cierra su puente antes y lo reabre después.
await core.descargarExtension({ version, destino }); // engram actualizar --extension --json → VSIX ya VERIFICADA por Rust (ver abajo). Nunca rechaza.
await core.estadoDiario();         // engram actualizar --diario --json → { abre: true|false|null, fase, aviso, motivo }
                                   // ¿puede el demonio abrir la base? `null` = no se supo (NO equivale a «abre»). Nunca rechaza.
await core.cerrar();               // para polling + cierra conexión. Idempotente.
```

Funciones sueltas (sirven antes de que exista una instalación, para la primera instalación desde la VSIX):

```js
import { rutaSemilla, carpetaPorDefecto, hallarInstalacionesNode } from '@sugo/engram-client-core';

rutaSemilla(context.extensionPath);          // <extensión>/motor/engram[.exe]: el motor que viaja dentro de la VSIX (no comprueba que exista)
await carpetaPorDefecto(semilla);            // <semilla> instalar --ruta-por-defecto → ?string. La tabla por sistema es de Rust. Nunca rechaza.
await hallarInstalacionesNode(semilla);      // <semilla> relevo --hallar → ?string: una línea de JSON {encontradas:[{raiz,version}], descartadas:[{raiz,motivo}]}
                                             // con las instalaciones 4.x (Node) halladas, o null si la orden falló. Solo lee. Qué es una 4.x es de Rust. Nunca rechaza.
```

### Desenlace de `actualizarMotor()`

`{ desenlace, codigo, exito, instalada, anterior, nueva, protoCambia, avisos, motivo, orden, cola }`. `desenlace` es uno de
`actualizada | al_dia | recuperada | vuelta_manual` (éxito, código 0), `vuelta` (1), `manual` (2, con la `orden` literal
de recuperación que compone Rust), `sin_tocar` (3), o los dos que fabrica la extensión: `sin_informe` (stdout sin JSON legible:
código de uso 4, ejecutable viejo, plazo vencido o fallo de lanzamiento; trae `codigo` y la `cola` de stderr) y `desconocido`
(un desenlace que este código no conoce o que contradice el código de salida del proceso). **Nada que no se entienda se pinta
como éxito**: `exito` solo es true con uno de los cuatro desenlaces de éxito Y su código 0. El plazo es de 30 min (vencerlo mata
el proceso a mitad y deja el diario en una fase intermedia; para eso está `estadoDiario()`).

### Resultado de `descargarExtension()`

`{ estado, codigo, exito, version, ruta, sha256, bytes, motivo, cola }`. `estado` es `descargada` (código 0, con `ruta`: lo único que
se instala), `sin_tocar` (3: la release no trae VSIX para esta plataforma) o `no_se_pudo` (5: red, firma, huella, longitud), más los dos
que fabrica la extensión, `sin_informe` y `desconocido`, con el mismo criterio que el desenlace (de hecho comparten el juicio,
`juzgarSalida` en formas.js). La extensión no comprueba ni calcula huellas: eso es de Rust. Quien instala debe borrar la VSIX después.

### Eventos

- `estado` - en cada `refrescarEstado()`.
- `cambio` - cuando el snapshot difiere del anterior (comparación superficial de
  `daemonVivo` / `status.version` / `status.hive.connected` / `status.pid`).

### `snapshot()` y `admin.snapshot`

Las tools MCP (`stats`, `list_memories`, `pending`) devuelven **texto humano**, no
datos estructurados. Para que panel, extensión y CLI enseñen lo mismo sin
re-implementar las consultas en cada cliente, el core usa el método **server-side**
`admin.snapshot` del demonio (contrato en `docs/daemon-ipc.md`, tabla `admin.*`). Reutiliza los servicios internos del motor.
Forma:

```js
{
  stats,            // estadísticas completas del corpus
  topics,           // [{ topic, n }]  (top-N, elevado desde stats)
  sparksRecientes,  // [ projectListRow stub: id, trigger, topic, created_at_iso, ... ]
  pendientes,       // [ fila prospective: id, trigger, lesson, cue_kind, due_at, ... ]
  handoff,          // { id, resumen, detalle, project_scope, updated_at } | null
  share,            // { total, team, private }  (compartición con la Colmena)
  hive_activity,    // { total_serves, sparks_servidos, ultimas: [{ spark_id, trigger, to_owner, served_at }] }
}
```

Añadir un método `admin.*` **no** sube `proto` (contrato §8).

## Tests

Este paquete es JavaScript (corre dentro de la extensión de VS Code), así que sus pruebas usan el ejecutor de Node; las del motor son `cargo test --workspace` (ver `docs/TESTING.md`).

```bash
node --test extension/core/test/*.test.js
# o: cd extension/core && npm test
```

> En Node ≥26 la forma con directorio a secas (`node --test extension/core/test/`)
> puede fallar al resolver la ruta como módulo; usa el glob `*.test.js`.

Requieren el ejecutable compilado (`cargo build -p engram`, o `ENGRAM_EXE`).

Las pruebas de `comprobarMotor`, `actualizarMotor` y `descargarExtension` contra el ejecutable real necesitan un llavero
vacío para no salir a la red, y eso solo existe con la característica `canal-de-pruebas`. Para ejecutarlas:
`cargo build -p engram --bins --examples` y `ENGRAM_EXE_CANAL_PRUEBAS=1 node --test extension/core/test/*.test.js`.
Sin esa variable (el caso de un ejecutable de producto, como el de `cargo build --release`) se saltan con su motivo.
La integración continua las pasa en un segundo ejecutable compilado así.

- `core.test.js`: contra el **ejecutable real** y un **demonio de Rust real** por escenario, en una
  instalación y un hogar temporales (`test/arnes.mjs`: base, extremo, token y `.env` propios; nunca el
  demonio ni el corpus del usuario). El arranque automático se prueba con un guion falso en el lugar del demonio que
  apunta cada arranque y levanta el demonio real.
- `formas.test.js`: la normalización sobre JSON REALES capturados del ejecutable compilado (`fixtures/*-rust.json`) y,
  donde hace falta una release firmada, sobre la forma documentada en Rust (`*-sintetico.json`).
- `puente.test.js`: el transporte (`Puente`, `ejecutarOrden`, `ejecutarOrdenConProgreso`) contra un ejecutable falso que habla el
  protocolo de líneas: hijo que muere, que no contesta, basura en stdout, respuestas desordenadas, cierre.

> `admin.snapshot` y el resto de métodos se ejercitan ya contra el demonio real (corpus vacío).
