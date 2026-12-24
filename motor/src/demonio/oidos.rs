//! Registro de «oídos» (toque en el hombro): quién escucha y cómo entregarle un empuje.
//!
//! Un oído es un proceso de larga vida (el hook `asyncRewake` de una sesión de IDE) que se conecta
//! al demonio, se registra y se queda dormido. Cuando vence un toque, el demonio le EMPUJA un
//! mensaje y el oído termina: esa salida despierta a la sesión. Este módulo solo guarda quién
//! escucha y entrega; el reloj que decide cuándo (necesita la base de datos) llegará con el
//! almacén y usará [`RegistroOidos::buscar`] y [`RegistroOidos::entregar`] tal cual.
//!
//! Porte de `src/daemon/registro-oidos.js`. Reglas que conserva, con su porqué:
//!
//! - UN oído por sesión: un segundo oído de la MISMA sesión se rechaza como `duplicado` sin pisar al
//!   primero (dos hooks de la misma sesión despertarían dos veces el mismo turno); el duplicado sabe
//!   que sobra y termina sin molestar.
//! - «Vivo» = presente en el mapa. `baja` lo vacía al cerrarse la conexión, así que un oído muerto
//!   nunca bloquea el alta de su reconexión.
//! - `buscar`: primero el oído exacto de la sesión; si no hay (o no se dio sesión), el de alta MÁS
//!   RECIENTE del proyecto (en empate de milisegundos gana el insertado después). El proyecto se
//!   casa por clave normalizada (caja y diacríticos): el scope del oído sale de la carpeta del IDE
//!   y el de la pendiente lo tecleó una persona o un agente, y «Mi-Web» y «mi-web» son el mismo.
//!   Los nombres unidos se traducen al BUSCAR, no al registrar: el oído vive lo que su sesión y
//!   una unión o separación hecha mientras escucha tiene que valerle.
//! - `entregar` da de baja el oído tras el empuje: el proceso termina al recibirlo y mantenerlo
//!   registrado dejaría un destinatario muerto.
//! - `despedir` (propio de Rust, sin gemelo en Node): al terminar una sesión su oído recibe
//!   [`EMPUJE_DESPEDIDA`] y sale sin despertar a nadie. Solo el oído EXACTO de la sesión: caer al
//!   del proyecto, como hace `buscar`, despediría al oído de otra sesión viva.
//!
//! Los nombres de los dos empujes son de este módulo ([`EMPUJE_TOQUE`], [`EMPUJE_DESPEDIDA`]): el
//! hook del oído los compara con estas constantes, así que emisor y receptor no pueden divergir.
//!
//! Puerta pública: [`RegistroOidos`], [`Oido`], [`EstadoAlta`], [`EMPUJE_TOQUE`], [`EMPUJE_DESPEDIDA`].

use crate::almacen::nombres_proyecto::NombresDeProyecto;
use crate::compat_js::ahora_ms;
use crate::json::{objeto, Valor};
use crate::plazos::limite_tras;
use crate::sincro::bloquear;
use crate::tuberia::marco::codificar_linea;
use crate::tuberia::transporte::Conexion;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Método del empuje que despierta a la sesión (`{texto, pendingId}`): el oído sale con código 2.
pub const EMPUJE_TOQUE: &str = "oido.toque";
/// Método del empuje que despide al oído al terminar su sesión (`{}`): el oído sale con 0, mudo.
pub const EMPUJE_DESPEDIDA: &str = "oido.despedida";

/// Resultado de un alta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoAlta {
    /// Quedó registrado.
    Registrado,
    /// Ya había un oído vivo para esa sesión; no se guardó nada.
    Duplicado,
}

/// Un oído registrado.
#[derive(Clone)]
pub struct Oido {
    /// Sesión de IDE a la que despierta.
    pub session_id: String,
    /// Proyecto de la sesión, como lo dijo al registrarse.
    pub scope: Option<String>,
    /// Identificador de la conexión del oído.
    pub conexion_id: u64,
    /// Instante de alta (desempata «el más reciente»).
    pub alta_ms: i64,
    /// Orden de inserción: segundo desempate cuando coinciden los milisegundos (un `HashMap`
    /// no conserva el orden de inserción que usaba el `Map` de Node).
    orden: u64,
    conexion: Arc<Conexion>,
}

#[derive(Default)]
struct Datos {
    oidos: HashMap<String, Oido>,
    contador: u64,
}

/// Oídos vivos, por sesión.
#[derive(Default)]
pub struct RegistroOidos {
    datos: Mutex<Datos>,
}

