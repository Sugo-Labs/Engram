//! Lado del que pregunta (5.3 de la especificación): las preguntas propias vivas, su ventana de
//! ofertas y lo que hace el nodo con cada oferta, entrega, fallo y aval.
//!
//! El estado de cada pregunta ([`Pregunta`]) es de este fichero; las acciones que cruzan con la
//! tabla de sesiones y la conexión son métodos de `NucleoNodo` (viven aquí porque son del que
//! pregunta). Reglas que no se recalculan aquí: la suite y su negociación son de `rele::suite`; si
//! una entrega vale, de la sesión (que solo da `Entregada` tras verificar el apretón y completar el
//! reensamblado); la forma de lo que se enseña al recall, de `seccion`.
//!
//! Fail-closed: nada se adopta hasta que una sesión termina `Entregada`; el `owner` de `offers`
//! solo sirve para enrutar y para compararlo con el carnet (lo hace la sesión), y el dueño que se
//! atribuye y se cobra es el del carnet.

use std::collections::HashSet;

use super::azar::{ask_id_nuevo, claves_de_sesion, secreto_nuevo, sesion_nueva};
use super::cable::{self, declara_rele};
use super::contadores::Cuenta;
use super::diario::linea;
use super::tabla::{Destino, OfertaAbierta, Viva};
use super::tratos::ResultadoDelAval;
use super::{Consulta, ContextoDelNodo, IdDeRespuesta, NucleoNodo, Salida};
use crate::colmena::protocolo::{
    milisegundos, MAX_DIMENSIONES_ASK, MAX_PREGUNTAS_VIVAS, MAX_RESPONDIDOS_POR_PREGUNTA,
    MAX_SESIONES_VIVAS, PLAZO_MINIMO_DE_OFERTA,
};
use crate::colmena::rele::sesion::{
    DatosDelIniciador, Etapa, FalloDeSesion, FinDeSesion, SesionRele,
};
use crate::colmena::rele::suite::{
    etiqueta_de_pregunta, huella_de_pregunta, suite_tras_el_rechazo, HuellaDePregunta,
    SecretoDePregunta, Suite,
};
use crate::colmena::rele::trama::{AskId, CodigoDeAborto};
use crate::colmena::seccion::{similitud_remota, EntregaDePar, ResultadoDelAsker};
use crate::json::Valor;

/// Cómo va la entrega de una oferta.
enum EstadoDeRanura {
    EnCurso,
    Entregada(EntregaDePar),
    Fallida,
}

/// Una oferta de la pregunta, en orden de llegada: la respuesta final va en este orden.
struct Ranura {
    par: String,
    estado: EstadoDeRanura,
}

/// Una pregunta propia viva.
pub(super) struct Pregunta {
    respuesta: IdDeRespuesta,
    ask_id: AskId,
    secreto: SecretoDePregunta,
    huella: HuellaDePregunta,
    inicio_ms: u64,
    /// Presupuesto total de la pregunta.
    presupuesto_ms: u64,
    cierre_de_ventana_ms: u64,
    audiencia: Option<u32>,
    respondidos: HashSet<String>,
    ranuras: Vec<Ranura>,
    /// Por qué se cerró la ventana de ofertas (`completo` o `ventana`), si ya se cerró.
    cierre: Option<&'static str>,
    /// El rechazo de un carnet ya forzó la renovación de esta pregunta (una sola vez por pregunta,
    /// no por oferta: un bróker malicioso no convierte cada pregunta en N peticiones al panel).
    renovacion_forzada: bool,
    top_n: Option<usize>,
}

impl Pregunta {
    /// `audiencia` conocida y alcanzada por ofertas más negativas.
    fn audiencia_completa(&self) -> bool {
        self.audiencia
            .is_some_and(|a| self.respondidos.len() >= usize::try_from(a).unwrap_or(usize::MAX))
    }

