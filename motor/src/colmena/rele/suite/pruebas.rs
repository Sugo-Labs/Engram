//! Pruebas de las suites, del prólogo, de las etiquetas y de la huella y el `ask_tag` de la
//! pregunta (2.2, 2.4 y 2.8 de la especificación del relé).

use super::*;

fn nombre(t: &str) -> NombreDeSuite {
    NombreDeSuite::nuevo(t).unwrap()
}

fn lista(ts: &[&str]) -> ListaDeSuites {
    ListaDeSuites::nueva(ts.iter().map(|t| nombre(t)).collect()).unwrap()
}

const SUITE_1: &str = "colmena-rele/1:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519";

#[test]
fn el_identificador_de_la_suite_1_es_el_de_la_especificacion() {
    assert_eq!(Suite::ColmenaRele1.identificador(), SUITE_1);
    assert_eq!(SUITE_1.len(), 55);
    assert_eq!(
        Suite::desde_identificador(SUITE_1),
        Some(Suite::ColmenaRele1)
    );
    for otro in [
        "",
        "colmena-rele/2:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519",
        "COLMENA-RELE/1:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519",
        " colmena-rele/1:Noise_XX_25519_ChaChaPoly_SHA256:Ed25519",
    ] {
        assert_eq!(Suite::desde_identificador(otro), None, "{otro:?}");
    }
}

#[test]
fn las_suites_admitidas_caben_en_una_lista_y_sus_nombres_son_validos() {
    assert!(!SUITES_ADMITIDAS.is_empty());
    assert!(SUITES_ADMITIDAS.len() <= MAX_SUITES_OFRECIDAS);
    for s in SUITES_ADMITIDAS {
        assert!(NombreDeSuite::nuevo(s.identificador()).is_ok());
        assert!(admite(s.identificador()));
    }
    assert_eq!(
        ListaDeSuites::admitidas().nombres().len(),
        SUITES_ADMITIDAS.len()
    );
}

#[test]
fn el_nombre_se_valida_en_su_borde() {
    assert_eq!(NombreDeSuite::nuevo(""), Err(ErrorSuite::NombreVacio));
    assert!(NombreDeSuite::nuevo(&"a".repeat(MAX_BYTES_DE_SUITE)).is_ok());
    assert_eq!(
        NombreDeSuite::nuevo(&"a".repeat(MAX_BYTES_DE_SUITE + 1)),
        Err(ErrorSuite::NombreDemasiadoLargo)
    );
    for malo in ["con espacio", "ñ", "tab\t", "nul\0", "salto\n", "\u{7f}"] {
        assert_eq!(
            NombreDeSuite::nuevo(malo),
            Err(ErrorSuite::NombreNoAscii),
            "{malo:?}"
        );
    }
}

#[test]
fn la_lista_se_valida_en_su_borde() {
    assert_eq!(ListaDeSuites::nueva(vec![]), Err(ErrorSuite::ListaVacia));
    let n = |k: usize| vec![nombre("x"); k];
    assert!(ListaDeSuites::nueva(n(1)).is_ok());
    assert!(ListaDeSuites::nueva(n(MAX_SUITES_OFRECIDAS)).is_ok());
    assert_eq!(
        ListaDeSuites::nueva(n(MAX_SUITES_OFRECIDAS + 1)),
        Err(ErrorSuite::ListaDemasiadoLarga)
    );
}

#[test]
fn el_respondedor_sigue_cuando_la_suite_es_la_mejor_comun() {
    assert_eq!(
        decidir_como_respondedor(&nombre(SUITE_1), &lista(&[SUITE_1])),
        DecisionDelRespondedor::Continuar(Suite::ColmenaRele1)
    );
    // Las suites que no conoce no cuentan para «la mejor común»: se salta hasta la propia.
    assert_eq!(
        decidir_como_respondedor(
            &nombre(SUITE_1),
            &lista(&["colmena-rele/9:futura", SUITE_1])
        ),
        DecisionDelRespondedor::Continuar(Suite::ColmenaRele1)
    );
}

#[test]
fn el_respondedor_rechaza_lo_que_no_admite() {
    assert_eq!(
        decidir_como_respondedor(
            &nombre("colmena-rele/9:futura"),
            &lista(&["colmena-rele/9:futura", SUITE_1])
        ),
        DecisionDelRespondedor::SuiteDesconocida
    );
}

