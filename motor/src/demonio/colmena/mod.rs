//! El puente entre el demonio y el enlace de la Colmena (5.5 de la especificación del relé): el
//! ÚNICO sitio que crea el [`Enlace`], lo para y le habla.
//!
//! Qué hace y qué no:
//!
//! - Crea el enlace al arrancar si la colmena está activada (`ENGRAM_HIVE=1`) y el nodo tiene
//!   identidad local; si no, el demonio sigue SIN Colmena y lo dice (registro y `admin.status`).
//! - Implementa [`Colmena`] para la herramienta `recall`: lanza la pregunta con los diales de
//!   [`DialesDelRecall`] y la recoge con lo que quede del presupuesto. Todo lo que decide qué se
//!   enseña es de `colmena::recall`; aquí solo se traduce.
//! - Aloja al enlace con `anfitrion::AnfitrionDelDemonio`, que contesta sobre los dueños que ya
//!   existen (almacén, `emparejar_local`, registro).
//! - Cuenta su estado: el bloque `hive` de `admin.status` ES la instantánea del enlace (nadie más
//!   decide qué significa «conectada») y la ficha del REST lee la identidad del mismo fichero.
//!
//! Regla de oro: lo local JAMÁS depende de la Colmena. Apagada, sin alta, con la identidad ilegible,
//! con el hilo muerto o con la cola llena, el recall local sale igual y la parte remota es UNA línea
//! de estado. Nada de aquí devuelve un error a la herramienta.
//!
//! Si el hilo de la Colmena muere, el demonio lo registra una vez, `admin.status` pasa a
//! `connected:false` con `error` y cada pregunta se resuelve como `error` sin esperar; no hay
//! reinicio automático del hilo (5.2): el componente roto no se reutiliza.
//!
//! Puerta pública: [`ColmenaDelDemonio`] y [`PreguntaDelDemonio`].

// Despachador (rust.md A.7): los `match` sobre `Fase` son exhaustivos. Con este lint, un `_` sobre un `enum` propio deja de
// compilar bajo `-D warnings`, y una variante nueva no se queda atendida por el comodín.
#![warn(clippy::wildcard_enum_match_arm)]

mod anfitrion;
mod pregunta;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use self::anfitrion::{AnfitrionDelDemonio, DEMONIO_APAGANDOSE};
pub use self::pregunta::PreguntaDelDemonio;
use self::pregunta::{desenlace_de, resolver_consulta, Espera};
use crate::almacen::meta::id_de_embebedor;
use crate::colmena::colmena_activada;
use crate::colmena::consulta::{ConsultaResuelta, RespuestaDeAval};
use crate::colmena::emparejar::ConfigEmparejado;
use crate::colmena::enlace::{
    ConfigDelEnlace, Enlace, EstadoDelEnlace, FalloDeRespuesta, PeticionDePregunta,
    PiezasDelEnlace, RespuestaEnCurso,
};
use crate::colmena::ficha::IdentidadDelNodo;
use crate::colmena::identidad::Identidad;
use crate::colmena::inyeccion::RelojDelSistema;
use crate::colmena::nodo::{ConfigDelNodo, ResultadoDelAval};
use crate::colmena::panel::RenovadorDelPanel;
use crate::colmena::recall::DialesDelRecall;
use crate::colmena::seccion::ResultadoDelAsker;
use crate::config::Config;
use crate::demonio::estado::Estado;
use crate::demonio::opciones::Opciones;
use crate::herramientas::{Colmena, PreguntaEnVuelo};
use crate::json::{objeto, Valor};
use crate::rutas::Rutas;
use crate::sincro::bloquear;

/// Lo que el puente necesita del enlace. Es una frontera FRÍA (una llamada por pregunta o por
/// lectura de estado): el enlace real la implementa y las pruebas ponen uno falso para provocar
/// la cola llena, el vencimiento o el hilo caído, que con un bróker real serían carreras.
trait Puerta: Send {
    fn preguntar(&self, peticion: PeticionDePregunta) -> RespuestaEnCurso<ResultadoDelAsker>;
    fn avalar(&self, ask_id: &str, owner: &str) -> RespuestaEnCurso<ResultadoDelAval>;
    fn estado(&self) -> EstadoDelEnlace;
    /// Para el enlace y espera su fin como mucho `plazo`; `true` si terminó.
    fn parar(self: Box<Self>, plazo: Duration) -> bool;
}

