//! Pruebas de la trama `relay` y del `relay_error` (3.2 y 3.3 de la especificación).

use super::*;
use crate::colmena::protocolo::leer_sobre;
use crate::json::leer;

const SUITE_1: &str = "colmena-rele/1:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519";
const ASK: &str = "00000000-0000-4000-8000-000000000001";
/// Los bytes `00..0f` en base64url sin relleno.
const SESION: &str = "AAECAwQFBgcICQoLDA0ODw";

fn sesion() -> SesionId {
    let mut b = [0u8; 16];
    for (i, x) in b.iter_mut().enumerate() {
        *x = u8::try_from(i).unwrap();
    }
    SesionId::desde_bytes(b)
}

fn trama(cuerpo: CuerpoRele) -> TramaRele {
    TramaRele {
        par: IdDePar::nuevo("peer-b").unwrap(),
        ask_id: AskId::nuevo(ASK).unwrap(),
        sesion: sesion(),
        suite: NombreDeSuite::nuevo(SUITE_1).unwrap(),
        cuerpo,
    }
}

fn lista(ts: &[&str]) -> ListaDeSuites {
    ListaDeSuites::nueva(
        ts.iter()
            .map(|t| NombreDeSuite::nuevo(t).unwrap())
            .collect(),
    )
    .unwrap()
}

/// Una trama bróker a nodo escrita a mano, con `campos_extra` ya con su coma delante.
fn entrante(fase: &str, extra: &str) -> String {
    format!(
        r#"{{"v":"0.6.0","type":"relay","payload":{{"to":"yo","from":"peer-b","ask_id":"{ASK}","sesion":"{SESION}","fase":"{fase}","suite":"{SUITE_1}"{extra}}}}}"#
    )
}

fn leer_trama(texto: &str) -> Result<TramaRele, ErrorTrama> {
    TramaRele::desde_sobre(&leer_sobre(texto).unwrap(), texto.len())
}

// --- tipos acotados -------------------------------------------------------------------

#[test]
fn la_sesion_es_la_forma_canonica_de_22_caracteres() {
    assert_eq!(sesion().a_texto(), SESION);
    assert_eq!(SesionId::desde_texto(SESION).unwrap(), sesion());
    assert_eq!(
        SesionId::desde_texto("AAAAAAAAAAAAAAAAAAAAAA")
            .unwrap()
            .bytes(),
        &[0u8; 16]
    );
    // Un carácter menos o más, relleno y alfabeto estándar: todo fuera.
    for malo in [
        "",
        "AAECAwQFBgcICQoLDA0OD",
        "AAECAwQFBgcICQoLDA0ODwA",
        "AAECAwQFBgcICQoLDA0ODw==",
        "AAECAwQFBgcICQoLDA0O+w",
        "AAECAwQFBgcICQoLDA0O/w",
    ] {
        assert!(SesionId::desde_texto(malo).is_err(), "{malo:?}");
    }
    // 22 caracteres cuyo último símbolo deja bits sobrantes distintos de cero: no canónico.
    assert_eq!(
        SesionId::desde_texto("AAECAwQFBgcICQoLDA0ODx"),
        Err(ErrorTrama::Base64(campos::SESION))
    );
}

#[test]
fn ask_id_en_sus_bordes() {
    assert!(AskId::nuevo("a").is_ok());
    assert!(AskId::nuevo(&"a".repeat(MAX_ASK_ID)).is_ok());
    assert_eq!(
        AskId::nuevo(""),
        Err(ErrorTrama::CampoFueraDeRango(campos::ASK_ID))
    );
    assert_eq!(
        AskId::nuevo(&"a".repeat(MAX_ASK_ID + 1)),
        Err(ErrorTrama::CampoFueraDeRango(campos::ASK_ID))
    );
    // Son BYTES, no caracteres: 65 letras de dos bytes pasan de 128.
    assert!(AskId::nuevo(&"ñ".repeat(64)).is_ok());
    assert!(AskId::nuevo(&"ñ".repeat(65)).is_err());
}

