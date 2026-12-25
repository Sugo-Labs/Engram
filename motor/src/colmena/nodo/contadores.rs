//! Contadores del nodo (regla «nada falla en silencio»): todo lo que se descarta, se rechaza o
//! falla suma aquí, y `admin.status` los enseña bajo `hive.rele`.
//!
//! Dueño de las ETIQUETAS de motivo: cada variante cerrada que puede fallar (trama, apretón,
//! fallo de sesión) se traduce a un `&'static str` en este fichero y no en quien cuenta, de modo
//! que el conjunto de claves visible es finito y no depende de texto que llegue del cable.

use std::collections::{BTreeMap, VecDeque};

use crate::colmena::protocolo::{milisegundos, MAX_PROBES_POR_VENTANA, VENTANA_DE_PROBES};
use crate::colmena::rele::registro::CodigoDeCierreRele;
use crate::colmena::rele::sesion::FalloDeSesion;
use crate::colmena::rele::trama::ErrorTrama;
use crate::colmena::rele::ErrorRele;
use crate::json::{Objeto, Valor};

/// Qué se cuenta. Las variantes con motivo (`sumar_motivo`) se agrupan por su etiqueta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cuenta {
    /// `probe` sin `ask_tag`: no se podría comprobar al preguntador.
    ProbesSinTag,
    /// `probe` con forma inválida.
    ProbesMalformados,
    /// `probe` de una pregunta que ya se está atendiendo.
    ProbesRepetidos,
    /// `probe` sin sitio en los preparados.
    ProbesSinSitio,
    /// `probe` que sobró del límite de ritmo y se contestó «no tengo» sin emparejar.
    ProbesLimitados,
    /// Emparejado local que llega cuando ya nadie lo espera (caducó o se perdió la conexión).
    EmparejadosHuerfanos,
    /// Pregunta propia pedida sin conexión.
    PreguntasSinConexion,
    /// Pregunta propia rechazada (vector inválido, tope de preguntas vivas, sin azar).
    PreguntasRechazadas,
    /// `offers` con forma inválida.
    OfertasMalformadas,
    /// `offers` que no se atiende (repetida, tardía, sin sitio, de par sin relé).
    OfertasIgnoradas,
    /// Mensaje de pregunta (`offers`, `ask_ack`, `no_offer`) de una pregunta que no es nuestra.
    MensajesDePreguntaAjena,
    /// Mensaje 1 repetido de una sesión ya abierta.
    TramasDuplicadas,
    /// Trama `relay` que no abre sesión y no tiene sesión.
    TramasSinSesion,
    /// Trama `relay` o `relay_error` que no se pudo leer; con motivo.
    TramasDescartadas,
    /// `relay_error` sin sesión nuestra.
    ErroresDeRelayAjenos,
    /// Sesión entrante rechazada por el tope (`aborto ocupado`).
    SesionesOcupadas,
    /// Sesión entrante sin candidatos preparados (`aborto caducada`).
    SesionesCaducadas,
    /// Sesión saliente que no se pudo abrir (sin sitio o sin azar).
    SesionesNoAbiertas,
    /// Sesiones terminadas mal (total).
    SesionesAbortadas,
    /// Sesión que este nodo dio por fallida; con la causa.
    FallosPropios,
    /// Sesión que el otro extremo abortó en claro; con el código.
    AbortosRecibidos,
    /// Sesión que el otro extremo cerró con un `CIERRE` autenticado; con el código.
    CierresRecibidos,
    /// Sesión en la que el bróker devolvió un `relay_error`; con el código.
    ErroresDeRelayRecibidos,
    /// Apretón que falló en un paso de 2.5; con motivo.
    ApretonesFallidos,
    /// Entregas que este nodo sirvió y registró.
    EntregasServidas,
    /// Entregas servidas que el iniciador acusó.
    EntregasAcusadas,
    /// Entregas completas recibidas y adoptadas.
    EntregasRecibidas,
    /// Renovaciones forzadas del carnet pedidas por un rechazo de par.
    RenovacionesForzadas,
    /// Rechazos de carnet que no forzaron renovación (ya forzada o en enfriamiento).
    RenovacionesNegadas,
    /// Reintentos de sesión por `suite_desconocida`.
    ReintentosDeSuite,
    /// Entregas fallidas sin suite común.
    SuiteIncompatible,
    /// Tratos de aval expulsados por el tope.
    TratosExpulsados,
    /// Mensaje del bróker de un tipo que el nodo no recibe.
    TiposInesperados,
    /// Mensaje del bróker sin forma legible o fuera de fase (reto, welcome, reauth).
    MensajesDeConexionInvalidos,
    /// `error` del bróker.
    ErroresDelBroker,
    /// Apunte de tráfico que no cupo en el acumulado pendiente de volcar.
    TraficoDescartado,
}