    /// Cierra la ventana si toca: por tiempo, o porque contestó toda la audiencia.
    fn avanzar(&mut self, ahora_ms: u64) {
        if self.cierre.is_some() {
            return;
        }
        if ahora_ms >= self.cierre_de_ventana_ms {
            self.cierre = Some("ventana");
        } else if self.audiencia_completa() {
            self.cierre = Some("completo");
        }
    }

    /// Ventana cerrada y ninguna entrega en curso.
    fn terminada(&self) -> bool {
        self.cierre.is_some()
            && !self
                .ranuras
                .iter()
                .any(|r| matches!(r.estado, EstadoDeRanura::EnCurso))
    }

    fn ranura_mut(&mut self, puesto: usize) -> Option<&mut Ranura> {
        self.ranuras.get_mut(puesto)
    }

    /// El resultado para quien preguntó: las entregas, en orden de llegada de las ofertas, con el
    /// tope total por similitud si se pidió.
    fn resultado(&self, ahora_ms: u64) -> ResultadoDelAsker {
        let mut entregas: Vec<EntregaDePar> = self
            .ranuras
            .iter()
            .filter_map(|r| match &r.estado {
                EstadoDeRanura::Entregada(e) => Some(e.clone()),
                EstadoDeRanura::EnCurso | EstadoDeRanura::Fallida => None,
            })
            .collect();
        if let Some(tope) = self.top_n.filter(|t| *t > 0) {
            limitar_por_similitud(&mut entregas, tope);
        }
        ResultadoDelAsker {
            resultados: Some(entregas),
            ms: Some(ahora_ms.saturating_sub(self.inicio_ms) as f64),
        }
    }
}

/// La similitud de un Spark recibido para ordenar (`sim ?? 0`): la regla de validez es la del dueño
/// (`seccion::similitud_remota`); lo que no pasa cuenta como 0.
fn similitud(spark: &Valor) -> f64 {
    similitud_remota(spark).unwrap_or(0.0)
}

/// Tope del total de Sparks devueltos, por similitud descendente, conservando el agrupado por par y
/// el orden de llegada (`#capResultsBySim` de Node). El orden es estable: a igual similitud gana el
/// que llegó antes.
fn limitar_por_similitud(entregas: &mut Vec<EntregaDePar>, tope: usize) {
    let total: usize = entregas
        .iter()
        .map(|e| e.sparks.as_ref().map_or(0, Vec::len))
        .sum();
    if total <= tope {
        return;
    }
    let mut planos: Vec<(usize, usize, f64)> = Vec::with_capacity(total);
    for (g, e) in entregas.iter().enumerate() {
        for (i, s) in e.sparks.iter().flatten().enumerate() {
            planos.push((g, i, similitud(s)));
        }
    }
    planos.sort_by(|a, b| b.2.total_cmp(&a.2));
    let conservar: HashSet<(usize, usize)> =
        planos.iter().take(tope).map(|(g, i, _)| (*g, *i)).collect();
    for (g, e) in entregas.iter_mut().enumerate() {
        if let Some(sparks) = e.sparks.take() {
            e.sparks = Some(
                sparks
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| conservar.contains(&(g, *i)))
                    .map(|(_, s)| s)
                    .collect(),
            );
        }
    }
    entregas.retain(|e| e.sparks.as_ref().is_some_and(|s| !s.is_empty()));
}

/// Las preguntas propias vivas, en orden de creación.
#[derive(Default)]
pub(super) struct Preguntas {
    vivas: Vec<Pregunta>,
}

impl Preguntas {
    pub(super) fn len(&self) -> usize {
        self.vivas.len()
    }

    fn buscar_mut(&mut self, ask_id: &str) -> Option<&mut Pregunta> {
        self.vivas
            .iter_mut()
            .find(|p| p.ask_id.como_texto() == ask_id)
    }

    fn buscar(&self, ask_id: &str) -> Option<&Pregunta> {
        self.vivas.iter().find(|p| p.ask_id.como_texto() == ask_id)
    }

    /// Cuándo hay que volver a mirar las preguntas: el cierre de la ventana de cada una.
    pub(super) fn proximo_vencimiento(&self) -> Option<u64> {
        self.vivas
            .iter()
            .filter(|p| p.cierre.is_none())
            .map(|p| p.cierre_de_ventana_ms)
            .min()
    }
}