#[test]
fn id_de_par_y_mensaje_en_sus_bordes() {
    assert!(IdDePar::nuevo(&"p".repeat(MAX_ID_DE_PAR)).is_ok());
    assert!(IdDePar::nuevo("").is_err());
    assert!(IdDePar::nuevo(&"p".repeat(MAX_ID_DE_PAR + 1)).is_err());
    assert!(MensajeDeFallo::nuevo("").is_ok());
    assert!(MensajeDeFallo::nuevo(&"m".repeat(MAX_BYTES_DE_MENSAJE)).is_ok());
    assert!(MensajeDeFallo::nuevo(&"m".repeat(MAX_BYTES_DE_MENSAJE + 1)).is_err());
}

#[test]
fn datos_en_sus_bordes_exactos() {
    assert!(DatosRele::nuevo(vec![]).is_err());
    assert!(DatosRele::nuevo(vec![0]).is_ok());
    assert!(DatosRele::nuevo(vec![0; MAX_DATOS_RELE]).is_ok());
    assert_eq!(
        DatosRele::nuevo(vec![0; MAX_DATOS_RELE + 1]),
        Err(ErrorTrama::CampoFueraDeRango(campos::DATOS))
    );
    // Mismos bordes pasando por el texto del cable.
    assert!(DatosRele::desde_texto(&base64url_codificar(&vec![7; MAX_DATOS_RELE])).is_ok());
    assert!(DatosRele::desde_texto(&base64url_codificar(&vec![7; MAX_DATOS_RELE + 1])).is_err());
    assert_eq!(
        DatosRele::desde_texto(""),
        Err(ErrorTrama::CampoFueraDeRango(campos::DATOS))
    );
    assert_eq!(
        DatosRele::desde_texto("3q2+7w=="),
        Err(ErrorTrama::Base64(campos::DATOS))
    );
    assert_eq!(
        DatosRele::desde_texto("3q2-7w").unwrap().bytes(),
        &[0xde, 0xad, 0xbe, 0xef]
    );
}

// --- codificar ------------------------------------------------------------------------

#[test]
fn el_apreton_sale_con_el_orden_y_el_texto_de_la_especificacion() {
    let t = trama(CuerpoRele::Apreton {
        suites: Some(lista(&[SUITE_1])),
        datos: DatosRele::nuevo(vec![0xde, 0xad, 0xbe, 0xef]).unwrap(),
    });
    assert_eq!(
        t.codificar().unwrap(),
        format!(
            r#"{{"v":"0.6.0","type":"relay","payload":{{"to":"peer-b","ask_id":"{ASK}","sesion":"{SESION}","fase":"apreton","suite":"{SUITE_1}","suites":["{SUITE_1}"],"datos":"3q2-7w"}}}}"#
        )
    );
    let sin_suites = trama(CuerpoRele::Apreton {
        suites: None,
        datos: DatosRele::nuevo(vec![1]).unwrap(),
    });
    assert!(!sin_suites.codificar().unwrap().contains("suites"));
}

#[test]
fn datos_y_aborto_salen_con_el_texto_de_la_especificacion() {
    let d = trama(CuerpoRele::Datos {
        datos: DatosRele::nuevo(vec![0xde, 0xad, 0xbe, 0xef]).unwrap(),
    });
    assert_eq!(
        d.codificar().unwrap(),
        format!(
            r#"{{"v":"0.6.0","type":"relay","payload":{{"to":"peer-b","ask_id":"{ASK}","sesion":"{SESION}","fase":"datos","suite":"{SUITE_1}","datos":"3q2-7w"}}}}"#
        )
    );
    let a = trama(CuerpoRele::Aborto {
        codigo: CodigoDeAborto::CarnetCaducado,
        suites: None,
        mensaje: Some(MensajeDeFallo::nuevo("tarde").unwrap()),
    });
    assert_eq!(
        a.codificar().unwrap(),
        format!(
            r#"{{"v":"0.6.0","type":"relay","payload":{{"to":"peer-b","ask_id":"{ASK}","sesion":"{SESION}","fase":"aborto","suite":"{SUITE_1}","code":"carnet_caducado","message":"tarde"}}}}"#
        )
    );
    let s = trama(CuerpoRele::Aborto {
        codigo: CodigoDeAborto::SuiteDesconocida,
        suites: Some(lista(&[SUITE_1])),
        mensaje: None,
    });
    assert!(s.codificar().unwrap().ends_with(&format!(
        r#""suites":["{SUITE_1}"],"code":"suite_desconocida"}}}}"#
    )));
}

