//! El relé del bróker (4.1): forma de cada `relay`, sesión existente o apertura autorizada por una
//! oferta, topes por sesión, reenvío con el `from` que pone el bróker, cierre de sesiones (aborto,
//! acuse, vida, cuota, par desconectado) y los modos hostiles que tocan el reenvío.
//!
//! Como el bróker real, es OPACO: mira el sobre, nunca el contenido cifrado (salvo el modo `altera`,
//! que cambia un bit a ciegas).

use std::sync::Arc;
use std::time::Instant;

use engram_motor::cifra::{base64url_codificar, base64url_decodificar};
use engram_motor::json::{objeto, Objeto, Valor};

use super::estado::{Estado, Peer, Rol, Sesion};
use super::forma::{campos, es_base64url_de, es_texto, t, texto_o_vacio};
use super::red::Conexion;
use super::{Modo, ASK_TTL, MAX_SESIONES_RELE_POR_PEER, TOPE_TRAMA_RELE, VIDA_SESION_RELE};

const FASES: [&str; 3] = ["apreton", "datos", "aborto"];

impl Estado {
    /// `relay` (4.1): forma, sesión o apertura autorizada, topes, y reenvío con `from` del bróker.
    pub fn relay(&mut self, yo: &Peer, p: &Valor, bytes: usize) {
        let fase = texto_o_vacio(p.campo("fase"));
        let forma = es_texto(p.campo("to"), 255)
            && es_texto(p.campo("ask_id"), 128)
            && es_base64url_de(p.campo("sesion"), 22)
            && FASES.contains(&fase)
            && es_texto(p.campo("suite"), 255)
            && (fase == "aborto" || p.campo("datos").and_then(Valor::como_texto).is_some());
        self.suceso(
            "relay",
            campos([
                ("de", Some(t(&yo.peer_id))),
                ("a", p.campo("to").cloned()),
                ("fase", p.campo("fase").cloned()),
                (
                    "code",
                    Some(p.campo("code").cloned().unwrap_or(Valor::Nulo)),
                ),
                ("sesion", p.campo("sesion").cloned()),
                ("bytes", Some(Valor::Numero(bytes as f64))),
            ]),
        );
        self.purgar();
        let c = &yo.conexion;
        let error =
            |e: &Estado, code: &str| e.relay_error(c, p.campo("sesion"), p.campo("to"), code);
        if bytes > TOPE_TRAMA_RELE && self.modo != Modo::Infla {
            return error(self, "demasiado_grande");
        }
        if !forma {
            return error(self, "mal_formado");
        }
        let (to, sesion) = (
            texto_o_vacio(p.campo("to")),
            texto_o_vacio(p.campo("sesion")),
        );
        let ask_id = texto_o_vacio(p.campo("ask_id"));
        let mut clave = format!("{}:{sesion}", yo.peer_id);
        let mut rol = Rol::I;
        if self.sesiones.obtener(&clave).is_none() {
            let inversa = format!("{to}:{sesion}");
            if self
                .sesiones
                .obtener(&inversa)
                .is_some_and(|s| s.respondedor == yo.peer_id)
            {
                clave = inversa;
                rol = Rol::R;
            }
        }
        match self.sesiones.obtener(&clave) {
            Some(s) => {
                let otro = match rol {
                    Rol::I => &s.respondedor,
                    Rol::R => &s.iniciador,
                };
                if otro != to {
                    return error(self, "no_autorizado");
                }
            }
            None => {
                if fase != "apreton" {
                    return error(self, "sesion_desconocida");
                }
                let pend = self.pendientes.obtener(ask_id);
                let destino = self.peers.obtener(to);
                let ofertado = pend.is_some_and(|pend| pend.ofertantes.obtener(to).is_some());
                let autorizada = if self.modo == Modo::RutaCruzada {
                    destino.is_some()
                } else {
                    pend.is_some_and(|pend| {
                        pend.asker_id == yo.peer_id && pend.at.elapsed() <= ASK_TTL
                    }) && ofertado
                        && destino.is_some_and(|d| d.rele)
                        && yo.rele
                };
                if destino.is_none() && ofertado {
                    return error(self, "no_peer");
                }
                if !autorizada {
                    return error(self, "no_autorizado");
                }
                let mias = self
                    .sesiones
                    .valores()
                    .filter(|s| s.iniciador == yo.peer_id)
                    .count();
                if mias >= MAX_SESIONES_RELE_POR_PEER {
                    return error(self, "cuota");
                }
                self.sesiones
                    .poner(clave.clone(), Sesion::nueva(ask_id, &yo.peer_id, to));
                if self.modo == Modo::InventaAborto {
                    return self.inventar_aborto(yo, p);
                }
            }
        }
        let Some(s) = self.sesiones.obtener_mut(&clave) else {
            return;
        };
        if !s.contar(rol, bytes) {
            self.cerrar_sesion(&clave, "cuota");
            return error(self, "cuota");
        }
        if fase == "datos" && rol == Rol::R {
            s.datos_de_r += 1;
        }
        let entrego = s.datos_de_r > 0;
        let Some(destino) = self.peers.obtener(to).map(|d| Arc::clone(&d.conexion)) else {
            return error(self, "no_peer");
        };
        let mut reenvio = p.como_objeto().cloned().unwrap_or_default();
        reenvio.eliminar("to");
        if self.modo == Modo::SinFrom {
            reenvio.eliminar("from");
        } else {
            reenvio.insertar("from", t(&yo.peer_id));
        }
        if self.modo == Modo::Degrada && fase == "apreton" && rol == Rol::I {
            if let Some(suites) = p.campo("suites").and_then(Valor::como_lista) {
                // Un bróker que fuerza una suite peor: la lista del iniciador deja de tener la usada.
                let usada = p.campo("suite");
                let resto: Vec<Valor> = suites
                    .iter()
                    .filter(|x| Some(*x) != usada)
                    .cloned()
                    .collect();
                let suites = if resto.is_empty() {
                    vec![t("otra/9")]
                } else {
                    resto
                };
                reenvio.insertar("suites", Valor::Lista(suites));
            }
        }
        if self.modo == Modo::Infla && fase == "apreton" && rol == Rol::R {
            // Bróker laxo: entrega una trama que mide más que el tope del cable.
            reenvio.insertar("relleno", t(&"x".repeat(TOPE_TRAMA_RELE)));
        }
        if fase == "datos" {
            if let Some(d) = self.caer_en_datos.take() {
                return self.caer(d);
            }
            if rol == Rol::R {
                return self.datos_de_r(&destino, reenvio, &clave);
            }
        }
        self.enviar(&destino, "relay", Valor::Objeto(reenvio));
        if fase == "aborto" {
            let code = p.campo("code").and_then(Valor::como_texto).unwrap_or("");
            self.cerrar_sesion(&clave, &format!("aborto:{code}"));
        }
        // Un `datos` del iniciador tras la entrega es el ACUSE (3.5): la sesión terminó.
        if fase == "datos" && rol == Rol::I && entrego {
            self.cerrar_sesion(&clave, "acuse");
        }
    }

