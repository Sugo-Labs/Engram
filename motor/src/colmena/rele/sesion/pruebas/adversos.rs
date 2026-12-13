//! Casos adversos de 7.4 que el oráculo de Node no puede expresar como vectores (topes exactos N y
//! N + 1, contador agotado, registros con forma válida pero fuera de lugar) o que necesitan un
//! extremo hecho a mano con el núcleo Noise. Los expresables como bytes viven en el diferencial
//! (`motor/tests/colmena_rele_diferencial.rs`, sección `escenarios`).

use super::super::carga::escribir_carga;
use super::*;
use crate::cifra::CanalNoise;
use crate::colmena::protocolo::{MAX_CARGA_APRETON, MAX_DOCUMENTO, MAX_REGISTRO};
use crate::colmena::rele::registro::{trocear, RegistroInterno, BYTES_DE_DOCUMENTO_POR_TROZO};
use crate::colmena::rele::suite::mensaje_de_firma;
use crate::colmena::rele::PasoDeAdmision;

/// La carga honrada de `nodo` como firmante `rol` sobre `h`, con el secreto si es el iniciador.
fn carga_de(
    nodo: &Nodo,
    rol: RolNoise,
    h: &[u8; 32],
    secreto: Option<&SecretoDePregunta>,
) -> Vec<u8> {
    let c = carnet(nodo);
    let firma = nodo.clave().firmar(&mensaje_de_firma(rol, h, &c));
    escribir_carga(&c, &firma, secreto).unwrap()
}

fn apreton_con(datos: Vec<u8>, suites: Option<ListaDeSuites>) -> TramaRele {
    trama_con(CuerpoRele::Apreton {
        suites,
        datos: DatosRele::nuevo(datos).unwrap(),
    })
}

fn datos_con(cifrado: Vec<u8>) -> TramaRele {
    trama_con(CuerpoRele::Datos {
        datos: DatosRele::nuevo(cifrado).unwrap(),
    })
}

/// A (sesión real) con un B hecho a mano que contesta con su carga honrada: devuelve la sesión de
/// A con el canal ya abierto y el canal de B para mandarle registros a voluntad.
fn a_frente_a_b_a_mano(e: &mut Escena) -> (SesionRele, CanalNoise) {
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let mut b = apreton_crudo(RolNoise::Respondedor, claves_de_b());
    b.leer(datos_de(&m1).bytes()).unwrap();
    let m2 = b
        .escribir(|h| carga_de(&B, RolNoise::Respondedor, h, None))
        .unwrap();
    let m3 = la_enviada(&e.a_recibe(&mut sa, apreton_con(m2, None), INICIO));
    b.leer(datos_de(&m3).bytes()).unwrap();
    (sa, b.terminar().unwrap().0)
}

/// B (sesión real) frente a un A hecho a mano cuyo mensaje 3 lleva la carga que diga `carga`.
fn b_frente_a_a_a_mano(
    e: &mut Escena,
    carga: impl FnOnce(&[u8; 32]) -> Vec<u8>,
) -> Vec<SalidaDeSesion> {
    let mut a = apreton_crudo(RolNoise::Iniciador, claves_de_a());
    let m1 = a.escribir(|_| Vec::new()).unwrap();
    let (mut sb, s2) = e.responder(
        por_el_broker(apreton_con(m1, Some(ListaDeSuites::admitidas())), &A),
        datos_del_respondedor(),
    );
    a.leer(datos_de(&la_enviada(&s2)).bytes()).unwrap();
    let m3 = a.escribir(carga).unwrap();
    e.b_recibe(&mut sb, apreton_con(m3, None), INICIO)
}

/// Lo que dice un `CIERRE` cifrado que A mandó a B.
fn cierre_leido(canal_b: &mut CanalNoise, t: &TramaRele) -> CodigoDeCierreRele {
    let claro = canal_b.descifrar(datos_de(t).bytes()).unwrap();
    match RegistroInterno::decodificar(&claro).unwrap() {
        RegistroInterno::Cierre { codigo, .. } => codigo,
        RegistroInterno::Trozo { .. } | RegistroInterno::Acuse { .. } => {
            panic!("se esperaba un cierre")
        }
    }
}

