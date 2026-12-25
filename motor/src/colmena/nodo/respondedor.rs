//! Lado del que responde (5.4 de la especificación): el `probe` que llega, los candidatos que se
//! dejan preparados y la apertura de la sesión cuando el preguntador viene a por ellos.
//!
//! El estado ([`Preparados`]) es de este fichero; las acciones que cruzan con la tabla de sesiones
//! y la conexión son métodos de `NucleoNodo`. No se decide aquí si el que viene a por la entrega
//! es quien preguntó (la sesión lo comprueba contra el `ask_tag` en el paso 7 de 2.5) ni cómo se
//! sirve (la sesión); aquí solo se decide si hay algo preparado y si cabe una sesión más.
//!
//! Fail-closed: la entrega preparada nunca sale sin que la sesión haya verificado el mensaje 3.

use super::cable::{self, ContenidoDelProbe};
use super::contadores::Cuenta;
use super::diario::linea;
use super::tabla::{Destino, Viva};
use super::{ContextoDelNodo, NucleoNodo, Salida};
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::protocolo::{milisegundos, MAX_PREPARADOS, TTL_DE_PREGUNTA};
use crate::colmena::rele::sesion::{
    aborto_en_respuesta, ClavesDeSesion, DatosDelRespondedor, SesionRele,
};
use crate::colmena::rele::suite::{huella_de_pregunta, EtiquetaDePregunta, HuellaDePregunta};
use crate::colmena::rele::trama::{CodigoDeAborto, TramaRele};
use crate::json::Valor;

/// Una pregunta ajena cuyo emparejado local está en marcha.
struct Pendiente {
    ask_id: String,
    etiqueta: EtiquetaDePregunta,
    huella: HuellaDePregunta,
    creado_ms: u64,
}

/// Los candidatos que este nodo dejó preparados para una pregunta ajena.
struct Preparado {
    ask_id: String,
    sparks: Vec<SparkCompartido>,
    etiqueta: EtiquetaDePregunta,
    huella: HuellaDePregunta,
    creado_ms: u64,
    /// La sesión ya mandó los registros de este lote (`Servida`): no se vuelve a ofrecer a nadie.
    servido: bool,
}

/// Lo preparado y lo que se está preparando, con su tope conjunto y su caducidad
/// ([`TTL_DE_PREGUNTA`]). Un lote que no llegó a servirse (nadie abrió sesión, o la sesión cayó
/// antes de la entrega, p. ej. por carnet caducado: el preguntador reintenta con otra) vive hasta
/// caducar. Uno servido se suelta al terminar su sesión, acusada o no: el tope de 256 cuenta lotes
/// vivos, no preguntas por minuto, y un lote ya entregado no se sirve dos veces.
#[derive(Default)]
pub(super) struct Preparados {
    pendientes: Vec<Pendiente>,
    listos: Vec<Preparado>,
}

impl Preparados {
    /// Lotes ocupados: los preparados y los que están preparándose.
    pub(super) fn len(&self) -> usize {
        self.pendientes.len() + self.listos.len()
    }

    fn contiene(&self, ask_id: &str) -> bool {
        self.pendientes.iter().any(|p| p.ask_id == ask_id)
            || self.listos.iter().any(|p| p.ask_id == ask_id)
    }

    /// Olvida lo que superó su vida (un emparejado que el enlace nunca devolvió también).
    pub(super) fn podar(&mut self, ahora_ms: u64) {
        let vigente = |creado: u64| ahora_ms.saturating_sub(creado) < milisegundos(TTL_DE_PREGUNTA);
        self.pendientes.retain(|p| vigente(p.creado_ms));
        self.listos.retain(|p| vigente(p.creado_ms));
    }

    pub(super) fn vaciar(&mut self) {
        self.pendientes.clear();
        self.listos.clear();
    }

    /// La sesión mandó la entrega de `ask_id`: desde ya no se ofrece a otra sesión (entre la
    /// entrega y el acuse una segunda apertura serviría el mismo lote dos veces).
    pub(super) fn marcar_servido(&mut self, ask_id: &str) {
        if let Some(lote) = self.listos.iter_mut().find(|p| p.ask_id == ask_id) {
            lote.servido = true;
        }
    }

