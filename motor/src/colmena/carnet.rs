//! Carnet del nodo VIGENTE EN EL MOMENTO DE FIRMAR (porte de la lógica de `CarnetVigente` de
//! `src/hive-carnet.js`, sin red ni ficheros).
//!
//! Causa raíz que este módulo existe para matar (incidente 05-08-2026): el carnet del panel dura
//! media hora y el nodo lo resolvía UNA vez al abrir la sesión; en un demonio de días, desde el
//! minuto 30 cada señalización llevaba un carnet caducado y el peer, con razón, abortaba el canal.
//! El antipatrón es una credencial de corta vida capturada por valor al inicio de una sesión larga:
//! el carnet no se «tiene», se PIDE en el instante de firmar a través de [`CarnetVigente`].
//!
//! Cometido acotado: entregar un carnet con vida suficiente para el mensaje que se va a firmar,
//! renovándolo si hace falta, SIN martillear al panel cuando está caído (cortafuegos con backoff y
//! jitter) y SIN tragarse jamás un fallo en silencio (línea de registro y estado observable). La
//! renovación real (red, fichero de identidad) es de quien implemente [`RenovadorDeCarnet`]: aquí
//! solo vive la decisión de CUÁNDO renovar y cuánto esperar tras un fallo.
//!
//! El reloj y el azar se inyectan ([`Reloj`], [`Azar`]); el orden de las lecturas de ambos es el de
//! Node (el jitter se pide antes que la segunda lectura del reloj), porque las pruebas
//! diferenciales los reproducen con valores fijos.
//!
//! Puerta pública: [`CarnetVigente`], [`RenovadorDeCarnet`], [`CarnetObtenido`],
//! [`ErrorDeRenovacion`], [`CausaDeFallo`], [`VidaExigida`], [`EstadoDelCarnet`],
//! [`MotivoDelCarnet`], [`pista_de_fallo`] y [`VIDA_MINIMA_DE_FIRMA`].

use std::time::Duration;

use super::inyeccion::{Azar, Reloj};
use crate::compat_js::redondear_js;
use crate::json::{objeto, Valor};

/// Vida MÍNIMA que debe quedarle al carnet en el instante de firmar (`VIDA_MINIMA_FIRMA_MS`).
///
/// Dos minutos y no el margen de refresco de la credencial (60 s): aquel responde a «¿me vale para
/// el `hello` de ahora?» y aquí la pregunta es «¿seguirá valiendo cuando el OTRO extremo lo
/// verifique?». Entre firmar y verificar median el viaje por el bróker, la negociación del canal
/// (10-15 s) y la deriva de reloj del peer, que no se controla.
pub const VIDA_MINIMA_DE_FIRMA: Duration = Duration::from_millis(120_000);

/// Espera del PRIMER reintento tras un fallo de renovación (crece ×2 hasta el tope).
const REINTENTO_BASE_MS: f64 = 2_000.0;
/// Tope de la espera entre reintentos (un minuto: el carnet dura treinta).
const REINTENTO_TOPE_MS: f64 = 60_000.0;

/// Qué clase de fallo fue una renovación. Solo importa distinguir el que se arregla a mano.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CausaDeFallo {
    /// El panel respondió 403: el nodo está dado de baja (`code === 'revocada'`).
    Revocada,
    /// Cualquier otra: panel caído, sin red, reloj desviado...
    Otra,
}

/// Fallo de una renovación. `mensaje` es el del error original (puede delatar un reloj desviado).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorDeRenovacion {
    /// Clase del fallo.
    pub causa: CausaDeFallo,
    /// Mensaje del error original.
    pub mensaje: String,
}

impl ErrorDeRenovacion {
    /// El texto con el que Node pintaba el fallo (`String(e?.message || e)`): un error sin mensaje
    /// se pinta por su nombre, `Error`.
    fn como_texto(&self) -> String {
        super::mensaje_de_error(&self.mensaje).to_string()
    }
}

