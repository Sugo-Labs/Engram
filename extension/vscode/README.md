# SUGO Engram - extensión de VS Code / VS Codium

Gestiona **SUGO Engram** (servidor MCP de memoria asociativa con embeddings locales)
desde la barra lateral de tu editor: buscador unificado, estado del demonio, preferencias,
doctor, recall y control del demonio. La gestión de Sparks (tabla, filtros, colmena) vive en
el **Panel local**, que se abre desde el propio IDE.

Publicable en **Open VSX** (VS Codium) y en el **Marketplace** de VS Code. API estándar
de VS Code, sin bundler: JavaScript CJS plano, cero dependencias de runtime.

## Qué ofrece

- **Vista Buscar**: buscador unificado (Sparks por recall semántico, topics, preferencias y
  checks de health) con la lanzadera destacada **«🧠 Panel completo»** al Panel local.
- **Vista Estado**: instalación, demonio (pid/uptime/embedder/http/sesiones), Colmena,
  health checks con iconos ✅/❌ y entorno técnico (`engram doctor --json`:
  versión, backend, dispositivo, GPU, corpus).
- **Vista Preferencias**: lista tus preferencias en un bloque plegable por capa (primero las generales, abiertas), con acciones inline editar/borrar y comando de nueva. Escribe por la puerta humana del demonio: no pide repaso ni confirmación, y cada cambio queda como revisión en el historial de preferencias con origen `extension`.
- **Vista Pendientes**: los pendientes de cada proyecto y los últimos cerrados, con el texto completo y acciones para dar por hecho (pide qué lo demuestra), posponer, descartar y reabrir.
- **Status bar**: `N sparks · demonio ✓/✗`; click enfoca la vista.
- **Mapa del corpus**: una pestaña con tus Sparks en 3D y sus relaciones (con la tarjeta gráfica y respaldo en 2D); ver la sección «Mapa del corpus».
- **Comandos** (categoría *Engram*): Refrescar, Doctor, Arrancar/Parar/Reiniciar demonio,
  Abrir panel Engram (dentro del IDE), Recall, Detalle de Spark,
  nueva/editar/borrar preferencia, Estado del demonio y su registro, Ajustes del motor,
  Actualizar Engram (motor y extensión) / Buscar actualizaciones / Recuperar una actualización cortada.

> **Gestión de Sparks = Panel local (0.8.0).** La vista *Sparks* del lateral (topics, listado y
> colmena) se retiró: su relevo es el **Panel local**, más completo (tabla con búsqueda, filtros
> por tipo/topic/visibilidad, paginación de 50 y gestión de colmena por selección múltiple).

## Cómo habla con el motor

La extensión no implementa el protocolo del demonio: lanza el ejecutable `bin/engram` de la
instalación (`engram puente` para el tráfico con el demonio, `engram doctor --json` y
`engram servicio status --json` para el entorno y el estado del demonio). Engram no se añade al
arranque del sistema: lo arranca solo el primer cliente que lo necesita. La extensión no
necesita Node, git ni npm en tu máquina: todo lo que ejecuta es ese ejecutable. Quien lanza un
proceso por ti es el núcleo (`extension/core`) o una terminal visible de la propia ventana.

## Primera instalación

La VSIX trae dentro el motor (`motor/engram[.exe]`, el de tu plataforma). Si no hay ninguna
instalación detectada, la vista *Estado* ofrece **«Instalar SUGO Engram…»** (también en la paleta):

1. Pregunta al propio ejecutable cuál es la carpeta que sugiere para tu sistema
   (`engram instalar --ruta-por-defecto`; la tabla es suya, la extensión no la repite) y te la
   propone en un cuadro de confirmación con **«Instalar aquí»** y **«Elegir otra carpeta»**. El
   cuadro te dice que esa carpeta contendrá el motor, la base y los modelos (cientos de MB), y te
   avisa si la ruta lleva espacios (Antigravity no admite comillas en la orden de sus hooks).
