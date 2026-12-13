//! Pruebas de los registros internos, el troceo y el reensamblado (3.4 de la especificación).

use super::*;

fn trozo(fin: bool, n: usize) -> RegistroInterno {
    RegistroInterno::Trozo {
        fin,
        bytes: vec![0xab; n],
    }
}

#[test]
fn los_registros_salen_con_los_bytes_de_la_especificacion() {
    assert_eq!(
        RegistroInterno::Trozo {
            fin: false,
            bytes: vec![7, 8]
        }
        .codificar()
        .unwrap(),
        vec![0x01, 0x00, 7, 8]
    );
    assert_eq!(
        RegistroInterno::Trozo {
            fin: true,
            bytes: vec![]
        }
        .codificar()
        .unwrap(),
        vec![0x01, 0x01]
    );
    assert_eq!(
        RegistroInterno::Acuse {
            sparks_validos: 0x0102_0304
        }
        .codificar()
        .unwrap(),
        vec![0x02, 1, 2, 3, 4]
    );
    assert_eq!(
        RegistroInterno::Cierre {
            codigo: CodigoDeCierreRele::Plazo,
            motivo: MotivoDeCierre::nuevo("ok").unwrap()
        }
        .codificar()
        .unwrap(),
        vec![0x03, 4, b'o', b'k']
    );
    assert_eq!(
        CodigoDeCierreRele::TODOS.map(CodigoDeCierreRele::como_byte),
        [0, 1, 2, 3, 4, 5, 6]
    );
}

#[test]
fn ida_y_vuelta_de_los_registros() {
    let casos = [
        trozo(false, 0),
        trozo(true, 1),
        trozo(false, BYTES_DE_DOCUMENTO_POR_TROZO),
        RegistroInterno::Acuse { sparks_validos: 0 },
        RegistroInterno::Acuse {
            sparks_validos: u32::MAX,
        },
        RegistroInterno::Cierre {
            codigo: CodigoDeCierreRele::Normal,
            motivo: MotivoDeCierre::nuevo("").unwrap(),
        },
        RegistroInterno::Cierre {
            codigo: CodigoDeCierreRele::Interno,
            motivo: MotivoDeCierre::nuevo(&"ñ".repeat(61)).unwrap(),
        },
    ];
    for r in casos {
        let bytes = r.codificar().unwrap();
        assert_eq!(RegistroInterno::decodificar(&bytes).unwrap(), r);
    }
}

#[test]
fn el_registro_en_el_borde_exacto_del_tope() {
    // Escribir: el trozo mayor deja el registro justo en MAX_REGISTRO.
    assert_eq!(
        trozo(false, BYTES_DE_DOCUMENTO_POR_TROZO)
            .codificar()
            .unwrap()
            .len(),
        MAX_REGISTRO
    );
    assert_eq!(
        trozo(false, BYTES_DE_DOCUMENTO_POR_TROZO + 1).codificar(),
        Err(ErrorRegistro::DemasiadoGrande)
    );
    // Leer: N y N + 1 bytes.
    let mut justo = vec![TIPO_TROZO, 0];
    justo.resize(MAX_REGISTRO, 1);
    assert!(RegistroInterno::decodificar(&justo).is_ok());
    justo.push(1);
    assert_eq!(
        RegistroInterno::decodificar(&justo),
        Err(ErrorRegistro::DemasiadoGrande)
    );
}

#[test]
fn registros_mal_formados_con_su_variante() {
    use ErrorRegistro as E;
    let d = RegistroInterno::decodificar;
    assert_eq!(d(&[]), Err(E::Vacio));
    assert_eq!(d(&[0x00]), Err(E::TipoDesconocido(0)));
    assert_eq!(d(&[0x04, 1]), Err(E::TipoDesconocido(4)));
    assert_eq!(d(&[0xff]), Err(E::TipoDesconocido(0xff)));
    assert_eq!(d(&[0x01]), Err(E::TrozoSinFin));
    assert_eq!(d(&[0x01, 2, 9]), Err(E::FinInvalido(2)));
    assert_eq!(d(&[0x01, 0xff]), Err(E::FinInvalido(0xff)));
    assert_eq!(
        d(&[0x02, 0, 0, 0, 0]).unwrap(),
        RegistroInterno::Acuse { sparks_validos: 0 }
    );
    assert_eq!(d(&[0x03]), Err(E::CierreSinCodigo));
    assert_eq!(d(&[0x03, 7]), Err(E::CodigoDeCierreDesconocido(7)));
    assert_eq!(d(&[0x03, 0xff]), Err(E::CodigoDeCierreDesconocido(0xff)));
    assert_eq!(d(&[0x03, 1, 0xff, 0xfe]), Err(E::MotivoNoUtf8));
    // El motivo, en N y N + 1 bytes.
    let con_motivo = |n: usize| {
        let mut r = vec![0x03, 1];
        r.extend(std::iter::repeat_n(b'm', n));
        r
    };
    assert!(d(&con_motivo(MAX_BYTES_DE_MOTIVO)).is_ok());
    assert_eq!(
        d(&con_motivo(MAX_BYTES_DE_MOTIVO + 1)),
        Err(E::MotivoDemasiadoLargo)
    );
    assert_eq!(
        MotivoDeCierre::nuevo(&"m".repeat(MAX_BYTES_DE_MOTIVO + 1)),
        Err(E::MotivoDemasiadoLargo)
    );
}

#[test]
fn el_acuse_exige_exactamente_cinco_bytes() {
    for n in 0..=8usize {
        let mut r = vec![TIPO_ACUSE];
        r.extend(std::iter::repeat_n(1u8, n));
        let leido = RegistroInterno::decodificar(&r);
        if n == 4 {
            assert!(leido.is_ok(), "{n}");
        } else {
            assert_eq!(leido, Err(ErrorRegistro::AcuseMalFormado), "{n}");
        }
    }
}

