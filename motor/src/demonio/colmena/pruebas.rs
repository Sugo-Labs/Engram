//! Pruebas del puente con un enlace FALSO: provocan la cola llena, el vencimiento, el hilo caído y
//! la falta de conexión, que con un bróker real serían carreras. El extremo a extremo con dos
//! demonios reales está en `tests/colmena_e2e/demonios.rs`.

use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::colmena::enlace::FalloDeRespuesta;
use crate::colmena::reconexion::{ConfigReconexion, Reconexion};
use crate::colmena::seccion::EntregaDePar;
use crate::json::Valor;

/// Qué hace el enlace falso con una pregunta.
#[derive(Clone)]
enum Modo {
    /// La cola está llena.
    Llena,
    /// Nadie contesta nunca (el presupuesto vence).
    Mudo,
    /// Contesta en el acto.
    Contesta(ResultadoDelAsker),
}

#[derive(Default)]
struct Registro {
    peticiones: Vec<PeticionDePregunta>,
    parado_con: Vec<Duration>,
}

struct Falso {
    modo: Modo,
    caido: Option<String>,
    registro: Arc<Mutex<Registro>>,
    /// Los emisores de los canales de las preguntas mudas, vivos hasta soltar el falso: soltarlos
    /// sería un hilo caído (`Disconnected`), no un vencimiento.
    _mudos: Mutex<Vec<std::sync::mpsc::SyncSender<ResultadoDelAsker>>>,
}

impl Puerta for Falso {
    fn preguntar(&self, peticion: PeticionDePregunta) -> RespuestaEnCurso<ResultadoDelAsker> {
        bloquear(&self.registro).peticiones.push(peticion);
        match &self.modo {
            Modo::Llena => RespuestaEnCurso::fallida(FalloDeRespuesta::ColaLlena),
            Modo::Mudo => {
                let (tx, rx) = sync_channel(1);
                bloquear(&self._mudos).push(tx);
                RespuestaEnCurso::por(rx)
            }
            Modo::Contesta(r) => {
                let (tx, rx) = sync_channel(1);
                tx.send(r.clone()).unwrap();
                RespuestaEnCurso::por(rx)
            }
        }
    }

    fn avalar(&self, _ask_id: &str, _owner: &str) -> RespuestaEnCurso<ResultadoDelAval> {
        RespuestaEnCurso::fallida(FalloDeRespuesta::SinEnlace)
    }

    fn estado(&self) -> EstadoDelEnlace {
        let mut supervisor = Reconexion::nueva(ConfigReconexion::default()).estado();
        supervisor.activada = true;
        supervisor.conectado = true;
        EstadoDelEnlace {
            supervisor,
            carnet: None,
            nodo: None,
            contadores: Default::default(),
            caido: self.caido.clone(),
            terminado: self.caido.is_some(),
        }
    }

    fn parar(self: Box<Self>, plazo: Duration) -> bool {
        bloquear(&self.registro).parado_con.push(plazo);
        true
    }
}

fn config(pares: &[(&str, &str)]) -> Config {
    Config::desde_pares(std::iter::once(("ENGRAM_HIVE", "1")).chain(pares.iter().copied()))
}

fn con_falso(modo: Modo, pares: &[(&str, &str)]) -> (ColmenaDelDemonio, Arc<Mutex<Registro>>) {
    con_falso_caido(modo, None, pares)
}

fn con_falso_caido(
    modo: Modo,
    caido: Option<&str>,
    pares: &[(&str, &str)],
) -> (ColmenaDelDemonio, Arc<Mutex<Registro>>) {
    let registro = Arc::new(Mutex::new(Registro::default()));
    let falso = Falso {
        modo,
        caido: caido.map(str::to_owned),
        registro: Arc::clone(&registro),
        _mudos: Mutex::new(Vec::new()),
    };
    let c = ColmenaDelDemonio::con_fase(
        &config(pares),
        PathBuf::from("no-existe/hive-identity.json"),
        Some(Box::new(falso)),
    );
    (c, registro)
}

fn texto_de(c: &ColmenaDelDemonio) -> (String, String) {
    let p = c.preguntar(&[1.0, 0.0]).expect("recall federado activo");
    let (texto, meta) = p.recoger();
    let estado = meta
        .obtener("estado")
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_owned();
    (texto, estado)
}

