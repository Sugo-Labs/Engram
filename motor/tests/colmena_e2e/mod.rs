//! Banco de las pruebas de extremo a extremo del enlace de la Colmena: el bróker de prueba con su
//! panel falso, en el propio proceso ([`Broker`], en `broker/`), nodos con su `Enlace` real, su
//! identidad dada de alta en el panel falso y un anfitrión en memoria ([`Nodo`]), y un cliente
//! WebSocket crudo para lo que un nodo honrado nunca manda ([`Crudo`]).
//!
//! Disciplina (la del encargo): puerto 0 siempre, hogares temporales por nodo y todo lo que se
//! arranca se para al soltarse, también si la prueba falla: el bróker corta sus conexiones y une
//! sus hilos con plazo, y cada enlace se para con plazo. Ninguna espera sin plazo: todas son
//! «hasta que se cumpla esta condición o venza este plazo». Nada de esto necesita `node`, salvo
//! `cruce_node`: el único que lanza el bróker real de Node (`comun/broker_node.rs`) y que se omite con aviso si se
//! declara `ENGRAM_PRUEBAS_SIN_BROKER_NODE=1`.

pub mod adversos;
mod broker;
pub mod consola;
pub mod cruce_node;
pub mod demonios;
pub mod flujo;
pub mod medida;
pub mod trafico;
pub mod vida;

pub use broker::{Ajustes, Broker, ConPanel, Modo, Orden, PanelFalso};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::comun::{dir_temporal, Limpieza};
use engram_motor::almacen::trafico::Apunte;
use engram_motor::almacen::IdMemoria;
use engram_motor::cifra::{base64url_codificar, base64url_decodificar, ClavePrivadaEd25519};
use engram_motor::colmena::ajeno::SparkAjeno;
use engram_motor::colmena::emparejar::SparkCompartido;
use engram_motor::colmena::enlace::{
    AnfitrionDelEnlace, ConfigDelEnlace, Enlace, EstadoDelEnlace, PeticionDePregunta,
    PiezasDelEnlace, RespuestaEnCurso,
};
use engram_motor::colmena::identidad::Identidad;
use engram_motor::colmena::inyeccion::RelojDelSistema;
use engram_motor::colmena::nodo::{ConfigDelNodo, Cuenta, OrdenDeRegistro, ResultadoDelAval};
use engram_motor::colmena::panel::RenovadorDelPanel;
use engram_motor::colmena::reconexion::ConfigReconexion;
use engram_motor::colmena::rele::suite::{mensaje_de_prueba_de_posesion, Suite};
use engram_motor::colmena::seccion::ResultadoDelAsker;
use engram_motor::compat_js::fecha::ahora_ms;
use engram_motor::json::{escribir, leer, objeto, Valor};
use engram_motor::red::http::{pedir, Opciones, Peticion};
use engram_motor::red::websocket::{Lectura, WebSocket};
use engram_motor::red::{Conexion, Plazos, Url};

/// Espacio de embeddings de todos los nodos de prueba (el bróker solo junta los del mismo).
pub const EMBEDDER: &str = "embedder-e2e";

/// Plazo general de las esperas de las pruebas: holgado para una máquina cargada, y aun así
/// acotado.
pub const PLAZO: Duration = Duration::from_secs(15);

/// Presupuesto y ventana de las preguntas de prueba.
pub const PRESUPUESTO: Duration = Duration::from_secs(3);
pub const VENTANA: Duration = Duration::from_millis(1_500);

/// Espera con plazo a una condición: el dueño es `comun::proceso`, aquí solo se reexporta.
pub use crate::comun::proceso::esperar_hasta;

fn bloquear<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Texto del campo `campo` de un suceso o mensaje JSON ("" si falta).
pub fn texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_owned()
}

// ---------------------------------------------------------------------------------------------
// Alta en el panel falso
// ---------------------------------------------------------------------------------------------

/// Un nodo dado de alta: su identidad está en `ruta`.
pub struct Alta {
    pub node_id: String,
    pub carnet: String,
    pub ruta: PathBuf,
}