impl Cuenta {
    /// El nombre visible en `admin.status`.
    pub fn como_texto(self) -> &'static str {
        match self {
            Cuenta::ProbesSinTag => "probes_sin_tag",
            Cuenta::ProbesMalformados => "probes_malformados",
            Cuenta::ProbesRepetidos => "probes_repetidos",
            Cuenta::ProbesSinSitio => "probes_sin_sitio",
            Cuenta::ProbesLimitados => "probes_limitados",
            Cuenta::EmparejadosHuerfanos => "emparejados_huerfanos",
            Cuenta::PreguntasSinConexion => "preguntas_sin_conexion",
            Cuenta::PreguntasRechazadas => "preguntas_rechazadas",
            Cuenta::OfertasMalformadas => "ofertas_malformadas",
            Cuenta::OfertasIgnoradas => "ofertas_ignoradas",
            Cuenta::MensajesDePreguntaAjena => "mensajes_de_pregunta_ajena",
            Cuenta::TramasDuplicadas => "tramas_duplicadas",
            Cuenta::TramasSinSesion => "tramas_sin_sesion",
            Cuenta::TramasDescartadas => "tramas_descartadas",
            Cuenta::ErroresDeRelayAjenos => "errores_de_relay_ajenos",
            Cuenta::SesionesOcupadas => "sesiones_ocupadas",
            Cuenta::SesionesCaducadas => "sesiones_caducadas",
            Cuenta::SesionesNoAbiertas => "sesiones_no_abiertas",
            Cuenta::SesionesAbortadas => "sesiones_abortadas",
            Cuenta::FallosPropios => "fallos_propios",
            Cuenta::AbortosRecibidos => "abortos_recibidos",
            Cuenta::CierresRecibidos => "cierres_recibidos",
            Cuenta::ErroresDeRelayRecibidos => "errores_de_relay_recibidos",
            Cuenta::ApretonesFallidos => "apretones_fallidos",
            Cuenta::EntregasServidas => "entregas_servidas",
            Cuenta::EntregasAcusadas => "entregas_acusadas",
            Cuenta::EntregasRecibidas => "entregas_recibidas",
            Cuenta::RenovacionesForzadas => "renovaciones_forzadas",
            Cuenta::RenovacionesNegadas => "renovaciones_negadas",
            Cuenta::ReintentosDeSuite => "reintentos_de_suite",
            Cuenta::SuiteIncompatible => "suite_incompatible",
            Cuenta::TratosExpulsados => "tratos_expulsados",
            Cuenta::TiposInesperados => "tipos_inesperados",
            Cuenta::MensajesDeConexionInvalidos => "mensajes_de_conexion_invalidos",
            Cuenta::ErroresDelBroker => "errores_del_broker",
            Cuenta::TraficoDescartado => "trafico_descartado",
        }
    }
}

/// Los contadores. Sin tope de claves: las cuentas son un conjunto cerrado y los motivos, etiquetas
/// estáticas de variantes cerradas.
#[derive(Debug, Clone, Default)]
pub struct Contadores {
    simples: BTreeMap<Cuenta, u64>,
    por_motivo: BTreeMap<(Cuenta, &'static str), u64>,
    /// Instantes (monotónicos, ms) de los `probe` admitidos dentro de la ventana deslizante.
    /// Acotada por [`MAX_PROBES_POR_VENTANA`]: nunca guarda más.
    probes_admitidos: VecDeque<u64>,
}

impl Contadores {
    /// Suma uno a `cuenta`.
    pub fn sumar(&mut self, cuenta: Cuenta) {
        let c = self.simples.entry(cuenta).or_insert(0);
        *c = c.saturating_add(1);
    }

    /// Suma uno a `cuenta` y también a su desglose por `motivo`.
    pub fn sumar_motivo(&mut self, cuenta: Cuenta, motivo: &'static str) {
        self.sumar(cuenta);
        let c = self.por_motivo.entry((cuenta, motivo)).or_insert(0);
        *c = c.saturating_add(1);
    }

    /// Límite de ritmo de los `probe`: ¿se puede emparejar uno más en `ahora_ms`?
    ///
    /// Vive aquí, junto a los contadores, porque lo que no se admite se cuenta
    /// ([`Cuenta::ProbesLimitados`]) y un solo dueño decide ambas cosas. Cada `probe` admitido cuesta
    /// un KNN síncrono en el hilo del enlace; sin ventana, un nodo con carnet válido lo satura. El
    /// reloj es el monotónico que inyecta el llamador: este módulo no lo lee.
    pub fn admitir_probe(&mut self, ahora_ms: u64) -> bool {
        let ventana = milisegundos(VENTANA_DE_PROBES);
        while self
            .probes_admitidos
            .front()
            .is_some_and(|t| ahora_ms.saturating_sub(*t) >= ventana)
        {
            self.probes_admitidos.pop_front();
        }
        if self.probes_admitidos.len() >= MAX_PROBES_POR_VENTANA {
            self.sumar(Cuenta::ProbesLimitados);
            return false;
        }
        self.probes_admitidos.push_back(ahora_ms);
        true
    }

    /// El valor de `cuenta` (0 si nunca se sumó).
    pub fn valor(&self, cuenta: Cuenta) -> u64 {
        self.simples.get(&cuenta).copied().unwrap_or(0)
    }

