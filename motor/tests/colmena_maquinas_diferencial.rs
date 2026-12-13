#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de la máquina de reconexión y del carnet vigente de la colmena
//! (`motor::colmena::{reconexion, carnet}`) contra `HiveDaemon` y `CarnetVigente` REALES de Node.
//! Puente temporal (etapa 5).
//!
//! - `reconexion_como_hive_daemon`: `tests/datos/gen_colmena_reconexion.mjs` maneja el supervisor
//!   real, con todo el exterior simulado, con 122 guiones (diez escritos a mano para los caminos
//!   del contrato y el resto al azar de semilla fija, con cuatro configuraciones de tiempos, con y
//!   sin base) y guarda tras cada paso el `status()`, los efectos hacia fuera EN ORDEN y qué
//!   respuesta se espera. Aquí un mini-conductor ejecuta los mismos guiones sobre la máquina
//!   (traduciendo sus órdenes a los mismos efectos) y compara paso a paso.
//! - `carnet_como_carnet_vigente`: 72 guiones de llamadas a `vigente` con renovador, reloj (que avanza
//!   en cada lectura) y azar inyectados; se compara el resultado, la vida pedida al renovador, las
//!   líneas de registro y el `estado()` serializado.

/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

use engram_motor::almacen::estadisticas::Compartidas;
use engram_motor::colmena::carnet::{
    CarnetObtenido, CarnetVigente, CausaDeFallo, ErrorDeRenovacion, RenovadorDeCarnet, VidaExigida,
};
use engram_motor::colmena::inyeccion::{Azar, Reloj};
use engram_motor::colmena::reconexion::{
    ConfigReconexion, DatosDeConexion, FalloDeResolucion, IdNodo, Orden, Reconexion, Suceso,
};
use engram_motor::json::{escribir, leer, Valor};
use std::path::Path;
use std::time::Duration;

fn cargar(nombre: &str) -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(nombre);
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta {} (ver su generador): {e}", ruta.display()));
    leer(&texto).unwrap()
}

fn lista<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo).and_then(Valor::como_texto).unwrap()
}

fn numero(v: &Valor, campo: &str) -> f64 {
    v.campo(campo).and_then(Valor::como_numero).unwrap()
}

fn booleano(v: &Valor, campo: &str) -> bool {
    v.campo(campo).and_then(Valor::como_booleano).unwrap()
}

/// Texto opcional: `null` o ausente es `None`.
fn texto_opcional(v: &Valor, campo: &str) -> Option<String> {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .map(str::to_string)
}

/// El azar de una lista fija; agotada, `0.5` (igual que el generador).
struct AzarEnLista {
    valores: Vec<f64>,
    siguiente: usize,
}

impl AzarEnLista {
    fn de(v: &Valor) -> Self {
        AzarEnLista {
            valores: lista(v, "azar")
                .iter()
                .map(|x| x.como_numero().unwrap())
                .collect(),
            siguiente: 0,
        }
    }
}

impl Azar for AzarEnLista {
    fn unidad(&mut self) -> f64 {
        let v = self.valores.get(self.siguiente).copied().unwrap_or(0.5);
        self.siguiente += 1;
        v
    }
}

// ── Reconexión ───────────────────────────────────────────────────────────────────────────────

/// Lo que el contador de Sparks de la base simulada responde (se arrastra entre pasos, como la
/// base simulada del generador).
struct BaseSimulada {
    error: Option<String>,
    total: i64,
    team: i64,
}

/// Mini-conductor: lo que en el producto hará el transporte de red. Ejecuta las órdenes de la
/// máquina como los mismos efectos que el generador registra de Node.
struct Conductor {
    maquina: Reconexion,
    azar: AzarEnLista,
    con_bd: bool,
    bd: BaseSimulada,
    nodos: Vec<Valor>,
    pendiente: Option<&'static str>,
    /// Datos del nodo cuya conexión está en vuelo.
    conectando: Option<usize>,
}

impl Conductor {
    /// Aplica el suceso y devuelve los efectos en el formato del generador.
    fn aplicar(&mut self, suceso: Suceso) -> Vec<String> {
        let ordenes = self.maquina.manejar(suceso, &mut self.azar);
        let mut efectos = Vec::new();
        for o in ordenes {
            match o {
                Orden::Registrar(m) => efectos.push(format!("log:{m}")),
                Orden::ResolverConexion => {
                    self.pendiente = Some("resolver");
                    efectos.push("llamar:resolver".into());
                }
                Orden::CrearNodo => {
                    self.pendiente = Some("crear");
                    efectos.push("llamar:crear".into());
                }
                Orden::Conectar => {
                    self.pendiente = Some("conectar");
                    efectos.push("llamar:conectar".into());
                }
                Orden::CerrarNodo(IdNodo(n)) => efectos.push(format!("cerrar:{n}")),
                Orden::ProgramarReintento(d) => {
                    efectos.push(format!("programar:reintento:{}", d.as_millis()));
                }
                Orden::CancelarReintento => efectos.push("cancelar:reintento".into()),
                Orden::ProgramarEstabilidad(d) => {
                    efectos.push(format!("programar:estable:{}", d.as_millis()));
                }
                Orden::CancelarEstabilidad => efectos.push("cancelar:estable".into()),
            }
        }
        efectos
    }