impl Puerta for Enlace {
    fn preguntar(&self, peticion: PeticionDePregunta) -> RespuestaEnCurso<ResultadoDelAsker> {
        Enlace::preguntar(self, peticion)
    }

    fn avalar(&self, ask_id: &str, owner: &str) -> RespuestaEnCurso<ResultadoDelAval> {
        Enlace::avalar(self, ask_id, owner)
    }

    fn estado(&self) -> EstadoDelEnlace {
        Enlace::estado(self)
    }

    fn parar(self: Box<Self>, plazo: Duration) -> bool {
        Enlace::parar(*self, plazo)
    }
}

/// Cuánto se espera a que el enlace anterior pare al recargar. Mayor que la peor espera de red del
/// hilo (≈6 s, D-397): parar antes de tiempo dejaría dos sesiones del mismo nodo vivas a la vez.
const PLAZO_DE_PARADA_EN_RECARGA: Duration = Duration::from_secs(8);

/// Holgura de quien espera una pregunta de la consola sobre el presupuesto del asker.
const TECHO_DE_HOLGURA: Duration = Duration::from_secs(1);

/// Cuánto espera el demonio el veredicto del núcleo sobre un aval (una vuelta del hilo).
const PLAZO_DEL_AVAL: Duration = Duration::from_secs(5);

/// Lo que quedó tras recargar la identidad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultadoDeRecarga {
    /// La colmena está desactivada en este demonio: no hay nada que recargar.
    Apagada,
    /// El enlace arrancó con la identidad nueva.
    EnMarcha,
    /// Sin enlace, con el motivo (sin alta tras una baja, sin URL, identidad ilegible…).
    SinEnlace(String),
}

impl ResultadoDeRecarga {
    /// Forma en la tubería: `{enlace: apagada|en_marcha|sin_enlace, error?}`.
    pub fn a_json(&self) -> Valor {
        let (enlace, motivo) = match self {
            ResultadoDeRecarga::Apagada => ("apagada", None),
            ResultadoDeRecarga::EnMarcha => ("en_marcha", None),
            ResultadoDeRecarga::SinEnlace(m) => ("sin_enlace", Some(m)),
        };
        let mut v = objeto([("enlace", Valor::Texto(enlace.to_owned()))]);
        if let (Valor::Objeto(o), Some(m)) = (&mut v, motivo) {
            o.insertar("error", Valor::Texto(m.clone()));
        }
        v
    }
}

/// En qué punto de su vida está el puente.
enum Fase {
    /// La colmena está apagada: no hay nada que hacer.
    Apagada,
    /// Activada pero sin enlace (aún por arrancar, sin alta, sin URL, identidad ilegible o el
    /// arranque falló): el motivo, para el registro y `admin.status`.
    SinEnlace(String),
    /// El hilo de la Colmena está en marcha.
    EnMarcha(Box<dyn Puerta>),
    /// Parado en el apagado del demonio.
    Parada,
}

/// El puente del demonio con la Colmena. Lo posee el [`Estado`] del demonio.
pub struct ColmenaDelDemonio {
    activada: bool,
    diales: DialesDelRecall,
    /// Fichero de identidad del nodo (`<raíz>/data/hive-identity.json`, el mismo de Node).
    ruta_identidad: PathBuf,
    fase: Mutex<Fase>,
    /// Serializa las recargas de identidad (ver [`ColmenaDelDemonio::recargar`]).
    recarga: Mutex<()>,
    /// El estado del demonio, para deduplicar contra el corpus y escribir en el registro. Débil
    /// por el mismo motivo que en el anfitrión (ver su cabecera).
    estado: OnceLock<Weak<Estado>>,
    /// Ya se registró que el hilo cayó: una línea, no una por lectura del estado.
    caida_registrada: AtomicBool,
}

