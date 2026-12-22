//! Todo lo que un evento de hook puede tocar, pasado por quien lo despacha.
//!
//! El demonio lo arma desde su [`Estado`](crate::demonio::estado::Estado) y la prueba diferencial
//! desde un almacén suelto: los eventos son genéricos sobre [`Base`] y no saben quién los llama.
//!
//! Puerta pública: [`EntornoEvento`], [`Entrada`].

use super::canario_turno::MedidaDeTurno;
use super::zona::ZonaDelUsuario;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::herramientas::contexto::{Base, FuenteDeDocumento};
use crate::herramientas::EntornoHerramientas;
use crate::hooks::Contexto;
use crate::json::Valor;
use crate::recall::FuenteDeConsulta;
use crate::rutas::Rutas;
use crate::sincro::bloquear;
use std::path::Path;
use std::sync::Mutex;

/// Lo que llega en la petición `hook.event` (sin normalizar: el `session_id` de un número o un
/// `null` entran como tales, como en Node).
#[derive(Debug, Clone, Copy, Default)]
pub struct Entrada<'a> {
    /// `payload` tal cual llegó.
    pub payload: Option<&'a Valor>,
    /// `session_id` sin normalizar.
    pub session_id: Option<&'a Valor>,
    /// Identidad del cliente que declara el adaptador, nunca adivinada por el demonio.
    pub client_id: Option<&'a str>,
    /// Superficie del cliente.
    pub client_surface: Option<&'a str>,
    /// Scope del workspace dicho por el adaptador: `None` = la clave no viajaba; `Some(None)` =
    /// «sin proyecto».
    pub client_scope: Option<Option<&'a str>>,
}

impl<'a> Entrada<'a> {
    /// Un campo del `payload` (`event.<campo>`).
    pub fn campo(&self, nombre: &str) -> Option<&'a Valor> {
        self.payload.and_then(|p| p.campo(nombre))
    }
}

/// El entorno de un evento. El instante es UNO (`ahora`) y las horas locales usan `zona`.
pub struct EntornoEvento<'a, B: Base> {
    /// El almacén, por tramos cortos.
    pub base: &'a B,
    /// El entorno resuelto de las herramientas: recall, plazo del handoff, ámbito local.
    pub herramientas: &'a EntornoHerramientas,
    /// Configuración del demonio (su `.env` y entorno), no la del proceso del hook.
    pub config: &'a Config,
    /// Raíz de instalación (ADN, `.mcp.json`).
    pub raiz: &'a Path,
    /// Ruta de la base (identidad del corpus del espejo).
    pub ruta_bd: &'a Path,
    /// Quien embebe documentos.
    pub documentos: &'a dyn FuenteDeDocumento,
    /// Quien embebe consultas.
    pub consultas: &'a dyn FuenteDeConsulta,
    /// El instante del evento, leído una vez.
    pub ahora: i64,
    /// Zona con la que se pintan las horas.
    pub zona: ZonaDelUsuario,
    /// Contexto de los módulos de hooks que ya son dueños de taps y cerrojos.
    pub hooks: Contexto,
    /// Lanza el afinador de la profundidad automática (proceso independiente). `None` en las
    /// pruebas: marcar el plazo se prueba, lanzar procesos no.
    pub afinador: Option<&'a dyn Fn()>,
    /// Refresca la caché de la comprobación de versión (hilo propio del demonio que consulta el
    /// canal). `None` en las pruebas: el aviso decide cuándo pedirlo, jamás se abre la red desde
    /// una prueba. El hook no la tiene: solo lee la caché.
    pub refrescador: Option<&'a dyn Fn()>,
    /// Recibe la medida del turno para hacerla después de contestar (la cola del demonio); no debe
    /// esperar. `None` donde no hay quien mida: el turno responde igual y no se mide.
    pub medidor: Option<&'a dyn Fn(MedidaDeTurno)>,
    /// ¿Está cargado el modelo de parecidos? `None` = no se sabe, y se da por no cargado.
    comprobar_modelo: Option<&'a dyn Fn() -> bool>,
    registro: Mutex<Vec<String>>,
}

impl<'a, B: Base> EntornoEvento<'a, B> {
    /// Arma el entorno. `zona` y `ahora` los fija quien llama.
    #[expect(
        clippy::too_many_arguments,
        reason = "es la frontera de inyección del evento: cada dependencia es una puerta distinta"
    )]
    pub fn nuevo(
        base: &'a B,
        herramientas: &'a EntornoHerramientas,
        config: &'a Config,
        raiz: &'a Path,
        ruta_bd: &'a Path,
        documentos: &'a dyn FuenteDeDocumento,
        consultas: &'a dyn FuenteDeConsulta,
        ahora: i64,
        zona: ZonaDelUsuario,
    ) -> Self {
        Self {
            base,
            herramientas,
            config,
            raiz,
            ruta_bd,
            documentos,
            consultas,
            ahora,
            zona,
            hooks: Contexto::nuevo(config.clone(), Rutas::desde_raiz(raiz)).con_base(ruta_bd),
            afinador: None,
            refrescador: None,
            medidor: None,
            comprobar_modelo: None,
            registro: Mutex::new(Vec::new()),
        }
    }

    /// Enchufa el lanzador del afinador.
    #[must_use]
    pub fn con_afinador(mut self, lanzar: &'a dyn Fn()) -> Self {
        self.afinador = Some(lanzar);
        self
    }

    /// Enchufa el lanzador del refresco de la caché de versión.
    #[must_use]
    pub fn con_refrescador(mut self, lanzar: &'a dyn Fn()) -> Self {
        self.refrescador = Some(lanzar);
        self
    }

    /// Enchufa a quien recibe las medidas de los turnos.
    #[must_use]
    pub fn con_medidor(mut self, encargar: &'a dyn Fn(MedidaDeTurno)) -> Self {
        self.medidor = Some(encargar);
        self
    }

    /// Enchufa cómo saber si el modelo de parecidos está cargado.
    #[must_use]
    pub fn con_modelo(mut self, comprobar: &'a dyn Fn() -> bool) -> Self {
        self.comprobar_modelo = Some(comprobar);
        self
    }

    /// ¿Se puede embeber ya, sin esperar a que se cargue el modelo?
    pub fn modelo_cargado(&self) -> bool {
        self.comprobar_modelo.is_some_and(|c| c())
    }

    /// La zona con la que se pintan las horas locales.
    pub fn zona_horaria(&self) -> ZonaHoraria {
        self.zona.zona
    }

    /// Anota una línea para el registro del demonio (donde Node escribía por `stderr`).
    pub fn avisar(&self, linea: impl Into<String>) {
        bloquear(&self.registro).push(linea.into());
    }

    /// Las líneas anotadas, para que quien despacha las escriba.
    pub fn registro(&self) -> Vec<String> {
        bloquear(&self.registro).clone()
    }
}