    /// Terminó una sesión respondedora de `ask_id`: si su lote ya se sirvió se suelta (el único
    /// reintento legítimo, carnet caducado, ocurre ANTES de servir). Si no se llegó a servir se
    /// conserva hasta caducar, sea cual sea la causa del fallo: un `aborto` en claro no está
    /// autenticado, y soltar el lote por él dejaría a cualquiera tumbar la respuesta del
    /// preguntador legítimo con un apretón basura.
    pub(super) fn sesion_terminada(&mut self, ask_id: &str) {
        self.listos.retain(|p| !(p.servido && p.ask_id == ask_id));
    }

    fn buscar(&self, ask_id: &str, ahora_ms: u64) -> Option<&Preparado> {
        self.listos.iter().find(|p| {
            p.ask_id == ask_id
                && !p.servido
                && ahora_ms.saturating_sub(p.creado_ms) < milisegundos(TTL_DE_PREGUNTA)
        })
    }
}

impl NucleoNodo {
    fn contestar_match(
        &self,
        ask_id: &str,
        tengo: bool,
        n: usize,
        mejor: f64,
        fuera: &mut Vec<Salida>,
    ) {
        fuera.push(Salida::enviar(&cable::coincidencia(
            ask_id, tengo, n, mejor,
        )));
    }

    /// `probe`: la pregunta de otro nodo. Sin `ask_tag` no se podría comprobar después al
    /// preguntador, así que se contesta `tengo:false` y se cuenta.
    pub(super) fn probe(
        &mut self,
        payload: &Valor,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Ok(probe) = cable::leer_probe(payload) else {
            self.cuentas.sumar(Cuenta::ProbesMalformados);
            return;
        };
        let ask_id = probe.ask_id.como_texto().to_owned();
        let (vector, etiqueta) = match probe.contenido {
            Ok(ContenidoDelProbe {
                vector,
                etiqueta: Some(etiqueta),
            }) => (vector, etiqueta),
            Ok(ContenidoDelProbe { etiqueta: None, .. }) => {
                self.cuentas.sumar(Cuenta::ProbesSinTag);
                self.contestar_match(&ask_id, false, 0, 0.0, fuera);
                return;
            }
            Err(_) => {
                self.cuentas.sumar(Cuenta::ProbesMalformados);
                self.contestar_match(&ask_id, false, 0, 0.0, fuera);
                return;
            }
        };
        if self.preparados.contiene(&ask_id) {
            self.cuentas.sumar(Cuenta::ProbesRepetidos);
            return;
        }
        self.trafico.recibida(&mut self.cuentas);
        if self.preparados.len() >= MAX_PREPARADOS {
            self.cuentas.sumar(Cuenta::ProbesSinSitio);
            self.trafico.sin_atender(&mut self.cuentas);
            self.contestar_match(&ask_id, false, 0, 0.0, fuera);
            return;
        }
        // Tras los topes baratos y antes de emparejar: es el KNN lo que se raciona, y un `probe` de
        // más se contesta «no tengo» sin llamar al anfitrión (el hilo del enlace no espera por él).
        if !self.cuentas.admitir_probe(ctx.momento.monotono_ms) {
            self.trafico.sin_atender(&mut self.cuentas);
            self.contestar_match(&ask_id, false, 0, 0.0, fuera);
            return;
        }
        // La huella se calcula sobre el vector TAL COMO se empareja: es lo que el iniciador ligó en
        // el prólogo, y un bróker que lo altere hace fallar el apretón.
        self.preparados.pendientes.push(Pendiente {
            ask_id: ask_id.clone(),
            etiqueta,
            huella: huella_de_pregunta(&vector),
            creado_ms: ctx.momento.monotono_ms,
        });
        fuera.push(Salida::Emparejar { ask_id, vector });
    }

