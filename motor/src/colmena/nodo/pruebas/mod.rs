//! Pruebas del núcleo del nodo: el arnés (un bróker de mentira EN MEMORIA que cumple el contrato
//! 0.6.0 y admite los modos de 7.3 sin red) y, por responsabilidad, el saludo (`saludo`), el flujo
//! de la pregunta (`flujo`), los casos adversos de 7.4 y los fallos inyectados de 7.5 (`adversos`)
//! y los topes y la memoria del nodo (`topes`).
//!
//! El bróker de mentira es FIEL en lo que el nodo no puede comprobar solo: pone el `from` de cada
//! `relay`, verifica de verdad la prueba de posesión del `hello` (3.8) y reparte `probe`,
//! `ask_ack`, `offers` y `no_offer` como lo haría el real. Los modos lo vuelven hostil de una
//! forma concreta cada uno. Todo es determinista: el reloj lo mueve la prueba y el azar es una
//! congruencia con semilla.
//!
//! El arnés de carnets, panel y nodos A, B y C es el de las pruebas de la sesión (7.2), para que un
//! fallo aquí y uno en el diferencial hablen de los mismos bytes.

mod adversos;
mod flujo;
mod saludo;
mod topes;

use std::collections::{HashMap, HashSet, VecDeque};

use super::*;
use crate::cifra::{base64url_codificar, base64url_decodificar, sha256, FirmaEd25519};
use crate::colmena::protocolo::{leer_sobre, TOPE_TRAMA_RELE};
use crate::colmena::rele::sesion::pruebas::{sparks, Extremo, Nodo, A, B, C, INICIO, T, VECTOR};
use crate::colmena::rele::suite::{etiqueta_de_pregunta, SecretoDePregunta};
use crate::colmena::rele::trama::{CuerpoRele, TramaRele};
use crate::json::{leer, Objeto};

/// Un cuarto nodo del mismo tenant que A y B: la segunda oferta de una pregunta.
pub(super) static D: Nodo = Nodo {
    semilla: 0xd4,
    sub: "nodo-d",
    owner: "d@ejemplo.test",
    tenant: "7",
    peer: "peer-d",
};

/// El espacio de embeddings de las pruebas.
pub(super) const EMBEDDER: &str = "embedder-de-prueba";

/// Azar determinista (congruencia lineal de 64 bits; los bytes altos): cada llamada da bytes
/// distintos, así que las sesiones, claves y preguntas no se repiten. `agotado` simula un sistema
/// sin generador (el nodo debe fallar cerrado).
pub(super) struct AzarDePrueba {
    estado: u64,
    pub(super) agotado: bool,
}

impl AzarDePrueba {
    pub(super) fn nuevo(semilla: u64) -> AzarDePrueba {
        AzarDePrueba {
            estado: semilla,
            agotado: false,
        }
    }
}

impl FuenteDeAzar for AzarDePrueba {
    fn rellenar(&mut self, destino: &mut [u8]) -> bool {
        if self.agotado {
            return false;
        }
        for b in destino {
            self.estado = self
                .estado
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            *b = (self.estado >> 56) as u8;
        }
        true
    }
}

/// Un nodo con todo lo que necesita para recibir entradas: núcleo, credencial y verificador (el
/// `Extremo` de las pruebas de la sesión) y azar.
pub(super) struct Banco {
    pub(super) nodo: &'static Nodo,
    pub(super) nucleo: NucleoNodo,
    pub(super) ext: Extremo,
    pub(super) azar: AzarDePrueba,
    /// Lo que contesta el «almacén» a un `Emparejar`.
    pub(super) almacen: Result<Vec<SparkCompartido>, String>,
    /// El carnet que daría el panel al renovar (`ForzarCarnet`).
    pub(super) carnet_renovado: Option<String>,
}

impl Banco {
    pub(super) fn nuevo(nodo: &'static Nodo, semilla: u64) -> Banco {
        Banco {
            nodo,
            nucleo: NucleoNodo::nuevo(ConfigDelNodo {
                embedder_id: EMBEDDER.to_owned(),
                engram_version: Some("0.0.0-prueba".to_owned()),
            }),
            ext: Extremo::de(nodo),
            azar: AzarDePrueba::nuevo(semilla),
            almacen: Ok(Vec::new()),
            carnet_renovado: None,
        }
    }