impl RegistroOidos {
    /// Registro vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Da de alta un oído. `session_id` ya validado (texto no vacío) por quien llama.
    pub fn registrar(
        &self,
        session_id: &str,
        scope: Option<String>,
        conexion_id: u64,
        conexion: Arc<Conexion>,
    ) -> EstadoAlta {
        self.registrar_en(session_id, scope, conexion_id, conexion, ahora_ms())
    }

    /// Como [`RegistroOidos::registrar`] con el instante dado (pruebas de desempate).
    pub fn registrar_en(
        &self,
        session_id: &str,
        scope: Option<String>,
        conexion_id: u64,
        conexion: Arc<Conexion>,
        alta_ms: i64,
    ) -> EstadoAlta {
        let mut d = bloquear(&self.datos);
        if d.oidos.contains_key(session_id) {
            return EstadoAlta::Duplicado;
        }
        d.contador += 1;
        let orden = d.contador;
        d.oidos.insert(
            session_id.to_string(),
            Oido {
                session_id: session_id.to_string(),
                scope,
                conexion_id,
                alta_ms,
                orden,
                conexion,
            },
        );
        EstadoAlta::Registrado
    }

    /// Elimina TODOS los oídos de una conexión (se llama al cerrarse).
    pub fn baja(&self, conexion_id: u64) {
        bloquear(&self.datos)
            .oidos
            .retain(|_, o| o.conexion_id != conexion_id);
    }

    /// A quién despertar: el oído de esa sesión si existe; si no (o sin sesión), el de alta más
    /// reciente cuyo proyecto vigente sea el de `scope` (`None` casa con oídos sin proyecto).
    pub fn buscar(
        &self,
        session_id: Option<&str>,
        scope: Option<&str>,
        nombres: &NombresDeProyecto,
    ) -> Option<Oido> {
        if let Some(exacto) = session_id.and_then(|s| self.de_sesion(s)) {
            return Some(exacto);
        }
        let clave = nombres.clave_vigente(scope);
        bloquear(&self.datos)
            .oidos
            .values()
            .filter(|o| nombres.clave_vigente(o.scope.as_deref()) == clave)
            // `>=` de Node: en empate de milisegundos gana el insertado después.
            .max_by_key(|o| (o.alta_ms, o.orden))
            .cloned()
    }

    /// El oído de EXACTAMENTE esa sesión, sin caer al del proyecto. La sesión vacía no tiene oído.
    pub fn de_sesion(&self, session_id: &str) -> Option<Oido> {
        if session_id.is_empty() {
            return None;
        }
        bloquear(&self.datos).oidos.get(session_id).cloned()
    }

    /// Empuja `{method: "oido.toque", params: {texto, pendingId}}` (SIN `id`: no es una respuesta)
    /// por la conexión del oído y lo da de baja. Devuelve si pudo escribir; `false` si su
    /// conexión ya no admite escritura. `limite` acota la escritura: un oído que no lee no puede
    /// bloquear a quien entrega.
    pub fn entregar(&self, oido: &Oido, texto: &str, pending_id: Valor, limite: Duration) -> bool {
        let params = objeto([
            ("texto", Valor::Texto(texto.to_string())),
            ("pendingId", pending_id),
        ]);
        self.empujar(oido, EMPUJE_TOQUE, params, limite)
    }

    /// Empuja `{method: "oido.despedida", params: {}}` al oído (su sesión terminó: sale sin despertar
    /// a nadie) y lo da de baja. Devuelve si pudo escribir; con la misma cota que
    /// [`RegistroOidos::entregar`].
    pub fn despedir(&self, oido: &Oido, limite: Duration) -> bool {
        self.empujar(oido, EMPUJE_DESPEDIDA, objeto([]), limite)
    }

    /// Escribe el aviso `{method, params}` (sin `id`) por la conexión del oído, con `limite`, y lo da
    /// de baja: es la regla común de los dos empujes (tras cualquiera de ellos el oído termina).
    fn empujar(&self, oido: &Oido, metodo: &str, params: Valor, limite: Duration) -> bool {
        let mensaje = objeto([
            ("method", Valor::Texto(metodo.to_string())),
            ("params", params),
        ]);
        let ok = match codificar_linea(&mensaje) {
            Ok(linea) => oido
                .conexion
                .escribir(&linea, Some(limite_tras(Instant::now(), limite)))
                .is_ok(),
            Err(_) => false,
        };
        self.baja(oido.conexion_id);
        ok
    }

    /// Oídos vivos.
    pub fn total(&self) -> usize {
        bloquear(&self.datos).oidos.len()
    }
}