    /// El enlace terminó de emparejar contra el almacén.
    pub(super) fn emparejado(
        &mut self,
        ask_id: &str,
        resultado: Result<Vec<SparkCompartido>, String>,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Some(puesto) = self
            .preparados
            .pendientes
            .iter()
            .position(|p| p.ask_id == ask_id)
        else {
            // Caducó o la conexión se perdió mientras tanto: nadie espera ya la respuesta.
            self.cuentas.sumar(Cuenta::EmparejadosHuerfanos);
            return;
        };
        let pendiente = self.preparados.pendientes.remove(puesto);
        match resultado {
            Ok(sparks) if !sparks.is_empty() => {
                self.trafico.contestable(&mut self.cuentas);
                let n = sparks.len();
                let mejor = sparks.first().map_or(0.0, |s| s.sim);
                self.preparados.listos.push(Preparado {
                    ask_id: pendiente.ask_id,
                    sparks,
                    etiqueta: pendiente.etiqueta,
                    huella: pendiente.huella,
                    // La vida cuenta desde que se prepara, no desde el `probe`.
                    creado_ms: ctx.momento.monotono_ms,
                    servido: false,
                });
                self.contestar_match(ask_id, true, n, mejor, fuera);
                fuera.push(linea(
                    "probe",
                    vec![
                        ("ask_id", Valor::Texto(ask_id.to_owned())),
                        ("n", Valor::Numero(n as f64)),
                    ],
                ));
            }
            Ok(_) => self.contestar_match(ask_id, false, 0, 0.0, fuera),
            Err(error) => {
                self.trafico.sin_atender(&mut self.cuentas);
                // Un fallo del almacén se contesta «no tengo nada» pero deja rastro: sin él, el
                // nodo parecería sano y no aportaría nunca.
                fuera.push(linea(
                    "match_local_failed",
                    vec![
                        ("ask_id", Valor::Texto(ask_id.to_owned())),
                        ("error", Valor::Texto(error)),
                    ],
                ));
                self.contestar_match(ask_id, false, 0, 0.0, fuera);
            }
        }
    }

    /// Un `aborto` en claro con el que se contesta a un mensaje 1 que no llega a abrir sesión.
    fn rechazar_apertura(
        &self,
        trama: &TramaRele,
        codigo: CodigoDeAborto,
        fuera: &mut Vec<Salida>,
    ) {
        match aborto_en_respuesta(trama, codigo).codificar() {
            Ok(texto) => fuera.push(Salida::Enviar(texto)),
            Err(e) => fuera.push(linea(
                "aborto_no_codificable",
                vec![("error", Valor::Texto(e.to_string()))],
            )),
        }
    }

    /// El primer mensaje de una (par, sesión) desconocida: si cabe y hay candidatos preparados de
    /// su `ask_id`, abre la sesión respondedora; si no, `aborto ocupado` o `aborto caducada`.
    pub(super) fn abrir_como_respondedor(
        &mut self,
        trama: TramaRele,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        if self.sesiones.hay_sitio(trama.par.como_texto()).is_err() {
            self.cuentas.sumar(Cuenta::SesionesOcupadas);
            self.rechazar_apertura(&trama, CodigoDeAborto::Ocupado, fuera);
            return;
        }
        let Some(preparado) = self
            .preparados
            .buscar(trama.ask_id.como_texto(), ctx.momento.monotono_ms)
        else {
            self.cuentas.sumar(Cuenta::SesionesCaducadas);
            self.rechazar_apertura(&trama, CodigoDeAborto::Caducada, fuera);
            return;
        };
        let datos = DatosDelRespondedor {
            huella: preparado.huella,
            etiqueta: preparado.etiqueta,
            sparks: preparado.sparks.clone(),
        };
        let Some(claves) = super::azar::claves_de_sesion(&mut *ctx.azar) else {
            fuera.push(linea("respuesta_sin_azar", Vec::new()));
            self.rechazar_apertura(&trama, CodigoDeAborto::Abortado, fuera);
            return;
        };
        self.responder_con(trama, datos, claves, ctx, fuera);
    }

    fn responder_con(
        &mut self,
        trama: TramaRele,
        datos: DatosDelRespondedor,
        claves: ClavesDeSesion,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let par = trama.par.como_texto().to_owned();
        let sesion = trama.sesion;
        let (s, salidas) = SesionRele::responder(trama, datos, claves, &mut ctx.de_sesion());
        self.sesiones.insertar(Viva {
            sesion: s,
            destino: Destino::Respuesta,
        });
        self.aplicar(&par, sesion, salidas, ctx, fuera);
    }
}