    /// Una entrada en el instante `momento`.
    pub(super) fn dar(&mut self, entrada: Entrada, momento: Momento) -> Vec<Salida> {
        let mut ctx = ContextoDelNodo {
            momento,
            verificador: &mut self.ext.verificador,
            credencial: &mut self.ext.credencial,
            azar: &mut self.azar,
        };
        self.nucleo.entrada(entrada, &mut ctx)
    }
}

/// Cómo se porta el bróker de mentira (7.3). `Honesto` cumple el contrato; los demás rompen UNA
/// cosa cada uno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Modo {
    Honesto,
    /// Intercambia dos `datos` seguidos de un mismo emisor y sesión.
    Reordena,
    /// Entrega cada `datos` dos veces.
    Duplica,
    /// Tira el último `datos` de cada emisor y sesión.
    Trunca,
    /// Cambia un bit del primer `datos` de cada emisor y sesión.
    Altera,
    /// Contesta al primer mensaje del iniciador con un `aborto suite_desconocida` inventado.
    InventaAborto,
    /// Altera el vector del `probe`.
    CambiaVector,
    /// Miente en el `owner` de `offers`.
    OwnerFalso,
    /// No pone el `from` en los `relay`.
    SinFrom,
    /// No reenvía el `ask_tag` en el `probe`.
    SinAskTag,
    /// Mete en la audiencia a nodos de otro tenant (abre sesiones entre quien no debe).
    RutaCruzada,
    /// Honesto, pero guarda los `relay` en vez de entregarlos: la prueba los suelta uno a uno.
    Retiene,
}

/// El bróker de mentira con sus nodos conectados a él.
pub(super) struct Red {
    pub(super) bancos: Vec<Banco>,
    pub(super) modo: Modo,
    pub(super) ahora: Momento,
    /// Líneas de registro de cada nodo.
    pub(super) registro: Vec<(usize, String)>,
    pub(super) respuestas: Vec<(usize, IdDeRespuesta, ResultadoDelAsker)>,
    pub(super) avales: Vec<(usize, IdDeRespuesta, ResultadoDelAval)>,
    pub(super) registros: Vec<(usize, OrdenDeRegistro)>,
    /// Los `usage` que recibió el bróker.
    pub(super) usos: Vec<(usize, Sobre)>,
    /// Los `match` que recibió el bróker.
    pub(super) matches: Vec<(usize, Sobre)>,
    /// Todo lo que mandaron los nodos al bróker, en orden.
    pub(super) enviadas: Vec<(usize, Sobre)>,
    pub(super) forzados: Vec<usize>,
    pub(super) cierres: Vec<(usize, MotivoDeCierreLocal)>,
    pub(super) sucesos: Vec<(usize, SucesoDelNodo)>,
    /// Los vectores con los que se pidió emparejar a cada nodo.
    pub(super) vectores: Vec<(usize, Vec<f32>)>,
    pub(super) saludos_validos: usize,
    pub(super) saludos_rechazados: usize,
    /// Nodos a los que el bróker no entrega los `probe` (parecen mudos).
    pub(super) mudos: HashSet<usize>,
    /// `relay` guardados por `Modo::Retiene`: (destino, sobre).
    pub(super) retenidas: VecDeque<(usize, Sobre)>,
    retos: HashMap<usize, [u8; 32]>,
    preguntas: HashMap<String, usize>,
    retenido: HashMap<(usize, String), Sobre>,
    alterados: HashSet<(usize, String)>,
    cola: VecDeque<(usize, Entrada)>,
}

/// El sobre de un mensaje del bróker como entrada del nodo (los bytes son los del texto).
pub(super) fn del_broker(sobre: Sobre) -> Entrada {
    let bytes = sobre.codificar().map_or(0, |t| t.len());
    Entrada::DelBroker { sobre, bytes }
}