#[test]
fn apagada_o_con_el_subgate_a_cero_no_pregunta_nada() {
    let apagada = ColmenaDelDemonio::con_fase(
        &Config::desde_pares([("ENGRAM_HIVE", "0")]),
        PathBuf::from("x"),
        None,
    );
    assert!(apagada.preguntar(&[1.0]).is_none());
    let (sin_pedir, registro) = con_falso(Modo::Mudo, &[("ENGRAM_HIVE_RECALL", "0")]);
    assert!(sin_pedir.preguntar(&[1.0]).is_none());
    // Ni siquiera llegó al enlace: apagar el subgate deja de PEDIR.
    assert!(bloquear(&registro).peticiones.is_empty());
}

/// 5.5: el presupuesto viaja menos el margen, la ventana acotada al 60 % y el tope de 3 Sparks.
#[test]
fn la_peticion_lleva_presupuesto_ventana_y_tope_de_la_especificacion() {
    let (c, registro) = con_falso(
        Modo::Contesta(ResultadoDelAsker {
            resultados: Some(vec![]),
            ms: Some(1.0),
        }),
        &[
            ("ENGRAM_HIVE_RECALL_TIMEOUT_MS", "2000"),
            ("ENGRAM_HIVE_RECALL_OFFERS_MS", "5000"),
        ],
    );
    let _ = texto_de(&c);
    let p = bloquear(&registro).peticiones.remove(0);
    assert_eq!(p.vector, vec![1.0, 0.0]);
    assert_eq!(p.presupuesto, Duration::from_millis(1_850));
    // 60 % de 2000 = 1200, menor que los 5000 pedidos (y 5000 se recorta antes a 10 000 máx.).
    assert_eq!(p.ventana, Duration::from_millis(1_200));
    assert_eq!(p.top_n, Some(3));
}

#[test]
fn una_respuesta_sin_entregas_dice_que_nadie_sabia() {
    let (c, _) = con_falso(
        Modo::Contesta(ResultadoDelAsker {
            resultados: Some(vec![]),
            ms: Some(1.0),
        }),
        &[],
    );
    let (texto, estado) = texto_de(&c);
    assert_eq!(estado, "ok");
    assert!(texto.contains("ningún nodo tenía experiencia"), "{texto}");
}

#[test]
fn una_respuesta_sin_resolver_es_sin_conexion() {
    let (c, _) = con_falso(
        Modo::Contesta(ResultadoDelAsker {
            resultados: None,
            ms: None,
        }),
        &[],
    );
    let (texto, estado) = texto_de(&c);
    assert_eq!(estado, "sin_conexion");
    assert!(texto.contains("sin conexión con el bróker"), "{texto}");
}

/// Sin enlace (sin alta, URL ausente, identidad ilegible o parado) el recall federado existe pero
/// se resuelve en el acto, sin tocar ninguna cola.
#[test]
fn sin_enlace_la_pregunta_se_resuelve_como_sin_conexion_sin_esperar() {
    let c = ColmenaDelDemonio::con_fase(&config(&[]), PathBuf::from("x"), None);
    // Sin cota de reloj: si esperase, el estado sería «timeout» (vence el presupuesto), no
    // «sin_conexion»; el estado ya distingue «resuelto en el acto» de «esperó».
    let (texto, estado) = texto_de(&c);
    assert_eq!(estado, "sin_conexion");
    assert!(texto.contains("sin conexión"), "{texto}");
}

#[test]
fn con_la_cola_llena_es_una_linea_de_error_y_no_un_fallo_del_recall() {
    let (c, _) = con_falso(Modo::Llena, &[]);
    let (texto, estado) = texto_de(&c);
    assert_eq!(estado, "error");
    assert!(
        texto.starts_with("🐝 Colmena: fallo al preguntar ("),
        "{texto}"
    );
    assert!(texto.contains("cola"), "{texto}");
}

/// Vencimiento: nadie contesta; el recall espera EL PRESUPUESTO y ni un milisegundo más.
#[test]
fn si_nadie_contesta_espera_el_presupuesto_entero_y_dice_timeout() {
    let (c, _) = con_falso(Modo::Mudo, &[("ENGRAM_HIVE_RECALL_TIMEOUT_MS", "300")]);
    let inicio = Instant::now();
    let (texto, estado) = texto_de(&c);
    let tardo = inicio.elapsed();
    assert_eq!(estado, "timeout");
    assert_eq!(texto, "🐝 Colmena: sin respuesta en 300 ms");
    assert!(tardo >= Duration::from_millis(290), "{tardo:?}");
    // La cota superior solo caza «espera sin fin» (los emisores mudos siguen vivos, así que sin
    // vencimiento no habría salida): 1,2 s sobre el presupuesto decidían la prueba por la carga.
    assert!(tardo < Duration::from_secs(30), "{tardo:?}");
}