#[test]
fn el_respondedor_detecta_la_degradacion() {
    // La suite usada no aparece en la lista del iniciador, o en ella no hay ninguna que
    // admita: es una trama incoherente y se lee como degradación, nunca como éxito.
    assert_eq!(
        decidir_como_respondedor(&nombre(SUITE_1), &lista(&["colmena-rele/9:futura"])),
        DecisionDelRespondedor::Degradacion
    );
}

/// La regla de orden con DOS suites sintéticas (hoy solo existe una real): gana la primera
/// de la lista del iniciador que cumple, no la última ni la que prefiera quien responde.
#[test]
fn gana_la_primera_del_orden_del_iniciador() {
    let orden = vec![nombre("a"), nombre("b"), nombre("c")];
    assert_eq!(
        primera_comun(&orden, |n| n == "b" || n == "c").map(NombreDeSuite::como_texto),
        Some("b")
    );
    assert_eq!(
        primera_comun(&orden, |n| n == "c").map(NombreDeSuite::como_texto),
        Some("c")
    );
    assert_eq!(
        primera_comun(&orden, |n| n == "a" || n == "b" || n == "c").map(NombreDeSuite::como_texto),
        Some("a")
    );
    assert_eq!(primera_comun(&orden, |_| false), None);
}

#[test]
fn el_iniciador_reintenta_con_la_mejor_comun_o_se_rinde() {
    assert_eq!(
        suite_tras_el_rechazo(&lista(&["colmena-rele/9:futura", SUITE_1])),
        Some(Suite::ColmenaRele1)
    );
    assert_eq!(
        suite_tras_el_rechazo(&lista(&["colmena-rele/9:futura"])),
        None
    );
}

// ---------------------------------------------------------------------------------------------
// Prólogo, etiquetas, firma, `ask_tag` y huella (2.2 y 2.4)
// ---------------------------------------------------------------------------------------------

fn sesion() -> SesionId {
    SesionId::desde_bytes(core::array::from_fn(|i| i as u8))
}

fn ask_id() -> AskId {
    AskId::nuevo("00000000-0000-4000-8000-000000000001").unwrap()
}

#[test]
fn las_etiquetas_son_las_de_la_especificacion() {
    assert_eq!(ETIQUETA_PROLOGO, b"colmena-rele/1 prologo\x00");
    assert_eq!(ETIQUETA_FIRMA_R, b"colmena-rele/1 firma respondedor\x00");
    assert_eq!(ETIQUETA_FIRMA_I, b"colmena-rele/1 firma iniciador\x00");
    assert_eq!(ETIQUETA_PREGUNTA, b"colmena-rele/1 ask\x00");
}

#[test]
fn el_prologo_sigue_el_formato_campo_a_campo() {
    let huella = huella_de_pregunta(&[0.5, -0.25]);
    let ofrecidas = lista(&["colmena-rele/9:futura", SUITE_1]);
    let p = prologo(
        Suite::ColmenaRele1,
        &ofrecidas,
        &sesion(),
        &ask_id(),
        &huella,
    )
    .unwrap();
    let mut esperado = ETIQUETA_PROLOGO.to_vec();
    esperado.push(55);
    esperado.extend_from_slice(SUITE_1.as_bytes());
    esperado.push(2);
    esperado.push(21);
    esperado.extend_from_slice(b"colmena-rele/9:futura");
    esperado.push(55);
    esperado.extend_from_slice(SUITE_1.as_bytes());
    esperado.extend(0u8..16);
    esperado.extend_from_slice(&[0, 36]);
    esperado.extend_from_slice(b"00000000-0000-4000-8000-000000000001");
    esperado.extend_from_slice(huella.bytes());
    assert_eq!(p, esperado);
}

