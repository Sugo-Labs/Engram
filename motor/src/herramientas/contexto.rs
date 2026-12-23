//! Contexto explícito de una llamada a herramienta: todo lo que una herramienta puede tocar,
//! pasado por quien la invoca. Nada de globales, ni de leer el entorno o el reloj por su cuenta.
//!
//! - [`Base`]: acceso al almacén en tramos CORTOS. La herramienta pide el almacén cada vez que lo
//!   necesita y lo suelta enseguida; lo caro (embeber) va siempre entre dos tramos, fuera del
//!   cerrojo del demonio (`BaseDelDemonio::con`).
//! - [`FuenteDeDocumento`]: quien embebe un texto como DOCUMENTO (el gemelo de indexación de
//!   `recall::FuenteDeConsulta`). El demonio enchufa el embebedor de sus modelos
//!   (`embeddings::proveedor::ProveedorEmbebedor`); sin modelos, [`SinEmbebedor`].
//! - `consultas` ([`FuenteDeConsulta`]) y `reranker` ([`Puntuador`]): quien embebe la consulta del
//!   recall y quien la reordena. Sin modelos, [`SinEmbebedor`] y `reranker::proveedor::SinReranker`:
//!   el recall responde el error del embebedor de Node y el reranker degrada con su aviso.
//! - [`Colmena`]: el recall federado. Dos dueños: `demonio::colmena::ColmenaDelDemonio` (el puente
//!   con el enlace real) y [`SinColmena`] (la salida es la de Node con la colmena apagada, la de las
//!   pruebas y la de quien no tiene demonio).
//! - [`SesionDeRender`]: el estado del render escalonado de la SESIÓN (ids ya servidos completos y
//!   si ya se mostró la cabecera), que el recall lee y anota.
//! - [`SesionDePreferencias`]: el identificador de la sesión MCP y las capas que ha repasado
//!   (`get_preferences` anota, `set_preference` exige).
//! - [`PresupuestoAuto`]: el tope anti-cascada del supersede automático, que es estado de la
//!   SESIÓN y debe comprobarse y gastarse de forma atómica.
//! - [`Efectos`]: lo que la herramienta quiere dejar fuera de la respuesta (líneas de registro,
//!   eventos del canario, el espejo de preferencias a regenerar, el reloj de toques a rearmar). Los escribe el llamador: la
//!   herramienta no hace E/S fuera del almacén.
//! - `ahora`: el instante de la llamada, UNA sola fuente de tiempo para las reglas que lo necesitan
//!   (qué pendiente está vencida, si un handoff caducó). Lo fija quien llama; ninguna herramienta
//!   lee el reloj.
//!
//! Puerta pública: [`Contexto`], [`Base`], [`FuenteDeDocumento`], [`SinEmbebedor`],
//! [`PresupuestoAuto`], [`SesionDeRender`], [`SesionDePreferencias`], [`RepasoEnMemoria`], [`Colmena`], [`PreguntaEnVuelo`], [`SinColmena`],
//! [`Efectos`], [`EventoCanario`].

use super::entorno::EntornoHerramientas;
use crate::almacen::preferencias::{Conjunto, Parte, Repaso, Revision};
use crate::almacen::{Almacen, IdMemoria};
use crate::demonio::sesiones::{Ambito, Origen};
use crate::embeddings::proveedor::ProveedorEmbebedor;
use crate::embeddings::Embebedor;
use crate::error::{ErrorAlmacen, ErrorEmbeddings};
use crate::json::Objeto;
use crate::recall::FuenteDeConsulta;
use crate::reranker::proveedor::Puntuador;
use crate::sincro::bloquear;
use std::collections::HashSet;
use std::sync::Mutex;

/// Acceso al almacén por tramos cortos.
pub trait Base {
    /// Ejecuta `f` con el almacén a solas.
    ///
    /// # Errors
    /// Lo que devuelva `f`, o el error del dueño si el almacén ya no está disponible.
    fn con<T>(
        &self,
        f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen>;
}

impl Base for Mutex<Almacen> {
    fn con<T>(
        &self,
        f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        f(&mut bloquear(self))
    }
}

/// Quien da el vector de un texto como DOCUMENTO (sin instrucción de consulta), el que se guarda.
pub trait FuenteDeDocumento {
    /// El vector de `texto`.
    ///
    /// # Errors
    /// El del embebedor.
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings>;
}

impl FuenteDeDocumento for Embebedor {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.embeber(texto)
    }
}