/// El resultado de una pregunta que no llegó a resolverse (sin conexión, rechazada, perdida).
fn sin_resultado(respuesta: IdDeRespuesta, ms: Option<f64>) -> Salida {
    Salida::Responder {
        respuesta,
        resultado: ResultadoDelAsker {
            resultados: None,
            ms,
        },
    }
}

/// Qué hacer con una entrega fallida.
enum Reintento {
    /// Abrir otra sesión con la mejor suite común.
    Suite(Suite),
    /// Abrir otra sesión tras el rechazo de nuestro carnet, forzando antes la renovación si esta
    /// pregunta aún no la forzó.
    Carnet,
    /// Es un fallo de la entrega.
    Ninguno,
}

impl NucleoNodo {
    /// `Preguntar`: lanza una pregunta propia por el bróker.
    pub(super) fn preguntar(
        &mut self,
        consulta: Consulta,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Consulta {
            respuesta,
            vector,
            presupuesto,
            ventana,
            top_n,
        } = consulta;
        let vector = vector.as_slice();
        if !self.conexion.esta_conectada() {
            self.cuentas.sumar(Cuenta::PreguntasSinConexion);
            fuera.push(sin_resultado(respuesta, None));
            return;
        }
        let valido = !vector.is_empty()
            && vector.len() <= MAX_DIMENSIONES_ASK
            && vector.iter().all(|x| x.is_finite());
        if !valido || self.preguntas.len() >= MAX_PREGUNTAS_VIVAS {
            self.cuentas.sumar(Cuenta::PreguntasRechazadas);
            fuera.push(sin_resultado(respuesta, None));
            return;
        }
        let nuevos = ask_id_nuevo(&mut *ctx.azar)
            .and_then(|t| AskId::nuevo(&t).ok())
            .zip(secreto_nuevo(&mut *ctx.azar));
        let Some((ask_id, secreto)) = nuevos else {
            // Sin azar de calidad no se pregunta: el secreto de la pregunta lo necesita.
            self.cuentas.sumar(Cuenta::PreguntasRechazadas);
            fuera.push(linea("ask_sin_azar", Vec::new()));
            fuera.push(sin_resultado(respuesta, None));
            return;
        };
        let etiqueta = etiqueta_de_pregunta(&secreto);
        fuera.push(Salida::enviar(&cable::ask(
            ask_id.como_texto(),
            vector,
            &self.cfg.embedder_id,
            &etiqueta,
        )));
        let ahora = ctx.momento.monotono_ms;
        let presupuesto_ms = milisegundos(presupuesto);
        // La ventana no puede pasar del presupuesto: tras él ya no queda tiempo para las entregas.
        let ventana_ms = milisegundos(ventana).min(presupuesto_ms);
        self.preguntas.vivas.push(Pregunta {
            respuesta,
            ask_id,
            secreto,
            huella: huella_de_pregunta(vector),
            inicio_ms: ahora,
            presupuesto_ms,
            cierre_de_ventana_ms: ahora.saturating_add(ventana_ms),
            audiencia: None,
            respondidos: HashSet::new(),
            ranuras: Vec::new(),
            cierre: None,
            renovacion_forzada: false,
            top_n,
        });
    }

    /// `ask_ack`: la audiencia de una pregunta nuestra. Solo cuenta el primero y solo si trae un
    /// entero válido.
    pub(super) fn ask_ack(&mut self, payload: &Valor) {
        let (ask_id, audiencia) = cable::leer_ask_ack(payload);
        let Some(p) = ask_id.and_then(|a| self.preguntas.buscar_mut(&a)) else {
            self.cuentas.sumar(Cuenta::MensajesDePreguntaAjena);
            return;
        };
        if p.audiencia.is_none() {
            p.audiencia = audiencia;
        }
    }

