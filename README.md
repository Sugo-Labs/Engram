# SUGO ENGRAM

> *La huella del razonamiento.*

Memoria asociativa para tu asistente de código. Cada recuerdo es un par atómico *situación → lección*; cuando el asistente va a hacer algo, Engram le devuelve por similitud semántica los recuerdos que más se parecen a lo que tiene entre manos.

Pensado para quien trabaja con asistentes de IA (Claude Code, Antigravity, VS Code, Cursor y cualquier cliente del [Model Context Protocol](https://modelcontextprotocol.io/)) y no quiere repetirles cada sesión lo que ya decidió, probó o descartó.

Todo corre en tu máquina: sin claves de API, sin coste por uso y sin enviar tus memorias a terceros. Un producto **SUGO Labs**. Evolución por versiones: [CHANGELOG.md](CHANGELOG.md).

---

## Novedad 5.0: un solo ejecutable nativo

La versión 5.0 traspasa el motor entero de Node.js a **Rust**. Para ti, que usas Engram:

- **Un solo fichero.** Sin Node, sin npm y sin `node_modules`: el motor es un ejecutable nativo, `engram`, que incluye el almacén SQLite y calcula dentro de sí mismo los dos modelos (embeddings y reordenado).
- **Tu memoria sigue siendo tu memoria.** Mismo corpus SQLite, mismas 19 herramientas MCP, mismos hooks y mismo panel local.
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

### Con el ejecutable suelto

Descarga el ejecutable de tu plataforma desde la página de **Releases** y, desde una terminal:

```bash
engram instalar --ruta-por-defecto           # imprime la carpeta que sugiere para tu sistema
engram instalar --en <carpeta> --apply       # crea la instalación, cablea los clientes y prepara los modelos
```

Sin `--apply` solo enseña el plan. Con `--en`, el ejecutable se copia a `<carpeta>/bin/`, cablea los clientes y descarga los modelos (`--sin-modelo` los salta; se bajan luego con `engram preparar`). Repetirla no rompe nada. Para comprobar el resultado: `engram verificar` (veredicto verde o rojo) y `engram doctor` (versión, modelos, GPU y estado del corpus). La guía paso a paso, cliente por cliente, está en [docs/QUICKSTART.md](docs/QUICKSTART.md); para deshacerlo, `engram desinstalar` (nunca borra tus datos salvo con `--borrar-datos`).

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

Al instalar la 5.0 por primera vez (`engram instalar --en <carpeta> --apply`, o la extensión de VS Code con sus botones) el instalador **detecta tu 4.x y te pregunta** si traslada tus memorias, modelos y configuración. Para no preguntar: `--trasladar`, `--trasladar-desde <carpeta>` o `--sin-trasladar`; `engram relevo --hallar` solo muestra qué 4.x encuentra. Responder que no, no cierra la puerta: mientras la instalación nueva siga sin memorias, `engram relevo --desde <carpeta de la 4.x>` te las trae después (añade `--en <carpeta de la 5.0>` si no está en la ruta por defecto; la base vacía que creó la instalación se aparta junto a ella, no se borra). Lo que sigue describe el traslado a mano (`engram relevo`), que hace lo mismo con más control.

1. Sirve **cualquier 4.x**, sin pasos intermedios: descarga el instalador de la 5.0 desde la [página de versiones](https://github.com/Sugo-Labs/Engram/releases).
2. Con él a mano, ejecuta `engram relevo`. **Sin `--apply` solo simula** y te enseña el plan completo del traslado; con `--apply` copia tu corpus, tus modelos y tu configuración a la instalación nueva.
3. El traslado copia y no escribe en la carpeta de la 4.x, que es tu vuelta atrás; lo único que cambia en ella es lo que su propio demonio hace al cerrarse, como en cualquier apagado. Tus clientes quedan apuntando a la 5.0 y el instalador deja una copia `.bak-<fecha>` de cada configuración que cambia; para volver a la 4.x basta ejecutar en su carpeta su propia orden de instalación (`npm run migrate`). Antes de pararlo, `relevo --apply` cierra los procesos de escucha de la 4.x (uno por cada sesión abierta de un cliente; no guardan datos), porque si no volverían a arrancar su demonio; aun así, cierra tus clientes (Claude Code, tu editor) o no los uses mientras dura el traslado. Si su demonio está en marcha, `relevo --apply` le pide un cierre limpio antes de copiar (nunca lo mata). Si todo queda hecho pero falta bajar un modelo, sale con código 4 y basta con `engram preparar`.
4. Si trabajas con una base ya existente, Engram hace antes de migrarla una **copia verificada** en una carpeta `pre-5.0.0/` junto a ella, que no se borra nunca sola.
5. **La extensión de VS Code se pone sola**: el instalador la instala (o sustituye la de la 4.x, que ya no funciona con el motor nuevo) en cada editor que uses, y también al trasladar desde una 4.x. Sin conexión, descarga la VSIX aparte y usa `engram instalar-extension --vsix <fichero>`; recarga la ventana del editor después. `engram doctor` te avisa si falta o está desfasada.

Una 4.x no se actualiza sola a la 5.0: el paso se hace descargando el instalador de la 5.0 desde la [página de versiones](https://github.com/Sugo-Labs/Engram/releases). Mientras tanto, la 4.x sigue funcionando como siempre. Ayuda de la orden: `engram relevo --help`.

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

Engram expone 19: `recall`, `remember`, `correct`, `forget`, `supersede`, `unsupersede`, `list_memories`, `mark_useful`, `propose_reflection`, `stats`, `health`, `repair`, `get_adn`, `get_preferences`, `set_preference`, `edit_preference`, `delete_preference`, `pending` y `handoff`. `mark_useful` es el termómetro: el asistente marca qué recuerdos le sirvieron de verdad, y esa señal mantiene sano el corpus.

### Órdenes de consola más útiles

| Para qué | Orden |
|---|---|
| Instalar, comprobar y reparar | `instalar`, `instalar-extension` (la extensión de VS Code), `preparar`, `verificar`, `doctor`, `desinstalar`, `almacen reparar` |
| Buscar e importar | `buscar`, `importar` |
| Mantener el corpus | `almacen` (`estado`, `verificar`, `copia`, `migrar`, `reparar`, `grafo`, `topics`, `estadisticas`, `reflexionar`, `cosecha`, `reindexar`) |
| Demonio y arranque automático | `demonio`, `servicio` (`install`, `uninstall`, `start`, `stop`, `restart`, `status`) |
| Panel local | `panel` |
| Actualizar | `actualizar` (`--comprobar`, `--volver`, `--recuperar`) |
| Venir de una 4.x | `relevo` |
| Modelos y calidad | `cambiar-embebedor`, `medir-anclajes`, `evaluar`, `canario`, `coste` |
| Colmena | `colmena` (`unir`, `salir`, `quien`, `preguntar`, `compartir`, `ocultar`) |

### Configuración

Vive en variables de entorno (o en el `.env` de la instalación). El catálogo, de **134 variables** con qué hace cada una, su valor por defecto y su recomendación, está en [recursos/env-catalog.json](recursos/env-catalog.json) y se ve en la pestaña *Config* del panel local y en los «Ajustes del motor» de la extensión de VS Code; las críticas para el recall van protegidas para no degradarlo por accidente.

### Panel local

`engram panel` abre en el navegador la vista local de tu corpus: Sparks con búsqueda y filtros, preferencias, configuración del motor y estado. Lo sirve el propio demonio con `ENGRAM_HTTP=1` y escucha solo en `127.0.0.1` (puerto `ENGRAM_HTTP_PORT`, 3001 por defecto). Toda petición a su API exige la llave del demonio, que `engram panel` pone en la URL que abre; si llamas al REST desde tus propios scripts, envía `Authorization: Bearer <contenido de daemon.token>` (fichero junto a la base). La extensión de VS Code lo embebe en una pestaña del editor.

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

- **Un demonio por usuario.** Engram no abre la base ni carga los modelos una vez por cliente: un proceso persistente es el único dueño de la base y de los modelos. El servidor MCP de cada cliente (`engram mcp`) y los hooks son clientes finos que le hablan por un canal local (tubería con nombre en Windows, socket Unix en macOS y Linux; nunca TCP). Si no está vivo, se arranca solo; `engram servicio install` lo deja arrancando con tu sesión, sin administrador. Detalle: [docs/DAEMON.md](docs/DAEMON.md) y [docs/daemon-ipc.md](docs/daemon-ipc.md).
- **SQLite como almacén único**, con la búsqueda de vecinos por similitud coseno dentro del propio ejecutable.
- **Modelos locales**: embebedor Qwen3-Embedding-0.6B (cuantización Q8_0) y reranker bge-reranker-v2-m3 (Q8_0), ambos GGUF y calculados por el motor, sin llamar a ningún servicio externo.
- **Grafo de memoria** que emerge del uso: lo que se recuerda junto queda enlazado, y puede traer memorias vecinas por entidad compartida o por cercanía semántica.
- **Cero LLM en el camino caliente.** Recordar es embedding, ranking y reordenado locales; no se llama a ningún modelo de lenguaje.
- **Seguridad del canal local**: el demonio y sus clientes se reconocen con un saludo mutuo en el que el token nunca viaja.
- **Colmena federada (experimental)**: un nodo puede preguntar a los corpus de tu equipo sin compartir el corpus; por el bróker viaja el vector de la duda, nunca el texto. Solo los Sparks que marcas como compartibles pueden recibirse; las preferencias y los Sparks sustituidos nunca se federan. Requiere `ENGRAM_HIVE=1` y se gestiona con `engram colmena`. La 5.0 necesita el bróker 0.8.0 o superior (si no lo administras tú, consulta con quien lleve tu Colmena).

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