#[test]
fn el_prologo_cambia_con_cada_entrada() {
    let h = huella_de_pregunta(&[1.0]);
    let base = prologo(
        Suite::ColmenaRele1,
        &lista(&[SUITE_1]),
        &sesion(),
        &ask_id(),
        &h,
    )
    .unwrap();
    let variantes = [
        prologo(
            Suite::ColmenaRele1,
            &lista(&[SUITE_1, "otra"]),
            &sesion(),
            &ask_id(),
            &h,
        ),
        prologo(
            Suite::ColmenaRele1,
            &lista(&["otra", SUITE_1]),
            &sesion(),
            &ask_id(),
            &h,
        ),
        prologo(
            Suite::ColmenaRele1,
            &lista(&[SUITE_1]),
            &SesionId::desde_bytes([9; 16]),
            &ask_id(),
            &h,
        ),
        prologo(
            Suite::ColmenaRele1,
            &lista(&[SUITE_1]),
            &sesion(),
            &AskId::nuevo("otra").unwrap(),
            &h,
        ),
        prologo(
            Suite::ColmenaRele1,
            &lista(&[SUITE_1]),
            &sesion(),
            &ask_id(),
            &huella_de_pregunta(&[1.0000001]),
        ),
    ];
    for v in variantes {
        assert_ne!(v.unwrap(), base);
    }
}

#[test]
fn el_mensaje_de_firma_separa_los_roles_y_cubre_el_carnet() {
    let h = [7u8; 32];
    let r = mensaje_de_firma(RolNoise::Respondedor, &h, "a.b.c");
    let i = mensaje_de_firma(RolNoise::Iniciador, &h, "a.b.c");
    let mut esperado = ETIQUETA_FIRMA_R.to_vec();
    esperado.extend_from_slice(&h);
    esperado.extend_from_slice(&sha256(b"a.b.c"));
    assert_eq!(r, esperado);
    assert_ne!(r, i);
    assert!(i.starts_with(ETIQUETA_FIRMA_I));
    assert_ne!(i, mensaje_de_firma(RolNoise::Iniciador, &h, "a.b.d"));
    assert_ne!(i, mensaje_de_firma(RolNoise::Iniciador, &[8; 32], "a.b.c"));
}

#[test]
fn el_ask_tag_es_el_hash_etiquetado_del_secreto() {
    let t = SecretoDePregunta::desde_bytes([0x5a; 32]);
    let etiqueta = etiqueta_de_pregunta(&t);
    let mut entrada = ETIQUETA_PREGUNTA.to_vec();
    entrada.extend_from_slice(&[0x5a; 32]);
    assert_eq!(etiqueta.bytes(), &sha256(&entrada));
    let texto = etiqueta.a_texto();
    assert_eq!(texto.len(), CARACTERES_DEL_ASK_TAG);
    let leida = EtiquetaDePregunta::desde_texto(&texto).unwrap();
    assert_eq!(leida.bytes(), etiqueta.bytes());
    assert!(leida.corresponde_a(&t));
    assert!(leida.corresponde_a(&t.duplicar()));
    assert!(!leida.corresponde_a(&SecretoDePregunta::desde_bytes([0x5b; 32])));
}

#[test]
fn un_ask_tag_mal_formado_se_rechaza() {
    let bueno = etiqueta_de_pregunta(&SecretoDePregunta::desde_bytes([1; 32])).a_texto();
    let malos = [
        String::new(),
        bueno[..42].to_string(),
        format!("{bueno}A"),
        format!("{}=", &bueno[..42]),
        format!("{}+", &bueno[..42]),
        // Último carácter con bits de relleno distintos de cero: no es canónico.
        format!("{}B", &bueno[..42]),
    ];
    for malo in malos {
        if malo == bueno {
            continue;
        }
        assert_eq!(
            EtiquetaDePregunta::desde_texto(&malo).map(|e| e.a_texto()),
            Err(ErrorSuite::EtiquetaDePreguntaInvalida),
            "{malo:?}"
        );
    }
}

#[test]
fn la_huella_es_el_sha256_de_los_f32_little_endian() {
    assert_eq!(
        huella_de_pregunta(&[1.0, -2.0]).bytes(),
        &sha256(&[0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0xc0])
    );
    assert_eq!(huella_de_pregunta(&[]).bytes(), &sha256(b""));
    assert_ne!(huella_de_pregunta(&[0.0]), huella_de_pregunta(&[-0.0]));
}

#[test]
fn el_secreto_de_la_pregunta_no_se_ve_en_debug() {
    let t = SecretoDePregunta::desde_bytes([0x5a; 32]);
    let texto = format!("{t:?}");
    assert!(!texto.contains("5a") && !texto.contains("90"), "{texto}");
}
