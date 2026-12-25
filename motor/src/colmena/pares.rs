//! Qué carnet de PAR vale ahora: la verificación del carnet del otro nodo (porte de
//! `PeerAuth.verify`, `src/hive-peer-auth.js`) y el refetch del JWKS del panel con enfriamiento.
//!
//! Es el ÚNICO dueño de la pregunta «¿este carnet de par vale en este instante?». La firma y el
//! JWKS son de [`crate::cifra`] (`verificar_jwt`, `Jwks`) y no se reimplementan; el reloj es el de
//! [`super::inyeccion`] y se lee UNA vez por verificación, de modo que la caducidad y el
//! enfriamiento se juzgan en el mismo instante. El refetch por HTTP no vive aquí: entra como
//! [`OrigenDeJwks`], que implementará quien tenga la identidad y la red (`identidad.rs`).
//!
//! Orden (fail-closed, el de Node): tamaño y firma con el JWKS guardado; un `kid` desconocido
//! provoca UN refetch y un reintento, a lo sumo uno cada [`ENFRIAMIENTO_DEL_REFETCH_MS`]; después se
//! juzgan emisor, audiencia y fechas, y por último el contenido que el relé necesita del par
//! (tenant, nodo, dueño y clave pública `cnf.pem`).
//!
//! Dónde se separa de Node, a propósito (todas más estrictas):
//! `exp` obligatorio, `owner` obligatorio, `grupos` solo de enteros, PEM canónico, clave del par
//! que no sea débil y `kid` obligatorio (este último es de `cifra::jwt`).
//!
//! La entrada es hostil (el carnet lo manda otro nodo a través de un bróker no fiable): ningún
//! camino entra en pánico y todo fallo es un [`RechazoDePar`].
//!
//! Puerta pública: [`VerificadorDePares`], [`ParVerificado`], [`RechazoDePar`], [`OrigenDeJwks`],
//! [`ENFRIAMIENTO_DEL_REFETCH_MS`], [`EMISOR_DEL_PANEL`] y [`AUDIENCIA_DE_LA_RED`].

use std::fmt;

use super::inyeccion::Reloj;
use super::protocolo::TOLERANCIA_DE_RELOJ;
use crate::cifra::{verificar_jwt, ClavePublicaEd25519, Jwks};
use crate::error::ErrorJwt;
use crate::json::{Objeto, Valor};

/// `iss` que emite el panel (`ISS`).
pub const EMISOR_DEL_PANEL: &str = "colmena-panel";

/// `aud` de los carnets de la red (`AUD`).
pub const AUDIENCIA_DE_LA_RED: &str = "colmena-broker";

/// Espera mínima entre dos refetch del JWKS (`COOLDOWN_REFETCH_JWKS_MS`).
///
/// Causa raíz de que exista (incidente de robustez de Node, 17-09-2026): un `kid` desconocido
/// disparaba una petición al panel POR CADA carnet. Un par con un carnet de otra red, o un bróker
/// malicioso que reenvíe carnets con `kid` inventados, convertía cada apretón en una petición
/// saliente y latencia en el camino caliente. Un minuto la acota, y la rotación de clave del panel
/// no depende de este camino (el refresco del carnet, cada 30 min, trae el JWKS fresco): esto es
/// solo un atajo.
pub const ENFRIAMIENTO_DEL_REFETCH_MS: i64 = 60_000;

/// De dónde sale el JWKS del panel cuando hay que ir a buscarlo (HTTP en producción, un simulacro
/// en las pruebas). Un solo método: aquí solo importa el resultado.
pub trait OrigenDeJwks {
    /// Trae el JWKS vigente del panel.
    ///
    /// # Errors
    /// El motivo del fallo, en texto. El verificador lo cita en su rechazo.
    fn traer(&mut self) -> Result<Jwks, String>;
}

/// La identidad VERIFICADA de un par, extraída de su carnet.
#[derive(Debug, Clone)]
pub struct ParVerificado {
    /// Reclamación `sub`: el nodo.
    pub node_id: String,
    /// Reclamación `owner`: el dueño del nodo. Es el que cuenta para la entrega, no el que
    /// anuncie el bróker.
    pub owner: String,
    /// Reclamación `tenant`: el corte entre empresas.
    pub tenant: String,
    /// Grupos que el panel atestigua (vacío si no hay).
    pub grupos: Vec<i64>,
    /// Reclamación `cnf.pem`: la clave con la que el par firma el apretón.
    pub clave: ClavePublicaEd25519,
    /// Primer instante (ms de reloj de pared) en que este carnet deja de valer, con la MISMA regla
    /// que lo acaba de aceptar (`exp` más la tolerancia, en segundos enteros). La sesión del relé lo
    /// usa como fecha límite: si cada uno recalculara la caducidad, podrían discrepar en un segundo.
    pub caduca_en_ms: i64,
}

