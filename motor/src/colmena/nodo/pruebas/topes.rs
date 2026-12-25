//! Los topes del nodo (5.2: 64 sesiones, 8 por par, 256 preparados, 256 tratos) y la memoria que
//! los acota: preparados con su caducidad, `probe` hostiles, emparejados que no llegan y tratos de
//! aval. Todo tope que se alcanza deja contador y respuesta explícita: nada falla en silencio.

use super::*;
use crate::colmena::rele::sesion::pruebas::{datos_del_iniciador, Escena};
use crate::colmena::rele::sesion::DatosDelIniciador;
use crate::colmena::rele::trama::{AskId, IdDePar, SesionId};

use super::super::tratos::Tratos;

/// El `probe` de la pregunta `ask_id` con el vector y la etiqueta de las pruebas.
pub(super) fn probe(ask_id: &str) -> Entrada {
    let q = Valor::Lista(
        VECTOR
            .iter()
            .map(|x| Valor::Numero(f64::from(*x)))
            .collect(),
    );
    let p = objeto([
        ("ask_id", Valor::Texto(ask_id.to_owned())),
        ("q_embedding", q),
        ("embedder_id", Valor::Texto(EMBEDDER.to_owned())),
        ("ask_tag", Valor::Texto(etiqueta_de_prueba())),
    ]);
    del_broker(Sobre::nuevo(TipoMensaje::Probe, p, None))
}

/// B a solas, saludado y con los tres Sparks, que ya preparó candidatos para `ASK_ID`.
fn b_preparado() -> Red {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(0, probe(ASK_ID));
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 1);
    r
}

/// El mensaje 1 de una sesión nueva (`k`) de ASK_ID tal como lo entregaría el bróker de parte de
/// `par`: es un apretón válido (A lo escribió de verdad), así que B llega a abrir la sesión.
fn apreton_de(par: &str, k: u8) -> Entrada {
    apreton_de_pregunta(par, k, ASK_ID)
}

/// Como [`apreton_de`] pero para la pregunta `ask_id` (los lotes se buscan por ese identificador).
pub(super) fn apreton_de_pregunta(par: &str, k: u8, ask_id: &str) -> Entrada {
    let datos = DatosDelIniciador {
        sesion: SesionId::desde_bytes([k; 16]),
        ..datos_del_iniciador()
    };
    let (_, m1) = Escena::abrir(datos);
    let trama = TramaRele {
        par: IdDePar::nuevo(par).unwrap(),
        ask_id: AskId::nuevo(ask_id).unwrap(),
        ..m1
    };
    del_broker(relay_de(&trama))
}

pub(super) fn abortos_en_claro(r: &Red, codigo: &str) -> usize {
    r.enviadas
        .iter()
        .filter(|(_, s)| {
            texto_de(&s.payload, "fase") == "aborto" && texto_de(&s.payload, "code") == codigo
        })
        .count()
}

#[test]
fn ocho_sesiones_por_par_y_la_novena_recibe_aborto_ocupado() {
    let mut r = b_preparado();
    for k in 1..=8 {
        r.dar(0, apreton_de("peer-x", k));
    }
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 8);
    assert_eq!(r.cuenta(0, Cuenta::SesionesOcupadas), 0);
    r.dar(0, apreton_de("peer-x", 9));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 8);
    assert_eq!(r.cuenta(0, Cuenta::SesionesOcupadas), 1);
    assert_eq!(abortos_en_claro(&r, "ocupado"), 1);
    // Otro par sigue teniendo sitio: el tope por par no es el total.
    r.dar(0, apreton_de("peer-y", 10));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 9);
}

#[test]
fn con_64_sesiones_vivas_la_65_recibe_aborto_ocupado() {
    let mut r = b_preparado();
    let mut k = 1u8;
    for par in 0..8 {
        for _ in 0..8 {
            r.dar(0, apreton_de(&format!("peer-{par}"), k));
            k += 1;
        }
    }
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 64);
    r.dar(0, apreton_de("peer-nuevo", k));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 64);
    assert_eq!(r.cuenta(0, Cuenta::SesionesOcupadas), 1);
    assert_eq!(abortos_en_claro(&r, "ocupado"), 1);
}

#[test]
fn una_sesion_que_vence_libera_su_sitio() {
    let mut r = b_preparado();
    for k in 1..=8 {
        r.dar(0, apreton_de("peer-x", k));
    }
    // Sin mensaje 3 en el plazo del apretón (10 s) las sesiones se dan por fallidas y se van.
    r.avanzar(10_000);
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 0);
    assert_eq!(r.cuenta(0, Cuenta::SesionesAbortadas), 8);
    r.dar(0, apreton_de("peer-x", 20));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 1);
}