/// Un `relay` bróker a nodo con el emisor `from` a partir de una trama (la trama lleva `par`).
pub(super) fn relay_de(trama: &TramaRele) -> Sobre {
    let mut sobre = trama.a_sobre().unwrap();
    if let Valor::Objeto(o) = &mut sobre.payload {
        o.eliminar("to");
        o.insertar("from", Valor::Texto(trama.par.como_texto().to_owned()));
    }
    sobre
}

/// Lo que firma el nodo según 3.8, escrito AQUÍ con la etiqueta literal y no con la función del
/// nodo: si el nodo cambiara la etiqueta, el orden o el hash, el bróker de mentira no verificaría
/// (un verificador que usa la misma función del firmante no detecta nada).
fn mensaje_independiente(nonce: &[u8; 32], id_token: &str) -> Vec<u8> {
    let mut m = b"colmena-hello/1\0".to_vec();
    m.extend_from_slice(nonce);
    m.extend_from_slice(&sha256(id_token.as_bytes()));
    m
}

fn texto_de(p: &Valor, campo: &str) -> String {
    p.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_owned()
}

impl Red {
    pub(super) fn nueva(nodos: &[&'static Nodo], modo: Modo) -> Red {
        Red {
            bancos: nodos
                .iter()
                .enumerate()
                .map(|(i, n)| Banco::nuevo(n, 0x1000 + 0x111 * i as u64))
                .collect(),
            modo,
            ahora: INICIO,
            registro: Vec::new(),
            respuestas: Vec::new(),
            avales: Vec::new(),
            registros: Vec::new(),
            usos: Vec::new(),
            matches: Vec::new(),
            enviadas: Vec::new(),
            forzados: Vec::new(),
            cierres: Vec::new(),
            sucesos: Vec::new(),
            vectores: Vec::new(),
            saludos_validos: 0,
            saludos_rechazados: 0,
            mudos: HashSet::new(),
            retenidas: VecDeque::new(),
            retos: HashMap::new(),
            preguntas: HashMap::new(),
            retenido: HashMap::new(),
            alterados: HashSet::new(),
            cola: VecDeque::new(),
        }
    }

    /// Una red con todos los nodos ya saludados y los de `con_sparks` con los tres Sparks.
    pub(super) fn conectada(nodos: &[&'static Nodo], modo: Modo, con_sparks: &[usize]) -> Red {
        let mut r = Red::nueva(nodos, modo);
        for i in 0..nodos.len() {
            r.conectar(i);
        }
        for i in con_sparks {
            r.bancos[*i].almacen = Ok(sparks());
        }
        r
    }

    /// Una entrada para el nodo `i` y todo lo que desencadene hasta que la red quede en calma.
    pub(super) fn dar(&mut self, i: usize, entrada: Entrada) {
        self.cola.push_back((i, entrada));
        self.drenar();
    }

    fn drenar(&mut self) {
        while let Some((i, entrada)) = self.cola.pop_front() {
            let salidas = self.bancos[i].dar(entrada, self.ahora);
            self.procesar(i, salidas);
        }
    }

    /// Abre el socket del nodo `i` y completa el saludo (reto, `hello` verificado, `welcome`).
    pub(super) fn conectar(&mut self, i: usize) {
        self.dar(i, Entrada::Conectado);
        self.reto(i, "challenge");
    }

    /// Manda un reto nuevo (`challenge` o `reauth`) al nodo `i`.
    pub(super) fn reto(&mut self, i: usize, tipo: &str) {
        let nonce = [0x40 + self.retos.len() as u8 + i as u8; 32];
        self.retos.insert(i, nonce);
        let tipo = TipoMensaje::desde_texto(tipo).unwrap();
        let payload = objeto([("nonce", Valor::Texto(base64url_codificar(&nonce)))]);
        self.dar(i, del_broker(Sobre::nuevo(tipo, payload, None)));
    }

    /// Avanza el reloj `ms` (monotónico y de pared) y avisa a todos los nodos.
    pub(super) fn avanzar(&mut self, ms: u64) {
        self.ahora = Momento {
            monotono_ms: self.ahora.monotono_ms + ms,
            pared_ms: self.ahora.pared_ms + ms as i64,
        };
        for i in 0..self.bancos.len() {
            self.cola.push_back((i, Entrada::Vencimientos));
        }
        self.drenar();
    }

    /// Pregunta desde el nodo `i` con el vector de las pruebas.
    pub(super) fn preguntar(
        &mut self,
        i: usize,
        respuesta: u64,
        ventana_ms: u64,
        presupuesto_ms: u64,
    ) {
        self.dar(
            i,
            entrada_preguntar(respuesta, VECTOR.to_vec(), ventana_ms, presupuesto_ms, None),
        );
    }

    /// Suelta la siguiente trama retenida. `false` si no había.
    pub(super) fn soltar(&mut self) -> bool {
        match self.retenidas.pop_front() {
            Some((destino, sobre)) => {
                self.dar(destino, del_broker(sobre));
                true
            }
            None => false,
        }
    }

    /// Cuántas veces se mandó un `relay` de la fase `fase` (`apreton`, `datos`, `aborto`).
    pub(super) fn relays_de_fase(&self, fase: &str) -> usize {
        self.enviadas
            .iter()
            .filter(|(_, s)| s.tipo == TipoMensaje::Relay && texto_de(&s.payload, "fase") == fase)
            .count()
    }

    /// Cuántas sesiones DISTINTAS abrió el nodo `i` (sus mensajes 1 y 3 comparten sesión).
    pub(super) fn sesiones_abiertas_por(&self, i: usize) -> usize {
        self.enviadas
            .iter()
            .filter(|(n, s)| {
                *n == i && s.tipo == TipoMensaje::Relay && texto_de(&s.payload, "fase") == "apreton"
            })
            .map(|(_, s)| texto_de(&s.payload, "sesion"))
            .collect::<HashSet<_>>()
            .len()
    }

    pub(super) fn cuenta(&self, i: usize, c: Cuenta) -> u64 {
        self.bancos[i].nucleo.contadores().valor(c)
    }

    /// Cuántas líneas de registro con ese `event` dejó el nodo `i`.
    pub(super) fn eventos(&self, i: usize, evento: &str) -> usize {
        self.registro
            .iter()
            .filter(|(n, l)| {
                *n == i
                    && leer(l)
                        .ok()
                        .and_then(|v| {
                            v.campo("event")
                                .and_then(Valor::como_texto)
                                .map(str::to_owned)
                        })
                        .is_some_and(|e| e == evento)
            })
            .count()
    }

    /// Las respuestas del nodo `i` a sus preguntas, en orden.
    pub(super) fn respuestas_de(&self, i: usize) -> Vec<&ResultadoDelAsker> {
        self.respuestas
            .iter()
            .filter(|(n, _, _)| *n == i)
            .map(|(_, _, r)| r)
            .collect()
    }

    /// Los Sparks que el nodo `i` recibió en total en sus respuestas.
    pub(super) fn sparks_recibidos(&self, i: usize) -> usize {
        self.respuestas_de(i)
            .iter()
            .flat_map(|r| r.resultados.iter().flatten())
            .map(|e| e.sparks.as_ref().map_or(0, Vec::len))
            .sum()
    }

    fn procesar(&mut self, i: usize, salidas: Vec<Salida>) {
        for s in salidas {
            match s {
                Salida::Enviar(texto) => self.del_nodo(i, &texto),
                Salida::Registrar(linea) => self.registro.push((i, linea)),
                Salida::Emparejar { ask_id, vector } => {
                    self.vectores.push((i, vector));
                    let resultado = self.bancos[i].almacen.clone();
                    self.cola
                        .push_back((i, Entrada::Emparejado { ask_id, resultado }));
                }
                Salida::RegistrarEntregas(o) => self.registros.push((i, o)),
                Salida::ForzarCarnet => {
                    self.forzados.push(i);
                    if let Some(c) = self.bancos[i].carnet_renovado.clone() {
                        self.bancos[i].ext.credencial.carnet = Ok(c);
                    }
                }
                Salida::CerrarConexion(m) => self.cierres.push((i, m)),
                Salida::Responder {
                    respuesta,
                    resultado,
                } => self.respuestas.push((i, respuesta, resultado)),
                Salida::ResponderAval {
                    respuesta,
                    resultado,
                } => self.avales.push((i, respuesta, resultado)),
                Salida::Suceso(s) => self.sucesos.push((i, s)),
            }
        }
    }

    fn indice_de_peer(&self, peer: &str) -> Option<usize> {
        self.bancos.iter().position(|b| b.nodo.peer == peer)
    }

    fn conectado(&self, i: usize) -> bool {
        self.bancos[i].nucleo.instantanea().fase == FaseDeConexion::Conectada
    }

    /// Lo que el bróker hace con un mensaje que manda el nodo `i`.
    fn del_nodo(&mut self, i: usize, texto: &str) {
        let sobre = leer_sobre(texto).expect("el nodo manda sobres legibles");
        self.enviadas.push((i, sobre.clone()));
        match sobre.tipo {
            TipoMensaje::Hello => self.saludo(i, &sobre),
            TipoMensaje::Ask => self.pregunta(i, &sobre),
            TipoMensaje::Match => self.coincidencia(i, sobre),
            TipoMensaje::Relay => self.relay(i, &sobre, texto.len()),
            TipoMensaje::Usage => self.usos.push((i, sobre)),
            TipoMensaje::Welcome
            | TipoMensaje::Challenge
            | TipoMensaje::Reauth
            | TipoMensaje::Probe
            | TipoMensaje::Offers
            | TipoMensaje::AskAck
            | TipoMensaje::NoOffer
            | TipoMensaje::RelayError
            | TipoMensaje::Error => panic!("el nodo no manda {:?}", sobre.tipo),
        }
    }

    /// `hello`: el bróker comprueba DE VERDAD la prueba de posesión de 3.8 contra la clave del
    /// carnet (aquí, la del nodo) y el reto que mandó; si vale, `welcome`.
    fn saludo(&mut self, i: usize, hello: &Sobre) {
        let id_token = texto_de(&hello.payload, "id_token");
        let firma = hello
            .payload
            .campo("prueba")
            .and_then(|p| p.campo("firma"))
            .and_then(Valor::como_texto)
            .and_then(|f| base64url_decodificar(f).ok())
            .and_then(|b| FirmaEd25519::desde_slice(&b).ok());
        let nonce = self.retos.get(&i).copied();
        let vale = match (firma, nonce) {
            (Some(f), Some(n)) => self.bancos[i]
                .nodo
                .clave()
                .publica()
                .verificar(&mensaje_independiente(&n, &id_token), &f)
                .is_ok(),
            _ => false,
        };
        if !vale {
            self.saludos_rechazados += 1;
            return;
        }
        self.saludos_validos += 1;
        let n = self.bancos[i].nodo;
        let payload = objeto([
            ("peer_id", Valor::Texto(n.peer.to_owned())),
            ("owner", Valor::Texto(n.owner.to_owned())),
            ("tenant", Valor::Texto(n.tenant.to_owned())),
        ]);
        self.cola.push_back((
            i,
            del_broker(Sobre::nuevo(TipoMensaje::Welcome, payload, None)),
        ));
    }

    /// `ask`: `ask_ack` con la audiencia al que pregunta y `probe` a cada uno de ella.
    fn pregunta(&mut self, i: usize, ask: &Sobre) {
        let ask_id = texto_de(&ask.payload, "ask_id");
        self.preguntas.insert(ask_id.clone(), i);
        let tenant = self.bancos[i].nodo.tenant;
        let audiencia: Vec<usize> = (0..self.bancos.len())
            .filter(|j| {
                *j != i
                    && self.conectado(*j)
                    && (self.modo == Modo::RutaCruzada || self.bancos[*j].nodo.tenant == tenant)
            })
            .collect();
        let ack = objeto([
            ("ask_id", Valor::Texto(ask_id.clone())),
            ("audiencia", Valor::Numero(audiencia.len() as f64)),
        ]);
        self.cola
            .push_back((i, del_broker(Sobre::nuevo(TipoMensaje::AskAck, ack, None))));
        for j in audiencia {
            if self.mudos.contains(&j) {
                continue;
            }
            let mut p = Objeto::new();
            p.insertar("ask_id", Valor::Texto(ask_id.clone()));
            let mut q = ask.payload.campo("q_embedding").cloned().unwrap();
            if self.modo == Modo::CambiaVector {
                if let Valor::Lista(l) = &mut q {
                    l[0] = Valor::Numero(l[0].como_numero().unwrap() + 0.5);
                }
            }
            p.insertar("q_embedding", q);
            p.insertar("embedder_id", Valor::Texto(EMBEDDER.to_owned()));
            if self.modo != Modo::SinAskTag {
                p.insertar("ask_tag", Valor::Texto(texto_de(&ask.payload, "ask_tag")));
            }
            self.cola.push_back((
                j,
                del_broker(Sobre::nuevo(TipoMensaje::Probe, Valor::Objeto(p), None)),
            ));
        }
    }

    /// `match`: `offers` (o `no_offer`) al que preguntó.
    fn coincidencia(&mut self, i: usize, sobre: Sobre) {
        let ask_id = texto_de(&sobre.payload, "ask_id");
        let tengo = sobre.payload.campo("tengo").and_then(Valor::como_booleano) == Some(true);
        self.matches.push((i, sobre));
        let Some(asker) = self.preguntas.get(&ask_id).copied() else {
            return;
        };
        let n = self.bancos[i].nodo;
        let (tipo, payload) = if tengo {
            let owner = if self.modo == Modo::OwnerFalso {
                "falso@ejemplo.test"
            } else {
                n.owner
            };
            (
                TipoMensaje::Offers,
                objeto([
                    ("ask_id", Valor::Texto(ask_id)),
                    ("peer_id", Valor::Texto(n.peer.to_owned())),
                    ("owner", Valor::Texto(owner.to_owned())),
                    (
                        "capacidades",
                        Valor::Lista(vec![Valor::Texto("relay/1".to_owned())]),
                    ),
                ]),
            )
        } else {
            (
                TipoMensaje::NoOffer,
                objeto([
                    ("ask_id", Valor::Texto(ask_id)),
                    ("peer_id", Valor::Texto(n.peer.to_owned())),
                ]),
            )
        };
        self.cola
            .push_back((asker, del_broker(Sobre::nuevo(tipo, payload, None))));
    }

    /// `relay`: valida el tamaño, pone el `from` y entrega al destino (con el modo puesto).
    fn relay(&mut self, i: usize, sobre: &Sobre, bytes: usize) {
        let origen = self.bancos[i].nodo;
        let sesion = texto_de(&sobre.payload, "sesion");
        if bytes > TOPE_TRAMA_RELE {
            let p = objeto([
                ("to", Valor::Texto(origen.peer.to_owned())),
                ("sesion", Valor::Texto(sesion)),
                ("code", Valor::Texto("demasiado_grande".to_owned())),
            ]);
            self.cola.push_back((
                i,
                del_broker(Sobre::nuevo(TipoMensaje::RelayError, p, None)),
            ));
            return;
        }
        let Some(destino) = self
            .indice_de_peer(&texto_de(&sobre.payload, "to"))
            .filter(|_| self.modo != Modo::InventaAborto)
        else {
            if self.modo == Modo::InventaAborto {
                self.inventar_aborto(i, sobre);
            }
            return;
        };
        let mut p = sobre.payload.como_objeto().cloned().unwrap();
        p.eliminar("to");
        if self.modo != Modo::SinFrom {
            p.insertar("from", Valor::Texto(origen.peer.to_owned()));
        }
        let fase = texto_de(&sobre.payload, "fase");
        if fase == "datos" {
            self.relay_de_datos(i, destino, p, &sesion);
        } else {
            self.entregar(destino, p);
        }
    }

    /// El bróker hostil de `InventaAborto`: no reenvía y contesta al emisor en nombre del otro.
    fn inventar_aborto(&mut self, i: usize, sobre: &Sobre) {
        let mut p = Objeto::new();
        p.insertar("from", sobre.payload.campo("to").cloned().unwrap());
        for campo in ["ask_id", "sesion", "suite"] {
            p.insertar(campo, sobre.payload.campo(campo).cloned().unwrap());
        }
        p.insertar("fase", Valor::Texto("aborto".to_owned()));
        p.insertar("code", Valor::Texto("suite_desconocida".to_owned()));
        p.insertar(
            "suites",
            Valor::Lista(vec![Valor::Texto("otra/9".to_owned())]),
        );
        self.cola.push_back((
            i,
            del_broker(Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None)),
        ));
    }

    /// El tratamiento de los `datos` según el modo.
    fn relay_de_datos(&mut self, i: usize, destino: usize, mut p: Objeto, sesion: &str) {
        let clave = (i, sesion.to_owned());
        match self.modo {
            Modo::Reordena => {
                let actual = Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None);
                match self.retenido.remove(&clave) {
                    None => {
                        self.retenido.insert(clave, actual);
                    }
                    Some(anterior) => {
                        self.cola.push_back((destino, del_broker(actual)));
                        self.cola.push_back((destino, del_broker(anterior)));
                    }
                }
            }
            Modo::Trunca => {
                let actual = Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None);
                if let Some(anterior) = self.retenido.insert(clave, actual) {
                    self.cola.push_back((destino, del_broker(anterior)));
                }
            }
            Modo::Duplica => {
                self.entregar(destino, p.clone());
                self.entregar(destino, p);
            }
            Modo::Altera => {
                if self.alterados.insert(clave) {
                    let datos = texto_de(&Valor::Objeto(p.clone()), "datos");
                    let mut b = base64url_decodificar(&datos).unwrap();
                    let ultimo = b.len() - 1;
                    b[ultimo] ^= 0x01;
                    p.insertar("datos", Valor::Texto(base64url_codificar(&b)));
                }
                self.entregar(destino, p);
            }
            Modo::Honesto
            | Modo::InventaAborto
            | Modo::CambiaVector
            | Modo::OwnerFalso
            | Modo::SinFrom
            | Modo::SinAskTag
            | Modo::RutaCruzada
            | Modo::Retiene => self.entregar(destino, p),
        }
    }

    /// Entrega un `relay` ya formado al destino, o lo guarda si el modo retiene.
    fn entregar(&mut self, destino: usize, p: Objeto) {
        let sobre = Sobre::nuevo(TipoMensaje::Relay, Valor::Objeto(p), None);
        if self.modo == Modo::Retiene {
            self.retenidas.push_back((destino, sobre));
        } else {
            self.cola.push_back((destino, del_broker(sobre)));
        }
    }
}