fn nada_adoptado(s: &[SalidaDeSesion]) -> bool {
    !s.iter().any(|x| {
        matches!(
            x,
            SalidaDeSesion::Fin(FinDeSesion::Entregada(_)) | SalidaDeSesion::Servida { .. }
        )
    })
}

// ---- Topes exactos (7.4: datos, carga del apretón, registro y documento) ----

#[test]
fn la_carga_del_apreton_en_su_tope_se_lee_y_una_mas_ni_se_lee() {
    // Una carga con forma válida no llega al tope (el carnet ya está acotado a `LIMITE_JWT`): en
    // N bytes la sesión la LEE y falla por la forma; en N + 1 la descarta por tamaño sin leerla.
    // En el cable las dos son `aborto formato` (no existe `aborto demasiado_grande`).
    for (extra, demasiado_grande) in [(0, false), (1, true)] {
        let mut e = Escena::nueva();
        let s = b_frente_a_a_a_mano(&mut e, |_| vec![b' '; MAX_CARGA_APRETON + extra]);
        assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Formato);
        assert_eq!(
            matches!(fallo_local(&s), ErrorRele::DemasiadoGrande(_)),
            demasiado_grande,
            "{s:?}"
        );
        assert!(nada_adoptado(&s));
    }
}

#[test]
fn un_registro_por_encima_del_tope_cierra_con_demasiado_grande() {
    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    // Registro de MAX_REGISTRO + 1 bytes en claro: un TROZO con un byte de más.
    let mut claro = vec![0x01, 0x00];
    claro.resize(MAX_REGISTRO + 1, b' ');
    let s = e.a_recibe(&mut sa, datos_con(canal_b.cifrar(&claro).unwrap()), INICIO);
    assert_eq!(fallo_local(&s), ErrorRele::DemasiadoGrande("registro"));
    assert_eq!(
        cierre_leido(&mut canal_b, &la_enviada(&s)),
        CodigoDeCierreRele::DemasiadoGrande
    );
    assert!(nada_adoptado(&s));
}

#[test]
fn el_documento_en_su_tope_se_adopta_y_uno_mas_se_cierra_sin_adoptar_nada() {
    // N bytes: `{"sparks":[]}` relleno con espacios hasta MAX_DOCUMENTO, en los trozos de `trocear`.
    let mut doc = br#"{"sparks":[]}"#.to_vec();
    doc.resize(MAX_DOCUMENTO, b' ');
    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    let mut ultima = Vec::new();
    for trozo in trocear(&doc).unwrap() {
        let cifrado = canal_b.cifrar(&trozo.codificar().unwrap()).unwrap();
        ultima = e.a_recibe(&mut sa, datos_con(cifrado), INICIO);
    }
    assert!(matches!(
        fin(&ultima),
        Some(FinDeSesion::Entregada(EntregaRecibida {
            sparks_validos: 0,
            ..
        }))
    ));

    // N + 1: el último trozo lleva un byte de más; el reensamblado lo rechaza al añadirlo.
    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    doc.push(b' ');
    let trozos: Vec<&[u8]> = doc.chunks(BYTES_DE_DOCUMENTO_POR_TROZO).collect();
    let total = trozos.len();
    let mut salidas = Vec::new();
    for (i, bytes) in trozos.into_iter().enumerate() {
        let r = RegistroInterno::Trozo {
            fin: i + 1 == total,
            bytes: bytes.to_vec(),
        };
        salidas = e.a_recibe(
            &mut sa,
            datos_con(canal_b.cifrar(&r.codificar().unwrap()).unwrap()),
            INICIO,
        );
        assert!(nada_adoptado(&salidas));
        if sa.terminada() {
            break;
        }
    }
    assert_eq!(
        fallo_local(&salidas),
        ErrorRele::DemasiadoGrande("documento")
    );
    assert_eq!(
        cierre_leido(&mut canal_b, &la_enviada(&salidas)),
        CodigoDeCierreRele::DemasiadoGrande
    );
}