2. Busca una instalación de Engram 4.x con Node (`engram relevo --hallar`, solo lectura; quien
   decide qué es una 4.x y si se puede trasladar es el motor). Si la hay, te lo **pregunta** en un
   cuadro: **«Trasladar mis memorias»** o **«Instalar sin trasladar»** (cerrar el cuadro cancela la
   instalación). Instalar sin trasladar no cierra la puerta: mientras la instalación nueva siga sin
   memorias, puedes traerlas después con `engram relevo`. Tus datos de la 4.x (memorias, modelos y
   ficheros) no se borran ni se cambian: se copian; se cierra su demonio, sus clientes pasan a la
   instalación nueva y su arranque automático (si lo tenía) se quita. Si hay
   varias, eliges cuál en una lista. Tu respuesta viaja en la orden y el motor no vuelve a
   preguntar.
3. Abre una **terminal a la vista** cuyo proceso es ese ejecutable con
   `instalar --en <carpeta> --apply` (más `--trasladar-desde <raíz>` o `--sin-trasladar` si había
   una 4.x): copia el motor a `<carpeta>/bin/`, cablea Claude Code, Antigravity y VS Code,
   **descarga el modelo en el acto** y, si elegiste trasladar, pasa tu corpus, tus modelos y tu
   configuración a la instalación nueva. Es una terminal y no un proceso oculto para que veas el
   progreso de la descarga y del traslado. No añade ningún arranque al iniciar sesión.
4. Al cerrarse la terminal, la instalación se da por buena solo si el proceso salió con código 0
   **y** existe `<carpeta>/bin/engram[.exe]`. Entonces se guarda `sugoEngram.projectRoot` y el
   núcleo se reinicia **sin recargar la ventana**. Si falla, ofrece **«Reintentar»** (la orden es
   idempotente) o elegir otra carpeta. Reinicia después tu cliente MCP para que use los hooks y el
   servidor nuevos.

Si tu extensión no trae el motor (instalada desde un mercado o fork que lo descartó), el comando
lo dice y remite al **ejecutable suelto de la release**: se instala con la misma orden
(`instalar --ruta-por-defecto`, luego `instalar --en <carpeta> --apply`) y después se señala la
carpeta con **«Ubicar instalación existente…»**. En Linux y macOS la extensión da permiso de
ejecución al motor de la VSIX antes del primer lanzamiento. La instalación se prueba con la
extensión corriendo en la misma máquina que el motor (VS Code remoto, WSL y SSH no están
declarados).

## Panel local dentro del IDE

El comando **«Abrir panel Engram (dentro del IDE)»** (la lanzadera **«🧠 Panel completo»** en lo
alto de la vista *Buscar*, o desde la paleta) embebe el **panel local** de Engram (tabla de
Sparks, filtros y vista de la colmena) en una pestaña del editor, sin salir del IDE ni abrir el
navegador.

Ese panel lo sirve el **propio demonio** (`engram demonio`): cuando arranca con `ENGRAM_HTTP=1`, expone
el panel por REST en **loopback** (`127.0.0.1`, puerto `ENGRAM_HTTP_PORT` o `3001` por
defecto), compartiendo el ÚNICO proceso dueño de la base de datos. Así se evita levantar un
segundo motor sobre el mismo corpus (lo que el demonio existe para impedir).

Si el REST está **desactivado**, el panel lo detecta y ofrece un botón **«Activar y reiniciar
demonio»**: con un clic escribe `ENGRAM_HTTP=1` en el `.env` del proyecto y reinicia el demonio
para servir el panel. Como el acceso es loopback, el panel **no queda expuesto a la red**.

Los datos del panel solo se sirven con una **sesión**: cada vez que se abre, la extensión pide al
motor (`engram panel --json`) una dirección que vale para una sola apertura y caduca a los 2
minutos, y el panel la canjea por su sesión. Así, otro proceso o usuario de la máquina no puede leer
ni modificar tu corpus por ese puerto. La sesión caduca tras 35 minutos sin usar el panel o a las 12
horas; basta con volver a abrirlo.

## Mapa del corpus