impl ColmenaDelDemonio {
    /// El puente de un demonio con estas `opciones`, sin arrancar nada: el enlace necesita el
    /// estado ya creado ([`ColmenaDelDemonio::arrancar`]).
    pub(in crate::demonio) fn nuevo(opciones: &Opciones) -> Self {
        let ruta = Rutas::desde_raiz(&opciones.raiz).identidad_colmena();
        Self::con_fase(&opciones.config, ruta, None)
    }

    /// El puente con una fase inicial dada: `None` es la de un demonio que aún no arrancó.
    fn con_fase(config: &Config, ruta_identidad: PathBuf, puerta: Option<Box<dyn Puerta>>) -> Self {
        let activada = colmena_activada(config);
        let fase = match (activada, puerta) {
            (false, _) => Fase::Apagada,
            (true, Some(p)) => Fase::EnMarcha(p),
            (true, None) => Fase::SinEnlace("la Colmena aún no ha arrancado".to_owned()),
        };
        Self {
            activada,
            diales: DialesDelRecall::desde_config(config),
            ruta_identidad,
            fase: Mutex::new(fase),
            recarga: Mutex::new(()),
            estado: OnceLock::new(),
            caida_registrada: AtomicBool::new(false),
        }
    }

    /// Arranca el enlace si la colmena está activada. Lo llama el ciclo del demonio con el estado
    /// ya creado y en marcha. Un fallo NO es de arranque del demonio: se registra y el demonio
    /// sigue sin Colmena (regla de oro).
    pub(in crate::demonio) fn arrancar(&self, estado: &Arc<Estado>) {
        if !self.activada {
            return;
        }
        // `set` solo falla si ya estaba puesto: un segundo arranque no lo cambia.
        let _ = self.estado.set(Arc::downgrade(estado));
        let fase = self.encender(estado);
        *bloquear(&self.fase) = fase;
    }

    /// Crea el enlace y dice lo que pasó en el registro: la fase resultante. UN sitio para el
    /// arranque del demonio y para la recarga, que deben contar lo mismo.
    fn encender(&self, estado: &Arc<Estado>) -> Fase {
        match self.crear_enlace(estado) {
            Ok(puerta) => {
                estado.log("[engramd] Colmena: enlace en marcha (ENGRAM_HIVE=1)");
                Fase::EnMarcha(puerta)
            }
            Err(motivo) => {
                estado.log(&format!(
                    "[engramd] aviso: la Colmena no arrancó ({motivo}); el demonio sigue sin ella"
                ));
                Fase::SinEnlace(motivo)
            }
        }
    }