/// Da de alta un nodo `owner` del `tenant` contra el panel falso y guarda su identidad en `dir`.
pub fn alta(panel: &impl ConPanel, dir: &Path, owner: &str, tenant: &str) -> Alta {
    let url_panel = panel.url_panel();
    let clave = ClavePrivadaEd25519::generar().unwrap();
    let cuerpo = objeto([
        ("clave", Valor::Texto(format!("{owner}|{tenant}"))),
        ("pubkey", Valor::Texto(clave.publica().a_pem())),
        ("nombre_dispositivo", Valor::Texto("e2e".to_owned())),
    ]);
    let url = Url::leer(&format!("{url_panel}/api/v1/nodes/redeem")).unwrap();
    let peticion = Peticion::post(
        url,
        "application/json",
        escribir(&cuerpo).unwrap().into_bytes(),
    )
    .unwrap();
    let r = pedir(&peticion, &Opciones::default()).unwrap();
    assert_eq!(r.estado, 200, "alta rechazada por el panel falso");
    let d = leer(std::str::from_utf8(&r.cuerpo).unwrap()).unwrap();
    let node_id = texto(&d, "node_id");
    let carnet = texto(&d, "carnet");
    let identidad = Identidad::nueva(
        &node_id,
        &url_panel,
        clave,
        &carnet,
        ahora_ms(),
        d.campo("panel_jwks").cloned(),
    )
    .unwrap();
    let ruta = dir.join("data").join("hive-identity.json");
    identidad.guardar(&ruta).unwrap();
    Alta {
        node_id,
        carnet,
        ruta,
    }
}

// ---------------------------------------------------------------------------------------------
// Nodos con su enlace real
// ---------------------------------------------------------------------------------------------

/// Lo que ve el anfitrión de un nodo de prueba (su «almacén» y su registro).
#[derive(Default)]
pub struct Diario {
    pub sparks: Vec<SparkCompartido>,
    pub lineas: Vec<String>,
    pub servidas: Vec<OrdenDeRegistro>,
    pub emparejados: usize,
    /// Si es cierto, emparejar entra en pánico (el pánico del hilo de la Colmena).
    pub panico: bool,
    /// El «almacén» del tráfico: cuánto suma cada cuenta y compañero, y cuántos volcados entraron.
    pub trafico: BTreeMap<(&'static str, String), u64>,
    pub volcados: usize,
    /// Si es cierto, el almacén del tráfico falla.
    pub trafico_roto: bool,
}

struct Anfitrion(Arc<Mutex<Diario>>);

impl AnfitrionDelEnlace for Anfitrion {
    fn emparejar(&mut self, _vector: &[f32]) -> Result<Vec<SparkCompartido>, String> {
        let mut d = bloquear(&self.0);
        d.emparejados += 1;
        if d.panico {
            drop(d);
            panic!("pánico de prueba dentro del almacén");
        }
        Ok(d.sparks.clone())
    }

    fn registrar_entregas(&mut self, orden: &OrdenDeRegistro) -> Result<(), String> {
        bloquear(&self.0).servidas.push(orden.clone());
        Ok(())
    }

    fn apuntar_trafico(&mut self, apuntes: &[Apunte]) -> Result<(), String> {
        let mut d = bloquear(&self.0);
        if d.trafico_roto {
            return Err("almacén roto a propósito".to_owned());
        }
        d.volcados += 1;
        for a in apuntes {
            let par = a
                .par
                .as_ref()
                .map_or_else(String::new, |p| p.como_texto().to_owned());
            *d.trafico.entry((a.cuenta.como_texto(), par)).or_insert(0) += a.n;
        }
        Ok(())
    }

