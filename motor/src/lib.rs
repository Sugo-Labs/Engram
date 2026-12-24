//! Pieza común del motor de Engram (migración a Rust, etapa 1).
//!
//! Un módulo por cometido, sin dependencias de terceros (decisión del dueño):
//! - [`error`]: errores tipados, uno por cometido.
//! - [`json`]: tipo `Valor`, lector estricto y escritor idéntico a `JSON.stringify`.
//! - [`cifra`]: SHA-256, HMAC-SHA-256, hex, comparación en tiempo constante y aleatorio del SO.
//! - [`rutas`]: rutas conocidas del proyecto (porte de `src/paths.js` y `resolveDbPath`).
//! - [`config`]: lectura de la configuración `.env` (porte de `src/env.js`).
//! - [`tuberia`]: cliente de la tubería local del demonio (porte de `src/daemon/cliente.js`,
//!   `handshake.js` y `rutas-ipc.js`).
//! - [`compat_js`]: equivalencias con JavaScript (`trim`, `Number()`, `String()`, fechas).
//! - [`hooks`]: piezas comunes y primera tanda de hooks (porte de `bin/hook-*.js`).
//! - [`escritor_env`]: lectura y escritura quirúrgica del `.env` (`src/env-file.js`).
//! - [`carpeta_privada`]: en la carpeta de Engram solo entra su usuario (dueño, permisos y cierre).
//! - [`escritura_atomica`]: escritura de un fichero entero sin dejarlo nunca a medias.
//! - [`lectura_acotada`]: lectura de un fichero entero con tope de tamaño (entrada no fiable).
//! - [`reintento`]: reintento acotado de una operación de disco ante un rechazo transitorio (antivirus).
//! - [`espejo_preferencias`]: el fichero de preferencias que importa el cliente
//!   (`src/PreferencesMirror.js`).
//! - [`formato`]: render del bloque de Sparks del recall, puentes, Colmena y preferencias
//!   (`src/formatters/`).
//! - [`listado`]: lógica pura de la herramienta `list_memories` (`src/list-memories.js`).
//! - [`recall`]: decisiones puras del recall (piso adaptativo, profundidad automática, umbrales
//!   orgánicos y dial de esfuerzo).
//! - [`captura`]: validación y saneado de la entrada de `remember` (`src/validators.js` y
//!   `src/sanitize.js`).
//! - [`vocabulario`]: clave de casado, boost por topic y vocabulario de topics (partes puras de
//!   `src/topic-boost.js`, `src/topics.js` y `src/project-scope.js`).
//! - [`adn`]: genoma (ADN) leído de `recursos/adn.json` y su composición (`src/adn.js`,
//!   `src/AdnComposer.js`).
//! - [`catalogo`]: catálogo de variables de entorno, diales del hook y servicio del `.env`
//!   (`src/env-catalog.js`, `src/config/HookConfig.js`, `src/env-service.js`).
//! - [`transcripts`]: descubrimiento de transcripts de Claude Code (`src/transcripts.js`).
//! - [`recursos`]: ficheros de datos comunes a Node y Rust incrustados al compilar.
//! - [`avisos`]: parte pura de los avisos de arranque (`src/notices.js`).
//! - [`bloque_semilla`]: marcadores del bloque SLE en los ficheros de reglas
//!   (`src/bloque-semilla.js`).
//! - [`agentes`]: ¿un subagente carga el `CLAUDE.md` del usuario? (`src/agent-definitions.js`).
//! - [`instalador`]: instalador (plan calculado sin escribir y aplicado aparte; porte de `bin/init-engram.js`).
//! - [`mcp`]: servidor MCP por entrada/salida estándar, relé fino hacia el demonio (porte de `src/server.js`).
//! - [`puente`]: relé de líneas JSON hacia el demonio para la extensión de VS Code (`engram puente`).
//! - [`regex`]: motor de expresiones regulares con la semántica de JavaScript (sin dependencias).
//! - [`demonio`]: el demonio `engramd` en Rust, lado servidor de la tubería (almacén, modelos,
//!   REST y Colmena; porte de `bin/engramd.js` y `src/daemon/`).
//! - [`sincro`]: cerrojos que no propagan el envenenamiento.
//! - [`panico`]: captura de un pánico en la cima de un hilo y texto de su causa.
//! - [`colmena`]: parte sin red de la colmena (protocolo, reconexión, carnet, canónicos, gate y sección del recall).
//! - [`consola`]: órdenes de consola de nivel superior (`buscar`, `importar`, `verificar`, `doctor`).
//! - [`colores`]: paleta ANSI de las órdenes de consola (`src/cli/colors.js`).
//! - [`servicio`]: arrancar, parar y consultar el demonio, y quitar la entrada de arranque que
//!   registraban versiones anteriores (Windows, Linux y macOS).
//! - [`inferencia`]: lo común a cualquier modelo GGUF (lector, cuantización, núcleos, hilos, atención).
//! - [`embeddings`]: inferencia propia de Qwen3-Embedding (tokenizador, red, `Embebedor`).
//! - [`modelos`]: dueño de cargar los modelos desde la configuración (demonio y consola).
//! - [`reranker`]: inferencia propia de bge-reranker-v2-m3 (tokenizador Unigram, red BERT, `Reranker`).
//! - [`almacen`]: almacén sobre la SQLite adoptada (`adoptadas/sqlite/`) con FFI propio: su
//!   envoltorio seguro (`almacen::sqlite`), el esquema con sus migraciones, el índice de vectores en
//!   memoria con la búsqueda de vecinos, la puerta `Almacen` y las operaciones por dominio.
//! - [`pendientes`]: cómo de cerca está un pendiente de la carpeta en la que se trabaja.
//! - [`red`]: salida a red (URL, TLS del sistema por FFI propia, cliente HTTP/1.1 y WebSocket).
//! - [`relevo`]: relevo desde una instalación de Node 4.x (copia verificada del corpus y de los
//!   modelos, `.env`, baja de su arranque automático; la carpeta de Node no se toca).
//! - [`actualizador`]: `engram actualizar`, sustitución del ejecutable por uno publicado y firmado.
//! - [`argumentos`]: análisis de los argumentos de línea de órdenes.
//! - [`canario`]: órdenes de medición del canario (registro de actividad de hooks y herramientas).
//! - [`herramientas`]: las herramientas MCP del motor (`recall`, `remember`, `pending`...).
//! - [`plazos`]: aritmética de duraciones e instantes que no entra en pánico.
//! - [`preparacion`]: `engram preparar`, orquestador del corpus en una máquina nueva.
//! - [`proceso`]: lanzar programas con tope de tiempo y conocer, vigilar y terminar procesos.
//! - `programas_sistema`: ruta completa de los programas que trae Windows (nunca por su nombre).
//! - `rotacion`: tope de tamaño de los registros de solo añadir, con una generación anterior.
//! - [`salud`]: autodiagnóstico de integración (`health`).
//! - [`saneado`]: neutralización del texto ajeno antes de enseñarlo.