    /// Una operación del guion.
    fn paso(&mut self, op: &Valor) -> Vec<String> {
        let suceso = match texto(op, "op") {
            "arrancar" => Suceso::Arrancar {
                activada: booleano(op, "activada"),
                hay_identidad: booleano(op, "identidad"),
            },
            "detener" => Suceso::Detener,
            "resolver_ok" => {
                self.pendiente = None;
                Suceso::ConexionResuelta {
                    url_del_broker: texto(op, "url").to_string(),
                }
            }
            "resolver_revocada" => {
                self.pendiente = None;
                Suceso::ResolucionFallida(FalloDeResolucion::Revocada)
            }
            "resolver_error" => {
                self.pendiente = None;
                Suceso::ResolucionFallida(FalloDeResolucion::Otro(texto(op, "mensaje").to_string()))
            }
            "crear_ok" => {
                self.pendiente = None;
                self.nodos.push(op.campo("datos").unwrap().clone());
                self.conectando = Some(self.nodos.len());
                Suceso::NodoCreado(IdNodo(self.nodos.len() as u64))
            }
            "crear_error" => {
                self.pendiente = None;
                Suceso::CreacionFallida(texto(op, "mensaje").to_string())
            }
            "conectar_ok" => {
                self.pendiente = None;
                if let Some(f) = op.campo("federados").filter(|f| !f.es_nulo()) {
                    if let Some(e) = f.campo("error").and_then(Valor::como_texto) {
                        self.bd.error = Some(e.to_string());
                    } else {
                        self.bd.error = None;
                        self.bd.total = numero(f, "total") as i64;
                        self.bd.team = numero(f, "team") as i64;
                    }
                }
                let datos = &self.nodos[self.conectando.unwrap() - 1];
                Suceso::ConexionEstablecida(DatosDeConexion {
                    peer_id: texto_opcional(datos, "peer_id"),
                    owner: texto_opcional(datos, "owner"),
                    cripto_de_peers: datos.campo("cripto").and_then(Valor::como_booleano),
                    federados: self.con_bd.then(|| match &self.bd.error {
                        Some(e) => Err(e.clone()),
                        None => Ok(Compartidas {
                            total: self.bd.total,
                            team: self.bd.team,
                            private: self.bd.total - self.bd.team,
                        }),
                    }),
                })
            }
            "conectar_error" => {
                self.pendiente = None;
                Suceso::ConexionFallida(texto(op, "mensaje").to_string())
            }
            "caida" => Suceso::NodoCerrado(IdNodo(numero(op, "nodo") as u64)),
            "vence_reintento" => Suceso::ReintentoVencido,
            "vence_estabilidad" => Suceso::EstabilidadVencida,
            otra => panic!("operación desconocida: {otra}"),
        };
        self.aplicar(suceso)
    }
}

#[test]
fn reconexion_como_hive_daemon() {
    let r = cargar("colmena_reconexion_node.json");
    let escenarios = lista(&r, "escenarios");
    let mut pasos = 0;
    for e in escenarios {
        let nombre = texto(e, "nombre");
        let cfg = e.campo("cfg").unwrap();
        let ms = |c: &str| Duration::from_millis(numero(cfg, c) as u64);
        let mut c = Conductor {
            maquina: Reconexion::nueva(ConfigReconexion {
                base: ms("base"),
                tope: ms("tope"),
                estable: ms("estable"),
            }),
            azar: AzarEnLista::de(e),
            con_bd: booleano(e, "con_bd"),
            bd: BaseSimulada {
                error: None,
                total: 0,
                team: 0,
            },
            nodos: Vec::new(),
            pendiente: None,
            conectando: None,
        };
        for (i, paso) in lista(e, "pasos").iter().enumerate() {
            let op = paso.campo("op").unwrap();
            let que = format!("{nombre}, paso {i} ({})", escribir(op).unwrap());
            let efectos = c.paso(op);
            let esperados: Vec<&str> = lista(paso, "eventos")
                .iter()
                .map(|v| v.como_texto().unwrap())
                .collect();
            assert_eq!(efectos, esperados, "efectos de {que}");
            assert_eq!(
                escribir(&c.maquina.estado().a_json(None)).unwrap(),
                texto(paso, "estado"),
                "status de {que}"
            );
            assert_eq!(
                c.pendiente,
                paso.campo("pendiente")
                    .and_then(Valor::como_texto)
                    .map(|t| match t {
                        "resolver" => "resolver",
                        "crear" => "crear",
                        _ => "conectar",
                    }),
                "respuesta esperada tras {que}"
            );
            pasos += 1;
        }
        assert_eq!(
            c.maquina.sucesos_descartados(),
            0,
            "{nombre}: la máquina descartó sucesos que Node sí atendió"
        );
    }
    eprintln!("{} guiones, {pasos} pasos iguales a Node", escenarios.len());
    assert!(escenarios.len() >= 120 && pasos >= 4000);
}

