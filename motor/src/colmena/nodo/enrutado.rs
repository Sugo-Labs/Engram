//! Enrutado de las tramas `relay` y de lo que las sesiones piden: a qué sesión va cada trama, qué
//! se hace con lo que una sesión devuelve y cuándo termina para su dueño.
//!
//! El nodo es dueño de QUÉ sesiones viven y de a quién va cada trama, y de nada más: dentro de una
//! sesión (el apretón, el transporte, los plazos) manda la propia sesión, y aquí solo se le da lo
//! que llega y se ejecuta lo que pide. La palabra del bróker (`from`) solo enruta; la identidad la
//! prueba el carnet que verifica la sesión.

use super::contadores::{etiqueta_de_error_de_trama, Cuenta};
use super::diario::linea;
use super::tabla::Destino;
use super::{ContextoDelNodo, NucleoNodo, OrdenDeRegistro, Salida};
use crate::colmena::protocolo::{campos, milisegundos, Sobre, ENFRIAMIENTO_DE_RENOVACION_FORZADA};
use crate::colmena::rele::sesion::{
    EntradaDeSesion, Etapa, FalloDeSesion, FinDeSesion, SalidaDeSesion,
};
use crate::colmena::rele::trama::{
    CodigoDeAborto, CuerpoRele, ErrorTrama, IdDePar, RelayError, SesionId, TramaRele,
};
use crate::json::Valor;
use crate::saneado::sanear_origen;

impl NucleoNodo {
    /// Una trama `relay` del bróker.
    pub(super) fn relay(
        &mut self,
        sobre: &Sobre,
        bytes: usize,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        match TramaRele::desde_sobre(sobre, bytes) {
            Ok(trama) => self.trama(trama, ctx, fuera),
            Err(error) => self.trama_ilegible(sobre, &error, ctx, fuera),
        }
    }

    /// Una trama que no se pudo leer (forma o tope del cable): se cuenta y, si se sabe de qué sesión
    /// viva es, esa sesión se termina con el aborto de formato (7.4: una trama de más de 96 KiB
    /// aborta la sesión). Si no se sabe, solo se cuenta: no hay a quién avisar.
    fn trama_ilegible(
        &mut self,
        sobre: &Sobre,
        error: &ErrorTrama,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        self.cuentas
            .sumar_motivo(Cuenta::TramasDescartadas, etiqueta_de_error_de_trama(error));
        let par = sobre
            .payload
            .campo(campos::FROM)
            .and_then(Valor::como_texto)
            .and_then(|t| IdDePar::nuevo(t).ok());
        let sesion = sobre
            .payload
            .campo(campos::SESION)
            .and_then(Valor::como_texto)
            .and_then(|t| SesionId::desde_texto(t).ok());
        let (Some(par), Some(sesion)) = (par, sesion) else {
            return;
        };
        let Some(puesto) = self.sesiones.buscar(par.como_texto(), sesion) else {
            return;
        };
        let salidas = self
            .sesiones
            .viva_mut(puesto)
            .map(|v| v.sesion.rechazar_trama_ilegible())
            .unwrap_or_default();
        self.aplicar(par.como_texto(), sesion, salidas, ctx, fuera);
    }

    /// Una trama bien formada: a su sesión; si no hay y es un primer mensaje, abre una respondedora.
    /// Un `datos` o un `aborto` sin sesión no se contesta jamás (contestar a un aborto abriría un
    /// bucle de abortos).
    fn trama(&mut self, trama: TramaRele, ctx: &mut ContextoDelNodo<'_>, fuera: &mut Vec<Salida>) {
        let par = trama.par.como_texto().to_owned();
        let sesion = trama.sesion;
        if self.sesiones.buscar(&par, sesion).is_some() {
            self.entrada_de_sesion(&par, sesion, EntradaDeSesion::Trama(trama), ctx, fuera);
            return;
        }
        match trama.cuerpo {
            CuerpoRele::Apreton { .. } => self.abrir_como_respondedor(trama, ctx, fuera),
            CuerpoRele::Datos { .. } | CuerpoRele::Aborto { .. } => {
                self.cuentas.sumar(Cuenta::TramasSinSesion);
            }
        }
    }