    /// `no_offer`: un par de la audiencia que ya no va a ofertar cuenta como contestado.
    pub(super) fn no_offer(&mut self, payload: &Valor) {
        let (ask_id, par) = cable::leer_no_offer(payload);
        let Some(p) = ask_id.and_then(|a| self.preguntas.buscar_mut(&a)) else {
            self.cuentas.sumar(Cuenta::MensajesDePreguntaAjena);
            return;
        };
        let Some(par) = par else {
            // Sin `peer_id` válido no hay a quién contar como contestado (auditoría 09/12, M2-01).
            self.cuentas.sumar(Cuenta::OfertasMalformadas);
            return;
        };
        if p.respondidos.len() < MAX_RESPONDIDOS_POR_PREGUNTA {
            p.respondidos.insert(par.como_texto().to_owned());
        }
    }

    /// `offers`: un par con coincidencia. Se atiende AL LLEGAR (esperar a cerrar la ventana solo
    /// sumaba latencia) y una oferta repetida del mismo par no abre otra sesión.
    pub(super) fn oferta(
        &mut self,
        payload: &Valor,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Ok(o) = cable::leer_oferta(payload) else {
            self.cuentas.sumar(Cuenta::OfertasMalformadas);
            return;
        };
        let par_texto = o.peer_id.como_texto().to_owned();
        let Some(p) = self.preguntas.buscar_mut(&o.ask_id) else {
            self.cuentas.sumar(Cuenta::MensajesDePreguntaAjena);
            return;
        };
        if p.cierre.is_some() {
            self.cuentas.sumar(Cuenta::OfertasIgnoradas);
            return;
        }
        if p.respondidos.len() < MAX_RESPONDIDOS_POR_PREGUNTA {
            p.respondidos.insert(par_texto.clone());
        }
        let repetida = p.ranuras.iter().any(|r| r.par == par_texto);
        if repetida
            || p.ranuras.len() >= MAX_SESIONES_VIVAS
            || !declara_rele(o.capacidades.as_deref())
        {
            self.cuentas.sumar(Cuenta::OfertasIgnoradas);
            return;
        }
        let ranura = p.ranuras.len();
        p.ranuras.push(Ranura {
            par: par_texto,
            estado: EstadoDeRanura::EnCurso,
        });
        let oferta = OfertaAbierta {
            par: o.peer_id,
            owner_anunciado: o.owner,
            reintento_de_suite: false,
            reintento_de_carnet: false,
        };
        self.abrir_oferta(&o.ask_id, ranura, oferta, Suite::ColmenaRele1, ctx, fuera);
    }

    /// Marca la ranura como fallida (la pregunta sigue con las demás).
    fn fallar_ranura(&mut self, ask_id: &str, ranura: usize) {
        if let Some(r) = self
            .preguntas
            .buscar_mut(ask_id)
            .and_then(|p| p.ranura_mut(ranura))
        {
            r.estado = EstadoDeRanura::Fallida;
        }
    }