/// Bytes pseudoaleatorios de todas las longitudes pequeñas y de los bordes: ningún pánico.
#[test]
fn registros_aleatorios_nunca_entran_en_panico() {
    let mut estado = 0x9e37_79b9_7f4a_7c15_u64;
    let mut siguiente = move || {
        // xorshift64: suficiente para sembrar casos, no es criptografía.
        estado ^= estado << 13;
        estado ^= estado >> 7;
        estado ^= estado << 17;
        estado
    };
    for longitud in (0..40).chain([MAX_REGISTRO - 1, MAX_REGISTRO, MAX_REGISTRO + 1]) {
        for _ in 0..30 {
            let bytes: Vec<u8> = (0..longitud)
                .map(|_| u8::try_from(siguiente() & 0xff).unwrap_or(0))
                .collect();
            let _ = RegistroInterno::decodificar(&bytes);
        }
    }
}

// --- troceo y reensamblado ---------------------------------------------------------------

#[test]
fn trocear_deja_el_ultimo_con_fin_y_ninguno_pasa_del_tope() {
    for tamano in [
        0,
        1,
        BYTES_DE_DOCUMENTO_POR_TROZO - 1,
        BYTES_DE_DOCUMENTO_POR_TROZO,
        BYTES_DE_DOCUMENTO_POR_TROZO + 1,
        3 * BYTES_DE_DOCUMENTO_POR_TROZO,
        MAX_DOCUMENTO,
    ] {
        let doc: Vec<u8> = (0..tamano)
            .map(|i| u8::try_from(i % 251).unwrap_or(0))
            .collect();
        let trozos = trocear(&doc).unwrap();
        let mut re = Reensamblado::nuevo();
        let mut salida = None;
        for (i, t) in trozos.iter().enumerate() {
            let bytes = t.codificar().unwrap();
            assert!(bytes.len() <= MAX_REGISTRO);
            let RegistroInterno::Trozo { fin, bytes } =
                RegistroInterno::decodificar(&bytes).unwrap()
            else {
                panic!("no es un trozo");
            };
            assert_eq!(fin, i + 1 == trozos.len(), "fin en {i} de {tamano}");
            salida = re.anadir(fin, &bytes).unwrap();
        }
        assert_eq!(salida.unwrap(), doc, "{tamano}");
    }
    // Una entrega máxima son 17 registros (3.4 y 2.6 de la especificación).
    assert_eq!(trocear(&vec![0; MAX_DOCUMENTO]).unwrap().len(), 17);
    assert_eq!(trocear(&[]).unwrap(), vec![trozo(true, 0)]);
    assert_eq!(
        trocear(&vec![0; MAX_DOCUMENTO + 1]),
        Err(ErrorRegistro::DocumentoDemasiadoGrande)
    );
}

#[test]
fn el_reensamblado_acepta_n_y_rechaza_n_mas_uno() {
    let mut re = Reensamblado::nuevo();
    assert_eq!(re.anadir(false, &vec![1; MAX_DOCUMENTO - 1]).unwrap(), None);
    let doc = re.anadir(true, &[2]).unwrap().unwrap();
    assert_eq!(doc.len(), MAX_DOCUMENTO);

    let mut re = Reensamblado::nuevo();
    assert_eq!(re.anadir(false, &vec![1; MAX_DOCUMENTO]).unwrap(), None);
    assert_eq!(
        re.anadir(true, &[2]),
        Err(ErrorRegistro::DocumentoDemasiadoGrande)
    );
    // Tras el fallo, nada se adopta y no se puede seguir.
    assert_eq!(re.anadir(true, &[]), Err(ErrorRegistro::ReensambladoRoto));

    // Un solo trozo mayor que el documento.
    let mut re = Reensamblado::nuevo();
    assert_eq!(
        re.anadir(true, &vec![1; MAX_DOCUMENTO + 1]),
        Err(ErrorRegistro::DocumentoDemasiadoGrande)
    );
}

#[test]
fn el_reensamblado_acota_el_numero_de_trozos_y_los_trozos_tras_el_fin() {
    let mut re = Reensamblado::nuevo();
    for _ in 0..MAX_REGISTROS_POR_SENTIDO - 1 {
        assert_eq!(re.anadir(false, &[]).unwrap(), None);
    }
    // El trozo 64 todavía entra (y cierra); el 65 no.
    assert_eq!(re.anadir(true, &[]).unwrap(), Some(vec![]));

    let mut re = Reensamblado::nuevo();
    for _ in 0..MAX_REGISTROS_POR_SENTIDO {
        assert_eq!(re.anadir(false, &[]).unwrap(), None);
    }
    assert_eq!(re.anadir(false, &[]), Err(ErrorRegistro::DemasiadosTrozos));
    assert_eq!(re.anadir(true, &[]), Err(ErrorRegistro::ReensambladoRoto));

    let mut re = Reensamblado::nuevo();
    assert!(re.anadir(true, b"{}").unwrap().is_some());
    assert_eq!(re.anadir(false, b"x"), Err(ErrorRegistro::TrozoTrasElFin));
    assert_eq!(re.anadir(true, b"x"), Err(ErrorRegistro::ReensambladoRoto));
}

#[test]
fn un_truncado_final_no_entrega_nada() {
    let mut re = Reensamblado::nuevo();
    assert_eq!(re.anadir(false, b"{\"sparks\":[").unwrap(), None);
    assert_eq!(re.anadir(false, b"1,2").unwrap(), None);
    // Sin trozo con fin no hay documento: el llamador agota su plazo y no adopta nada.
}