    /// Un `relay_error` del bróker: solo trae la sesión, así que se da a cuantas sesiones vivas la
    /// tengan (la sesión ignora el de otra).
    pub(super) fn relay_error(
        &mut self,
        sobre: &Sobre,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let error = match RelayError::desde_sobre(sobre) {
            Ok(e) => e,
            Err(e) => {
                self.cuentas
                    .sumar_motivo(Cuenta::TramasDescartadas, etiqueta_de_error_de_trama(&e));
                return;
            }
        };
        let claves: Vec<(String, SesionId)> = self
            .sesiones
            .por_sesion(error.sesion)
            .into_iter()
            .filter_map(|i| self.sesiones.viva(i))
            .map(|v| (v.sesion.par().como_texto().to_owned(), v.sesion.sesion()))
            .collect();
        if claves.is_empty() {
            self.cuentas.sumar(Cuenta::ErroresDeRelayAjenos);
        }
        for (par, sesion) in claves {
            self.entrada_de_sesion(
                &par,
                sesion,
                EntradaDeSesion::ErrorDelBroker(error.clone()),
                ctx,
                fuera,
            );
        }
    }

    /// Da `entrada` a la sesión (`par`, `sesion`) y ejecuta lo que pida.
    pub(super) fn entrada_de_sesion(
        &mut self,
        par: &str,
        sesion: SesionId,
        entrada: EntradaDeSesion,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Some(puesto) = self.sesiones.buscar(par, sesion) else {
            return;
        };
        let Some(viva) = self.sesiones.viva_mut(puesto) else {
            return;
        };
        let salidas = viva.sesion.entrada(entrada, &mut ctx.de_sesion());
        self.aplicar(par, sesion, salidas, ctx, fuera);
    }

    /// Da el paso del tiempo a las sesiones cuyo vencimiento llegó.
    pub(super) fn vencer_sesiones(
        &mut self,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let ahora = ctx.momento.monotono_ms;
        let vencidas: Vec<(String, SesionId)> = self
            .sesiones
            .claves()
            .into_iter()
            .filter(|(_, _, v)| v.is_some_and(|v| v <= ahora))
            .map(|(p, s, _)| (p, s))
            .collect();
        for (par, sesion) in vencidas {
            self.entrada_de_sesion(&par, sesion, EntradaDeSesion::Vencimiento, ctx, fuera);
        }
    }

    /// Ejecuta, en orden, lo que una sesión pide.
    pub(super) fn aplicar(
        &mut self,
        par: &str,
        sesion: SesionId,
        salidas: Vec<SalidaDeSesion>,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        for salida in salidas {
            match salida {
                SalidaDeSesion::Enviar(trama) => match trama.codificar() {
                    Ok(texto) => fuera.push(Salida::Enviar(texto)),
                    Err(e) => {
                        self.cuentas.sumar_motivo(
                            Cuenta::TramasDescartadas,
                            etiqueta_de_error_de_trama(&e),
                        );
                        fuera.push(linea(
                            "trama_no_enviable",
                            vec![("error", Valor::Texto(e.to_string()))],
                        ));
                    }
                },
                SalidaDeSesion::TramaDuplicada => self.cuentas.sumar(Cuenta::TramasDuplicadas),
                SalidaDeSesion::Servida { dueno, spark_ids } => {
                    let ask_id = self
                        .sesiones
                        .buscar(par, sesion)
                        .and_then(|i| self.sesiones.viva(i))
                        .map(|v| v.sesion.ask_id().como_texto().to_owned())
                        .unwrap_or_default();
                    self.preparados.marcar_servido(&ask_id);
                    self.cuentas.sumar(Cuenta::EntregasServidas);
                    fuera.push(linea(
                        "delivered",
                        vec![
                            ("ask_id", Valor::Texto(ask_id.clone())),
                            ("sparks", Valor::Numero(spark_ids.len() as f64)),
                        ],
                    ));
                    fuera.push(Salida::RegistrarEntregas(OrdenDeRegistro {
                        spark_ids,
                        ask_id,
                        // Se guarda y se enseña en el Panel: es texto de otro nodo.
                        to_owner: sanear_origen(&dueno),
                        to_peer: sanear_origen(par),
                        servido_en_ms: ctx.momento.pared_ms,
                    }));
                }
                SalidaDeSesion::Fin(fin) => self.terminar_sesion(par, sesion, fin, ctx, fuera),
            }
        }
    }