    fn registrar(&mut self, linea: &str) {
        bloquear(&self.0).lineas.push(linea.to_owned());
    }
}

/// Los tres Sparks de las pruebas; uno con una evidencia de 20 000 caracteres fuerza dos TROZO.
pub fn tres_sparks() -> Vec<SparkCompartido> {
    (1..=3)
        .map(|i| SparkCompartido {
            id: IdMemoria::nuevo(i).unwrap(),
            trigger: format!("disparador de prueba {i}"),
            lesson: format!("lección de prueba {i}"),
            evidence: Some(if i == 3 {
                "e".repeat(20_000)
            } else {
                format!("evidencia {i}")
            }),
            created_at: 1_780_000_000_000 + i,
            sim: 0.9,
        })
        .collect()
}

/// La configuración del enlace de las pruebas: la de producción con los plazos acortados.
pub fn config(url: &str) -> ConfigDelEnlace {
    let mut c = ConfigDelEnlace::nueva(
        url,
        ConfigDelNodo {
            embedder_id: EMBEDDER.to_owned(),
            engram_version: Some("e2e".to_owned()),
        },
    );
    c.reconexion = ConfigReconexion {
        base: Duration::from_millis(100),
        tope: Duration::from_millis(500),
        estable: Duration::from_secs(60),
    };
    // Conectar con plazo de 1 s: es la espera de red más larga que una parada no puede
    // interrumpir, y la que acota el apagado con el bróker caído.
    c.websocket.plazos = Plazos {
        conexion: Duration::from_secs(1),
        inactividad: Duration::from_secs(2),
    };
    c.websocket.plazo_apreton = Duration::from_secs(2);
    c.plazo_de_cierre = Duration::from_millis(500);
    c.intervalo_de_trafico = Duration::from_millis(100);
    c
}

/// Un nodo de prueba: identidad en su hogar temporal, anfitrión en memoria y su enlace.
pub struct Nodo {
    pub alta: Alta,
    pub diario: Arc<Mutex<Diario>>,
    enlace: Option<Enlace>,
    // Se declara el último: el hogar se borra después de parar el enlace.
    _hogar: Limpieza,
}

impl Nodo {
    /// Da de alta el nodo (sin arrancar su enlace).
    pub fn nuevo(panel: &impl ConPanel, owner: &str, tenant: &str) -> Nodo {
        let hogar = dir_temporal("colmena-e2e");
        Nodo {
            alta: alta(panel, &hogar, owner, tenant),
            diario: Arc::new(Mutex::new(Diario::default())),
            enlace: None,
            _hogar: Limpieza(hogar),
        }
    }

    /// Da de alta, arranca y espera el saludo; con `sparks`, el almacén ofrece los tres de prueba.
    pub fn conectado(broker: &Broker, owner: &str, tenant: &str, sparks: bool) -> Nodo {
        Nodo::conectado_en(broker, &broker.url_broker(), owner, tenant, sparks)
    }

    /// Como [`Nodo::conectado`] con el bróker en una URL WebSocket ajena al panel (el bróker de
    /// Node, que valida los carnets de `panel`).
    pub fn conectado_en(
        panel: &impl ConPanel,
        url_broker: &str,
        owner: &str,
        tenant: &str,
        sparks: bool,
    ) -> Nodo {
        let mut n = Nodo::nuevo(panel, owner, tenant);
        if sparks {
            n.diario().sparks = tres_sparks();
        }
        n.arrancar(config(url_broker));
        assert!(n.esperar_conexion(), "{owner} no llegó a saludar al bróker");
        n
    }

    pub fn diario(&self) -> MutexGuard<'_, Diario> {
        bloquear(&self.diario)
    }

    /// Lo apuntado en una cuenta, sumando todos los compañeros.
    pub fn trafico(&self, cuenta: &str) -> u64 {
        self.diario()
            .trafico
            .iter()
            .filter(|((c, _), _)| *c == cuenta)
            .map(|(_, n)| n)
            .sum()
    }

    /// Arranca el enlace con `cfg` y las piezas reales (renovador y JWKS del panel).
    pub fn arrancar(&mut self, cfg: ConfigDelEnlace) {
        let identidad = Identidad::cargar(&self.alta.ruta).unwrap().unwrap();
        let ruta = self.alta.ruta.clone();
        let piezas = PiezasDelEnlace {
            identidad,
            renovador: Box::new(RenovadorDelPanel::nuevo(
                ruta.clone(),
                Some("e2e".to_owned()),
            )),
            origen_jwks: Some(Box::new(RenovadorDelPanel::nuevo(ruta, None))),
            anfitrion: Box::new(Anfitrion(Arc::clone(&self.diario))),
            reloj: Box::new(RelojDelSistema),
        };
        self.enlace = Some(Enlace::arrancar(cfg, piezas).unwrap());
    }

    fn enlace(&self) -> &Enlace {
        self.enlace.as_ref().expect("enlace arrancado")
    }

    pub fn estado(&self) -> EstadoDelEnlace {
        self.enlace().estado()
    }

    pub fn esperar_conexion(&self) -> bool {
        esperar_hasta(PLAZO, || self.estado().conectado())
    }

    /// El `peer_id` que le dio el bróker.
    pub fn peer_id(&self) -> String {
        self.estado()
            .nodo
            .and_then(|n| n.peer_id)
            .expect("nodo saludado")
    }