    /// Relee la identidad y deja el enlace como toca: lo llama la consola tras un alta o una baja
    /// (`admin.colmena.reconectar`). ESTE es el único sitio que decide la fase: si hay enlace, lo
    /// para; si hay identidad y la colmena está activada, lo arranca de nuevo; si no, queda sin
    /// enlace con el motivo. Un enlace con la identidad vieja nunca sobrevive a una recarga.
    ///
    /// Si el enlace anterior no termina de pararse en [`PLAZO_DE_PARADA_EN_RECARGA`] NO se arranca
    /// otro: dos sesiones del mismo nodo contra el bróker se expulsarían entre sí. La fase queda
    /// «sin enlace» con ese motivo y repetir la recarga lo reintenta.
    ///
    /// # Errors
    /// El motivo en texto si el demonio se está apagando o no tiene su estado.
    pub(in crate::demonio) fn recargar(&self) -> Result<ResultadoDeRecarga, String> {
        if !self.activada {
            return Ok(ResultadoDeRecarga::Apagada);
        }
        // Una recarga a la vez: dos juntas pararían y arrancarían el mismo enlace cruzadas.
        let _una_a_la_vez = bloquear(&self.recarga);
        let estado = self
            .estado
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| DEMONIO_APAGANDOSE.to_owned())?;
        let anterior = {
            let mut fase = bloquear(&self.fase);
            if matches!(*fase, Fase::Parada) {
                return Err(DEMONIO_APAGANDOSE.to_owned());
            }
            std::mem::replace(
                &mut *fase,
                Fase::SinEnlace("la Colmena se está recargando".to_owned()),
            )
        };
        // El cerrojo de la fase se suelta ANTES de esperar al hilo, que puede tardar.
        if let Fase::EnMarcha(puerta) = anterior {
            if !puerta.parar(PLAZO_DE_PARADA_EN_RECARGA) {
                let motivo =
                    "el enlace anterior sigue cerrándose; repite la recarga en unos segundos"
                        .to_owned();
                estado.log(&format!("[engramd] aviso: {motivo}"));
                *bloquear(&self.fase) = Fase::SinEnlace(motivo.clone());
                return Ok(ResultadoDeRecarga::SinEnlace(motivo));
            }
            estado.log("[engramd] Colmena: enlace parado para recargar la identidad");
        }
        let nueva = self.encender(&estado);
        let resultado = match &nueva {
            Fase::SinEnlace(m) => ResultadoDeRecarga::SinEnlace(m.clone()),
            Fase::EnMarcha(_) | Fase::Apagada | Fase::Parada => ResultadoDeRecarga::EnMarcha,
        };
        let mut fase = bloquear(&self.fase);
        if matches!(*fase, Fase::Parada) {
            // El demonio empezó a apagarse mientras se arrancaba: el enlace nuevo no se queda.
            drop(fase);
            if let Fase::EnMarcha(puerta) = nueva {
                puerta.parar(PLAZO_DE_PARADA_EN_RECARGA);
            }
            return Err(DEMONIO_APAGANDOSE.to_owned());
        }
        *fase = nueva;
        Ok(resultado)
    }

    /// Lanza una pregunta explícita (la de la consola) y espera su resultado completo, ya sin lo
    /// que el corpus propio tiene. `ventana` sustituye a la del dial. Nunca bloquea el cerrojo de la
    /// fase mientras espera.
    ///
    /// # Errors
    /// El motivo en texto si no hay enlace (colmena apagada, sin alta, parada…): es una
    /// respuesta, no una avería.
    pub(in crate::demonio) fn consultar(
        &self,
        vector: Vec<f32>,
        ventana: Option<Duration>,
        estado: &Estado,
    ) -> Result<ConsultaResuelta, String> {
        let peticion = self.diales.peticion_de_consola(vector, ventana);
        // El asker ya acota por su presupuesto; el techo de quien espera da un segundo de holgura
        // para que su respuesta (aunque vacía) llegue antes de contar un vencimiento.
        let techo = peticion.presupuesto.saturating_add(TECHO_DE_HOLGURA);
        let inicio = std::time::Instant::now();
        let en_vuelo = {
            let fase = bloquear(&self.fase);
            match &*fase {
                Fase::EnMarcha(puerta) => {
                    self.registrar_caida(&puerta.estado());
                    puerta.preguntar(peticion)
                }
                otra @ (Fase::Apagada | Fase::SinEnlace(_) | Fase::Parada) => {
                    return Err(motivo_sin_enlace(otra))
                }
            }
        };
        let desenlace = desenlace_de(Some(en_vuelo.recoger(techo)), inicio.elapsed(), techo);
        Ok(resolver_consulta(desenlace, estado))
    }

    /// Avala la entrega de `owner` en `ask_id` y espera el veredicto del núcleo.
    ///
    /// # Errors
    /// El motivo en texto si no hay enlace, o si el hilo no contestó a tiempo.
    pub(in crate::demonio) fn avalar(
        &self,
        ask_id: &str,
        owner: &str,
    ) -> Result<RespuestaDeAval, String> {
        let en_vuelo = {
            let fase = bloquear(&self.fase);
            match &*fase {
                Fase::EnMarcha(puerta) => puerta.avalar(ask_id, owner),
                otra @ (Fase::Apagada | Fase::SinEnlace(_) | Fase::Parada) => {
                    return Err(motivo_sin_enlace(otra))
                }
            }
        };
        match en_vuelo.recoger(PLAZO_DEL_AVAL) {
            Ok(r) => Ok(RespuestaDeAval::desde_resultado(r, owner)),
            // `Vencida` concreta el motivo genérico porque aquí se sabe qué se esperaba.
            Err(FalloDeRespuesta::Vencida) => {
                Err("el hilo de la Colmena no contestó al aval a tiempo".to_owned())
            }
            Err(otro) => Err(otro.motivo().to_owned()),
        }
    }

    /// Reúne las piezas y arranca el hilo. El motivo del fallo va en texto para el registro y
    /// `admin.status`; jamás lleva la clave ni el carnet.
    fn crear_enlace(&self, estado: &Arc<Estado>) -> Result<Box<dyn Puerta>, String> {
        let opciones = &estado.opciones;
        let identidad = match Identidad::cargar(&self.ruta_identidad) {
            Ok(Some(i)) => i,
            Ok(None) => return Err("el nodo no tiene alta: falta su identidad".to_owned()),
            Err(e) => return Err(format!("identidad del nodo no válida: {e}")),
        };
        let url = opciones
            .config
            .definida("ENGRAM_HIVE_BROKER_URL")
            .ok_or_else(|| "falta ENGRAM_HIVE_BROKER_URL (URL del bróker)".to_owned())?;
        // El espacio de embeddings es el del sello del corpus, no el del entorno.
        let embedder_id = estado.base.con(|a| a.leer(id_de_embebedor)).map_err(|e| {
            format!(
                "no se pudo leer el sello del corpus: {}",
                e.mensaje_cliente()
            )
        })?;
        let cfg = ConfigDelEnlace::nueva(
            url,
            ConfigDelNodo {
                embedder_id,
                engram_version: Some(opciones.version.clone()),
            },
        );
        let emparejado = ConfigEmparejado::desde_config(
            &opciones.config,
            &crate::rutas::datos_de(&opciones.raiz),
        );
        let piezas = PiezasDelEnlace {
            identidad,
            renovador: Box::new(RenovadorDelPanel::nuevo(
                self.ruta_identidad.clone(),
                Some(opciones.version.clone()),
            )),
            origen_jwks: Some(Box::new(RenovadorDelPanel::nuevo(
                self.ruta_identidad.clone(),
                None,
            ))),
            anfitrion: Box::new(AnfitrionDelDemonio::nuevo(
                Arc::downgrade(estado),
                emparejado,
            )),
            reloj: Box::new(RelojDelSistema),
        };
        Enlace::arrancar(cfg, piezas)
            .map(|e| Box::new(e) as Box<dyn Puerta>)
            .map_err(|e| e.to_string())
    }

    /// Para el enlace dentro del apagado del demonio, con `plazo` como mucho. Va con los clientes
    /// ya fuera y ANTES de tocar el almacén (el hilo emparejaba contra él). Si el hilo no
    /// termina a tiempo (su espera de red en curso no se puede interrumpir), se deja registrado y
    /// el apagado sigue: terminará solo en cuanto salga de esa espera, y un almacén ya cerrado
    /// contesta error, nunca pánico.
    pub(in crate::demonio) fn parar(&self, estado: &Estado, plazo: Duration) {
        match self.detener(plazo) {
            Some(true) => estado.log("[engramd] Colmena: enlace parado"),
            Some(false) => estado.log(&format!(
                "[engramd] aviso: el hilo de la Colmena no terminó en {} ms; se sigue apagando y terminará solo al salir de su espera de red",
                plazo.as_millis()
            )),
            None => {}
        }
    }

    /// Pasa el puente a parado y, si había enlace, lo para: `Some(terminó)`; `None` si no había
    /// nada que parar (apagada, sin enlace o ya parada: parar dos veces no hace nada). El cerrojo
    /// de la fase se suelta ANTES de esperar al hilo, que puede tardar.
    fn detener(&self, plazo: Duration) -> Option<bool> {
        let anterior = std::mem::replace(&mut *bloquear(&self.fase), Fase::Parada);
        match anterior {
            Fase::EnMarcha(puerta) => Some(puerta.parar(plazo)),
            Fase::Apagada | Fase::SinEnlace(_) | Fase::Parada => None,
        }
    }

    /// El bloque `hive` de `admin.status`. Apagada es `{enabled:false, connected:false}` (la forma
    /// de Node); con el enlace en marcha es SU instantánea; activada sin enlace dice por qué en
    /// `error`.
    pub fn bloque_hive(&self) -> Valor {
        match &*bloquear(&self.fase) {
            Fase::Apagada => objeto([
                ("enabled", Valor::Booleano(false)),
                ("connected", Valor::Booleano(false)),
            ]),
            Fase::SinEnlace(motivo) => sin_enlace(Some(motivo)),
            Fase::Parada => sin_enlace(None),
            Fase::EnMarcha(puerta) => {
                let e = puerta.estado();
                self.registrar_caida(&e);
                e.a_json()
            }
        }
    }

    /// La identidad del nodo para la ficha del REST: se lee del fichero en cada llamada (como
    /// `whoAmI` de Node, sin red), así que enseña el alta aunque el enlace no esté en marcha.
    pub fn identidad(&self) -> IdentidadDelNodo {
        IdentidadDelNodo::leer(&self.ruta_identidad)
    }

    /// Registra UNA vez que el hilo cayó, con su motivo.
    fn registrar_caida(&self, e: &EstadoDelEnlace) {
        let Some(motivo) = &e.caido else { return };
        if self.caida_registrada.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some(estado) = self.estado.get().and_then(Weak::upgrade) {
            estado.log(&format!(
                "[engramd] aviso: {motivo}; el recall sigue sin Colmena y el hilo no se reinicia"
            ));
        }
    }
}