#[test]
fn sin_azar_el_respondedor_aborta_en_claro_y_no_abre_sesion() {
    let mut r = b_preparado();
    r.bancos[0].azar.agotado = true;
    r.dar(0, apreton_de("peer-x", 1));
    assert_eq!(r.eventos(0, "respuesta_sin_azar"), 1);
    assert_eq!(abortos_en_claro(&r, "abortado"), 1);
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 0);
}

#[test]
fn con_256_preparados_el_257_recibe_tengo_false_y_se_cuenta() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    for k in 0..256 {
        // El límite de ritmo admite 64 por ventana de 10 s: se espacian para llegar al tope de
        // preparados (que viven 60 s) sin tropezar con él.
        if k % 64 == 0 && k > 0 {
            r.avanzar(10_000);
        }
        r.dar(0, probe(&ask_de(k)));
    }
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 256);
    assert_eq!(r.cuenta(0, Cuenta::ProbesLimitados), 0);
    r.avanzar(10_000);
    assert_eq!(r.cuenta(0, Cuenta::ProbesSinSitio), 0);
    r.dar(0, probe(&ask_de(256)));
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 256);
    assert_eq!(r.cuenta(0, Cuenta::ProbesSinSitio), 1);
    let (_, ultimo) = r.matches.last().unwrap();
    assert_eq!(texto_de(&ultimo.payload, "ask_id"), ask_de(256));
    assert_eq!(
        ultimo.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(false)
    );
}

#[test]
fn una_rafaga_de_probes_se_raciona_y_la_ventana_se_recupera() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    for k in 0..70 {
        r.dar(0, probe(&ask_de(k)));
    }
    // Los 64 primeros se emparejan; los 6 que sobran se contestan «no tengo» sin llamar al
    // anfitrión y se cuentan.
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 64);
    assert_eq!(r.cuenta(0, Cuenta::ProbesLimitados), 6);
    let (_, ultimo) = r.matches.last().unwrap();
    assert_eq!(texto_de(&ultimo.payload, "ask_id"), ask_de(69));
    assert_eq!(
        ultimo.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(false)
    );
    // La ventana es deslizante: pasados 10 s vuelven a admitirse.
    r.avanzar(10_000);
    r.dar(0, probe(&ask_de(70)));
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 65);
    assert_eq!(r.cuenta(0, Cuenta::ProbesLimitados), 6);
}

#[test]
fn los_preparados_caducan_a_los_60_s_y_liberan_sitio() {
    let mut r = b_preparado();
    r.avanzar(59_999);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 1);
    r.avanzar(1);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 0);
    // Con el lote caducado, un apretón de esa pregunta recibe `caducada`.
    r.dar(0, apreton_de("peer-x", 1));
    assert_eq!(r.cuenta(0, Cuenta::SesionesCaducadas), 1);
    assert_eq!(abortos_en_claro(&r, "caducada"), 1);
}

#[test]
fn un_probe_sin_ask_id_valido_se_cuenta_y_no_se_contesta() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(
        0,
        del_broker(Sobre::nuevo(TipoMensaje::Probe, objeto([]), None)),
    );
    assert_eq!(r.cuenta(0, Cuenta::ProbesMalformados), 1);
    assert!(r.matches.is_empty());
}

#[test]
fn un_probe_con_vector_malo_se_contesta_tengo_false_y_se_cuenta() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    let p = objeto([
        ("ask_id", Valor::Texto(ask_de(1))),
        ("q_embedding", Valor::Texto("no es una lista".to_owned())),
        ("ask_tag", Valor::Texto(etiqueta_de_prueba())),
    ]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::Probe, p, None)));
    assert_eq!(r.cuenta(0, Cuenta::ProbesMalformados), 1);
    assert_eq!(r.matches.len(), 1);
    assert!(
        r.vectores.is_empty(),
        "no se empareja contra un vector ilegible"
    );
}

#[test]
fn un_ask_tag_que_no_es_una_etiqueta_se_trata_como_probe_malformado() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    let q = Valor::Lista(vec![Valor::Numero(1.0)]);
    let p = objeto([
        ("ask_id", Valor::Texto(ask_de(1))),
        ("q_embedding", q),
        ("ask_tag", Valor::Texto("corto".to_owned())),
    ]);
    r.dar(0, del_broker(Sobre::nuevo(TipoMensaje::Probe, p, None)));
    assert_eq!(r.cuenta(0, Cuenta::ProbesMalformados), 1);
    assert_eq!(r.cuenta(0, Cuenta::ProbesSinTag), 0);
    assert!(r.vectores.is_empty());
}