// ── Carnet ───────────────────────────────────────────────────────────────────────────────────

/// Reloj que avanza `tick` ms en cada lectura (como el del generador).
struct RelojQueAvanza {
    t: i64,
    tick: i64,
}

impl Reloj for RelojQueAvanza {
    fn ahora_ms(&mut self) -> i64 {
        self.t += self.tick;
        self.t
    }
}

/// Renovador simulado: devuelve lo que el guion dice y anota las peticiones y el registro.
struct RenovadorGuionizado {
    resultado: Valor,
    peticiones: Vec<Valor>,
    logs: Vec<String>,
}

impl RenovadorDeCarnet for RenovadorGuionizado {
    fn obtener(&mut self, vida: VidaExigida) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        self.peticiones.push(match vida {
            VidaExigida::Forzar => Valor::Texto("forzar".into()),
            VidaExigida::AlMenos(d) => Valor::Numero(d.as_millis() as f64),
        });
        if let Some(e) = self.resultado.campo("error") {
            return Err(ErrorDeRenovacion {
                causa: if booleano(e, "revocada") {
                    CausaDeFallo::Revocada
                } else {
                    CausaDeFallo::Otra
                },
                mensaje: texto(e, "mensaje").to_string(),
            });
        }
        Ok(CarnetObtenido {
            texto: texto(&self.resultado, "texto").to_string(),
            // `Infinity` no cabe en JSON: el generador lo guarda como la palabra.
            exp_segundos: match self.resultado.campo("exp_segundos") {
                Some(Valor::Texto(t)) if t == "inf" => f64::INFINITY,
                _ => numero(&self.resultado, "exp_segundos"),
            },
        })
    }

    fn registrar(&mut self, linea: &str) {
        self.logs.push(linea.to_string());
    }
}

#[test]
fn carnet_como_carnet_vigente() {
    let r = cargar("colmena_carnet_node.json");
    let escenarios = lista(&r, "escenarios");
    let mut llamadas = 0;
    let mut al_renovador = 0;
    for e in escenarios {
        let mut carnet = CarnetVigente::con_reintentos(
            Duration::from_millis(numero(e, "base") as u64),
            Duration::from_millis(numero(e, "tope") as u64),
        );
        let mut reloj = RelojQueAvanza {
            t: numero(e, "t0") as i64,
            tick: numero(e, "tick") as i64,
        };
        let mut azar = AzarEnLista::de(e);
        for (i, paso) in lista(e, "pasos").iter().enumerate() {
            let op = paso.campo("op").unwrap();
            let que = format!(
                "escenario base {}, paso {i} ({})",
                numero(e, "base"),
                escribir(op).unwrap()
            );
            reloj.t += numero(op, "dt") as i64;
            let forzar = booleano(op, "forzar");
            let vida = if forzar {
                VidaExigida::Forzar
            } else {
                VidaExigida::AlMenos(Duration::from_millis(
                    op.campo("vida")
                        .and_then(Valor::como_numero)
                        .unwrap_or(120_000.0) as u64,
                ))
            };
            let mut renovador = RenovadorGuionizado {
                resultado: op.campo("resultado").unwrap().clone(),
                peticiones: Vec::new(),
                logs: Vec::new(),
            };
            let salida = carnet.vigente(vida, &mut reloj, &mut azar, &mut renovador);
            match (texto(paso, "res"), &salida) {
                ("ok", Ok(v)) => assert_eq!(v, texto(paso, "valor"), "valor de {que}"),
                ("err", Err(er)) => {
                    let esperado = texto(paso, "valor");
                    let propio = if er.mensaje.is_empty() {
                        "Error"
                    } else {
                        &er.mensaje
                    };
                    assert_eq!(propio, esperado, "error de {que}");
                }
                (esperado, otro) => panic!("{que}: Node dio {esperado} y Rust {otro:?}"),
            }
            let esperadas: Option<Vec<Valor>> = paso
                .campo("obtener")
                .and_then(Valor::como_lista)
                .map(<[Valor]>::to_vec);
            assert_eq!(
                (!renovador.peticiones.is_empty()).then_some(renovador.peticiones.clone()),
                esperadas,
                "peticiones al renovador de {que}"
            );
            if !renovador.peticiones.is_empty() {
                al_renovador += 1;
            }
            let logs: Vec<String> = lista(paso, "logs")
                .iter()
                .map(|v| textos::a_texto_de_rust(v.como_texto().unwrap()))
                .collect();
            assert_eq!(renovador.logs, logs, "registro de {que}");
            assert_eq!(
                escribir(&carnet.estado(&mut reloj).a_json()).unwrap(),
                textos::a_texto_de_rust(texto(paso, "estado")),
                "estado de {que}"
            );
            llamadas += 1;
        }
    }
    eprintln!("{llamadas} llamadas a vigente iguales a Node ({al_renovador} fueron al renovador)");
    assert!(llamadas >= 2800 && al_renovador >= 1000);
}