#[test]
fn un_documento_que_no_es_la_forma_se_cierra_con_formato() {
    for doc in [&b"no es json"[..], br#"{"sparks":[],"otra":1}"#, b"\xff"] {
        let mut e = Escena::nueva();
        let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
        let r = RegistroInterno::Trozo {
            fin: true,
            bytes: doc.to_vec(),
        };
        let s = e.a_recibe(
            &mut sa,
            datos_con(canal_b.cifrar(&r.codificar().unwrap()).unwrap()),
            INICIO,
        );
        assert!(nada_adoptado(&s));
        assert!(matches!(fallo_local(&s), ErrorRele::Formato(_)));
        assert_eq!(
            cierre_leido(&mut canal_b, &la_enviada(&s)),
            CodigoDeCierreRele::Formato
        );
    }
}

#[test]
fn un_registro_cifrado_sin_forma_se_cierra_con_formato() {
    // Descifra, pero no es un registro: el canal sigue sano y el aviso es un CIERRE autenticado.
    for claro in [vec![], vec![0x09], vec![0x01], vec![0x02, 0, 0]] {
        let mut e = Escena::nueva();
        let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
        let s = e.a_recibe(&mut sa, datos_con(canal_b.cifrar(&claro).unwrap()), INICIO);
        assert!(
            matches!(fallo_local(&s), ErrorRele::Formato(_)),
            "{claro:?}"
        );
        assert_eq!(
            cierre_leido(&mut canal_b, &la_enviada(&s)),
            CodigoDeCierreRele::Formato
        );
    }
}

#[test]
fn un_acuse_al_iniciador_es_formato_y_un_cierre_del_par_es_fallo() {
    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    let acuse = RegistroInterno::Acuse { sparks_validos: 3 };
    let s = e.a_recibe(
        &mut sa,
        datos_con(canal_b.cifrar(&acuse.codificar().unwrap()).unwrap()),
        INICIO,
    );
    assert!(matches!(fallo_local(&s), ErrorRele::Formato(_)));

    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    let cierre = RegistroInterno::Cierre {
        codigo: CodigoDeCierreRele::Normal,
        motivo: crate::colmena::rele::registro::MotivoDeCierre::nuevo("").unwrap(),
    };
    let s = e.a_recibe(
        &mut sa,
        datos_con(canal_b.cifrar(&cierre.codificar().unwrap()).unwrap()),
        INICIO,
    );
    // Hasta un cierre «normal» antes del documento es fallo: nada se adopta.
    assert_eq!(
        fin(&s),
        Some(FinDeSesion::Fallida(FalloDeSesion::CierreDelPar(
            CodigoDeCierreRele::Normal
        )))
    );
    assert!(enviadas(&s).is_empty());
}

#[test]
fn un_trozo_al_respondedor_es_formato() {
    let mut e = Escena::nueva();
    let (_sa, mut sb, entrega) = e.apreton_completo();
    assert!(servida(&entrega));
    // Un registro que no descifra rompe el canal en los dos sentidos: el aviso va en claro.
    let s = e.b_recibe(&mut sb, datos_con(vec![0; 40]), INICIO);
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Formato);

    // Uno que descifra pero es un TROZO: hace falta el canal de A, así que A va hecho a mano.
    let mut e = Escena::nueva();
    let mut a = apreton_crudo(RolNoise::Iniciador, claves_de_a());
    let m1 = a.escribir(|_| Vec::new()).unwrap();
    let (mut sb, s2) = e.responder(
        por_el_broker(apreton_con(m1, Some(ListaDeSuites::admitidas())), &A),
        datos_del_respondedor(),
    );
    a.leer(datos_de(&la_enviada(&s2)).bytes()).unwrap();
    let m3 = a
        .escribir(|h| {
            carga_de(
                &A,
                RolNoise::Iniciador,
                h,
                Some(&SecretoDePregunta::desde_bytes(T)),
            )
        })
        .unwrap();
    assert!(servida(&e.b_recibe(&mut sb, apreton_con(m3, None), INICIO)));
    let mut canal_a = a.terminar().unwrap().0;
    let trozo = RegistroInterno::Trozo {
        fin: true,
        bytes: b"{}".to_vec(),
    };
    let s = e.b_recibe(
        &mut sb,
        datos_con(canal_a.cifrar(&trozo.codificar().unwrap()).unwrap()),
        INICIO,
    );
    assert!(matches!(fallo_local(&s), ErrorRele::Formato(_)));
    assert!(matches!(la_enviada(&s).cuerpo, CuerpoRele::Datos { .. }));
}