/// Pista accionable para el humano según el fallo (`pistaDeFallo`): distingue las tres causas que
/// antes se confundían en un único «no se pudo renovar» (revocado, reloj desviado, panel
/// inalcanzable), cada una con una acción DISTINTA.
pub fn pista_de_fallo(e: &ErrorDeRenovacion) -> &'static str {
    match e.causa {
        CausaDeFallo::Revocada => "El panel ha dado de baja este nodo: vuelve a darlo de alta con `engram colmena unir <clave>`.",
        CausaDeFallo::Otra => {
            // El panel rechaza la prueba de posesión con «marca de tiempo fuera de la ventana»
            // cuando el `ts` firmado se aleja más de 5 min de SU reloj: síntoma inequívoco de un
            // reloj local desviado y no de un problema de credencial. `/.../i` de Node sin la
            // bandera `u` solo iguala mayúsculas ASCII, por eso `to_ascii_lowercase`.
            let m = e.mensaje.to_ascii_lowercase();
            if m.contains("fuera de la ventana") || m.contains("ts_fuera_ventana") {
                "El reloj de este equipo está desviado más de 5 minutos respecto al panel: sincroniza la hora del sistema y reintenta."
            } else {
                "No se pudo renovar el carnet (panel inalcanzable o sin red). El nodo lo reintenta solo; mientras tanto no podrá abrir canales con otros nodos."
            }
        }
    }
}

/// Un carnet recién obtenido del renovador.
#[derive(Debug, Clone, PartialEq)]
pub struct CarnetObtenido {
    /// El carnet (JWT).
    pub texto: String,
    /// Su `exp` en segundos desde la época, ya leído del JWT por quien renueva. `NaN` o ausente
    /// cuentan como 0 («sin caducidad conocida»), como `Number(exp) || 0` de Node.
    pub exp_segundos: f64,
}

/// Cuánta vida debe quedarle al carnet que devuelve el renovador.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VidaExigida {
    /// Al menos esta vida por delante; si no, hay que ir al panel.
    AlMenos(Duration),
    /// Renovar SÍ o SÍ (Node pedía `Infinity`): la reacción a un rechazo del peer por carnet
    /// caducado, cuya palabra pesa más que la caché propia.
    Forzar,
}

/// Quien renueva de verdad (en el producto, la identidad del nodo contra el panel) y quien recibe
/// las líneas de registro. Capa fría: una llamada por firma como mucho.
pub trait RenovadorDeCarnet {
    /// Devuelve un carnet con la vida exigida, renovándolo en el panel si el guardado no basta.
    ///
    /// # Errors
    /// El fallo de la renovación: sin alta, nodo revocado, panel inalcanzable...
    fn obtener(&mut self, vida: VidaExigida) -> Result<CarnetObtenido, ErrorDeRenovacion>;

    /// Anota una línea de registro. Un fallo de refresco jamás es silencioso.
    fn registrar(&mut self, linea: &str);
}

/// Por qué el carnet está como está (`motivo` del estado).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoDelCarnet {
    /// Hay carnet y no ha caducado.
    Vigente,
    /// La última renovación falló por una causa transitoria.
    RefrescoFallido,
    /// La última renovación falló porque el nodo está dado de baja.
    Revocado,
    /// Aún no se ha resuelto ningún carnet.
    SinResolver,
    /// El carnet guardado ya caducó.
    Caducado,
}

impl MotivoDelCarnet {
    /// El token del estado en JSON.
    pub fn como_texto(self) -> &'static str {
        match self {
            MotivoDelCarnet::Vigente => "vigente",
            MotivoDelCarnet::RefrescoFallido => "refresco_fallido",
            MotivoDelCarnet::Revocado => "revocado",
            MotivoDelCarnet::SinResolver => "sin_resolver",
            MotivoDelCarnet::Caducado => "caducado",
        }
    }
}

/// Estado observable del carnet para `hive whoami` y el `status()` del demonio: el fallo tiene que
/// VERSE, no solo estar en un registro que nadie mira. Nunca contiene el carnet en sí.
#[derive(Debug, Clone, PartialEq)]
pub struct EstadoDelCarnet {
    /// Carnet vigente y sin fallos pendientes.
    pub ok: bool,
    /// Causa del estado.
    pub motivo: MotivoDelCarnet,
    /// Caducidad en milisegundos desde la época; `None` si no hay.
    pub exp_ms: Option<f64>,
    /// Milisegundos que le quedan; `None` si no hay carnet. Negativo si ya caducó.
    pub expira_en_ms: Option<f64>,
    /// Fallos de renovación consecutivos.
    pub fallos: u32,
    /// Mensaje del último fallo.
    pub ultimo_error: Option<String>,
    /// Pista accionable del último fallo.
    pub pista: Option<String>,
    /// Milisegundos hasta el próximo intento permitido; `None` si no hay fallos.
    pub proximo_intento_en_ms: Option<f64>,
}

