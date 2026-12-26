# SUGO ENGRAM

> *La huella del razonamiento.*

Memoria asociativa para tu asistente de código. Cada recuerdo es un par atómico *situación → lección*; cuando el asistente va a hacer algo, Engram le devuelve por similitud semántica los recuerdos que más se parecen a lo que tiene entre manos.

Pensado para quien trabaja con asistentes de IA (Claude Code, Antigravity, VS Code, Cursor y cualquier cliente del [Model Context Protocol](https://modelcontextprotocol.io/)) y no quiere repetirles cada sesión lo que ya decidió, probó o descartó.

Todo corre en tu máquina: sin claves de API, sin coste por uso y sin enviar tus memorias a terceros. Un producto **SUGO Labs**. Evolución por versiones: [CHANGELOG.md](CHANGELOG.md).

---

## Novedad 5.0: un solo ejecutable nativo

La versión 5.0 traspasa el motor entero de Node.js a **Rust**. Para ti, que usas Engram:

- **Un solo fichero.** Sin Node, sin npm y sin `node_modules`: el motor es un ejecutable nativo, `engram`, que incluye el almacén SQLite y calcula dentro de sí mismo los dos modelos (embeddings y reordenado).
- **Tu memoria sigue siendo tu memoria.** Mismo corpus SQLite, mismos hooks y mismo panel local, con 17 herramientas MCP.
- **Las órdenes `npm run X` pasan a ser `engram X`**: `npm run doctor` es `engram doctor`, `npm run service` es `engram servicio`, `npm run upgrade` es `engram actualizar`.
- **Actualizaciones firmadas.** `engram actualizar` comprueba la firma y la huella de cada versión, conserva la anterior para volver con `--volver` y vuelve sola a ella si algo falla a mitad.
- **Colmena:** si tu equipo usa la Colmena, la 5.0 necesita el bróker 0.8.0 o superior (si no lo administras tú, consulta con quien lleve tu Colmena).
- **Hay rupturas** para quien llama al REST local desde sus propios scripts o venía de una 4.x: están al principio de la entrada 5.0.0 del [CHANGELOG](CHANGELOG.md).

---

## Filosofía

La memoria humana no se carga "por archivo". Cuando alguien dice *"manzana"*, no abrimos un cajón etiquetado «MANZANA»: se nos disparan a la vez el árbol, el color, el olor, el sabor, el recuerdo de una merienda concreta. Es **recuperación asociativa**, y es así como recordamos de verdad.

**SUGO Engram** le da esa misma clase de memoria a un asistente de IA. Tres ideas:

- **Guarda experiencia, no conocimiento.** Un buscador o un RAG te traen *los libros*: información que ya estaba escrita. Engram guarda **lo que aprendiste usando esos libros**: «esto lo probamos y salió mal por esto», «aquí decidimos X y por este motivo». Lo que un compañero veterano lleva en la cabeza y un recién llegado no.
- **Un recuerdo es razonamiento ya hecho.** Cada memoria (un **Spark**) es un par *situación → lección*: la próxima vez que aparezca esa situación, no hay que volver a pensarla desde cero.
- **Recuerda por olfato, no por carpeta.** No se busca por etiqueta ni por nombre de archivo: Engram devuelve los recuerdos que *se parecen* a lo que el asistente tiene entre manos. Y las conexiones entre recuerdos **emergen del uso** (lo que se recuerda junto queda enlazado).

### Frugal con tu contexto

Cada token que Engram inyecta compite con tu conversación y tu código. Por eso un Spark llega **entero** (situación, lección y evidencia) o como **llave** (su situación íntegra, con la que recuperar la lección completa bajo demanda); `recall` sirve completos los de arriba y el resto en modo índice, y lo ya servido entero en la sesión vuelve como referencia corta. Para ajustar la profundidad basta el dial `effort` de `recall` (`low`, `medium`, `high`, `max`).

---

## Instalación

### Con la extensión de VS Code (recomendada)

1. Instala la extensión **SUGO Engram** en VS Code o VS Codium. Existe una por plataforma (la página de Releases del repositorio publica la VSIX de cada una) y lleva el motor dentro.
2. En la vista *Estado* pulsa **«Instalar SUGO Engram…»**. La extensión propone una carpeta (el motor, la base y los modelos ocupan cientos de MB) y abre una terminal a la vista con la instalación.
3. La instalación copia el motor a `<carpeta>/bin/`, cablea los clientes que encuentra (Claude Code, Antigravity y VS Code), crea la base de datos y descarga los modelos (una sola vez; después funciona sin conexión).
4. Reinicia tu cliente MCP para que cargue los hooks y el servidor nuevos.

Hoy instalar y actualizar requieren que la extensión corra en la misma máquina que el motor (VS Code remoto, WSL y SSH aún no están soportados).

La extensión también abre un **mapa del corpus** en una pestaña del editor: tus Sparks activos colocados en 3D según sus relaciones, con un color por proyecto y los de tus carpetas abiertas encendidos. Se gira, se amplía y se desplaza; al señalar un Spark ves sus datos y al pulsarlo se abre su ficha. Se pinta con la tarjeta gráfica y, si no la hay o el tema es claro, con un pintor sencillo en 2D. El mismo mapa está en el panel local.

### Con el ejecutable suelto

Descarga de la página de **Releases** el ejecutable de tu plataforma (la versión va en el nombre; aquí, la 5.3.0):

| Plataforma | Fichero |
|---|---|
| Windows x64 | `engram-5.3.0-x86_64-pc-windows-msvc.exe` |
| Linux x64 | `engram-5.3.0-x86_64-unknown-linux-gnu` |
| Linux ARM64 | `engram-5.3.0-aarch64-unknown-linux-gnu` |
| macOS Apple Silicon | `engram-5.3.0-aarch64-apple-darwin` |
| macOS Intel | `engram-5.3.0-x86_64-apple-darwin` |

Antes de ejecutarlo:

- **Linux y macOS:** dale permiso de ejecución con `chmod +x <fichero>`.
- **macOS:** el sistema marca lo descargado en cuarentena; quítala con `xattr -d com.apple.quarantine <fichero>`.
- **Windows:** el ejecutable no está firmado, así que SmartScreen puede avisar al abrirlo. Pulsa «Más información» y «Ejecutar de todas formas». Con «Smart App Control» activado, Windows 11 puede bloquearlo sin ofrecer «Ejecutar de todas formas»: desactiva Smart App Control o espera a una versión firmada.

En las órdenes de esta sección, `engram` es el fichero que acabas de descargar: ejecútalo con su ruta (por ejemplo `./engram-5.3.0-x86_64-unknown-linux-gnu`). Desde una terminal:

```bash
engram instalar --ruta-por-defecto           # imprime la carpeta que sugiere para tu sistema
engram instalar --en <carpeta> --apply       # crea la instalación, cablea los clientes y prepara los modelos
```

Sin `--apply` solo enseña el plan. Con `--en`, el ejecutable se copia a `<carpeta>/bin/`, cablea los clientes y descarga los modelos (`--sin-modelo` los salta; se bajan luego con `engram preparar`). Repetirla no rompe nada.

**La carpeta queda solo para ti.** El instalador quita el acceso a las demás cuentas del equipo, también si la carpeta ya existía o está en la raíz del disco (`C:\Engram`). No pongas en ella ficheros que otros tengan que leer. Si la creó otra cuenta, no instala nada y te da la orden para ponerla a tu nombre.

**Modelos y redes con proxy.** Los dos modelos por defecto se comprueban contra su huella SHA-256 y su tamaño oficiales: al descargarlos y, una sola vez, si los dejaste tú a mano en la carpeta de modelos (si no cuadra, Engram no lo borra ni se detiene: te avisa, sigue usándolo y te dice cómo cambiarlo). Con una URI propia (`ENGRAM_QWEN_GGUF_URI`, `ENGRAM_RERANKER_GGUF_URI`) o una ruta propia no se verifica. Engram no descarga a través de un proxy (`HTTPS_PROXY` y similares); si la descarga falla por conexión y hay uno en tu entorno, el mensaje te lo recuerda. Tienes dos salidas: apuntar a un espejo accesible con `MODEL_ENDPOINT` (o `HF_ENDPOINT`), o descargar el fichero con el navegador, dejarlo en la carpeta de modelos con su nombre exacto y lanzar `engram preparar`, que lo reconocerá y comprobará.

**La orden `engram` queda en tu PATH.** Al instalar, `engram` se puede llamar por su nombre. **Windows:** el instalador añade `<carpeta>\bin` al final del PATH de tu usuario (nunca al de la máquina, y sin tocar el resto de entradas): abre una terminal nueva para que lo vea. **Linux y macOS:** crea un enlace `engram` en `~/.local/bin`, solo si esa carpeta existe y está en tu PATH; no edita ningún fichero de perfil (`.bashrc`, `.zshrc`…) y no pisa un `engram` tuyo. Si no puede (esa carpeta no está en el PATH, el PATH de Windows quedaría demasiado largo o falla la escritura), la instalación no falla: al terminar te avisa y te da la orden con la ruta completa (`<carpeta>/bin/engram`, `engram.exe` en Windows); puedes añadir esa carpeta al PATH a mano. `engram desinstalar` retira solo lo que puso, y solo si apunta a esta instalación. Los clientes que cablea el instalador apuntan siempre a la ruta completa, así que no dependen del PATH.

Para comprobar el resultado: `engram verificar` (veredicto verde o rojo; sale con error si algún cliente sigue arrancando la 4.x, porque su memoria iría a la base vieja) y `engram doctor` (versión, modelos, GPU y estado del corpus). Si lo único pendiente es algo que te toca hacer a mano (clientes que siguen en la 4.x), el instalador y `engram preparar` dicen que Engram está instalado y qué falta, sin mandarte repetir la instalación. La guía paso a paso, cliente por cliente, está en [docs/QUICKSTART.md](docs/QUICKSTART.md); para deshacerlo, `engram desinstalar` (nunca borra tus datos salvo con `--borrar-datos`).

El instalador también deja disponible la skill de minado de experiencia (`SLE-minar`), que va dentro del ejecutable: la enlaza en `~/.claude/skills` (reapunta el enlace que dejó la 4.x u otra instalación de Engram, o uno roto, sin tocar nada tuyo) y `engram desinstalar` la retira.

También deja la orden `/engram-limpia`, que limpia a fondo la lista de pendientes: busca pruebas de cuáles están hechos, desfasados o repetidos, cierra los que las tienen, pone al día el resto y te cuenta el resultado. Si un mismo programa aparece con varios nombres de proyecto, te propone unirlos. Si se lo pides, repasa tus preferencias, pero solo te propone cambios. Los clientes que admiten prompts MCP la tienen además como prompt `engram-limpia`.

Con Claude Code también deja la orden `/engram-panel`, que abre el panel local en el navegador del sistema, con las carpetas del proyecto encendidas en el mapa y sin que quede en la conversación nada que dé acceso: es otra carpeta con `SKILL.md` en `~/.claude/skills`, que llama a `engram panel`, y `engram desinstalar` la retira igual. Si el panel está apagado, te dice cómo encenderlo. A mano, `engram panel --no-open` te da una dirección para abrirlo tú: vale para una sola apertura y caduca a los 2 minutos.

### Requisitos

| Componente | Requisito |
|---|---|
| Sistema | Windows x64, Linux x64 o ARM64 (glibc), macOS Apple Silicon o Intel (macOS: ver nota) |
| Node, npm, compiladores | Ninguno |
| Disco | El motor, la base y dos modelos GGUF (embeddings y reranker; solo el reranker pesa unos 650 MB) |
| Red | Solo para descargar los modelos y para actualizar |
| Cuentas o claves | Ninguna |

**macOS, en pruebas.** Los ejecutables de macOS se compilan y pasan la batería automática en cada versión, pero todavía no los hemos instalado en un Mac real. Si lo usas en Mac y algo no va, cuéntanoslo en las [incidencias](https://github.com/Sugo-Labs/Engram/issues).

El motor corre en el procesador. El reordenado de resultados se acelera en una gráfica NVIDIA si la hay (el instalador deja `ENGRAM_GPU=cuda` en el `.env` cuando la detecta y tú no has elegido) y, si no, trabaja sobre un tramo reducido de resultados. La aceleración en GPU integrada, Vulkan o NPU no existe todavía. `engram doctor` dice qué ha detectado.

---

## Si vienes de la 4.x

### Qué no hacer

**No intentes actualizar una 4.x a la 5 con las órdenes de la 4.x.** Su aviso de versión nueva dirá «hay versión nueva v5.x.x… npm run upgrade» (con el número de la última 5 publicada), pero `npm run upgrade` falla con mensajes como «refusing to merge unrelated histories» o «Tu master local divergió de origin». Es lo esperado: no rompe nada y la 4.x sigue funcionando como siempre. Tampoco fuerces el cambio con git: poner la carpeta de la 4.x en una etiqueta de la 5 la dejaría inservible. El paso se hace descargando el ejecutable de la 5 desde la [página de versiones](https://github.com/Sugo-Labs/Engram/releases); sirve cualquier 4.x, sin pasos intermedios.

### Antes de empezar

**Cierra todos tus clientes** (Claude Code, Antigravity, Cursor, VS Code…). Si queda abierto alguno que use la 4.x, `engram relevo --apply` no empieza: te dice cuáles (con su número de proceso, el programa que lo lanzó y, si se sabe, la aplicación que hay que cerrar para soltarlo, p. ej. «dentro de VS Code»), no toca nada y sale con código 3. Si ya los has cerrado y siguen quedando procesos huérfanos (el traslado te dice que ya no pertenecen a ningún cliente abierto), repite con `--cerrar-clientes` y los cierra él; no guardan datos.

### Cómo se hace

Al instalar la 5.0 por primera vez (`engram instalar --en <carpeta> --apply`, o la extensión de VS Code con sus botones) el instalador **detecta tu 4.x y te pregunta** si traslada tus memorias, modelos y configuración. Para no preguntar: `--trasladar`, `--trasladar-desde <carpeta>` o `--sin-trasladar`. Si ya has cerrado los clientes y quedan procesos huérfanos, `engram instalar --en <carpeta> --trasladar --apply --cerrar-clientes` hace lo mismo que `--cerrar-clientes` en `engram relevo`. Responder que no, no cierra la puerta: mientras la instalación nueva siga sin memorias, `engram relevo` te las trae después. Lo que sigue describe el traslado a mano, que hace lo mismo con más control:

```bash
engram relevo                 # solo enseña el plan completo, no toca nada
engram relevo --apply         # hace el traslado
```

Si tienes varias 4.x o la 4.x no está donde se espera, indícala con `--desde <carpeta de la 4.x>`; la 5.0 se toma de la instalación desde la que ejecutas `engram` (y, si ese ejecutable aún no está instalado, de la carpeta por defecto): si es otra, añade `--en <carpeta de la 5.0>`. `engram relevo --hallar` solo muestra qué 4.x encuentra. Otras opciones: `--sin-modelo` (no prepara el modelo al terminar), `--sin-arranque` (no mira ni toca el arranque automático) y `--dejar-atras` (ver «Casos especiales»). Ayuda completa: `engram relevo --help`.

Con `--apply`, para la 4.x, copia y verifica el corpus, trae los modelos y la configuración, instala la 5.0, cablea tus clientes y quita el arranque automático de la 4.x, sin poner otro. Con un corpus pequeño tarda medio minuto. No escribe en la carpeta de la 4.x, que sigue ahí tal como estaba; lo único que cambia en ella es lo que su propio demonio hace al cerrarse, como en cualquier apagado, y una marca temporal que el traslado pone mientras dura y retira al terminar. Antes de copiar cierra los procesos de escucha de la 4.x (uno por cada sesión abierta de un cliente; no guardan datos) y, si su demonio está en marcha, le pide un cierre limpio (nunca lo mata). Si trabajas con una base ya existente, Engram hace antes de migrarla una **copia verificada** en una carpeta `pre-5.0.0/` junto a ella, que no se borra nunca sola.

### Qué clientes cambia y cuáles no

Solo cambia las entradas que apuntaban a la 4.x trasladada, y deja una copia `.bak-<fecha>` al lado de cada fichero que modifica:

- **Los cambia solo:** Claude Code (los avisos y el servidor MCP de usuario, y los `.mcp.json` y avisos de los proyectos que Claude Code conoce), Antigravity, Cursor (`~/.cursor/mcp.json`) y Gemini CLI (`~/.gemini/settings.json`).
- **Solo los detecta** y te da el fragmento exacto para pegar: Claude Desktop, Windsurf, VS Code (el fichero `mcp.json` de usuario) y Codex.
- **Claude Code de ámbito local** (una entrada solo de esa carpeta) no se toca: se quita con `claude mcp remove engram --scope local`, ejecutado en esa carpeta.

Si al terminar queda algún cliente usando la 4.x, el traslado lo lista y sale con código 1. Arréglalo como indica y repite `engram relevo --apply` para comprobarlo. Después del traslado, `engram verificar` (que sale con error en ese caso) y `engram doctor` te avisan si algún cliente sigue arrancando la 4.x o si se han guardado memorias en ella.

### La extensión de VS Code

El instalador la pone o la sustituye sola en los editores de la familia VS Code que tengan orden de consola. La de la 4.x (0.9.x) nunca se queda: si no puede sustituirla, la desinstala, y si ni eso puede, el traslado termina con un error que dice cómo quitarla a mano. Después, recarga la ventana del editor. `engram instalar-extension [--vsix <fichero>]` repite solo este paso (`--vsix` sirve sin conexión: lee antes la versión de la VSIX, no instala una ilegible ni una de la 4.x y no retrocede la extensión de un editor salvo con `--permitir-retroceso`). Sale con 0 si todos los editores con orden de consola quedan al día; un editor que solo carece de orden de consola (como el servidor remoto de VS Code) es un aviso con el camino manual, «Instalar desde VSIX…» con la carpeta de la VSIX, no un error. Sale con 1 si un editor con orden se queda sin la extensión o con una más vieja, o sigue viva una de la 4.x, y con 2 si la orden está mal escrita.

### Si se corta o hay que repetir

Repetir es seguro. `engram relevo --apply` sin indicar carpeta repasa un traslado ya hecho. Si se cortó a medias (un apagón, un cierre), repite la misma orden: lo ya copiado es consistente y se completa sin duplicar nada. Si la 4.x ha seguido guardando memorias después del traslado y **nadie ha usado todavía la 5.0**, repetir sustituye su corpus por una copia nueva y completa del de la 4.x; si ya has usado la 5.0, no se toca (ver el código 5). Mientras dura el traslado, el demonio de la 5.0 no arranca aunque lo relance el sistema; vuelve solo al terminar.

### Códigos de salida de `engram relevo`

| Código | Significado |
|---|---|
| 0 | Hecho, simulación (sin `--apply`) o nada que repasar. |
| 1 | Falló un paso (repetir la orden suele completarlo, salvo que el mensaje diga otra cosa); o el traslado está hecho, pero queda algún cliente usando la 4.x; o está hecho, pero no se pudo comprobar que la 4.x esté parada (el mensaje dice por qué); o está hecho, pero no se pudo quitar el arranque automático de la 4.x (el mensaje dice cómo quitarlo a mano). |
| 2 | No hay una 4.x que trasladar, hay varias (indica una con `--desde`) o la orden está mal escrita. |
| 3 | La 4.x sigue en uso (clientes abiertos, un proceso que no se deja cerrar, un demonio que no se para o vuelve, memorias nuevas en su base durante el traslado); `MCP_MEMORY_DB` está en el entorno o en la configuración de un cliente de esa 4.x; o la base de la instalación nueva es la de la 4.x o está dentro de su carpeta. No se da por terminado. |
| 4 | Todo quedó hecho, pero falta bajar el modelo: basta `engram preparar` con red. |
| 5 | La instalación nueva ya tiene memorias y a la 4.x le quedan otras que no están en ella: no se ha tocado nada (ver «Casos especiales»). |

### Casos especiales

- **Código 5: dos corpus que no se pueden fusionar.** Ocurre cuando ya has usado la 5.0 y la 4.x tiene memorias que no están en ella. Todavía no se pueden juntar los dos corpus. Tienes dos salidas: `--dejar-atras` completa el traslado sin traer esas memorias (no se borran: siguen en la base de la 4.x), o bien borras la instalación nueva con `engram desinstalar --apply --borrar-datos` y vuelves a trasladar. Ojo: `--borrar-datos` borra **todo lo que hayas guardado en la 5.0** y no se puede deshacer; antes te enseña qué se pierde y te pide escribir «borrar» (sin terminal, hay que añadir `--confirmo-borrar-datos`).
- **`MCP_MEMORY_DB` en el entorno o en la configuración de un cliente** detiene el traslado (código 3), porque la 4.x usaría esa base y no la de su `.env`. Si esa es la base de tu 4.x, anótala en el `.env` de la 4.x y quítala del entorno y de la configuración del cliente. Una ruta relativa en el `.env` de la 4.x se entiende desde la carpeta de la 4.x, como hace ella.
- **La base de la instalación nueva dentro de la 4.x.** Si el `.env` de la 5.0 apunta a la base de la 4.x o a algo dentro de su carpeta, el traslado se detiene (código 3) sin tocar nada: pon allí una ruta fuera de la 4.x.
- **Una 4.x sin base.** Si no hay ninguna base donde dice el `.env` de la 4.x, el plan y el final del traslado lo avisan: la 5.0 empezará vacía. Si tus memorias estaban en otro sitio, anota esa ruta en el `.env` de la 4.x y repite antes de usar la 5.0.
- **Colmena.** La 5.0 necesita el bróker 0.8.0 o posterior y solo intercambia memorias con nodos 5.x: un equipo mixto no comparte hasta que todos pasen a la 5.
- **Antigravity y carpetas con espacios.** Antigravity no admite rutas con espacios en sus avisos. En Windows, si la carpeta de instalación los lleva (por ejemplo, por el nombre de tu usuario), los avisos se cablean con la ruta corta del ejecutable y funciona con la carpeta por defecto. Si el sistema no da ruta corta, Engram avisa una sola vez y conviene instalar en otra carpeta: `engram instalar --en C:\Engram --apply`.

---

## Volver a la 4.x

Se puede, y está probado. Lo que guardes en la 5.0 **no** vuelve a la 4.x: la 4.x conserva las memorias que tenía en el momento del traslado.

1. Desinstala la 5.0: `engram desinstalar --apply`. Retira sus avisos, sus servidores MCP, la extensión 5.0 de VS Code y el arranque automático que dejara una versión anterior, y conserva tus datos salvo que añadas `--borrar-datos` (que pide confirmación: escribir «borrar», o `--confirmo-borrar-datos` si no hay terminal). Si no puede descablear algún cliente, se detiene antes de borrar el motor. También limpia las carpetas de proyecto donde se instaló, aunque Claude Code no las conozca. Avisa de las sesiones abiertas y toma el cerrojo de la instalación antes de parar el demonio, para que ningún cliente lo relance a mitad. Los clientes que Engram no edita (Claude Desktop, Windsurf, el `mcp.json` de usuario de VS Code y Codex) los lista si siguen apuntando a la 5.0, con el fichero y la entrada que tienes que quitar a mano.
2. En la carpeta de la 4.x, ejecuta `node bin/init-engram.js --apply`: vuelve a cablear tus clientes a Node.
3. Si quieres la extensión de VS Code de la 4.x, instálala a mano: la desinstalación de la 5.0 no la repone.

No basta con ejecutar la instalación de la 4.x sin desinstalar antes la 5.0: quedarían avisos duplicados y dos demonios.

---

## Uso esencial

El servidor MCP y los hooks los lanza tu cliente; tú casi no tocas nada. Para lo demás, `engram --help` lista las órdenes y `engram <orden> --help` explica cada una.

### Clientes

| Cliente | Cómo entra la memoria |
|---|---|
| Claude Code, Antigravity, VS Code (hooks de agente) | Inyección automática por hooks (carril PUSH) más servidor MCP |
| Cursor, Gemini CLI y cualquier cliente MCP por stdio | El asistente llama a las herramientas MCP (carril PULL) |

Cliente por cliente, en [docs/MODELS-IDES-MATRIX.md](docs/MODELS-IDES-MATRIX.md). Para registrar a mano el servidor en un cliente que el instalador no cablea:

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

### Herramientas MCP

Engram expone 17: `recall`, `remember`, `correct`, `forget`, `supersede`, `unsupersede`, `list_memories`, `mark_useful`, `propose_reflection`, `stats`, `health`, `repair`, `get_adn`, `get_preferences`, `set_preference`, `pending` y `handoff`. `mark_useful` es el termómetro: el asistente marca qué recuerdos le sirvieron de verdad, y esa señal mantiene sano el corpus.

### Pendientes: la lista de trabajo del equipo

Pídele al asistente que apunte algo para luego y no tendrás que acordarte tú. Con tu primer mensaje de la siguiente sesión en ese proyecto, él te dirá lo que hay pendiente.

La lista es de todos: tuya y de cada modelo que uses. Un asistente puede apuntarse «cuando esté publicada la versión, actualiza la guía», y será otro, días después, quien lo vea, compruebe si ya toca y lo cierre.

- **Al empezar** salen cinco como mucho, los de la carpeta en la que trabajas. Para verlos todos, pide «todos los pendientes» o abre la pestaña **Pendientes** del panel o la vista de VS Code.
- **Si un proyecto aparece con varios nombres**, `engram almacen proyectos` los enseña y los une, y se puede deshacer.
- **Al terminar algo**, el asistente cierra el pendiente diciendo qué lo demuestra. Si se equivoca, se reabre: lo cerrado se guarda 180 días.
- **Si uno no toca ahora**, se pospone hasta una fecha, se deja para después de otro o se descarta.

Que algo esté en la lista no autoriza al asistente a hacerlo: solo lo tiene presente. La lista llega por su cuenta en los clientes con hooks (Claude Code, Antigravity y los de agente de VS Code); en los demás, pídesela al asistente. `ENGRAM_PENDIENTES_DISABLE=1` apaga los avisos.

### Preferencias por capas

Tus preferencias (cómo quieres que trabaje el asistente) no entran todas siempre. Se reparten en una **capa base**, que se carga al empezar cada sesión, y **capas por tema** (un lenguaje, una familia de proyecto, una actividad) que el asistente pide por su nombre cuando va a trabajar en ese tema. Al arrancar solo entra la base más una lista corta de las demás capas, con cuándo cargar cada una y la llamada exacta. Todo vive en la base de datos: copiarla a otro equipo se lleva capas, reglas e historial.

- **Cargar una capa**: `get_preferences(capa: "rust")`. Sin parámetros devuelve la base y la lista de capas; `get_preferences(historial: true)` enseña las últimas revisiones.
- **Freno**: una capa puede declarar qué ficheros la delatan (por ejemplo `*.rs`). Si el asistente va a escribir uno de ellos con Claude Code sin haber cargado esa capa, el motor deniega la escritura y le ordena cargarla; cada peón carga las suyas, y tras compactar la conversación se vuelve a exigir. Funciona solo en clientes cuyo hook de antes de usar una herramienta puede denegar. Si el freno falla por un error interno, deja pasar la escritura y lo cuenta en `engram verificar`. `ENGRAM_FRENO_CAPAS=0` lo apaga.
- **Guardar es proponer**: `set_preference` ya no guarda de golpe. El asistente repasa todas las capas, propone un plan (crear, retocar, mover, fundir, partir, retirar, ordenar capas), el motor enseña el antes y el después, y no se aplica nada hasta que dices que sí. La propuesta caduca a las 24 horas. Una preferencia solo desaparece dejando constancia de en qué se fundió o por qué se retiró.
- **Historial**: cada cambio guarda una versión completa del conjunto y se puede volver a cualquiera (es una versión nueva, no borra nada). Lo que haces a mano desde el panel o la extensión de VS Code también queda en el historial, sin repaso ni propuesta.
- **Tope**: 40.000 caracteres por capa; `engram verificar` avisa cuando una se acerca. Si la tuya ya lo pasa, el asistente la lee en varias partes y puede reducirla o repartirla en capas; lo que no puede es ampliarla.

Detalle técnico para quien mantiene el motor o integra un cliente: [docs/PREFERENCIAS-CAPAS.md](docs/PREFERENCIAS-CAPAS.md).

### Órdenes de consola más útiles

| Para qué | Orden |
|---|---|
| Instalar, comprobar y reparar | `instalar`, `instalar-extension` (repite solo el paso de la extensión de VS Code; `--vsix <fichero>` sin conexión, `--permitir-retroceso` para instalar una más vieja), `preparar`, `verificar`, `doctor`, `desinstalar` (retira avisos, servidores MCP, extensión y el arranque automático que dejara una versión anterior; conserva tus datos salvo con `--borrar-datos`, que pide confirmación: «borrar», o `--confirmo-borrar-datos` sin terminal), `almacen reparar` |
| Buscar e importar | `buscar`, `importar` |
| Mantener el corpus | `almacen` (`estado`, `verificar`, `copia`, `migrar`, `reparar`, `grafo`, `topics`, `proyectos`, `estadisticas`, `reflexionar`, `cosecha`, `reindexar`) |
| Demonio | `demonio`, `servicio` (`start`, `stop`, `restart`, `status`; `stop`, `start` y `restart` esperan a que el demonio cierre y a que el nuevo responda, y `stop` avisa de que las sesiones abiertas lo volverán a arrancar) |
| Panel local | `panel` (`--carpeta <ruta>` elige los proyectos encendidos en el mapa; `--no-open` da la dirección sin abrir el navegador) |
| Actualizar | `actualizar` (`--comprobar`, `--volver`, `--recuperar`) |
| Venir de una 4.x | `relevo` (`--apply`, `--desde`, `--en`, `--hallar`, `--sin-modelo`, `--sin-arranque`, `--cerrar-clientes`, `--dejar-atras`) |
| Modelos y calidad | `cambiar-embebedor`, `medir-anclajes`, `evaluar`, `canario`, `coste` |
| Colmena | `colmena` (`unir`, `salir`, `quien`, `preguntar`, `compartir`, `ocultar`) |

### Configuración

Vive en variables de entorno (o en el `.env` de la instalación). El catálogo, de **130 variables** con qué hace cada una, su valor por defecto y su recomendación, está en [recursos/env-catalog.json](recursos/env-catalog.json) y se ve en la pestaña *Config* del panel local y en los «Ajustes del motor» de la extensión de VS Code; las críticas para el recall van protegidas para no degradarlo por accidente.

### Panel local

`engram panel` abre en el navegador la vista local de tu corpus: el mapa, los Sparks con búsqueda y filtros, los pendientes por proyecto, las preferencias agrupadas por capas, la configuración del motor, el estado y, si estás en una Colmena, su tráfico (preguntas y memorias de 7 días, 30 días o todo). En el mapa salen encendidos los proyectos de la carpeta actual, o de las que indiques con `--carpeta <ruta>` (repetible). Lo sirve el propio demonio con `ENGRAM_HTTP=1` y escucha solo en `127.0.0.1` (puerto `ENGRAM_HTTP_PORT`, 3001 por defecto). Cada vez que abres el panel, `engram panel` pide al demonio un vale de un solo uso, que caduca a los 2 minutos; la página lo canjea por una sesión, y sin sesión no hay datos. El panel se bloquea solo a los 30 minutos sin actividad y borra lo que enseñaba; la sesión se cierra al bloquearse, tras 35 minutos sin usarla, a las 12 horas y al reiniciar el demonio: vuelve a abrirlo con `engram panel`. La API es solo del panel y no admite `daemon.token`; desde tus scripts, usa las órdenes de consola (`engram --help`). La extensión de VS Code lo embebe en una pestaña del editor.

### Actualizar

```bash
engram actualizar --comprobar     # ¿hay versión nueva? (código 0 al día, 1 hay nueva, 5 no se pudo comprobar)
engram actualizar                 # instala la última versión publicada
engram actualizar --volver        # vuelve a la versión anterior conservada
engram actualizar --recuperar     # deja en orden una actualización que se cortó
```

Cada paso queda anotado en un diario, de modo que un corte a mitad se recupera sin perder la base. Con la extensión de VS Code es un clic en **«Actualizar Engram (motor y extensión)…»**: motor y extensión viajan siempre en la misma versión.

---

## Arquitectura en corto

- **Un demonio por usuario.** Engram no abre la base ni carga los modelos una vez por cliente: un proceso persistente es el único dueño de la base y de los modelos. El servidor MCP de cada cliente (`engram mcp`) y los hooks son clientes finos que le hablan por un canal local (tubería con nombre en Windows, socket Unix en macOS y Linux; nunca TCP). Si no está vivo, se arranca solo: lo arranca cualquier cliente MCP o gancho al usarlo, y la extensión al abrir VS Code. No hay arranque al iniciar sesión, así que un nodo de la Colmena solo contesta con el demonio en marcha. Detalle: [docs/DAEMON.md](docs/DAEMON.md) y [docs/daemon-ipc.md](docs/daemon-ipc.md).
- **SQLite como almacén único**, con la búsqueda de vecinos por similitud coseno dentro del propio ejecutable.
- **Modelos locales**: embebedor Qwen3-Embedding-0.6B (cuantización Q8_0) y reranker bge-reranker-v2-m3 (Q8_0), ambos GGUF y calculados por el motor, sin llamar a ningún servicio externo.
- **Significado y palabras.** Los recuerdos se buscan por parecido de significado y el reranker los ordena. Además lee los 10 que más palabras comparten con la pregunta, y así aparece el que nombra un fichero, un número o un producto; solo sale si lo da por pertinente. Sin gráfica NVIDIA apenas se nota. `ENGRAM_RERANK_WORDS=0` lo apaga.
- **Grafo de memoria** que emerge del uso: lo que se recuerda junto queda enlazado, y puede traer memorias vecinas por entidad compartida o por cercanía semántica.
- **Cero LLM en el camino caliente.** Recordar es embedding, ranking y reordenado locales; no se llama a ningún modelo de lenguaje.
- **Seguridad local**: el demonio y sus clientes se reconocen con un saludo mutuo en el que el token nunca viaja, y en la carpeta de Engram solo entráis tú y los administradores del equipo.
- **Colmena federada (experimental)**: un nodo puede preguntar a los corpus de tu equipo sin juntarlos en ningún sitio; por el bróker viaja el vector de la duda, nunca el texto. Tus Sparks nacen compartidos si estás en una Colmena: los puede leer cualquiera de tu empresa en ella, salvo los bloqueos entre grupos que ponga su administrador (los aplica el servidor). Con `engram colmena ocultar <id>` retiras los que quieras, también antes de entrar; ocultar uno no borra las copias que otros ya hayan recibido. Las preferencias y los Sparks sustituidos nunca se comparten. Requiere `ENGRAM_HIVE=1` y se gestiona con `engram colmena`. La 5.0 necesita el bróker 0.8.0 o superior (si no lo administras tú, consulta con quien lleve tu Colmena).

Más a fondo: [Whitepaper](docs/SUGO-ENGRAM-WHITEPAPER.md), [protocolo de hooks](docs/HOOK-CONFIG-PROTOCOL.md) y [resolución de problemas MCP](docs/MCP-TROUBLESHOOTING.md).

---

## Desarrollo

Se compila con el compilador de Rust que fija `rust-toolchain.toml`, sin crates de terceros:

```bash
cargo build --release        # el ejecutable queda en target/release/engram
cargo test --workspace       # suite completa
```

La integración continua exige además `cargo fmt --all --check` y `cargo clippy --all-targets -- -D warnings`. Qué prueba cada suite y cómo lanzar las lentas (las que cargan los modelos reales): [TESTING.md](TESTING.md) y [docs/TESTING.md](docs/TESTING.md). Cómo aportar código (firma DCO): [CONTRIBUTING.md](CONTRIBUTING.md). Lo único de JavaScript que queda en el repositorio es la extensión de VS Code, el panel web y un `package.json` mínimo que explica el camino a quien ejecute `npm install` en un clon nuevo.

---

## Documentación

- [CHANGELOG.md](CHANGELOG.md): evolución por versiones.
- [docs/QUICKSTART.md](docs/QUICKSTART.md): inicio rápido por cliente.
- [docs/DAEMON.md](docs/DAEMON.md): el demonio como servicio por usuario.
- [docs/MCP-TROUBLESHOOTING.md](docs/MCP-TROUBLESHOOTING.md): diagnóstico cuando algo no responde.
- [docs/MODELS-IDES-MATRIX.md](docs/MODELS-IDES-MATRIX.md): qué carril usa cada cliente.
- [docs/PREFERENCIAS-CAPAS.md](docs/PREFERENCIAS-CAPAS.md): preferencias por capas, plan, historial y freno.
- [ADAPTERS.md](ADAPTERS.md): adaptadores de hooks por cliente.
- [docs/SUGO-ENGRAM-WHITEPAPER.md](docs/SUGO-ENGRAM-WHITEPAPER.md): el porqué de la memoria asociativa.

---

## Licencia

**Doble licencia (open-core):**

- **AGPL-3.0-or-later** (ver [LICENSE.md](LICENSE.md)): libre para usar, estudiar, modificar y compartir. Si distribuyes una versión modificada o la ofreces como servicio en red, debes liberar tu código bajo la misma licencia. **El uso interno no obliga a nada.**
- **Licencia comercial**: para integrar SUGO Engram en un producto propietario o un servicio cerrado sin las obligaciones del copyleft. Escríbenos a [info@sugo.es](mailto:info@sugo.es).

¿Soporte, integración o features a medida? También en [info@sugo.es](mailto:info@sugo.es).

**Feedback y bugs**: por [issues de GitHub](https://github.com/Sugo-Labs/Engram/issues), encantados de arreglarlos. Para aportar código, ver [CONTRIBUTING.md](CONTRIBUTING.md).

Un producto de **SUGO Labs**.