/// `Entrada::Preguntar` con el vector dado.
pub(super) fn entrada_preguntar(
    respuesta: u64,
    vector: Vec<f32>,
    ventana_ms: u64,
    presupuesto_ms: u64,
    top_n: Option<usize>,
) -> Entrada {
    Entrada::Preguntar(Consulta {
        respuesta: IdDeRespuesta(respuesta),
        vector,
        presupuesto: Duration::from_millis(presupuesto_ms),
        ventana: Duration::from_millis(ventana_ms),
        top_n,
    })
}

/// La etiqueta de pregunta de las pruebas (con el secreto `t` de 7.2).
pub(super) fn etiqueta_de_prueba() -> String {
    etiqueta_de_pregunta(&SecretoDePregunta::desde_bytes(T)).a_texto()
}

/// El cuerpo de un `aborto` en claro del código dado, sin `suites`.
pub(super) fn aborto(codigo: &str) -> CuerpoRele {
    use crate::colmena::rele::trama::CodigoDeAborto;
    CuerpoRele::Aborto {
        codigo: CodigoDeAborto::desde_texto(codigo).unwrap(),
        suites: None,
        mensaje: None,
    }
}

/// `ask_id` de la sesión de las pruebas con otro texto, para preguntas sueltas.
pub(super) fn ask_de(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

pub(super) use crate::colmena::rele::sesion::pruebas::ASK_ID;