    /// La sesión terminó: sale de la tabla y su dueño (pregunta o respuesta) toma nota.
    fn terminar_sesion(
        &mut self,
        par: &str,
        sesion: SesionId,
        fin: FinDeSesion,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let Some(viva) = self
            .sesiones
            .buscar(par, sesion)
            .and_then(|i| self.sesiones.quitar(i))
        else {
            return;
        };
        if let FinDeSesion::Fallida(fallo) = &fin {
            self.cuentas.sesion_fallida(fallo);
        }
        match viva.destino {
            Destino::Pregunta {
                ask_id,
                ranura,
                oferta,
            } => self.fin_de_oferta(&ask_id, ranura, oferta, fin, ctx, fuera),
            Destino::Respuesta => {
                let ask_id = viva.sesion.ask_id().como_texto().to_owned();
                self.preparados.sesion_terminada(&ask_id);
                match fin {
                    FinDeSesion::Acusada { sparks_validos } => {
                        self.cuentas.sumar(Cuenta::EntregasAcusadas);
                        fuera.push(linea(
                            "acuse",
                            vec![
                                ("ask_id", Valor::Texto(ask_id)),
                                ("n", Valor::Numero(f64::from(sparks_validos))),
                            ],
                        ));
                    }
                    FinDeSesion::Fallida(fallo) => {
                        if !el_otro_reintenta(&fallo) {
                            self.trafico.cortadas(1, &mut self.cuentas);
                        }
                        self.curar_carnet(&fallo, ctx, fuera);
                        fuera.push(linea(
                            "sesion_fallida",
                            vec![
                                ("ask_id", Valor::Texto(ask_id)),
                                ("rol", Valor::Texto("respondedor".to_owned())),
                            ],
                        ));
                    }
                    // Una sesión respondedora no recibe entregas: no hay nada que tomar.
                    FinDeSesion::Entregada(_) => {}
                }
            }
        }
    }

    /// Auto-cura del respondedor: si el iniciador rechazó NUESTRO carnet por caducado tras
    /// nuestro mensaje 2, se fuerza la renovación como mucho una vez por minuto y no se reintenta
    /// (7.4). Sin el enfriamiento, un bróker malicioso convertiría cada rechazo en una petición al
    /// panel.
    fn curar_carnet(
        &mut self,
        fallo: &FalloDeSesion,
        ctx: &ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        let FalloDeSesion::AbortoDelPar {
            codigo: CodigoDeAborto::CarnetCaducado,
            etapa: Etapa::Apreton,
            ..
        } = fallo
        else {
            return;
        };
        let ahora = ctx.momento.monotono_ms;
        let toca = self.ultima_renovacion_forzada_ms.is_none_or(|t| {
            ahora.saturating_sub(t) >= milisegundos(ENFRIAMIENTO_DE_RENOVACION_FORZADA)
        });
        if toca {
            self.ultima_renovacion_forzada_ms = Some(ahora);
            self.cuentas.sumar(Cuenta::RenovacionesForzadas);
            fuera.push(Salida::ForzarCarnet);
        } else {
            self.cuentas.sumar(Cuenta::RenovacionesNegadas);
        }
    }
}

/// ¿Es el rechazo tras el que el iniciador abre otra sesión? Entonces la entrega aún no se ha cortado.
fn el_otro_reintenta(fallo: &FalloDeSesion) -> bool {
    matches!(
        fallo,
        FalloDeSesion::AbortoDelPar {
            codigo: CodigoDeAborto::CarnetCaducado | CodigoDeAborto::SuiteDesconocida,
            ..
        }
    )
}