/// El embebedor del demonio: carga el modelo en la primera petición (`embedDocument`).
impl FuenteDeDocumento for ProveedorEmbebedor {
    fn vector_de_documento(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.embeber_documento(texto)
    }
}

/// Frontera sin modelo: toda petición de vector falla con [`ErrorEmbeddings::NoDisponible`]. Es lo
/// que enchufan por defecto las opciones del demonio (las pruebas que no inyectan modelo).
#[derive(Debug, Clone, Copy, Default)]
pub struct SinEmbebedor;

impl FuenteDeDocumento for SinEmbebedor {
    fn vector_de_documento(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        Err(ErrorEmbeddings::NoDisponible)
    }
}

impl FuenteDeConsulta for SinEmbebedor {
    fn vector_de_consulta(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        Err(ErrorEmbeddings::NoDisponible)
    }
}

/// Estado del render escalonado de una sesión (`kernel.session.servedIds` y `headerShown`).
///
/// Por qué un rasgo y no el registro de la sesión: el demonio lo guarda en su mapa de sesiones,
/// bajo su cerrojo, y el arnés diferencial en una celda local; la herramienta solo lee y anota.
pub trait SesionDeRender {
    /// Ids ya servidos COMPLETOS en la sesión (una copia: el render la consulta sin cerrojo).
    fn servidos(&self) -> HashSet<IdMemoria>;
    /// ¿Ya se mostró la cabecera explicativa?
    fn cabecera_mostrada(&self) -> bool;
    /// Anota los servidos completos de un recall y marca la cabecera como mostrada.
    fn anotar(&self, completos: &[IdMemoria]);
}

/// Lo que `get_preferences` y `set_preference` necesitan saber de la SESIÓN MCP: su identificador
/// (la propuesta pendiente es una por sesión) y qué capas ha leído en modo repaso.
///
/// Por qué un rasgo: el demonio lo guarda en su mapa de sesiones, bajo su cerrojo, y el arnés
/// diferencial y las pruebas en una celda local ([`RepasoEnMemoria`]). La regla en sí («faltan
/// estas capas») es de [`Repaso`]; aquí solo se da acceso al estado.
pub trait SesionDePreferencias {
    /// Identificador de la sesión MCP (el que la tubería manda en cada `tool.call`).
    fn identificador(&self) -> &str;
    /// Anota que la `parte` de `capa` se ha leído en modo repaso en `revision`.
    fn anotar_repaso(&self, capa: &str, revision: Revision, parte: Parte);
    /// ¿Ha repasado la sesión todas las capas de `conjunto` en su revisión vigente?
    ///
    /// # Errors
    /// [`crate::error::MotivoPreferencias::CapasSinRepasar`] con las capas que faltan.
    fn exigir_repaso(&self, conjunto: &Conjunto) -> Result<(), ErrorAlmacen>;
}

/// Sesión de preferencias con el estado en memoria local: la usan las pruebas y el arnés
/// diferencial, donde no hay mapa de sesiones del demonio.
#[derive(Debug, Default)]
pub struct RepasoEnMemoria {
    id: &'static str,
    repaso: Mutex<Repaso>,
}

impl RepasoEnMemoria {
    /// Sesión `id` sin nada repasado (`const`: las pruebas la guardan en un `static`).
    pub const fn nueva(id: &'static str) -> Self {
        RepasoEnMemoria {
            id,
            repaso: Mutex::new(Repaso::nuevo()),
        }
    }
}

impl SesionDePreferencias for RepasoEnMemoria {
    fn identificador(&self) -> &str {
        self.id
    }
    fn anotar_repaso(&self, capa: &str, revision: Revision, parte: Parte) {
        bloquear(&self.repaso).anotar(capa, revision, parte);
    }
    fn exigir_repaso(&self, conjunto: &Conjunto) -> Result<(), ErrorAlmacen> {
        bloquear(&self.repaso).exigir(conjunto)
    }
}

/// Una pregunta a la colmena ya lanzada, que madura mientras se rankea lo local.
pub trait PreguntaEnVuelo {
    /// Espera lo que quede del presupuesto y devuelve la sección (o la línea de estado) que se
    /// anexa al render y la telemetría del canario (`hiveMeta`). Nunca falla: un percance remoto es
    /// una línea de estado, jamás un error del recall (regla de oro de Node).
    fn recoger(self: Box<Self>) -> (String, Objeto);
}