impl EstadoDelCarnet {
    /// La forma JSON de Node (mismo orden de claves).
    pub fn a_json(&self) -> Valor {
        let numero = |n: Option<f64>| n.map_or(Valor::Nulo, Valor::Numero);
        let texto = |t: &Option<String>| t.clone().map_or(Valor::Nulo, Valor::Texto);
        objeto([
            ("ok", Valor::Booleano(self.ok)),
            ("motivo", Valor::Texto(self.motivo.como_texto().to_string())),
            ("exp", numero(self.exp_ms)),
            ("expira_en_ms", numero(self.expira_en_ms)),
            ("fallos", Valor::Numero(f64::from(self.fallos))),
            ("ultimo_error", texto(&self.ultimo_error)),
            ("pista", texto(&self.pista)),
            ("proximo_intento_en_ms", numero(self.proximo_intento_en_ms)),
        ])
    }
}

/// Puerta única al carnet vigente del nodo.
#[derive(Debug, Clone)]
pub struct CarnetVigente {
    base_ms: f64,
    tope_ms: f64,
    carnet: Option<String>,
    /// Caducidad del carnet guardado en ms desde la época; 0 = no hay.
    exp_ms: f64,
    fallos: u32,
    ultimo_error: Option<String>,
    pista: Option<String>,
    error: Option<ErrorDeRenovacion>,
    /// Instante del reloj MONOTÓNICO (ms, [`Reloj::momento`]) a partir del cual se puede volver a
    /// intentar. Con el de pared (auditoría 09/12, M2-07) un salto atrás del reloj del sistema
    /// alargaba el retroceso sin tope y uno adelante lo anulaba; la pared queda para `exp`.
    proximo_intento_ms: f64,
}

impl Default for CarnetVigente {
    fn default() -> Self {
        CarnetVigente::nuevo()
    }
}

impl CarnetVigente {
    /// Carnet sin resolver, con los reintentos por defecto (2 s, tope de 1 min).
    pub fn nuevo() -> CarnetVigente {
        CarnetVigente::con_reintentos(
            Duration::from_millis(REINTENTO_BASE_MS as u64),
            Duration::from_millis(REINTENTO_TOPE_MS as u64),
        )
    }

    /// Carnet sin resolver con otra espera base y otro tope (las pruebas aceleran el reintento).
    pub fn con_reintentos(base: Duration, tope: Duration) -> CarnetVigente {
        CarnetVigente {
            base_ms: base.as_secs_f64() * 1000.0,
            tope_ms: tope.as_secs_f64() * 1000.0,
            carnet: None,
            exp_ms: 0.0,
            fallos: 0,
            ultimo_error: None,
            pista: None,
            error: None,
            proximo_intento_ms: 0.0,
        }
    }

    /// Devuelve un carnet con al menos `vida_minima` por delante, renovándolo si hace falta. ES LA
    /// ÚNICA forma legítima de obtener el carnet para firmar: guardar el texto devuelto más allá del
    /// mensaje que se está firmando reintroduce el incidente que este módulo cierra.
    ///
    /// Cortafuegos anti-martilleo: si la última renovación falló, durante la espera de backoff se
    /// devuelve EL MISMO error sin tocar la red. Sin esto, un panel caído convertía cada
    /// señalización en una petición fallida, y una ráfaga de ofertas son decenas por segundo
    /// contra un servicio que ya está mal. `forzar` se salta caché y cortafuegos.
    ///
    /// # Errors
    /// El de la renovación (sin alta, nodo revocado, panel inalcanzable) o, en backoff, el último.
    pub fn vigente(
        &mut self,
        vida: VidaExigida,
        reloj: &mut dyn Reloj,
        azar: &mut dyn Azar,
        renovador: &mut dyn RenovadorDeCarnet,
    ) -> Result<String, ErrorDeRenovacion> {
        let momento = reloj.momento();
        let ahora = momento.pared_ms as f64;
        if let VidaExigida::AlMenos(minima) = vida {
            if let Some(c) = self.carnet.as_deref().filter(|c| !c.is_empty()) {
                if self.exp_ms - ahora > minima.as_secs_f64() * 1000.0 {
                    return Ok(c.to_string());
                }
            }
            if self.fallos > 0 && (momento.monotono_ms as f64) < self.proximo_intento_ms {
                if let Some(e) = &self.error {
                    return Err(e.clone());
                }
            }
        }
        match renovador.obtener(vida) {
            Ok(obtenido) => {
                let exp = if obtenido.exp_segundos.is_nan() {
                    0.0
                } else {
                    obtenido.exp_segundos
                };
                self.carnet = Some(obtenido.texto.clone());
                self.exp_ms = exp * 1000.0;
                if self.fallos > 0 {
                    renovador.registrar(&format!(
                        "[hive-carnet] carnet renovado tras {} intento(s) fallido(s): el nodo vuelve a poder abrir canales.",
                        self.fallos
                    ));
                }
                self.fallos = 0;
                self.ultimo_error = None;
                self.pista = None;
                self.error = None;
                self.proximo_intento_ms = 0.0;
                Ok(obtenido.texto)
            }
            Err(e) => {
                self.anotar_fallo(&e, reloj, azar, renovador);
                Err(e)
            }
        }
    }