#[test]
fn un_probe_repetido_no_empareja_otra_vez() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(0, probe(&ask_de(1)));
    r.dar(0, probe(&ask_de(1)));
    assert_eq!(r.cuenta(0, Cuenta::ProbesRepetidos), 1);
    assert_eq!(r.vectores.len(), 1);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 1);
}

#[test]
fn el_probe_se_empareja_con_el_vector_que_llego() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(0, probe(&ask_de(1)));
    assert_eq!(r.vectores, vec![(0, VECTOR.to_vec())]);
    assert_eq!(r.eventos(0, "probe"), 1);
}

#[test]
fn un_emparejado_que_nadie_espera_se_cuenta() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    r.dar(
        0,
        Entrada::Emparejado {
            ask_id: ask_de(5),
            resultado: Ok(sparks()),
        },
    );
    assert_eq!(r.cuenta(0, Cuenta::EmparejadosHuerfanos), 1);
    assert!(r.matches.is_empty());
}

#[test]
fn si_el_almacen_falla_se_contesta_tengo_false_y_queda_rastro() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    r.bancos[0].almacen = Err("base bloqueada".to_owned());
    r.dar(0, probe(&ask_de(1)));
    let (_, m) = &r.matches[0];
    assert_eq!(
        m.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(false)
    );
    assert_eq!(r.eventos(0, "match_local_failed"), 1);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 0);
}

#[test]
fn sin_candidatos_se_contesta_tengo_false_y_no_se_prepara_nada() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    r.dar(0, probe(&ask_de(1)));
    let (_, m) = &r.matches[0];
    assert_eq!(
        m.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(false)
    );
    assert_eq!(
        m.payload.campo("best_sim").and_then(Valor::como_numero),
        Some(0.0)
    );
    assert_eq!(r.eventos(0, "match_local_failed"), 0);
    assert_eq!(r.bancos[0].nucleo.instantanea().preparados, 0);
}

#[test]
fn el_match_dice_cuantos_y_la_mejor_similitud_sin_contenido() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    r.dar(0, probe(&ask_de(1)));
    let (_, m) = &r.matches[0];
    assert_eq!(
        m.payload.campo("tengo").and_then(Valor::como_booleano),
        Some(true)
    );
    assert_eq!(m.payload.campo("n").and_then(Valor::como_numero), Some(3.0));
    assert_eq!(
        m.payload.campo("best_sim").and_then(Valor::como_numero),
        Some(0.9375)
    );
}

#[test]
fn la_desconexion_abandona_lo_preparado_y_las_sesiones() {
    let mut r = b_preparado();
    r.dar(0, apreton_de("peer-x", 1));
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_respondedoras, 1);
    r.dar(0, Entrada::Desconectado);
    let s = r.bancos[0].nucleo.instantanea();
    assert_eq!((s.sesiones_respondedoras, s.preparados), (0, 0));
    assert_eq!(r.eventos(0, "sesiones_abandonadas"), 1);
}

#[test]
fn sin_azar_ni_pregunta_en_curso_no_hay_vencimientos() {
    let r = Red::conectada(&[&B], Modo::Honesto, &[0]);
    assert_eq!(r.bancos[0].nucleo.proximo_vencimiento(), None);
}

#[test]
fn el_proximo_vencimiento_incluye_la_ventana_de_la_pregunta_y_la_vida_de_las_sesiones() {
    // Nadie contesta: solo vive la pregunta y manda el cierre de su ventana.
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    r.mudos.insert(1);
    r.preguntar(0, 1, 30_000, 90_000);
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 30_000)
    );
    // Con la audiencia contestada la ventana ya cerró; queda la sesión abierta y manda su vida
    // (60 s), que cae antes del presupuesto de la pregunta.
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    r.preguntar(0, 1, 30_000, 90_000);
    assert_eq!(
        r.bancos[0].nucleo.proximo_vencimiento(),
        Some(INICIO.monotono_ms + 60_000)
    );
}