    /// Espera a que el estado publicado de OTRO nodo cumpla `cond`: lo que hace un par no tiene
    /// por qué estar publicado cuando la respuesta llega al que pregunta.
    pub fn llega(&self, cond: impl Fn(&EstadoDelEnlace) -> bool) -> bool {
        esperar_hasta(PLAZO, || cond(&self.estado()))
    }

    pub fn cuenta(&self, c: Cuenta) -> u64 {
        self.estado().nodo.map_or(0, |n| n.contadores.valor(c))
    }

    pub fn cuenta_de(&self, c: Cuenta, motivo: &str) -> u64 {
        self.estado()
            .nodo
            .map_or(0, |n| n.contadores.valor_de(c, motivo))
    }

    /// Una pregunta con el vector de prueba, sin esperar la respuesta.
    pub fn preguntar_en_curso(&self, presupuesto: Duration) -> RespuestaEnCurso<ResultadoDelAsker> {
        self.enlace().preguntar(PeticionDePregunta {
            vector: vec![0.5, -0.25, 1.0, 0.0, 0.125, -1.0, 0.75, 0.0625],
            presupuesto,
            ventana: VENTANA.min(presupuesto),
        })
    }

    /// Una pregunta y su respuesta.
    pub fn preguntar(&self) -> ResultadoDelAsker {
        self.preguntar_en_curso(PRESUPUESTO)
            .recoger(PLAZO)
            .expect("la pregunta debe contestarse dentro del plazo")
    }

    pub fn avalar(&self, ask_id: &str, owner: &str) -> ResultadoDelAval {
        self.enlace().avalar(ask_id, owner).recoger(PLAZO).unwrap()
    }

    /// Para el enlace con `plazo`; `true` si terminó y se unió su hilo.
    pub fn parar(&mut self, plazo: Duration) -> bool {
        self.enlace.take().is_none_or(|e| e.parar(plazo))
    }

    /// Cuántas líneas JSON de registro con ese `event` dejó el enlace.
    pub fn eventos(&self, evento: &str) -> usize {
        self.diario()
            .lineas
            .iter()
            .filter(|l| leer(l).is_ok_and(|v| texto(&v, "event") == evento))
            .count()
    }
}

impl Drop for Nodo {
    fn drop(&mut self) {
        // Un enlace que no se paró en la prueba se para aquí: ningún hilo sobrevive a su prueba.
        let _ = self.parar(Duration::from_secs(5));
    }
}

/// ¿Lleva la evidencia larga de los Sparks de prueba, ya acotada al tope de lo ajeno?
pub fn evidencia_acotada(s: &SparkAjeno) -> bool {
    let e = s.visible.evidencia.as_deref().unwrap_or_default();
    e.chars().count() == 1_000
}

/// Los Sparks recibidos en total en una respuesta.
pub fn recibidos(r: &ResultadoDelAsker) -> usize {
    r.resultados.iter().flatten().map(|e| e.sparks.len()).sum()
}

/// Nada adoptado por `a` (conectado) en la respuesta `r`, y nada cobrado por él en el bróker.
pub fn nada_adoptado(broker: &Broker, a: &Nodo, r: &ResultadoDelAsker) {
    nada_adoptado_por(broker, &a.peer_id(), a, r);
}

/// Como [`nada_adoptado`], con el `peer_id` que tenía `a` al preguntar (ya puede no tenerlo).
pub fn nada_adoptado_por(broker: &Broker, peer: &str, a: &Nodo, r: &ResultadoDelAsker) {
    assert_eq!(recibidos(r), 0, "se adoptó algo que no debía");
    assert_eq!(a.cuenta(Cuenta::EntregasRecibidas), 0);
    assert!(
        broker
            .usos_de(peer)
            .iter()
            .all(|u| u.campo("endorsed").and_then(Valor::como_booleano) == Some(true)),
        "no se cobra lo que no se adoptó"
    );
}

// ---------------------------------------------------------------------------------------------
// Cliente crudo
// ---------------------------------------------------------------------------------------------

/// Un cliente WebSocket que saluda como un nodo y luego manda lo que la prueba quiera.
pub struct Crudo {
    ws: WebSocket<Conexion>,
    pub peer_id: String,
}