/// Por qué un carnet de par no vale. Solo se distingue el caducado, porque es lo único que el otro
/// extremo puede arreglar por su cuenta (renovándolo): el resto se contesta igual, sin dar pistas
/// sobre la política de admisión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RechazoDePar {
    /// `exp` ya pasó, descontada la tolerancia de reloj.
    CarnetCaducado,
    /// Cualquier otro motivo, en texto para el registro local (nunca para el cable).
    Otro(String),
}

impl fmt::Display for RechazoDePar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RechazoDePar::CarnetCaducado => write!(
                f,
                "carnet del par caducado; ese nodo debe renovarlo, o el reloj de ESTE equipo va adelantado"
            ),
            RechazoDePar::Otro(motivo) => write!(f, "{motivo}"),
        }
    }
}

impl std::error::Error for RechazoDePar {}

/// Atajo de un rechazo que no es la caducidad.
fn otro<T>(motivo: impl Into<String>) -> Result<T, RechazoDePar> {
    Err(RechazoDePar::Otro(format!("peer-auth: {}", motivo.into())))
}

/// Verificador de carnets de par. Guarda el JWKS del panel y el momento del último refetch.
pub struct VerificadorDePares {
    /// El JWKS guardado; `None` en un alta anterior a que el panel lo entregara.
    jwks: Option<Jwks>,
    /// Vía de refresco; `None` si no la hay (entonces un `kid` desconocido es rechazo final).
    origen: Option<Box<dyn OrigenDeJwks>>,
    /// Instante del último intento de refetch. Se estampa ANTES de llamar, y también si falla: un
    /// panel caído y lento no debe permitir una petición por carnet, que es el martilleo que el
    /// enfriamiento viene a cortar.
    ultimo_refetch_ms: Option<i64>,
}

impl fmt::Debug for VerificadorDePares {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerificadorDePares")
            .field("con_jwks", &self.jwks.is_some())
            .field("con_origen", &self.origen.is_some())
            .field("ultimo_refetch_ms", &self.ultimo_refetch_ms)
            .finish()
    }
}

impl VerificadorDePares {
    /// Un verificador con el JWKS guardado (si lo hay) y la vía de refresco (si la hay).
    pub fn nuevo(jwks: Option<Jwks>, origen: Option<Box<dyn OrigenDeJwks>>) -> VerificadorDePares {
        VerificadorDePares {
            jwks,
            origen,
            ultimo_refetch_ms: None,
        }
    }

    /// ¿Se puede ir al panel a por el JWKS ahora? Hay vía y o no se usó nunca o ya pasó el
    /// enfriamiento. El primer refetch jamás se bloquea: se acota la repetición, no el mecanismo.
    fn puede_refrescar(&self, ahora_ms: i64) -> bool {
        self.origen.is_some()
            && self
                .ultimo_refetch_ms
                .is_none_or(|ultimo| ahora_ms.saturating_sub(ultimo) >= ENFRIAMIENTO_DEL_REFETCH_MS)
    }

    /// Trae el JWKS y lo guarda. Si falla, el guardado no cambia (pero el enfriamiento corre).
    fn refrescar(&mut self, ahora_ms: i64) -> Result<(), RechazoDePar> {
        self.ultimo_refetch_ms = Some(ahora_ms);
        let Some(origen) = self.origen.as_mut() else {
            return otro("no hay vía para refrescar las claves del panel");
        };
        match origen.traer() {
            Ok(jwks) => {
                self.jwks = Some(jwks);
                Ok(())
            }
            Err(motivo) => otro(format!(
                "no se pudo refrescar las claves del panel ({motivo})"
            )),
        }
    }

    /// Verifica la firma del carnet con el JWKS guardado y, ante un `kid` desconocido y con vía de
    /// refresco, hace como mucho un refetch y un reintento.
    fn verificar_firma(&mut self, carnet: &str, ahora_ms: i64) -> Result<Objeto, RechazoDePar> {
        let Some(jwks) = self.jwks.as_ref() else {
            return otro("este nodo no tiene la clave pública del panel");
        };
        let primero = match verificar_jwt(carnet, jwks) {
            Ok(reclamaciones) => return Ok(reclamaciones),
            Err(e) => e,
        };
        if !matches!(primero, ErrorJwt::KidDesconocido { .. }) || self.origen.is_none() {
            return otro(format!("carnet del par inválido ({primero})"));
        }
        if !self.puede_refrescar(ahora_ms) {
            return otro(
                "el carnet del par viene firmado con una clave que este nodo no conoce (kid \
                 desconocido) y el refresco de claves del panel está en espera",
            );
        }
        self.refrescar(ahora_ms)?;
        let Some(jwks) = self.jwks.as_ref() else {
            return otro("este nodo no tiene la clave pública del panel");
        };
        // Reintento ÚNICO: cualquier fallo del segundo intento (también otro `kid` desconocido) es
        // final.
        verificar_jwt(carnet, jwks)
            .or_else(|e| otro(format!("carnet del par inválido tras refrescar ({e})")))
    }