    /// El valor del desglose de `cuenta` por `motivo`.
    pub fn valor_de(&self, cuenta: Cuenta, motivo: &str) -> u64 {
        self.por_motivo
            .iter()
            .find(|((c, m), _)| *c == cuenta && *m == motivo)
            .map_or(0, |(_, v)| *v)
    }

    /// Los contadores como JSON para `admin.status`: un objeto con las cuentas que no son cero y,
    /// de las que tienen desglose, un objeto `{total, motivos}`.
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        for (cuenta, total) in &self.simples {
            let motivos: Vec<(String, Valor)> = self
                .por_motivo
                .iter()
                .filter(|((c, _), _)| c == cuenta)
                .map(|((_, m), v)| ((*m).to_owned(), Valor::Numero(*v as f64)))
                .collect();
            let valor = if motivos.is_empty() {
                Valor::Numero(*total as f64)
            } else {
                let mut d = Objeto::new();
                d.insertar("total", Valor::Numero(*total as f64));
                d.insertar("motivos", Valor::Objeto(Objeto::desde_pares(motivos)));
                Valor::Objeto(d)
            };
            o.insertar(cuenta.como_texto(), valor);
        }
        Valor::Objeto(o)
    }
}

/// Etiqueta del motivo por el que una trama o un `relay_error` no se pudo leer.
pub(super) fn etiqueta_de_error_de_trama(e: &ErrorTrama) -> &'static str {
    match e {
        ErrorTrama::NoEsRelay | ErrorTrama::NoEsRelayError => "tipo",
        ErrorTrama::TramaDemasiadoGrande { .. } => "demasiado_grande",
        ErrorTrama::PayloadNoEsObjeto => "payload",
        ErrorTrama::FaltaCampo(_) => "falta_campo",
        ErrorTrama::CampoDeOtroTipo(_) => "campo_de_otro_tipo",
        ErrorTrama::CampoFueraDeRango(_) => "campo_fuera_de_rango",
        ErrorTrama::Base64(_) => "base64",
        ErrorTrama::ValorDesconocido(_) => "valor_desconocido",
        ErrorTrama::CampoNoPermitido(_) => "campo_no_permitido",
        ErrorTrama::Suite(_) => "suite",
        ErrorTrama::Json(_) => "json",
    }
}

/// Etiqueta de un fallo propio de sesión.
fn etiqueta_de_error_de_sesion(e: &ErrorRele) -> &'static str {
    match e {
        ErrorRele::Formato(_) => "formato",
        ErrorRele::DemasiadoGrande(_) => "demasiado_grande",
        ErrorRele::SuiteDesconocida => "suite_desconocida",
        ErrorRele::Degradacion => "degradacion",
        ErrorRele::CarnetCaducado => "carnet_caducado",
        ErrorRele::CarnetRechazado(_) => "carnet_rechazado",
        ErrorRele::Admision(paso) => paso.como_texto(),
        ErrorRele::Plazo => "plazo",
        ErrorRele::CarnetDelParVencido => "carnet_del_par_vencido",
        ErrorRele::Agotado => "agotado",
        ErrorRele::CarnetPropio(_) => "carnet_propio",
        ErrorRele::Interno(_) => "interno",
    }
}

fn etiqueta_de_cierre(c: CodigoDeCierreRele) -> &'static str {
    match c {
        CodigoDeCierreRele::Normal => "normal",
        CodigoDeCierreRele::CarnetCaducado => "carnet_caducado",
        CodigoDeCierreRele::DemasiadoGrande => "demasiado_grande",
        CodigoDeCierreRele::Formato => "formato",
        CodigoDeCierreRele::Plazo => "plazo",
        CodigoDeCierreRele::Agotado => "agotado",
        CodigoDeCierreRele::Interno => "interno",
    }
}

impl Contadores {
    /// Cuenta una sesión que terminó mal: el total y, aparte, quién la dio por fallida y por qué
    /// (fallo propio, aborto en claro del par, cierre autenticado del par o error del bróker). Los
    /// apretones que no pasaron 2.5 se cuentan además por paso, para ver QUÉ paso falla.
    pub(super) fn sesion_fallida(&mut self, fallo: &FalloDeSesion) {
        self.sumar(Cuenta::SesionesAbortadas);
        match fallo {
            FalloDeSesion::Local(e) => {
                self.sumar_motivo(Cuenta::FallosPropios, etiqueta_de_error_de_sesion(e));
                if matches!(e, ErrorRele::Admision(_) | ErrorRele::CarnetRechazado(_)) {
                    self.sumar_motivo(Cuenta::ApretonesFallidos, etiqueta_de_error_de_sesion(e));
                }
            }
            FalloDeSesion::AbortoDelPar { codigo, .. } => {
                self.sumar_motivo(Cuenta::AbortosRecibidos, codigo.como_texto());
            }
            FalloDeSesion::CierreDelPar(c) => {
                self.sumar_motivo(Cuenta::CierresRecibidos, etiqueta_de_cierre(*c));
            }
            FalloDeSesion::Broker(c) => {
                self.sumar_motivo(Cuenta::ErroresDeRelayRecibidos, c.como_texto());
            }
        }
    }
}