impl Crudo {
    /// Se conecta con la identidad de `alta`, contesta el reto con la prueba de posesión y
    /// espera el `welcome`.
    pub fn conectar(broker: &Broker, alta: &Alta) -> Crudo {
        let mut c = Crudo::saludar(&broker.url_broker(), alta, None);
        let welcome = c.esperar("welcome").expect("welcome del bróker");
        c.peer_id = texto(&welcome, "peer_id");
        c
    }

    /// Abre la conexión en `url_broker`, espera el reto y manda el `hello` con el carnet de `alta`
    /// y una prueba de posesión firmada con `firmante` (`None`: la clave de la propia identidad,
    /// que es la honrada). NO espera el `welcome`: un saludo con la firma de otra clave debe poder
    /// verse rechazado.
    pub fn saludar(url_broker: &str, alta: &Alta, firmante: Option<&ClavePrivadaEd25519>) -> Crudo {
        let identidad = Identidad::cargar(&alta.ruta).unwrap().unwrap();
        let url = Url::leer(url_broker).unwrap();
        let ws = WebSocket::conectar(&url, &config(url_broker).websocket).unwrap();
        let mut c = Crudo {
            ws,
            peer_id: String::new(),
        };
        let reto = c.esperar("challenge").unwrap();
        let nonce: [u8; 32] = base64url_decodificar(&texto(&reto, "nonce"))
            .unwrap()
            .try_into()
            .unwrap();
        let firma = firmante
            .unwrap_or_else(|| identidad.clave())
            .firmar(&mensaje_de_prueba_de_posesion(&nonce, identidad.carnet()));
        let hello = objeto([
            ("v", Valor::Texto("0.6.0".to_owned())),
            ("type", Valor::Texto("hello".to_owned())),
            (
                "payload",
                objeto([
                    ("id_token", Valor::Texto(identidad.carnet().to_owned())),
                    ("embedder_id", Valor::Texto(EMBEDDER.to_owned())),
                    (
                        "capacidades",
                        Valor::Lista(vec![Valor::Texto("relay/1".to_owned())]),
                    ),
                    (
                        "prueba",
                        objeto([("firma", Valor::Texto(base64url_codificar(firma.bytes())))]),
                    ),
                ]),
            ),
        ]);
        c.enviar(&escribir(&hello).unwrap());
        c
    }

    pub fn enviar(&mut self, texto: &str) {
        self.ws.enviar_texto(texto).unwrap();
    }

    /// El código con que cierra el bróker la conexión (descarta lo que llegue antes), o `None` si
    /// vence [`PLAZO`] o la conexión se va sin código.
    pub fn esperar_cierre(&mut self) -> Option<u16> {
        let limite = Instant::now() + PLAZO;
        while Instant::now() < limite {
            match self.ws.leer(limite) {
                Ok(Lectura::Cerrado(c)) => return c.codigo.map(|c| c.valor()),
                Err(_) => return None,
                Ok(_) => {}
            }
        }
        None
    }

    /// El `payload` del siguiente mensaje de tipo `tipo` (descarta los demás), o `None` si vence
    /// [`PLAZO`] o se cierra la conexión.
    pub fn esperar(&mut self, tipo: &str) -> Option<Valor> {
        let limite = Instant::now() + PLAZO;
        while Instant::now() < limite {
            match self.ws.leer(limite) {
                Ok(Lectura::Texto(t)) => {
                    let v = leer(&t).ok()?;
                    if texto(&v, "type") == tipo {
                        return v.campo("payload").cloned();
                    }
                }
                Ok(Lectura::Cerrado(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
        None
    }
}

/// Un `relay` del cliente crudo hacia `to` con `datos` dados (de relleno: el bróker no los mira).
pub fn relay_crudo(to: &str, ask_id: &str, fase: &str, datos: &[u8]) -> String {
    let v = objeto([
        ("v", Valor::Texto("0.6.0".to_owned())),
        ("type", Valor::Texto("relay".to_owned())),
        (
            "payload",
            objeto([
                ("to", Valor::Texto(to.to_owned())),
                ("ask_id", Valor::Texto(ask_id.to_owned())),
                ("sesion", Valor::Texto(base64url_codificar(&[7u8; 16]))),
                ("fase", Valor::Texto(fase.to_owned())),
                (
                    "suite",
                    Valor::Texto(Suite::ColmenaRele1.identificador().to_owned()),
                ),
                ("datos", Valor::Texto(base64url_codificar(datos))),
            ]),
        ),
    ]);
    escribir(&v).unwrap()
}