    /// Abre (o reabre) la sesión iniciadora de una oferta con `suite`. El plazo de la oferta es lo
    /// que queda del presupuesto, con un mínimo, como `askVector`.
    fn abrir_oferta(
        &mut self,
        ask_id: &str,
        ranura: usize,
        oferta: OfertaAbierta,
        suite: Suite,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let ahora = ctx.momento.monotono_ms;
        let Some(p) = self.preguntas.buscar(ask_id) else {
            return;
        };
        let transcurrido = ahora.saturating_sub(p.inicio_ms);
        let resto = p
            .presupuesto_ms
            .saturating_sub(transcurrido)
            .max(milisegundos(PLAZO_MINIMO_DE_OFERTA));
        let plazo = ahora.saturating_add(resto);
        let huella = p.huella;
        let secreto = p.secreto.duplicar();
        let ask = p.ask_id.clone();
        if let Err(sin_sitio) = self.sesiones.hay_sitio(oferta.par.como_texto()) {
            self.cuentas.sumar(Cuenta::SesionesNoAbiertas);
            fuera.push(linea(
                "oferta_sin_sitio",
                vec![
                    ("ask_id", Valor::Texto(ask_id.to_owned())),
                    ("tope", Valor::Texto(format!("{sin_sitio:?}"))),
                ],
            ));
            self.fallar_ranura(ask_id, ranura);
            return;
        }
        let aleatorios = sesion_nueva(&mut *ctx.azar).zip(claves_de_sesion(&mut *ctx.azar));
        let Some((sesion, claves)) = aleatorios else {
            self.cuentas.sumar(Cuenta::SesionesNoAbiertas);
            fuera.push(linea("oferta_sin_azar", Vec::new()));
            self.fallar_ranura(ask_id, ranura);
            return;
        };
        let par = oferta.par.clone();
        let datos = DatosDelIniciador {
            par: par.clone(),
            ask_id: ask,
            sesion,
            suite,
            huella,
            secreto,
            owner_anunciado: oferta.owner_anunciado.clone(),
            plazo_de_la_oferta_ms: plazo,
        };
        let (s, salidas) = SesionRele::iniciar(datos, claves, ctx.momento);
        self.sesiones.insertar(Viva {
            sesion: s,
            destino: Destino::Pregunta {
                ask_id: ask_id.to_owned(),
                ranura,
                oferta,
            },
        });
        self.aplicar(par.como_texto(), sesion, salidas, ctx, fuera);
    }

    /// Qué hacer con el fallo de una sesión iniciadora (2.7 y 2.8).
    fn decidir_reintento(fallo: &FalloDeSesion, oferta: &OfertaAbierta) -> Reintento {
        let FalloDeSesion::AbortoDelPar {
            codigo,
            suites,
            etapa,
        } = fallo
        else {
            return Reintento::Ninguno;
        };
        match codigo {
            CodigoDeAborto::SuiteDesconocida if !oferta.reintento_de_suite => suites
                .as_ref()
                .and_then(suite_tras_el_rechazo)
                .map_or(Reintento::Ninguno, Reintento::Suite),
            // Solo vale tras mandar nuestro mensaje 3: es el que lleva NUESTRO carnet. Antes del 3
            // un `carnet_caducado` no puede ser legítimo (nadie ha visto aún nuestro carnet).
            CodigoDeAborto::CarnetCaducado
                if !oferta.reintento_de_carnet && *etapa == Etapa::Transporte =>
            {
                Reintento::Carnet
            }
            CodigoDeAborto::SuiteDesconocida
            | CodigoDeAborto::Degradacion
            | CodigoDeAborto::CarnetCaducado
            | CodigoDeAborto::Abortado
            | CodigoDeAborto::Ocupado
            | CodigoDeAborto::Caducada
            | CodigoDeAborto::Formato => Reintento::Ninguno,
        }
    }