// ---- Otros casos del respondedor ----

#[test]
fn el_respondedor_rechaza_a_un_par_de_otro_tenant() {
    let mut e = Escena::nueva();
    let s = b_frente_a_a_a_mano(&mut e, |h| {
        carga_de(
            &C,
            RolNoise::Iniciador,
            h,
            Some(&SecretoDePregunta::desde_bytes(T)),
        )
    });
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(fallo_local(&s), ErrorRele::Admision(PasoDeAdmision::Tenant));
    assert!(nada_adoptado(&s), "R nunca envía datos a otro tenant");
}

#[test]
fn una_primera_trama_que_no_es_el_mensaje_1_no_se_contesta() {
    let mut e = Escena::nueva();
    let (sb, s) = e.responder(datos_con(vec![1; 40]), datos_del_respondedor());
    assert!(sb.terminada());
    assert!(enviadas(&s).is_empty());
    let (sb, s) = e.responder(
        trama_con(CuerpoRele::Aborto {
            codigo: CodigoDeAborto::Abortado,
            suites: None,
            mensaje: None,
        }),
        datos_del_respondedor(),
    );
    assert!(sb.terminada());
    assert!(enviadas(&s).is_empty());
    assert!(matches!(
        fin(&s),
        Some(FinDeSesion::Fallida(FalloDeSesion::AbortoDelPar { .. }))
    ));
}

#[test]
fn una_trama_de_otra_sesion_o_de_otra_pregunta_es_formato() {
    let mut e = Escena::nueva();
    let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
    let (_sb, s2) = e.responder(m1, datos_del_respondedor());
    let mut m2 = la_enviada(&s2);
    m2.ask_id = AskId::nuevo("00000000-0000-4000-8000-000000000002").unwrap();
    let s = e.a_recibe(&mut sa, m2, INICIO);
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Formato);
    assert!(matches!(fallo_local(&s), ErrorRele::Formato(_)));
}

#[test]
fn datos_antes_de_terminar_el_apreton_es_formato() {
    let mut e = Escena::nueva();
    let (mut sa, _m1) = Escena::abrir(datos_del_iniciador());
    let s = e.a_recibe(&mut sa, datos_con(vec![7; 40]), INICIO);
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Formato);
}

// ---- Entrada hostil ----

#[test]
fn ningun_bit_alterado_de_un_mensaje_entrega_nada_ni_entra_en_panico() {
    // Cada byte de los mensajes 2 y 3 y de los trozos, con un bit cambiado: la sesión termina sin
    // entregar ni servir nada (el mensaje 1 va en claro: lo cubre el caso de la efímera).
    let mut e = Escena::nueva();
    let (mut sa0, m1) = Escena::abrir(datos_del_iniciador());
    let (_sb0, s2) = e.responder(m1.clone(), datos_del_respondedor());
    let m2 = la_enviada(&s2);
    let m3 = la_enviada(&e.a_recibe(&mut sa0, m2.clone(), INICIO));
    let alterar = |t: &TramaRele, i: usize| {
        let mut b = datos_de(t).into_bytes();
        b[i] ^= 0x01 << (i % 8);
        match &t.cuerpo {
            CuerpoRele::Datos { .. } => datos_con(b),
            CuerpoRele::Apreton { .. } | CuerpoRele::Aborto { .. } => apreton_con(b, None),
        }
    };
    let paso = 7;
    for i in (0..datos_de(&m2).bytes().len()).step_by(paso) {
        let (mut sa, _) = Escena::abrir(datos_del_iniciador());
        let s = e.a_recibe(&mut sa, alterar(&m2, i), INICIO);
        assert!(sa.terminada() && nada_adoptado(&s), "mensaje 2, byte {i}");
    }
    for i in (0..datos_de(&m3).bytes().len()).step_by(paso) {
        let (mut sb, _) = e.responder(m1.clone(), datos_del_respondedor());
        let s = e.b_recibe(&mut sb, alterar(&m3, i), INICIO);
        assert!(sb.terminada() && nada_adoptado(&s), "mensaje 3, byte {i}");
    }
    let (_sa, _sb, entrega) = e.apreton_completo();
    let trozo = enviadas(&entrega).remove(0);
    for i in (0..datos_de(&trozo).bytes().len()).step_by(997) {
        let (mut sa, _sb, _) = e.apreton_completo();
        let s = e.a_recibe(&mut sa, alterar(&trozo, i), INICIO);
        assert!(sa.terminada() && nada_adoptado(&s), "trozo, byte {i}");
    }
}

