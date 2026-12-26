//! Demonio `engramd` en Rust: el lado SERVIDOR de la tubería local (con almacén y modelos). Porte de `bin/engramd.js` y `src/daemon/{servidor,registro-oidos,log}.js`; la
//! especificación completa está en `docs/daemon-ipc.md` (contrato congelado).
//!
//! El almacén ([`base_datos`] y [`cierre`]) y los modelos ([`modelos`]) están enchufados; todos los
//! métodos del contrato están implementados. `not_implemented`
//! ([`crate::error::ErrorTuberia::NotImplemented`]) queda solo para una herramienta cuyo nombre el
//! demonio no conoce, un código que Node jamás emite y que por tanto no se confunde con una avería.
//! Es el único demonio del producto: lo lanzan el cliente y el servicio en cualquier raíz
//! (`rutas::demonio`).
//!
//! Un módulo por cometido, con el cliente de [`crate::tuberia`] como contraparte y compartiendo con
//! él el marco de líneas, el saludo, el extremo, el usuario y el transporte (cada lado usa la misma
//! implementación, no una copia):
//!
//! - [`opciones`]: opciones de arranque y límites.
//! - [`registro`]: `daemon.log` con rotación.
//! - [`resumen_log`]: ficha de ese registro (ruta, tamaño, última línea) para `engram servicio status`.
//! - [`cerrojo_base`]: la posesión del corpus por un demonio (cerrojo del sistema sobre un fichero
//!   hermano de la base), que cubre lo que el extremo no ve: la misma base por otra ruta o usuario.
//! - [`testigo`]: el secreto del saludo, creado en exclusiva y con permisos restringidos.
//! - [`instancia`]: el enlace del extremo como cerrojo de instancia única y el reciclaje de
//!   sockets huérfanos.
//! - [`aceptador`]: el hilo que acepta conexiones y aplica el tope.
//! - [`conexion`]: el hilo de una conexión (saludo, líneas, reparto, respuesta).
//! - [`eventos`]: la lógica de los eventos de hook que tocan la base (`hook.event`).
//! - [`reparto`] y [`metodos`]: la tabla de métodos y sus manejadores.
//! - [`rest`]: el REST local y la entrega del panel web (porte de `src/http-server.js`).
//! - [`accesos`]: los vales de apertura y las sesiones del panel (quién puede entrar en ese REST).
//! - [`herramientas`]: la lista de herramientas MCP (dato común con Node).
//! - [`estado`], [`conexiones`], [`sesiones`], [`oidos`]: el estado en memoria.
//! - [`descarga`] y [`temporizador`]: la descarga por inactividad.
//! - [`modelos`]: el ciclo de vida de los modelos (carga perezosa, precalentamiento y descarga).
//! - `medidas`: la cola y el hilo de las medidas de los turnos (el canario no hace esperar al usuario).
//! - [`reloj_toques`] y [`toques`]: el reloj de toques (qué vence y su temporizador).
//! - [`base_datos`]: el almacén abierto, única instancia en escritura y su ciclo de vida.
//! - [`cierre`]: el mantenimiento del almacén al apagar (porte de `cierre-motor.js`).
//! - `retejido`: el recálculo de las aristas del grafo, al cerrar y en marcha (su hilo y cuándo toca).
//! - [`colmena`]: el puente con la Colmena (crea el enlace, lo para y le habla).
//! - [`ciclo`]: arranque y apagado ordenado.
//! - [`proceso`] y [`senales`]: la ejecución como proceso (`engram demonio`).
//!
//! Puerta pública: [`Demonio`], [`Opciones`], [`Modelos`], [`servir_proceso`], [`PROTO`].

pub mod accesos;
pub mod aceptador;
pub mod base_datos;
pub mod cerrojo_base;
pub mod ciclo;
pub mod cierre;
pub mod colmena;
pub mod conexion;
pub mod conexiones;
pub mod descarga;
pub mod estado;
pub mod eventos;
pub mod herramientas;
pub mod instancia;
mod medidas;
pub mod metodos;
pub mod modelos;
pub mod oidos;
pub mod opciones;
pub mod proceso;
pub mod registro;
pub mod reloj_toques;
pub mod reparto;
pub mod rest;
pub mod resumen_log;
mod retejido;
pub mod senales;
pub mod sesiones;
pub mod temporizador;
pub mod testigo;
pub mod toques;

pub use ciclo::Demonio;
pub use modelos::Modelos;
pub use opciones::{ConfigDescarga, Consultas, Documentos, Limites, Opciones, Reordenador};
pub use proceso::servir_proceso;

/// Declaración de la orden `demonio`: de aquí salen la lectura de argumentos y la ayuda. No admite
/// nada: se ejecuta en primer plano y se detiene con `Ctrl+C`, `SIGTERM` o `admin.shutdown`.
pub static GRAMATICA: crate::argumentos::Gramatica = crate::argumentos::Gramatica::nueva(
    "demonio",
    "demonio de la tubería local en primer plano (almacén, modelos, REST y Colmena)",
)
.con_detalle(
    "Equivale a ejecutar el demonio del producto: abre el almacén, enchufa los modelos reales y sirve el
contrato completo (herramientas, eventos de hook, REST local y puente con la Colmena). Stdout no se
usa nunca; el registro va a daemon.log y a stderr.",
);

/// Versión del contrato de la tubería que habla este demonio.
pub const PROTO: u64 = 1;