Un mapa de tu memoria entera, en una pestaña del editor: cada Spark es un punto (más grande cuanto más importante) y cada relación entre ellos, una línea, en un espacio en 3D que puedes girar. Lo que queda cerca se ve más grande y brillante; lo lejano, más pequeño y tenue. Los proyectos que tienes abiertos se iluminan con tres niveles de luz: lo de tus proyectos brilla, lo que se parece a ellos se ve con luz media y el resto queda como fondo tenue, siempre a la vista.

Se abre solo la primera vez, en cada ventana, que pulsas el icono de Engram en la barra lateral. Cuando quieras verlo de nuevo, usa la orden **«Engram: Abrir mapa del corpus»** o el botón del grafo en la cabecera de la vista de estado; si ya está abierto, te lo trae al frente.

- **Leyenda**: cada clase de relación tiene su color y su número de líneas; púlsala para mostrarla u ocultarla. Tu elección se recuerda al volver a abrir VS Code.
- **Proyectos**: la lista flota en una esquina y empieza resumida, con los encendidos y los más grandes (**Ver los N** la despliega entera). Enseña cuántos Sparks tiene cada uno; púlsalos para encenderlos o apagarlos y ver cómo cambia la luz del mapa.
- **Moverte**: arrastra para girar el mapa y usa la rueda para acercar o alejar; para desplazarlo, arrastra con el botón derecho, con la rueda pulsada o con Mayús pulsada. Con doble clic el mapa vuelve a encajarse entero (también con el botón **Encajar**). Tras unos segundos con el ratón quieto el mapa gira despacio solo, y se para en cuanto lo tocas.
- **Señalar**: al pasar el ratón por un punto verás su número, su disparador, su tema, su proyecto, su importancia y cuántas relaciones tiene de cada clase; sus vecinos y sus líneas se resaltan.
- **Detalle**: pulsa un punto para abrir el detalle de ese Spark.

Si prefieres que no se abra por su cuenta, desactiva el ajuste `sugoEngram.grafo.abrirAlEntrar`; la orden y el botón siguen funcionando.

Con un tema oscuro y una tarjeta gráfica que lo permita, el mapa se pinta con ella (fibras que brillan y puntos con halo, con impulsos de luz que recorren los proyectos encendidos). Si el equipo no la ofrece, o el tema es claro, se pinta con un lienzo sencillo y, cuando es por falta de tarjeta gráfica, la barra de arriba lo dice. Si el pintor sencillo es el que pinta, el mapa se ve igual y se gira del mismo modo, pero sin impulsos de luz ni giro automático. Para tener el mapa quieto, desactiva `sugoEngram.grafo.animacion`.

## Ajustes del motor

El comando **«Ajustes del motor…»** (icono $(gear) en la cabecera de la vista *Estado*,
o desde la paleta) abre un editor sobre el **`.env` real** del proyecto.

**Fuente única, por diseño:** las variables del motor **no** se duplican como *settings* de VS
Code. El `.env` es la **única fuente de verdad** - el demonio lo lee al arrancar; tener también
ajustes en VS Code crearía dos fuentes que derivan (*drift*) y habría que decidir cuál gana. Por
eso la extensión edita el `.env` directamente en vez de replicar sus claves.

**El catálogo lo sirve el motor (0.9.0).** Hasta la 0.8.2 el editor se fabricaba su propio catálogo
leyendo `.env.example` - una segunda lista, escrita a mano, que envejecía sola. Ahora pide al motor
su catálogo real (las **130 variables** de `recursos/env-catalog.json`) por el canal del demonio, con el
estado de cada una: si manda tu `.env`, el entorno del sistema o el valor por defecto del código, y
si un ajuste guardado está **pendiente de reinicio**. Es exactamente lo que ve la pestaña *Config*
del panel local: dos superficies, un solo catálogo.

Cada variable trae para qué sirve, su valor por defecto y la recomendación, con el control que le
corresponde (interruptor, desplegable con la explicación de cada opción, o campo con su rango).
Con **niveles de protección para no degradar el recall**: se abre con las variables seguras a la
vista, un interruptor destapa las **avanzadas** (con aviso) y las de **motor** quedan con candado,
de solo lectura - las calibra el propio motor, y quien rechaza editarlas es el servidor, no solo la
interfaz. Los valores sensibles se muestran enmascarados. **«Volver al default»** *comenta* la línea
en el `.env` (reversible, conserva el valor). Los cambios **no se aplican hasta reiniciar el
demonio**: el editor avisa de cuáles están pendientes y ofrece un botón para reiniciarlo.