#[test]
fn no_se_escribe_un_aborto_con_suites_de_mas_ni_de_menos() {
    for (codigo, suites) in [
        (CodigoDeAborto::SuiteDesconocida, None),
        (CodigoDeAborto::Formato, Some(lista(&[SUITE_1]))),
    ] {
        let t = trama(CuerpoRele::Aborto {
            codigo,
            suites,
            mensaje: None,
        });
        assert_eq!(
            t.codificar(),
            Err(ErrorTrama::CampoNoPermitido(campos::SUITES))
        );
    }
}

#[test]
fn la_trama_de_datos_maximos_cabe_en_el_tope_del_cable() {
    let t = trama(CuerpoRele::Datos {
        datos: DatosRele::nuevo(vec![0xff; MAX_DATOS_RELE]).unwrap(),
    });
    let texto = t.codificar().unwrap();
    assert!(texto.len() <= TOPE_TRAMA_RELE);
}

#[test]
fn los_codigos_y_las_fases_tienen_los_nombres_de_la_especificacion() {
    assert_eq!(
        CodigoDeAborto::TODOS.map(CodigoDeAborto::como_texto),
        [
            "suite_desconocida",
            "degradacion",
            "carnet_caducado",
            "abortado",
            "ocupado",
            "caducada",
            "formato"
        ]
    );
    assert_eq!(
        CodigoErrorRelay::TODOS.map(CodigoErrorRelay::como_texto),
        [
            "no_peer",
            "no_autorizado",
            "sesion_desconocida",
            "demasiado_grande",
            "cuota",
            "saturado",
            "par_desconectado",
            "mal_formado"
        ]
    );
    assert_eq!(
        FaseRele::TODAS.map(FaseRele::como_texto),
        ["apreton", "datos", "aborto"]
    );
    for c in CodigoDeAborto::TODOS {
        assert_eq!(CodigoDeAborto::desde_texto(c.como_texto()), Some(c));
    }
    for c in CodigoErrorRelay::TODOS {
        assert_eq!(CodigoErrorRelay::desde_texto(c.como_texto()), Some(c));
    }
    assert_eq!(CodigoDeAborto::desde_texto("Formato"), None);
    assert_eq!(FaseRele::desde_texto("APRETON"), None);
}

// --- leer -----------------------------------------------------------------------------