    /// Una sesión iniciadora terminó (ya está fuera de la tabla).
    pub(super) fn fin_de_oferta(
        &mut self,
        ask_id: &str,
        ranura: usize,
        oferta: OfertaAbierta,
        fin: FinDeSesion,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        match fin {
            FinDeSesion::Entregada(entrega) => {
                let n = entrega.sparks_validos;
                // `from` es el dueño del CARNET verificado, no el que dijo `offers`.
                fuera.push(Salida::enviar(&cable::consumo(
                    ask_id,
                    &entrega.dueno,
                    self.conexion.owner(),
                    n,
                    false,
                )));
                if self
                    .tratos
                    .recordar(ask_id, &entrega.dueno, n, ctx.momento.monotono_ms)
                {
                    self.cuentas.sumar(Cuenta::TratosExpulsados);
                }
                self.cuentas.sumar(Cuenta::EntregasRecibidas);
                fuera.push(linea(
                    "entrega_recibida",
                    vec![
                        ("ask_id", Valor::Texto(ask_id.to_owned())),
                        ("n", Valor::Numero(f64::from(n))),
                    ],
                ));
                if let Some(r) = self
                    .preguntas
                    .buscar_mut(ask_id)
                    .and_then(|p| p.ranura_mut(ranura))
                {
                    r.estado = EstadoDeRanura::Entregada(EntregaDePar {
                        dueno: Some(entrega.dueno),
                        par: Some(entrega.par.como_texto().to_owned()),
                        ask_id: Some(ask_id.to_owned()),
                        sparks: Some(entrega.sparks),
                    });
                }
            }
            // El iniciador nunca recibe un acuse: el acuse lo manda él.
            FinDeSesion::Acusada { .. } => {}
            FinDeSesion::Fallida(fallo) => {
                match NucleoNodo::decidir_reintento(&fallo, &oferta) {
                    Reintento::Suite(suite) => {
                        self.cuentas.sumar(Cuenta::ReintentosDeSuite);
                        let oferta = OfertaAbierta {
                            reintento_de_suite: true,
                            ..oferta
                        };
                        self.abrir_oferta(ask_id, ranura, oferta, suite, ctx, fuera);
                        return;
                    }
                    Reintento::Carnet => {
                        self.reintentar_tras_carnet(ask_id, ranura, oferta, ctx, fuera);
                        return;
                    }
                    Reintento::Ninguno => {}
                }
                if matches!(
                    &fallo,
                    FalloDeSesion::AbortoDelPar {
                        codigo: CodigoDeAborto::SuiteDesconocida,
                        ..
                    }
                ) {
                    self.cuentas.sumar(Cuenta::SuiteIncompatible);
                    fuera.push(linea(
                        "suite_incompatible",
                        vec![("ask_id", Valor::Texto(ask_id.to_owned()))],
                    ));
                }
                fuera.push(linea(
                    "deliver_failed",
                    vec![
                        ("ask_id", Valor::Texto(ask_id.to_owned())),
                        ("from", Valor::Texto(oferta.owner_anunciado)),
                        ("error", Valor::Texto(texto_del_fallo(&fallo))),
                    ],
                ));
                self.fallar_ranura(ask_id, ranura);
            }
        }
    }

    /// El par rechazó nuestro carnet por caducado: se fuerza la renovación UNA vez por pregunta
    /// (compartida por todas sus ofertas) y se reabre esta oferta con una sesión nueva, una sola
    /// vez por oferta. Un segundo rechazo es fallo de la entrega.
    fn reintentar_tras_carnet(
        &mut self,
        ask_id: &str,
        ranura: usize,
        oferta: OfertaAbierta,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let forzar = self.preguntas.buscar_mut(ask_id).is_some_and(|p| {
            let primera = !p.renovacion_forzada;
            p.renovacion_forzada = true;
            primera
        });
        if forzar {
            self.cuentas.sumar(Cuenta::RenovacionesForzadas);
            fuera.push(Salida::ForzarCarnet);
        } else {
            self.cuentas.sumar(Cuenta::RenovacionesNegadas);
        }
        let oferta = OfertaAbierta {
            reintento_de_carnet: true,
            ..oferta
        };
        self.abrir_oferta(ask_id, ranura, oferta, Suite::ColmenaRele1, ctx, fuera);
    }

    /// Cierra ventanas que tocan y responde las preguntas terminadas. Se llama tras CADA entrada:
    /// el cierre depende tanto del reloj como de lo último que llegó.
    pub(super) fn avanzar_preguntas(
        &mut self,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let ahora = ctx.momento.monotono_ms;
        for p in &mut self.preguntas.vivas {
            p.avanzar(ahora);
        }
        let (terminadas, vivas): (Vec<Pregunta>, Vec<Pregunta>) =
            std::mem::take(&mut self.preguntas.vivas)
                .into_iter()
                .partition(Pregunta::terminada);
        self.preguntas.vivas = vivas;
        for p in terminadas {
            let resultado = p.resultado(ahora);
            let (entregas, sparks) = resumen(&resultado);
            fuera.push(linea(
                "ask",
                vec![
                    ("ask_id", Valor::Texto(p.ask_id.como_texto().to_owned())),
                    (
                        "audiencia",
                        p.audiencia
                            .map_or(Valor::Nulo, |a| Valor::Numero(f64::from(a))),
                    ),
                    (
                        "cierre",
                        Valor::Texto(p.cierre.unwrap_or("ventana").to_owned()),
                    ),
                    ("ofertas", Valor::Numero(p.ranuras.len() as f64)),
                    ("entregas", Valor::Numero(entregas as f64)),
                    ("sparks", Valor::Numero(sparks as f64)),
                    (
                        "ms",
                        Valor::Numero(ahora.saturating_sub(p.inicio_ms) as f64),
                    ),
                ],
            ));
            fuera.push(Salida::Responder {
                respuesta: p.respuesta,
                resultado,
            });
        }
    }