## Actualización de Engram (motor y extensión)

Una sola versión para todo: la VSIX de la release `X.Y.Z` lleva el motor `X.Y.Z`. La extensión es la
puerta; quien sabe comprobar, actualizar, bajar la VSIX y **verificar** su firma y su huella es el
ejecutable (`engram actualizar`, `engram actualizar --extension`). La extensión nunca verifica ni
calcula huellas: instala la ruta que Rust le entrega.

- **Comprobación** automática y silenciosa (al arrancar y al recuperar el foco cada 4 h):
  `engram actualizar --comprobar --json`. Solo avisa si hay un motor nuevo o si la extensión no
  coincide con el motor; si todo coincide, no molesta. Si el usuario desactivó la comprobación, el
  ejecutable lo dice como motivo y se muestra tal cual.
- **Actualizar** siempre con clic, con modal: **«Actualizar Engram (motor y extensión)…»**. La
  extensión cierra su puente, lanza `engram actualizar --si --json` (sin terminal, con el progreso en
  vivo), interpreta el desenlace (actualizada, al día, vuelta atrás, intervención manual, sin tocar…),
  reabre el puente y, si la extensión no coincide con el motor, baja con Rust la VSIX de esa versión,
  la instala con la API de la ventana y borra el fichero. La recarga de la ventana se ofrece solo
  **después** de que la actualización haya terminado, en una única notificación.
- **Recuperar**: si una actualización quedó a medias (luz, ventana cerrada) el demonio se niega a abrir
  la base. El árbol de *Estado* lo muestra con un banner (según `engram actualizar --diario --json`) y
  el botón **«Recuperar»** lanza `engram actualizar --recuperar`.
- **VS Code remoto (WSL/SSH)** no está soportado en 5.0: instalar y actualizar deben hacerse con la
  extensión corriendo en la misma máquina que el motor.

## Probar en desarrollo (F5)

1. Abre `extension/vscode/` en VS Code o VS Codium (esta extensión es JavaScript: para desarrollarla sí hace falta Node).
2. Pulsa **F5** → arranca un *Extension Development Host* con la extensión cargada
   (usa `.vscode/launch.json`, `extensionDevelopmentPath`).
3. La extensión detecta la instalación desde el core; si no la encuentra, fija el ajuste de usuario
   `sugoEngram.projectRoot` (abrir la carpeta del proyecto no basta).

En desarrollo el cliente core se carga desde `../core/index.js` (el monorepo).

## Empaquetar la VSIX (cinco, una por plataforma)

Una sola versión para todo: la VSIX de la release `X.Y.Z` es `X.Y.Z` y lleva el ejecutable `X.Y.Z`.
Quién decide cada cosa, sin copiarla:

| Dato | Dueño |
|---|---|
| Versión de la VSIX | el ejecutable (`engram --version`); el `package.json` del repo no se toca |
| Destino de VS Code y nombre canónico de VSIX y ejecutable | Rust (`actualizador::objetivo`), vía `cargo run -q -p engram-motor --example emitir_manifiesto -- --nombres --version X.Y.Z` |
| Qué entra en la VSIX (`dist-core/`, `motor/engram[.exe]`) | `scripts/preparar-vsix.js` (lo que se excluye: `.vscodeignore`) |

Scripts (`extension/vscode/scripts/`, no viajan en la VSIX):

- `preparar-vsix.js --exe <ruta>`: copia `extension/core` a `dist-core/` y el ejecutable a
  `motor/engram[.exe]` (con bit de ejecución). Sin `--exe` o con un fichero inexistente falla:
  nunca sale una VSIX sin motor.