    /// ¿Vale este carnet de par en el instante que marca `reloj`?
    ///
    /// # Errors
    /// [`RechazoDePar::CarnetCaducado`] si `exp` pasó (con 60 s de gracia); [`RechazoDePar::Otro`]
    /// en cualquier otro caso: carnet vacío, sin clave del panel, firma o estructura inválidas,
    /// emisor o audiencia ajenos, fechas incoherentes, o sin tenant, nodo, dueño o clave del par.
    pub fn verificar(
        &mut self,
        carnet: &str,
        reloj: &mut dyn Reloj,
    ) -> Result<ParVerificado, RechazoDePar> {
        if carnet.is_empty() {
            return otro("carnet del par vacío");
        }
        let ahora_ms = reloj.ahora_ms();
        // Sin JWKS (alta anterior a que el panel lo entregara) se intenta traerlo ANTES de verificar.
        // Con el enfriamiento corriendo, o sin vía, el rechazo es inmediato y SIN red: un panel
        // inalcanzable no convierte cada verificación en una petición.
        if self.jwks.is_none() {
            if !self.puede_refrescar(ahora_ms) {
                return otro(
                    "este nodo no tiene la clave pública del panel; renueva el carnet (se entrega \
                     en el refresco) o vuelve a dar de alta el nodo",
                );
            }
            self.refrescar(ahora_ms)?;
        }
        let reclamaciones = self.verificar_firma(carnet, ahora_ms)?;
        let exp = juzgar_reclamaciones(&reclamaciones, ahora_ms)?;
        extraer_par(&reclamaciones, caduca_en_ms(exp))
    }
}

/// `Some(texto)` si la reclamación es un texto.
fn texto<'a>(r: &'a Objeto, nombre: &str) -> Option<&'a str> {
    r.obtener(nombre).and_then(Valor::como_texto)
}

/// Texto NO vacío de la reclamación, o el rechazo que nombra lo que falta.
fn texto_obligatorio<'a>(r: &'a Objeto, nombre: &str, que: &str) -> Result<&'a str, RechazoDePar> {
    match texto(r, nombre) {
        Some(t) if !t.is_empty() => Ok(t),
        Some(_) | None => otro(format!("el carnet del par no atestigua {que}")),
    }
}

/// Una fecha NumericDate opcional: ausente es `None`, presente y no numérica es rechazo (como
/// `validateNumericDate` de `jose`; un `null` cuenta como presente).
fn fecha_opcional(r: &Objeto, nombre: &str) -> Result<Option<f64>, RechazoDePar> {
    match r.obtener(nombre) {
        None => Ok(None),
        Some(v) => match v.como_numero() {
            Some(n) => Ok(Some(n)),
            None => otro(format!("la reclamación \"{nombre}\" debe ser un número")),
        },
    }
}

/// ¿La audiencia (texto o lista) incluye la de la red?
fn audiencia_incluye_la_red(r: &Objeto) -> bool {
    match r.obtener("aud") {
        Some(Valor::Texto(t)) => t == AUDIENCIA_DE_LA_RED,
        Some(Valor::Lista(l)) => l
            .iter()
            .any(|v| v.como_texto() == Some(AUDIENCIA_DE_LA_RED)),
        Some(_) | None => false,
    }
}