    /// Registra un fallo: contador, pista, backoff y UNA línea de registro. Un fallo de refresco
    /// jamás es silencioso: era exactamente lo que impedía diagnosticar el incidente desde fuera.
    fn anotar_fallo(
        &mut self,
        e: &ErrorDeRenovacion,
        reloj: &mut dyn Reloj,
        azar: &mut dyn Azar,
        renovador: &mut dyn RenovadorDeCarnet,
    ) {
        self.fallos = self.fallos.saturating_add(1);
        let texto = e.como_texto();
        let pista = pista_de_fallo(e);
        self.ultimo_error = Some(texto.clone());
        self.pista = Some(pista.to_string());
        self.error = Some(e.clone());
        // Un nodo revocado no se arregla reintentando rápido: se espacia al tope desde el primer
        // fallo (el supervisor del demonio ya tiene su propia política de horas para el 403).
        let espera = match e.causa {
            CausaDeFallo::Revocada => self.tope_ms,
            CausaDeFallo::Otra => {
                let exponente = i32::try_from(self.fallos - 1).unwrap_or(i32::MAX);
                self.tope_ms.min(self.base_ms * 2f64.powi(exponente))
            }
        };
        // Jitter ±25 %: varios nodos que caen a la vez no vuelven en manada al panel. El azar se
        // pide ANTES de la segunda lectura del reloj, como en Node.
        let con_jitter = redondear_js(espera * (0.75 + azar.unidad() * 0.5));
        self.proximo_intento_ms = reloj.momento().monotono_ms as f64 + con_jitter;
        renovador.registrar(&format!(
            "[hive-carnet] fallo {} al renovar el carnet: {texto} — {pista} Próximo intento en {} ms.",
            self.fallos,
            crate::json::numero_a_texto(con_jitter)
        ));
    }

    /// Estado observable (ver [`EstadoDelCarnet`]).
    pub fn estado(&self, reloj: &mut dyn Reloj) -> EstadoDelCarnet {
        let momento = reloj.momento();
        let ahora = momento.pared_ms as f64;
        let expira_en = (self.exp_ms != 0.0).then_some(self.exp_ms - ahora);
        let motivo = if self.fallos > 0 {
            match self.error.as_ref().map(|e| e.causa) {
                Some(CausaDeFallo::Revocada) => MotivoDelCarnet::Revocado,
                Some(CausaDeFallo::Otra) | None => MotivoDelCarnet::RefrescoFallido,
            }
        } else if self.exp_ms == 0.0 {
            MotivoDelCarnet::SinResolver
        } else if expira_en.is_some_and(|e| e <= 0.0) {
            MotivoDelCarnet::Caducado
        } else {
            MotivoDelCarnet::Vigente
        };
        EstadoDelCarnet {
            ok: self.fallos == 0 && self.exp_ms > 0.0 && expira_en.is_some_and(|e| e > 0.0),
            motivo,
            exp_ms: (self.exp_ms != 0.0).then_some(self.exp_ms),
            expira_en_ms: expira_en,
            fallos: self.fallos,
            ultimo_error: self.ultimo_error.clone(),
            pista: self.pista.clone(),
            proximo_intento_en_ms: (self.fallos > 0)
                .then(|| (self.proximo_intento_ms - momento.monotono_ms as f64).max(0.0)),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    struct RelojFijo(i64);
    impl Reloj for RelojFijo {
        fn ahora_ms(&mut self) -> i64 {
            self.0
        }
    }
    struct AzarFijo(f64);
    impl Azar for AzarFijo {
        fn unidad(&mut self) -> f64 {
            self.0
        }
    }
    #[derive(Default)]
    struct Guion {
        respuestas: Vec<Result<CarnetObtenido, ErrorDeRenovacion>>,
        llamadas: Vec<VidaExigida>,
        lineas: Vec<String>,
    }
    impl RenovadorDeCarnet for Guion {
        fn obtener(&mut self, vida: VidaExigida) -> Result<CarnetObtenido, ErrorDeRenovacion> {
            self.llamadas.push(vida);
            self.respuestas.remove(0)
        }
        fn registrar(&mut self, linea: &str) {
            self.lineas.push(linea.to_string());
        }
    }
    fn carnet(exp: f64) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        Ok(CarnetObtenido {
            texto: format!("jwt-{exp}"),
            exp_segundos: exp,
        })
    }
    fn fallo(causa: CausaDeFallo, m: &str) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        Err(ErrorDeRenovacion {
            causa,
            mensaje: m.to_string(),
        })
    }