- `construir-vsix.js --exe <ruta> [--salida <carpeta>]`: construye UNA VSIX, la del objetivo de la
  máquina. Lee la versión del ejecutable, pregunta nombres a Rust, prepara, estampa la versión en el
  `package.json` solo mientras empaqueta (después lo restaura byte a byte), ejecuta `vsce package
  --target <destino> --out <salida>/<nombre canónico>`, limpia `dist-core/` y `motor/` y verifica.
  Usa el `@vscode/vsce` ya instalado (busca en `node_modules` hacia arriba); no usa `npx` y no
  descarga nada.
- `verificar-vsix.js <vsix> --exe <ruta>`: verificación previa a publicar. Abre la VSIX como zip y
  comprueba nombre == canónico de Rust, `motor/engram[.exe]` idéntico byte a byte al ejecutable,
  `dist-core/` presente, sin `test/` ni `scripts/`, y `version` empaquetada == versión del ejecutable.

### Pipeline de release (a ejecutar en cada una de las cinco máquinas de compilación)

Objetivos: `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
`aarch64-apple-darwin`, `x86_64-apple-darwin`. En CADA una, desde la raíz del repositorio y con la
carpeta `release/` como destino común de lo que se sube:

```bash
cargo build --release -p engram
npm install --no-save @vscode/vsce@<versión fijada>      # solo herramienta de build
V=$(target/release/engram --version | cut -d' ' -f2)
# nombre canónico del ejecutable suelto (lo da Rust, no se escribe a mano):
EXE=$(cargo run -q -p engram-motor --example emitir_manifiesto -- --nombres --version "$V" | sed -n 's/^ejecutable=//p')
mkdir -p release && cp target/release/engram "release/$EXE"   # en Windows: engram.exe
node extension/vscode/scripts/construir-vsix.js --exe target/release/engram --salida release
```

Cada máquina deja en `release/` su ejecutable y su VSIX. Un paso posterior reúne las cinco
`release/` en UNA carpeta (los nombres son únicos por objetivo, no colisionan) y sobre ella:
`emitir_manifiesto <carpeta> --version "$V"` → `firmar_release firmar <carpeta>/manifiesto.json`
(semilla por entorno) → se suben los diez binarios y, AL FINAL, manifiesto y firma. El workflow que
lo automatiza es otra pieza y aún no existe.

Desarrollo local sin empaquetar: la extensión carga el core desde `../core/index.js`; la VSIX lo
trae en `./dist-core/index.js` (fallback automático). Instalación manual de una VSIX construida:
"Extensions: Install from VSIX…".

## Ajustes

| Ajuste | Defecto | Descripción |
|---|---|---|
| `sugoEngram.projectRoot` | `""` | Carpeta de la instalación (absoluta y local). Vacío = se detecta por `ENGRAM_HOME` y los ganchos de tu perfil. |
| `sugoEngram.pollIntervalMs` | `15000` | Intervalo del polling de estado del demonio. |
| `sugoEngram.dbPath` | `""` | Ruta absoluta y local a la BD SQLite (opcional). |
| `sugoEngram.grafo.abrirAlEntrar` | `true` | Abre el mapa del corpus la primera vez, en cada ventana, que se muestra el panel de Engram. |
| `sugoEngram.grafo.animacion` | `true` | Anima el mapa (impulsos de luz, latido y giro automático) cuando se pinta con la tarjeta gráfica y la pestaña está a la vista. |

Por seguridad, `projectRoot`, `dbPath` y `pollIntervalMs` solo se leen de los ajustes de usuario: lo que
defina un proyecto se ignora. La extensión no se activa en carpetas sin confianza.

## Límites de la v1

- Solo lectura sobre el corpus salvo: preferencias (crear/editar/borrar, sin gestionar capas) y compartir/retirar
  un Spark de la Colmena desde su detalle. No hay `remember`/`supersede` desde la UI. El
  termómetro `mark_useful` NO se dispara desde la UI (0.8.0): debe nacer del uso real del
  agente; un click humano de navegación falsearía la señal que auto-regula el corpus.
- Sin bundler ni tests de integración con GUI; verificación por `test/smoke.js` (node puro).
- El demonio y la instalación los gestiona el core; la extensión es un cliente. Al abrir VS Code
  arranca el demonio una vez por ventana; si después lo paras, no lo vuelve a levantar por su cuenta.