#[test]
fn con_entregas_nuevas_y_sin_corpus_al_que_preguntar_el_fallo_queda_dicho() {
    // Sin demonio detrás (el estado débil está vacío) el dedup no puede consultar el corpus: el
    // fallo se dice en la línea, el recall local no se rompe.
    let entrega = EntregaDePar {
        dueno: Some("b@ejemplo.test".into()),
        par: None,
        ask_id: None,
        sparks: Some(vec![
            crate::json::leer(r#"{"trigger":"t","lesson":"l"}"#).unwrap()
        ]),
    };
    let (c, _) = con_falso(
        Modo::Contesta(ResultadoDelAsker {
            resultados: Some(vec![entrega]),
            ms: Some(1.0),
        }),
        &[],
    );
    let (texto, estado) = texto_de(&c);
    assert_eq!(estado, "error");
    assert!(texto.contains("el demonio se está apagando"), "{texto}");
}

#[test]
fn el_bloque_hive_cuenta_cada_situacion() {
    // Colmena apagada: la forma de Node.
    let apagada = ColmenaDelDemonio::con_fase(
        &Config::desde_pares([("ENGRAM_HIVE", "0")]),
        PathBuf::from("x"),
        None,
    );
    assert_eq!(
        crate::json::escribir(&apagada.bloque_hive()).unwrap(),
        r#"{"enabled":false,"connected":false}"#
    );
    // Activada sin enlace: lo dice y da el motivo.
    let sin = ColmenaDelDemonio::con_fase(&config(&[]), PathBuf::from("x"), None);
    *bloquear(&sin.fase) = Fase::SinEnlace("el nodo no tiene alta: falta su identidad".into());
    let v = sin.bloque_hive();
    assert_eq!(v.campo("enabled"), Some(&Valor::Booleano(true)));
    assert_eq!(v.campo("connected"), Some(&Valor::Booleano(false)));
    assert!(v
        .campo("error")
        .and_then(Valor::como_texto)
        .is_some_and(|e| e.contains("sin alta") || e.contains("no tiene alta")));
    // Con el enlace en marcha es SU instantánea.
    let (en_marcha, _) = con_falso(Modo::Mudo, &[]);
    let v = en_marcha.bloque_hive();
    assert_eq!(v.campo("enabled"), Some(&Valor::Booleano(true)));
    assert_eq!(v.campo("connected"), Some(&Valor::Booleano(true)));
    assert!(v.campo("enlace").is_some());
    assert!(v.campo("error").is_none());
}

/// Hilo muerto: `connected:false` con `error`, y las preguntas se resuelven como error sin
/// colgarse; el recall local no se entera.
#[test]
fn con_el_hilo_caido_el_estado_lo_cuenta_y_las_preguntas_no_esperan() {
    let (c, _) = con_falso_caido(
        Modo::Llena,
        Some("el hilo de la Colmena cayó por un pánico: prueba"),
        &[],
    );
    let v = c.bloque_hive();
    assert_eq!(v.campo("connected"), Some(&Valor::Booleano(false)));
    assert_eq!(
        v.campo("error").and_then(Valor::como_texto),
        Some("el hilo de la Colmena cayó por un pánico: prueba")
    );
    // Sin cota de reloj: esperar daría «timeout», no «error» (ver la prueba del enlace ausente).
    let (_, estado) = texto_de(&c);
    assert_eq!(estado, "error");
    // Se registra UNA vez.
    assert!(c.caida_registrada.load(Ordering::Acquire));
}

#[test]
fn parar_es_una_vez_con_el_plazo_dado_y_deja_el_puente_parado() {
    let (c, registro) = con_falso(Modo::Mudo, &[]);
    assert_eq!(c.detener(Duration::from_secs(2)), Some(true));
    // Parar dos veces no vuelve a parar el enlace.
    assert_eq!(c.detener(Duration::from_secs(2)), None);
    assert_eq!(bloquear(&registro).parado_con, vec![Duration::from_secs(2)]);
    let v = c.bloque_hive();
    assert_eq!(v.campo("enabled"), Some(&Valor::Booleano(true)));
    assert_eq!(v.campo("connected"), Some(&Valor::Booleano(false)));
    // Parado, una pregunta se resuelve sin enlace.
    let (_, estado) = texto_de(&c);
    assert_eq!(estado, "sin_conexion");
}