/// Emisor, audiencia y fechas, en el orden de `jose` (emisor, audiencia, `iat`, `nbf`, `exp`).
///
/// `exp` es OBLIGATORIO: `jose` acepta un carnet sin `exp`, es decir una credencial que no
/// caduca jamás; el panel siempre lo emite, así que su ausencia es un carnet forjado o roto. La
/// comparación es en segundos enteros (`jose` trunca): caduca si `exp <= ahora - 60`. Devuelve el
/// `exp` aceptado.
fn juzgar_reclamaciones(r: &Objeto, ahora_ms: i64) -> Result<f64, RechazoDePar> {
    if texto(r, "iss") != Some(EMISOR_DEL_PANEL) {
        return otro("emisor del carnet del par incorrecto (claim \"iss\")");
    }
    if !audiencia_incluye_la_red(r) {
        return otro("audiencia del carnet del par incorrecta (claim \"aud\")");
    }
    fecha_opcional(r, "iat")?;
    let ahora_s = ahora_ms.div_euclid(1000) as f64;
    let tolerancia_s = TOLERANCIA_DE_RELOJ.as_secs_f64();
    if let Some(nbf) = fecha_opcional(r, "nbf")? {
        if nbf > ahora_s + tolerancia_s {
            return otro("el carnet del par aún no es válido (claim \"nbf\")");
        }
    }
    match fecha_opcional(r, "exp")? {
        None => otro("el carnet del par no trae caducidad (claim \"exp\")"),
        Some(exp) if exp <= ahora_s - tolerancia_s => Err(RechazoDePar::CarnetCaducado),
        Some(exp) => Ok(exp),
    }
}

/// El primer milisegundo de pared en que un carnet con ese `exp` deja de valer según
/// [`juzgar_reclamaciones`]: caduca cuando `floor(ahora_ms / 1000) >= exp + 60`, es decir desde
/// `ceil(exp + 60) * 1000`. Un `exp` enorme satura (`as` de `f64` a `i64` lo hace por definición).
fn caduca_en_ms(exp: f64) -> i64 {
    ((exp + TOLERANCIA_DE_RELOJ.as_secs_f64()).ceil() * 1000.0) as i64
}

/// Los grupos que atestigua el panel. Ausentes o no lista: vacío (como Node). Una lista con algo
/// que no sea un entero es rechazo: Node la deja pasar tal cual y el consumidor se
/// encontraría con basura del bróker.
fn grupos_de(r: &Objeto) -> Result<Vec<i64>, RechazoDePar> {
    let Some(lista) = r.obtener("grupos").and_then(Valor::como_lista) else {
        return Ok(Vec::new());
    };
    lista
        .iter()
        .map(|v| match v.como_numero() {
            // `i64::MAX as f64` redondea hacia arriba (2^63): un valor igual a él no cabe, de ahí
            // el `<`; el límite inferior sí es exacto.
            Some(n) if n.fract() == 0.0 && n >= i64::MIN as f64 && n < i64::MAX as f64 => {
                Ok(n as i64)
            }
            Some(_) | None => otro("los grupos del carnet del par no son enteros"),
        })
        .collect()
}

/// Lo que el relé necesita del par, ya con la firma y las fechas dadas por buenas.
fn extraer_par(r: &Objeto, caduca_en_ms: i64) -> Result<ParVerificado, RechazoDePar> {
    // El tenant es OBLIGATORIO: el corte entre empresas compara tenants, y un carnet sin él haría
    // pasar la comparación por «ausente igual a ausente».
    let tenant = texto_obligatorio(r, "tenant", "tenant")?;
    let node_id = texto_obligatorio(r, "sub", "node_id (sub)")?;
    // El dueño es OBLIGATORIO: la entrega se atribuye al dueño del CARNET, y sin él no hay
    // a quién atribuirla ni con qué comparar el que anuncia el bróker.
    let owner = texto_obligatorio(r, "owner", "owner")?;
    let pem = r
        .obtener("cnf")
        .and_then(Valor::como_objeto)
        .and_then(|cnf| texto(cnf, "pem"))
        .filter(|p| !p.is_empty());
    let Some(pem) = pem else {
        return otro("el carnet del par no trae su clave pública (cnf.pem)");
    };
    // PEM canónico: `cifra::claves` no perdona saltos de línea ni espacios que OpenSSL sí.
    let clave = match ClavePublicaEd25519::desde_pem(pem) {
        Ok(c) => c,
        Err(e) => {
            return otro(format!(
                "la clave pública del par (cnf.pem) no es una Ed25519 legible ({e})"
            ))
        }
    };
    // Con una clave débil la firma del apretón no prueba nada: cualquiera puede hacerla. Juzgada
    // aquí la clave, la firma puede seguir verificándose con la aceptación de OpenSSL.
    if let Err(e) = clave.comprobar_estricta() {
        return otro(format!(
            "la clave pública del par (cnf.pem) no identifica a nadie ({e})"
        ));
    }
    Ok(ParVerificado {
        node_id: node_id.to_string(),
        owner: owner.to_string(),
        tenant: tenant.to_string(),
        grupos: grupos_de(r)?,
        clave,
        caduca_en_ms,
    })
}

#[cfg(test)]
mod pruebas;