    /// Los modos hostiles que tocan los `datos` del respondedor (la entrega).
    fn datos_de_r(&mut self, destino: &Conexion, mut reenvio: Objeto, clave: &str) {
        match self.modo {
            Modo::Reordena => {
                // Intercambia los dos primeros: retiene el primero y lo suelta detrás del segundo.
                if self.alterados.contains(clave) {
                    return self.enviar(destino, "relay", Valor::Objeto(reenvio));
                }
                let Some(anterior) = self.retenidos.remove(clave) else {
                    self.retenidos.insert(clave.to_owned(), reenvio);
                    return;
                };
                self.alterados.insert(clave.to_owned());
                self.enviar(destino, "relay", Valor::Objeto(reenvio));
                self.enviar(destino, "relay", Valor::Objeto(anterior));
            }
            Modo::Trunca => {
                // Siempre retiene el último: la entrega nunca termina.
                if let Some(anterior) = self.retenidos.insert(clave.to_owned(), reenvio) {
                    self.enviar(destino, "relay", Valor::Objeto(anterior));
                }
            }
            Modo::Duplica => {
                self.enviar(destino, "relay", Valor::Objeto(reenvio.clone()));
                self.enviar(destino, "relay", Valor::Objeto(reenvio));
            }
            Modo::Altera => {
                if self.alterados.insert(clave.to_owned()) {
                    let datos = reenvio.obtener("datos").and_then(Valor::como_texto);
                    if let Some(mut b) = datos.and_then(|d| base64url_decodificar(d).ok()) {
                        if let Some(ultimo) = b.last_mut() {
                            *ultimo ^= 0x01;
                        }
                        reenvio.insertar("datos", t(&base64url_codificar(&b)));
                    }
                }
                self.enviar(destino, "relay", Valor::Objeto(reenvio));
            }
            Modo::Honesto
            | Modo::InventaAborto
            | Modo::Degrada
            | Modo::CambiaVector
            | Modo::OwnerFalso
            | Modo::SinFrom
            | Modo::RutaCruzada
            | Modo::SinAskTag
            | Modo::Infla
            | Modo::Mudo => self.enviar(destino, "relay", Valor::Objeto(reenvio)),
        }
    }