    #[test]
    fn con_vida_de_sobra_no_vuelve_a_resolver() {
        let mut c = CarnetVigente::nuevo();
        let mut g = Guion {
            respuestas: vec![carnet(2000.0)],
            ..Default::default()
        };
        let (mut r, mut a) = (RelojFijo(1_000_000), AzarFijo(0.5));
        let vida = VidaExigida::AlMenos(VIDA_MINIMA_DE_FIRMA);
        assert_eq!(c.vigente(vida, &mut r, &mut a, &mut g).unwrap(), "jwt-2000");
        assert_eq!(c.vigente(vida, &mut r, &mut a, &mut g).unwrap(), "jwt-2000");
        assert_eq!(g.llamadas.len(), 1);
        assert_eq!(c.estado(&mut r).motivo, MotivoDelCarnet::Vigente);
    }

    #[test]
    fn un_fallo_entra_en_backoff_y_se_recupera() {
        let mut c = CarnetVigente::nuevo();
        let mut g = Guion {
            respuestas: vec![fallo(CausaDeFallo::Otra, "sin red"), carnet(9000.0)],
            ..Default::default()
        };
        let mut a = AzarFijo(0.5);
        let vida = VidaExigida::AlMenos(VIDA_MINIMA_DE_FIRMA);
        let mut r = RelojFijo(1_000);
        assert!(c.vigente(vida, &mut r, &mut a, &mut g).is_err());
        // Jitter 0,5 -> x1: 2000 ms de espera. Dentro de ella no toca la red.
        r.0 = 2_500;
        assert_eq!(
            c.vigente(vida, &mut r, &mut a, &mut g).unwrap_err().mensaje,
            "sin red"
        );
        assert_eq!(g.llamadas.len(), 1);
        assert_eq!(c.estado(&mut r).proximo_intento_en_ms, Some(500.0));
        r.0 = 3_000;
        assert!(c.vigente(vida, &mut r, &mut a, &mut g).is_ok());
        assert_eq!(g.lineas.len(), 2);
        assert!(g.lineas[0].contains("Próximo intento en 2000 ms."));
        assert!(g.lineas[1].contains("tras 1 intento(s)"));
    }

    #[test]
    fn forzar_se_salta_la_cache_y_la_revocacion_espacia_al_tope() {
        let mut c = CarnetVigente::nuevo();
        let mut g = Guion {
            respuestas: vec![carnet(9000.0), fallo(CausaDeFallo::Revocada, "403")],
            ..Default::default()
        };
        let (mut r, mut a) = (RelojFijo(0), AzarFijo(0.0));
        c.vigente(
            VidaExigida::AlMenos(VIDA_MINIMA_DE_FIRMA),
            &mut r,
            &mut a,
            &mut g,
        )
        .unwrap();
        assert!(c
            .vigente(VidaExigida::Forzar, &mut r, &mut a, &mut g)
            .is_err());
        assert_eq!(g.llamadas[1], VidaExigida::Forzar);
        let e = c.estado(&mut r);
        assert_eq!(e.motivo, MotivoDelCarnet::Revocado);
        // Jitter 0 -> x0,75 del tope de 60 s.
        assert_eq!(e.proximo_intento_en_ms, Some(45_000.0));
    }

    #[test]
    fn pistas() {
        let e = |causa, m: &str| ErrorDeRenovacion {
            causa,
            mensaje: m.into(),
        };
        assert!(
            pista_de_fallo(&e(CausaDeFallo::Revocada, "")).starts_with("El panel ha dado de baja")
        );
        assert!(pista_de_fallo(&e(CausaDeFallo::Otra, "TS_FUERA_VENTANA")).starts_with("El reloj"));
        assert!(
            pista_de_fallo(&e(CausaDeFallo::Otra, "Marca fuera de la ventana"))
                .starts_with("El reloj")
        );
        assert!(pista_de_fallo(&e(CausaDeFallo::Otra, "x")).starts_with("No se pudo renovar"));
    }
}