// El veto de `unsafe` y la exigencia de `// SAFETY:` viven en `[workspace.lints]` (Cargo.toml raíz):
// aquí solo declaran su excepción, con `#![expect(unsafe_code, reason = "...")]`, los módulos
// frontera (FFI, sistema operativo, núcleos vectoriales).

pub mod actualizador;
pub mod adn;
pub mod agentes;
pub mod almacen;
pub mod argumentos;
pub mod avisos;
pub mod azar;
mod biblioteca;
pub use biblioteca::limitar_bibliotecas_al_sistema;
pub mod bloque_semilla;
pub mod canario;
pub mod captura;
pub mod carpeta_privada;
pub mod catalogo;
pub mod cifra;
pub mod colmena;
pub mod colores;
pub mod compat_js;
pub mod config;
pub mod consola;
pub mod demonio;
pub mod embeddings;
pub mod error;
pub mod escritor_env;
pub mod escritura_atomica;
pub mod espejo_preferencias;
pub mod formato;
pub mod herramientas;
pub mod hooks;
pub mod inferencia;
pub mod instalador;
pub mod json;
pub mod lectura_acotada;
pub mod listado;
pub mod mapa;
pub mod mcp;
pub mod modelos;
pub mod panico;
pub mod pendientes;
pub mod plazos;
pub mod preparacion;
pub mod proceso;
mod programas_sistema;
pub mod puente;
pub mod recall;
pub mod recursos;
pub mod red;
pub mod regex;
pub mod reintento;
pub mod relevo;
pub mod reranker;
mod rotacion;
pub mod rutas;
pub mod salud;
pub mod saneado;
pub mod servicio;
pub mod sincro;
pub mod transcripts;
pub mod tuberia;
pub mod vocabulario;