    /// `inventa-aborto`: no reenvía la apertura y contesta en nombre del respondedor.
    fn inventar_aborto(&self, yo: &Peer, p: &Valor) {
        self.suceso(
            "aborto_inventado",
            campos([
                ("a", Some(t(&yo.peer_id))),
                ("sesion", p.campo("sesion").cloned()),
            ]),
        );
        let aborto = campos([
            ("from", p.campo("to").cloned()),
            ("ask_id", p.campo("ask_id").cloned()),
            ("sesion", p.campo("sesion").cloned()),
            ("fase", Some(t("aborto"))),
            ("suite", p.campo("suite").cloned()),
            ("code", Some(t("suite_desconocida"))),
            ("suites", Some(Valor::Lista(vec![t("otra/9")]))),
        ]);
        self.enviar(&yo.conexion, "relay", aborto);
    }

    /// Una sesión de relé se cierra: suceso `relay_cerrado` y fuera del mapa (a las cerradas con
    /// datos si hubo entrega).
    pub fn cerrar_sesion(&mut self, clave: &str, motivo: &str) {
        let Some(s) = self.sesiones.quitar(clave) else {
            return;
        };
        self.retenidos.remove(clave);
        self.alterados.remove(clave);
        self.suceso(
            "relay_cerrado",
            objeto([
                ("ask_id", t(&s.ask_id)),
                ("motivo", t(motivo)),
                ("tramas", Sesion::por_sentido(s.tramas())),
                ("bytes", Sesion::por_sentido(s.bytes())),
            ]),
        );
        if s.datos_de_r > 0 {
            self.cerradas_con_datos.push_back((s, Instant::now()));
        }
    }

    /// Las sesiones que pasaron su vida se cierran (el bróker no ve el fin de una sesión con éxito
    /// más que por el acuse; una abandonada no puede ocupar el cupo del iniciador para siempre).
    fn purgar(&mut self) {
        for clave in self.sesiones.claves() {
            if self
                .sesiones
                .obtener(&clave)
                .is_some_and(|s| s.creada.elapsed() > VIDA_SESION_RELE)
            {
                self.cerrar_sesion(&clave, "vida");
            }
        }
        while self
            .cerradas_con_datos
            .front()
            .is_some_and(|(_, cerrada)| cerrada.elapsed() > 2 * ASK_TTL)
        {
            self.cerradas_con_datos.pop_front();
        }
    }
}