/// El recall federado (`launchHiveAsk` de Node) visto desde la herramienta.
pub trait Colmena {
    /// Lanza la pregunta con el vector de la consulta si la colmena y su recall están encendidos;
    /// `None` si no (la salida queda byte a byte como la de Node con la colmena apagada).
    fn preguntar(&self, consulta: &[f32]) -> Option<Box<dyn PreguntaEnVuelo>>;
}

/// Sin colmena: nunca pregunta. Es lo que enchufan las pruebas y quien no tiene puente (el demonio
/// enchufa `ColmenaDelDemonio`, que también devuelve `None` con la colmena apagada).
#[derive(Debug, Clone, Copy, Default)]
pub struct SinColmena;

impl Colmena for SinColmena {
    fn preguntar(&self, _consulta: &[f32]) -> Option<Box<dyn PreguntaEnVuelo>> {
        None
    }
}

/// Tope anti-cascada del supersede automático de una sesión (`kernel.autoSupersede`).
pub trait PresupuestoAuto {
    /// `(máximo por sesión, longitud mínima de la verdad terreno en el motivo)`.
    fn limites(&self) -> (u32, u32);
    /// Gasta una unidad si queda: comprobar y gastar es UNA operación, para que dos llamadas a la
    /// vez de la misma sesión no pasen las dos con el último hueco.
    fn reservar(&self) -> bool;
    /// Devuelve la unidad de una reserva cuyo supersede falló (en Node solo se contaba tras éxito).
    fn devolver(&self);
}

/// Un evento para el registro del canario (`logCanaryEvent`): la fuente y su carga sin contenido.
#[derive(Debug, Clone, PartialEq)]
pub struct EventoCanario {
    /// `source` (`mark_useful`).
    pub fuente: &'static str,
    /// Campos propios del evento.
    pub carga: Objeto,
}

/// Lo que la herramienta deja para el llamador.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Efectos {
    /// Líneas para el registro del proceso (lo que Node escribía por `stderr`).
    pub registro: Vec<String>,
    /// Eventos del canario.
    pub canario: Vec<EventoCanario>,
    /// Regenerar el espejo de preferencias con este conjunto (el vigente tras el cambio, leído en la
    /// misma transacción que lo hizo). `None`: la llamada no cambió preferencias.
    pub espejo: Option<Conjunto>,
    /// Rearmar el reloj de toques: cambiaron las pendientes y su próxima hora puede ser otra
    /// (`kernel.relojToques.rearmar()` de Node). Sin reloj (fuera del demonio) no hace nada.
    pub rearmar_reloj: bool,
}

/// Todo lo que recibe una herramienta.
pub struct Contexto<'a, B: Base> {
    /// El almacén.
    pub base: &'a B,
    /// Quien embebe documentos.
    pub documentos: &'a dyn FuenteDeDocumento,
    /// Quien embebe la consulta del recall.
    pub consultas: &'a dyn FuenteDeConsulta,
    /// Quien reordena el recall.
    pub reranker: &'a dyn Puntuador,
    /// El recall federado.
    pub colmena: &'a dyn Colmena,
    /// Estado del render escalonado de la sesión.
    pub sesion: &'a dyn SesionDeRender,
    /// Identidad y repaso de preferencias de la sesión MCP.
    pub preferencias: &'a dyn SesionDePreferencias,
    /// Configuración ya leída.
    pub entorno: &'a EntornoHerramientas,
    /// Ámbito de proyecto que informó el canal de la sesión.
    pub ambito: &'a Ambito,
    /// Carpeta y programa del cliente, si el canal los manda.
    pub origen: &'a Origen,
    /// Tope del supersede automático de la sesión.
    pub presupuesto: &'a dyn PresupuestoAuto,
    /// ¿Existe esta ruta? (anclas de `evidence`; las relativas, contra la carpeta del proceso).
    pub existe: &'a dyn Fn(&str) -> bool,
    /// Instante de la llamada en ms desde la época (el `Date.now()` de Node).
    pub ahora: i64,
    /// Lo que la herramienta deja para el llamador.
    pub efectos: Efectos,
}