    /// La conexión se perdió: las preguntas vivas se resuelven sin resultado (lo local jamás
    /// depende de la Colmena) y la tabla de sesiones se vacía.
    pub(super) fn abandonar_preguntas(&mut self, ahora_ms: u64, fuera: &mut Vec<Salida>) {
        for p in std::mem::take(&mut self.preguntas.vivas) {
            fuera.push(sin_resultado(
                p.respuesta,
                Some(ahora_ms.saturating_sub(p.inicio_ms) as f64),
            ));
        }
    }

    /// `Avalar`: el usuario avala una entrega recibida.
    pub(super) fn avalar(
        &mut self,
        respuesta: IdDeRespuesta,
        ask_id: &str,
        owner: &str,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let resultado = if self.conexion.esta_conectada() {
            self.tratos.avalar(ask_id, owner, ctx.momento.monotono_ms)
        } else {
            ResultadoDelAval::SinConexion
        };
        match resultado {
            ResultadoDelAval::Avalado { n } => fuera.push(Salida::enviar(&cable::consumo(
                ask_id,
                owner,
                self.conexion.owner(),
                n,
                true,
            ))),
            ResultadoDelAval::FueraDeVentana => fuera.push(linea(
                "endorse_fuera_de_ventana",
                vec![
                    ("ask_id", Valor::Texto(ask_id.to_owned())),
                    ("from", Valor::Texto(owner.to_owned())),
                ],
            )),
            ResultadoDelAval::YaAvalado | ResultadoDelAval::SinConexion => {}
        }
        fuera.push(Salida::ResponderAval {
            respuesta,
            resultado,
        });
    }
}

/// (entregas, Sparks) de un resultado, para la línea de registro.
fn resumen(r: &ResultadoDelAsker) -> (usize, usize) {
    let entregas = r.resultados.as_deref().unwrap_or(&[]);
    (
        entregas.len(),
        entregas
            .iter()
            .map(|e| e.sparks.as_ref().map_or(0, Vec::len))
            .sum(),
    )
}

/// El fallo de sesión como texto para el registro (sin secretos: ningún error los lleva).
fn texto_del_fallo(f: &FalloDeSesion) -> String {
    match f {
        FalloDeSesion::Local(e) => e.to_string(),
        FalloDeSesion::AbortoDelPar { codigo, etapa, .. } => {
            format!("aborto del par: {} ({etapa:?})", codigo.como_texto())
        }
        FalloDeSesion::CierreDelPar(c) => format!("cierre del par: {c:?}"),
        FalloDeSesion::Broker(c) => format!("el bróker no pudo: {}", c.como_texto()),
    }
}

#[cfg(test)]
mod pruebas_de_similitud {
    use super::*;

    /// El orden de las ofertas usa la regla única de `sim`: lo fuera de [-1, 1] o no finito cuenta 0
    /// y no puede colarse arriba.
    #[test]
    fn la_similitud_hostil_cuenta_cero() {
        let con = |n: f64| {
            let mut o = crate::json::Objeto::new();
            o.insertar("sim", Valor::Numero(n));
            Valor::Objeto(o)
        };
        for malo in [f64::INFINITY, 999.0, -5.0, f64::NAN] {
            assert_eq!(similitud(&con(malo)), 0.0);
        }
        assert_eq!(similitud(&con(0.8)), 0.8);
    }
}