#[test]
fn el_tope_del_documento_se_aplica_al_anadir_cada_trozo_sin_esperar_al_fin() {
    // Trozos llenos SIN fin: en cuanto lo acumulado pasaría de MAX_DOCUMENTO, la sesión corta. Si
    // el tope solo se mirara al llegar el fin, un par podría hacer acumular sin límite.
    let mut e = Escena::nueva();
    let (mut sa, mut canal_b) = a_frente_a_b_a_mano(&mut e);
    let lleno = vec![b' '; BYTES_DE_DOCUMENTO_POR_TROZO];
    let caben = MAX_DOCUMENTO / BYTES_DE_DOCUMENTO_POR_TROZO;
    for i in 0..=caben {
        let r = RegistroInterno::Trozo {
            fin: false,
            bytes: lleno.clone(),
        };
        let s = e.a_recibe(
            &mut sa,
            datos_con(canal_b.cifrar(&r.codificar().unwrap()).unwrap()),
            INICIO,
        );
        if i < caben {
            assert!(s.is_empty(), "trozo {i}");
        } else {
            assert_eq!(fallo_local(&s), ErrorRele::DemasiadoGrande("documento"));
            assert_eq!(
                cierre_leido(&mut canal_b, &la_enviada(&s)),
                CodigoDeCierreRele::DemasiadoGrande
            );
        }
    }
}

// ---- Los de 7.4 que también cubre el diferencial, aquí sin depender de Node ----

#[test]
fn un_secreto_ask_equivocado_no_sirve_nada() {
    let mut e = Escena::nueva();
    let s = b_frente_a_a_a_mano(&mut e, |h| {
        carga_de(
            &A,
            RolNoise::Iniciador,
            h,
            Some(&SecretoDePregunta::desde_bytes([0x5b; 32])),
        )
    });
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(
        fallo_local(&s),
        ErrorRele::Admision(PasoDeAdmision::SecretoAsk)
    );
    assert!(nada_adoptado(&s));
}

#[test]
fn el_owner_de_offers_solo_se_compara_y_la_entrega_es_del_carnet() {
    let mut e = Escena::nueva();
    let mut datos = datos_del_iniciador();
    datos.owner_anunciado = "otro@ejemplo.test".into();
    let (mut sa, m1) = Escena::abrir(datos);
    let (_sb, s2) = e.responder(m1, datos_del_respondedor());
    let s = e.a_recibe(&mut sa, la_enviada(&s2), INICIO);
    assert_eq!(codigo_del_aborto(&la_enviada(&s)), CodigoDeAborto::Abortado);
    assert_eq!(fallo_local(&s), ErrorRele::Admision(PasoDeAdmision::Owner));
}

#[test]
fn un_aborto_en_claro_con_el_canal_abierto_es_fallo_en_los_dos_roles() {
    let aborto = || {
        trama_con(CuerpoRele::Aborto {
            codigo: CodigoDeAborto::Abortado,
            suites: None,
            mensaje: None,
        })
    };
    let esperado = Some(FinDeSesion::Fallida(FalloDeSesion::AbortoDelPar {
        codigo: CodigoDeAborto::Abortado,
        suites: None,
        etapa: Etapa::Transporte,
    }));
    let mut e = Escena::nueva();
    let (mut sa, mut sb, _) = e.apreton_completo();
    assert_eq!(fin(&e.a_recibe(&mut sa, aborto(), INICIO)), esperado);
    assert_eq!(fin(&e.b_recibe(&mut sb, aborto(), INICIO)), esperado);
}