/// Por qué no hay enlace en esta fase, para quien pide algo que lo necesita.
fn motivo_sin_enlace(fase: &Fase) -> String {
    match fase {
        Fase::Apagada => "la Colmena está desactivada en este demonio (ENGRAM_HIVE=1)".to_owned(),
        Fase::SinEnlace(m) => m.clone(),
        Fase::Parada => DEMONIO_APAGANDOSE.to_owned(),
        Fase::EnMarcha(_) => "el enlace de la Colmena está en marcha".to_owned(),
    }
}

/// `{enabled:true, connected:false}` y, si hay motivo, `error`.
fn sin_enlace(motivo: Option<&String>) -> Valor {
    let mut v = objeto([
        ("enabled", Valor::Booleano(true)),
        ("connected", Valor::Booleano(false)),
    ]);
    if let (Valor::Objeto(o), Some(m)) = (&mut v, motivo) {
        o.insertar("error", Valor::Texto(m.clone()));
    }
    v
}

impl Colmena for ColmenaDelDemonio {
    /// `None` si el recall federado está apagado (la salida queda como la de Node con la colmena
    /// apagada). Si no, SIEMPRE devuelve una pregunta: sin enlace se resuelve como «sin conexión»
    /// y con la cola llena o el hilo caído, como `error`, nunca como fallo del recall.
    fn preguntar(&self, consulta: &[f32]) -> Option<Box<dyn PreguntaEnVuelo>> {
        if !self.diales.activo {
            return None;
        }
        let espera = match &*bloquear(&self.fase) {
            Fase::EnMarcha(puerta) => {
                self.registrar_caida(&puerta.estado());
                Espera::Enlace(puerta.preguntar(self.diales.peticion(consulta.to_vec())))
            }
            Fase::Apagada | Fase::SinEnlace(_) | Fase::Parada => Espera::SinEnlace,
        };
        let estado = self.estado.get().cloned().unwrap_or_default();
        Some(Box::new(PreguntaDelDemonio::nueva(
            espera,
            self.diales.presupuesto,
            estado,
        )))
    }
}

#[cfg(test)]
mod pruebas;