#[test]
fn con_ocho_sesiones_abiertas_a_un_par_la_novena_oferta_no_abre_sesion() {
    let mut r = Red::conectada(&[&A, &B], Modo::Retiene, &[1]);
    for k in 0..8 {
        r.preguntar(0, k, 60_000, 90_000);
    }
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_iniciadoras, 8);
    assert!(r.respuestas.is_empty());
    r.preguntar(0, 8, 60_000, 90_000);
    assert_eq!(r.cuenta(0, Cuenta::SesionesNoAbiertas), 1);
    assert_eq!(r.eventos(0, "oferta_sin_sitio"), 1);
    assert_eq!(r.bancos[0].nucleo.instantanea().sesiones_iniciadoras, 8);
    // La pregunta que no pudo abrir sesión se resuelve vacía; las otras siguen esperando.
    assert_eq!(r.respuestas.len(), 1);
    assert_eq!(r.respuestas[0].1, IdDeRespuesta(8));
    assert_eq!(r.respuestas[0].2.resultados, Some(Vec::new()));
}

#[test]
fn los_contadores_se_vuelcan_con_su_desglose_por_motivo() {
    let mut r = Red::conectada(&[&B], Modo::Honesto, &[]);
    let basura = Sobre::nuevo(TipoMensaje::Relay, objeto([]), None);
    r.dar(0, del_broker(basura));
    let j = r.bancos[0].nucleo.contadores().a_json();
    let d = j.campo("tramas_descartadas").unwrap();
    assert_eq!(d.campo("total").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(
        d.campo("motivos")
            .and_then(|m| m.campo("falta_campo"))
            .and_then(Valor::como_numero),
        Some(1.0)
    );
}

// ---------------------------------------------------------------------------------------------
// Tratos de aval
// ---------------------------------------------------------------------------------------------

#[test]
fn con_256_tratos_el_siguiente_expulsa_al_mas_antiguo() {
    let mut t = Tratos::default();
    for k in 0..256 {
        assert!(!t.recordar(&ask_de(k), "dueno", 3, 1_000), "cabe");
    }
    assert_eq!(t.len(), 256);
    assert!(t.recordar(&ask_de(256), "dueno", 3, 1_000), "expulsa uno");
    assert_eq!(t.len(), 256);
    // El más antiguo ya no se puede avalar; el último, sí.
    assert_eq!(
        t.avalar(&ask_de(0), "dueno", 1_000).0,
        ResultadoDelAval::FueraDeVentana
    );
    assert_eq!(
        t.avalar(&ask_de(256), "dueno", 1_000).0,
        ResultadoDelAval::Avalado { n: 3 }
    );
}

#[test]
fn un_trato_se_avala_una_vez_y_caduca_a_los_5_minutos() {
    let mut t = Tratos::default();
    t.recordar("p", "dueno", 2, 0);
    assert_eq!(
        t.avalar("p", "dueno", 299_999).0,
        ResultadoDelAval::Avalado { n: 2 }
    );
    assert_eq!(
        t.avalar("p", "dueno", 299_999).0,
        ResultadoDelAval::YaAvalado
    );
    t.recordar("q", "dueno", 2, 0);
    assert_eq!(
        t.avalar("q", "dueno", 300_000).0,
        ResultadoDelAval::FueraDeVentana
    );
    assert_eq!(t.len(), 0, "la poda olvida lo vencido");
}

#[test]
fn recordar_dos_veces_lo_mismo_no_duplica_ni_permite_avalar_dos_veces() {
    let mut t = Tratos::default();
    t.recordar("p", "dueno", 2, 0);
    assert_eq!(
        t.avalar("p", "dueno", 1).0,
        ResultadoDelAval::Avalado { n: 2 }
    );
    assert!(!t.recordar("p", "dueno", 3, 2));
    assert_eq!(t.len(), 1);
    assert_eq!(t.avalar("p", "dueno", 3).0, ResultadoDelAval::YaAvalado);
}

#[test]
fn se_avala_con_el_nombre_ensenado_y_al_broker_va_el_del_carnet() {
    let crudo = "ana\u{200b}@ejemplo.test";
    let mut t = Tratos::default();
    t.recordar("p", crudo, 2, 0);
    assert_eq!(
        t.avalar("p", "ana@ejemplo.test", 1),
        (ResultadoDelAval::Avalado { n: 2 }, Some(crudo.to_owned()))
    );
    // Dos dueños que se enseñan igual: no se adivina a cuál.
    t.recordar("q", crudo, 2, 0);
    t.recordar("q", "ana\u{feff}@ejemplo.test", 2, 0);
    assert_eq!(
        t.avalar("q", "ana@ejemplo.test", 1),
        (ResultadoDelAval::FueraDeVentana, None)
    );
}
