//! La identidad propia del nodo tal como la pide el núcleo ([`CredencialPropia`]): quién es, su
//! tenant, su carnet VIGENTE en el instante de firmar y su firma.
//!
//! No decide nada: cuándo renovar y cuánto esperar tras un fallo es de [`CarnetVigente`]; cómo
//! se renueva (HTTP, disco) es del [`RenovadorDeCarnet`] inyectado; el fichero es de
//! [`Identidad`]. Aquí solo se juntan para el hilo de la Colmena, que es su único dueño.
//!
//! Las líneas que `CarnetVigente` manda registrar se guardan en un búfer acotado y el hilo las
//! vuelca al anfitrión tras cada paso: la credencial se llama desde dentro del núcleo, que no
//! puede tocar al anfitrión. Lo que no cabe se cuenta (nada se pierde en silencio).

use crate::cifra::{leer_reclamaciones_sin_verificar, FirmaEd25519};
use crate::colmena::carnet::{
    CarnetObtenido, CarnetVigente, ErrorDeRenovacion, EstadoDelCarnet, RenovadorDeCarnet,
    VidaExigida, VIDA_MINIMA_DE_FIRMA,
};
use crate::colmena::identidad::Identidad;
use crate::colmena::inyeccion::AzarDelSistema;
use crate::colmena::rele::sesion::{CredencialPropia, Momento};
use crate::json::Valor;

/// Líneas de la renovación que caben a la espera de volcarse (una renovación deja una o dos).
const MAX_LINEAS_PENDIENTES: usize = 64;

/// La credencial del nodo dentro del hilo de la Colmena.
pub(super) struct CredencialDelNodo {
    identidad: Identidad,
    /// Tenant del carnet PROPIO, leído una vez al arrancar (nunca el del `welcome`).
    tenant: String,
    carnet: CarnetVigente,
    renovador: Box<dyn RenovadorDeCarnet + Send>,
    azar: AzarDelSistema,
    lineas: Vec<String>,
    lineas_perdidas: u64,
}

/// El tenant del carnet propio: texto no vacío o el nodo no puede comparar el de sus pares.
pub(super) fn tenant_del_carnet(carnet: &str) -> Result<String, String> {
    let reclamaciones = leer_reclamaciones_sin_verificar(carnet)
        .map_err(|e| format!("el carnet propio no se puede leer: {e}"))?;
    reclamaciones
        .obtener("tenant")
        .and_then(Valor::como_texto)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "el carnet propio no trae tenant".to_owned())
}

/// Lo que ve `CarnetVigente` como renovador: el inyectado para obtener, el búfer para registrar.
struct Renovacion<'a> {
    interno: &'a mut dyn RenovadorDeCarnet,
    lineas: &'a mut Vec<String>,
    perdidas: &'a mut u64,
}

impl RenovadorDeCarnet for Renovacion<'_> {
    fn obtener(&mut self, vida: VidaExigida) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        self.interno.obtener(vida)
    }

    fn registrar(&mut self, linea: &str) {
        if self.lineas.len() < MAX_LINEAS_PENDIENTES {
            self.lineas.push(linea.to_owned());
        } else {
            *self.perdidas = self.perdidas.saturating_add(1);
        }
    }
}

impl CredencialDelNodo {
    /// La credencial de `identidad`, con el carnet aún sin resolver (la primera firma lo pide).
    ///
    /// # Errors
    /// El motivo si el carnet guardado no trae tenant.
    pub(super) fn nueva(
        identidad: Identidad,
        renovador: Box<dyn RenovadorDeCarnet + Send>,
    ) -> Result<CredencialDelNodo, String> {
        let tenant = tenant_del_carnet(identidad.carnet())?;
        Ok(CredencialDelNodo {
            identidad,
            tenant,
            carnet: CarnetVigente::nuevo(),
            renovador,
            azar: AzarDelSistema::default(),
            lineas: Vec::new(),
            lineas_perdidas: 0,
        })
    }

    /// El carnet con la vida exigida en `momento` (la pared juzga el `exp`; el monotónico, el
    /// retroceso tras un fallo).
    ///
    /// # Errors
    /// El de la renovación (o, en el cortafuegos de `CarnetVigente`, el último).
    pub(super) fn vigente(
        &mut self,
        vida: VidaExigida,
        momento: Momento,
    ) -> Result<String, ErrorDeRenovacion> {
        let mut renovacion = Renovacion {
            interno: &mut *self.renovador,
            lineas: &mut self.lineas,
            perdidas: &mut self.lineas_perdidas,
        };
        self.carnet
            .vigente(vida, &mut { momento }, &mut self.azar, &mut renovacion)
    }

    /// El estado observable del carnet en `momento`.
    pub(super) fn estado(&self, momento: Momento) -> EstadoDelCarnet {
        self.carnet.estado(&mut { momento })
    }

    /// Las líneas pendientes de volcar al registro.
    pub(super) fn tomar_lineas(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lineas)
    }

    /// Líneas que no cupieron en el búfer.
    pub(super) fn lineas_perdidas(&self) -> u64 {
        self.lineas_perdidas
    }
}

impl CredencialPropia for CredencialDelNodo {
    fn node_id(&self) -> &str {
        self.identidad.node_id()
    }

    fn tenant(&self) -> &str {
        &self.tenant
    }

    fn carnet_para_firmar(&mut self, momento: Momento) -> Result<String, String> {
        self.vigente(VidaExigida::AlMenos(VIDA_MINIMA_DE_FIRMA), momento)
            .map_err(|e| crate::colmena::mensaje_de_error(&e.mensaje).to_owned())
    }

    fn firmar(&self, mensaje: &[u8]) -> FirmaEd25519 {
        self.identidad.clave().firmar(mensaje)
    }
}