/// Ida y vuelta: lo que sale hacia el bróker, leído como lo que llega del bróker (el bróker
/// cambia `to` por `from`).
#[test]
fn ida_y_vuelta_de_cada_fase() {
    let casos = [
        CuerpoRele::Apreton {
            suites: Some(lista(&[SUITE_1, "otra"])),
            datos: DatosRele::nuevo(vec![9; 32]).unwrap(),
        },
        CuerpoRele::Apreton {
            suites: None,
            datos: DatosRele::nuevo(vec![9; 100]).unwrap(),
        },
        CuerpoRele::Datos {
            datos: DatosRele::nuevo(vec![1, 2, 3]).unwrap(),
        },
        CuerpoRele::Aborto {
            codigo: CodigoDeAborto::SuiteDesconocida,
            suites: Some(lista(&[SUITE_1])),
            mensaje: Some(MensajeDeFallo::nuevo("m").unwrap()),
        },
        CuerpoRele::Aborto {
            codigo: CodigoDeAborto::Caducada,
            suites: None,
            mensaje: None,
        },
    ];
    for cuerpo in casos {
        let original = trama(cuerpo);
        let texto = original
            .codificar()
            .unwrap()
            .replace(r#""to":"#, r#""from":"#);
        assert_eq!(leer_trama(&texto).unwrap(), original, "{texto}");
    }
}

#[test]
fn lee_las_tramas_escritas_a_mano() {
    let t = leer_trama(&entrante("datos", r#","datos":"3q2-7w""#)).unwrap();
    assert_eq!(t.par.como_texto(), "peer-b");
    assert_eq!(t.fase(), FaseRele::Datos);
    assert_eq!(t.sesion, sesion());
    let a = leer_trama(&entrante("aborto", r#","code":"degradacion""#)).unwrap();
    assert_eq!(
        a.cuerpo,
        CuerpoRele::Aborto {
            codigo: CodigoDeAborto::Degradacion,
            suites: None,
            mensaje: None
        }
    );
    // Un campo desconocido se ignora (contrato aditivo).
    assert!(leer_trama(&entrante("datos", r#","datos":"3q2-7w","futuro":1"#)).is_ok());
}

#[test]
fn el_tope_de_la_trama_se_aplica_en_su_borde_exacto() {
    let texto = entrante("datos", r#","datos":"3q2-7w""#);
    let sobre = leer_sobre(&texto).unwrap();
    assert!(TramaRele::desde_sobre(&sobre, TOPE_TRAMA_RELE).is_ok());
    assert_eq!(
        TramaRele::desde_sobre(&sobre, TOPE_TRAMA_RELE + 1),
        Err(ErrorTrama::TramaDemasiadoGrande {
            bytes: TOPE_TRAMA_RELE + 1
        })
    );
}

#[test]
fn datos_ask_id_y_mensaje_en_los_bordes_del_cable() {
    let con_datos = |n: usize| {
        entrante(
            "datos",
            &format!(r#","datos":"{}""#, base64url_codificar(&vec![5; n])),
        )
    };
    assert!(leer_trama(&con_datos(MAX_DATOS_RELE)).is_ok());
    assert_eq!(
        leer_trama(&con_datos(MAX_DATOS_RELE + 1)),
        Err(ErrorTrama::CampoFueraDeRango(campos::DATOS))
    );
    assert_eq!(
        leer_trama(&entrante("datos", r#","datos":"""#)),
        Err(ErrorTrama::CampoFueraDeRango(campos::DATOS))
    );
    let con_ask = |n: usize| entrante("datos", r#","datos":"3q2-7w""#).replace(ASK, &"a".repeat(n));
    assert!(leer_trama(&con_ask(MAX_ASK_ID)).is_ok());
    assert_eq!(
        leer_trama(&con_ask(MAX_ASK_ID + 1)),
        Err(ErrorTrama::CampoFueraDeRango(campos::ASK_ID))
    );
    assert_eq!(
        leer_trama(&con_ask(0)),
        Err(ErrorTrama::CampoFueraDeRango(campos::ASK_ID))
    );
    let con_mensaje = |n: usize| {
        entrante(
            "aborto",
            &format!(r#","code":"formato","message":"{}""#, "m".repeat(n)),
        )
    };
    assert!(leer_trama(&con_mensaje(MAX_BYTES_DE_MENSAJE)).is_ok());
    assert_eq!(
        leer_trama(&con_mensaje(MAX_BYTES_DE_MENSAJE + 1)),
        Err(ErrorTrama::CampoFueraDeRango(campos::MESSAGE))
    );
}

#[test]
fn las_suites_en_los_bordes_del_cable() {
    let con_n = |n: usize| {
        let lista = vec![format!("\"{SUITE_1}\""); n].join(",");
        entrante(
            "apreton",
            &format!(r#","suites":[{lista}],"datos":"3q2-7w""#),
        )
    };
    assert!(leer_trama(&con_n(1)).is_ok());
    assert!(leer_trama(&con_n(MAX_SUITES_OFRECIDAS)).is_ok());
    assert_eq!(
        leer_trama(&con_n(MAX_SUITES_OFRECIDAS + 1)),
        Err(ErrorTrama::Suite(ErrorSuite::ListaDemasiadoLarga))
    );
    assert_eq!(
        leer_trama(&con_n(0)),
        Err(ErrorTrama::Suite(ErrorSuite::ListaVacia))
    );
    let largo = "a".repeat(256);
    assert_eq!(
        leer_trama(&entrante(
            "apreton",
            &format!(r#","suites":["{largo}"],"datos":"3q2-7w""#)
        )),
        Err(ErrorTrama::Suite(ErrorSuite::NombreDemasiadoLargo))
    );
    assert_eq!(
        leer_trama(&entrante("datos", r#","datos":"3q2-7w""#).replace(SUITE_1, "con espacio")),
        Err(ErrorTrama::Suite(ErrorSuite::NombreNoAscii))
    );
}

#[test]
fn cada_campo_obligatorio_ausente_o_de_otro_tipo_se_rechaza_por_su_nombre() {
    let base = |fase: &str, extra: &str| entrante(fase, extra);
    // (campo, valor entero tal como aparece en la trama de partida, trama de partida)
    let datos = base("datos", r#","datos":"3q2-7w""#);
    let aborto = base("aborto", r#","code":"formato""#);
    let casos: [(&str, String, &str); 8] = [
        (campos::FROM, r#""from":"peer-b""#.into(), &datos),
        (campos::ASK_ID, format!(r#""ask_id":"{ASK}""#), &datos),
        (campos::SESION, format!(r#""sesion":"{SESION}""#), &datos),
        (campos::FASE, r#""fase":"datos""#.into(), &datos),
        (campos::SUITE, format!(r#""suite":"{SUITE_1}""#), &datos),
        (campos::DATOS, r#""datos":"3q2-7w""#.into(), &datos),
        (campos::CODE, r#""code":"formato""#.into(), &aborto),
        (campos::FROM, r#""from":"peer-b""#.into(), &aborto),
    ];
    for (campo, literal, trama_base) in casos {
        // Ausente.
        let sin = trama_base
            .replace(&format!("{literal},"), "")
            .replace(&format!(",{literal}"), "");
        assert!(!sin.contains(&literal), "{campo}");
        assert_eq!(
            leer_trama(&sin),
            Err(ErrorTrama::FaltaCampo(campo)),
            "sin {campo}"
        );
        // De otro tipo: un número, `null`, una lista.
        for raro in ["5", "null", "[]", "{}", "true"] {
            let con = trama_base.replace(&literal, &format!("\"{campo}\":{raro}"));
            assert_eq!(
                leer_trama(&con),
                Err(ErrorTrama::CampoDeOtroTipo(campo)),
                "{campo} = {raro}"
            );
        }
    }
}

#[test]
fn el_payload_ha_de_ser_un_objeto_y_el_tipo_relay() {
    let lista = leer_sobre(r#"{"type":"relay","payload":[1]}"#).unwrap();
    assert_eq!(
        TramaRele::desde_sobre(&lista, 10),
        Err(ErrorTrama::PayloadNoEsObjeto)
    );
    let otro = leer_sobre(r#"{"type":"match","payload":{}}"#).unwrap();
    assert_eq!(
        TramaRele::desde_sobre(&otro, 10),
        Err(ErrorTrama::NoEsRelay)
    );
    assert_eq!(
        RelayError::desde_sobre(&otro),
        Err(ErrorTrama::NoEsRelayError)
    );
}

#[test]
fn valores_desconocidos_y_campos_de_otra_fase() {
    assert_eq!(
        leer_trama(&entrante("fase_rara", r#","datos":"3q2-7w""#)),
        Err(ErrorTrama::ValorDesconocido(campos::FASE))
    );
    assert_eq!(
        leer_trama(&entrante("aborto", r#","code":"inventado""#)),
        Err(ErrorTrama::ValorDesconocido(campos::CODE))
    );
    assert_eq!(
        leer_trama(&entrante("datos", r#","datos":"3q2-7w","code":"formato""#)),
        Err(ErrorTrama::CampoNoPermitido(campos::CODE))
    );
    assert_eq!(
        leer_trama(&entrante("datos", r#","datos":"3q2-7w","suites":["x"]"#)),
        Err(ErrorTrama::CampoNoPermitido(campos::SUITES))
    );
    assert_eq!(
        leer_trama(&entrante("apreton", r#","datos":"3q2-7w","message":"m""#)),
        Err(ErrorTrama::CampoNoPermitido(campos::MESSAGE))
    );
    assert_eq!(
        leer_trama(&entrante("aborto", r#","code":"formato","datos":"3q2-7w""#)),
        Err(ErrorTrama::CampoNoPermitido(campos::DATOS))
    );
    // `suites` obligatoria en el aborto de suite desconocida y prohibida en los demás.
    assert_eq!(
        leer_trama(&entrante("aborto", r#","code":"suite_desconocida""#)),
        Err(ErrorTrama::FaltaCampo(campos::SUITES))
    );
    assert_eq!(
        leer_trama(&entrante("aborto", r#","code":"formato","suites":["x"]"#)),
        Err(ErrorTrama::CampoNoPermitido(campos::SUITES))
    );
    assert_eq!(
        leer_trama(&entrante("aborto", r#","code":"formato","message":5"#)),
        Err(ErrorTrama::CampoDeOtroTipo(campos::MESSAGE))
    );
    assert_eq!(
        leer_trama(&entrante("apreton", r#","datos":"3q2-7w","suites":"x""#)),
        Err(ErrorTrama::CampoDeOtroTipo(campos::SUITES))
    );
    assert_eq!(
        leer_trama(&entrante("apreton", r#","datos":"3q2-7w","suites":[5]"#)),
        Err(ErrorTrama::CampoDeOtroTipo(campos::SUITES))
    );
    assert_eq!(
        leer_trama(&entrante("datos", r#","datos":"3q2+7w==""#)),
        Err(ErrorTrama::Base64(campos::DATOS))
    );
}

#[test]
fn relay_error_se_lee_y_se_rechaza_por_campos() {
    let leer_e = |t: &str| RelayError::desde_sobre(&leer_sobre(t).unwrap());
    let ok = format!(
        r#"{{"v":"0.6.0","type":"relay_error","payload":{{"sesion":"{SESION}","to":"x","code":"saturado","message":"lleno"}}}}"#
    );
    let e = leer_e(&ok).unwrap();
    assert_eq!(e.sesion, sesion());
    assert_eq!(e.codigo, CodigoErrorRelay::Saturado);
    assert_eq!(e.mensaje.unwrap().como_texto(), "lleno");
    // `to` y `message` son opcionales.
    let minimo =
        format!(r#"{{"type":"relay_error","payload":{{"sesion":"{SESION}","code":"no_peer"}}}}"#);
    assert_eq!(leer_e(&minimo).unwrap().mensaje, None);
    assert_eq!(
        leer_e(r#"{"type":"relay_error","payload":{"code":"no_peer"}}"#),
        Err(ErrorTrama::FaltaCampo(campos::SESION))
    );
    assert_eq!(
        leer_e(&format!(
            r#"{{"type":"relay_error","payload":{{"sesion":"{SESION}"}}}}"#
        )),
        Err(ErrorTrama::FaltaCampo(campos::CODE))
    );
    assert_eq!(
        leer_e(&format!(
            r#"{{"type":"relay_error","payload":{{"sesion":"{SESION}","code":"raro"}}}}"#
        )),
        Err(ErrorTrama::ValorDesconocido(campos::CODE))
    );
    assert_eq!(
        leer_e(r#"{"type":"relay_error","payload":{"sesion":5,"code":"cuota"}}"#),
        Err(ErrorTrama::CampoDeOtroTipo(campos::SESION))
    );
    assert_eq!(
        leer_e(r#"{"type":"relay_error","payload":{"sesion":"corta","code":"cuota"}}"#),
        Err(ErrorTrama::CampoFueraDeRango(campos::SESION))
    );
    assert_eq!(
        leer_e(r#"{"type":"relay_error","payload":[]}"#),
        Err(ErrorTrama::PayloadNoEsObjeto)
    );
}

/// Entrada hostil: cada byte de una trama válida sustituido por caracteres de estructura. Nunca
/// debe haber un pánico (la prueba falla sola si lo hay); lo que importa es que termina.
#[test]
fn la_entrada_corrupta_nunca_entra_en_panico() {
    let base = entrante(
        "apreton",
        &format!(r#","suites":["{SUITE_1}"],"datos":"3q2-7w""#),
    );
    let bytes = base.as_bytes();
    let mut aceptadas = 0usize;
    for i in 0..bytes.len() {
        for sustituto in [b'"', b'{', b'}', b'[', b'0', b'-', b'\\', b' ', 0xff_u8] {
            let mut copia = bytes.to_vec();
            if let Some(b) = copia.get_mut(i) {
                *b = sustituto;
            }
            let texto = String::from_utf8_lossy(&copia).into_owned();
            if let Ok(sobre) = leer_sobre(&texto) {
                if TramaRele::desde_sobre(&sobre, texto.len()).is_ok() {
                    aceptadas += 1;
                }
                let _ = RelayError::desde_sobre(&sobre);
            }
        }
    }
    // Algunas mutaciones caen en un campo ignorado o en un valor igualmente válido.
    assert!(aceptadas < bytes.len() * 9);
    // Y una trama que es solo basura de JSON anidado tampoco rompe nada.
    let hondo = format!(
        r#"{{"type":"relay","payload":{}1{}}}"#,
        "[".repeat(200),
        "]".repeat(200)
    );
    if let Ok(sobre) = leer_sobre(&hondo) {
        assert_eq!(
            TramaRele::desde_sobre(&sobre, hondo.len()),
            Err(ErrorTrama::PayloadNoEsObjeto)
        );
    }
    // El tipo del payload anterior se lee como lista: confirma que `leer` lo aceptó.
    assert!(leer(&hondo).is_ok());
}
