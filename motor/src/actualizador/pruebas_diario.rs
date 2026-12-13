//! Pruebas del diario: forma estricta, ida y vuelta, transiciones legales e ilegales, anotación
//! atómica y lectura de lo que no es un diario.

use super::*;
use crate::almacen::pruebas_comunes::Carpeta;

fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

fn h(byte: u8) -> Huella {
    Huella::desde_bytes([byte; 32])
}

fn op() -> Operacion {
    Operacion::nueva(v("5.0.0"), h(1), v("5.1.0"), h(2)).unwrap()
}

fn texto_valido() -> String {
    format!(
        r#"{{
  "formato": 1,
  "fase": "colocado",
  "operacion": {{
    "anterior": "5.0.0",
    "sha256_anterior": "{a}",
    "nueva": "5.1.0",
    "sha256_nueva": "{b}"
  }},
  "restauracion": null,
  "base": null,
  "mayor_vista": "5.1.0",
  "conservados": [
    {{
      "version": "5.0.0",
      "sha256": "{a}",
      "esquema_max": 2,
      "copia": null
    }}
  ]
}}"#,
        a = h(1),
        b = h(2)
    )
}

#[test]
fn ida_y_vuelta_identica() {
    let d = Diario::leer(texto_valido().as_bytes()).unwrap();
    assert_eq!(d.fase(), &Fase::Colocado(op()));
    assert_eq!(d.mayor_vista(), Some(v("5.1.0")));
    assert_eq!(
        d.conservados(),
        [Conservado {
            version: v("5.0.0"),
            huella: h(1),
            esquema_max: Some(2),
            copia: None,
        }]
    );
    assert_eq!(d.a_texto().unwrap(), texto_valido());
    let vacio = Diario::vacio();
    assert_eq!(
        Diario::leer(vacio.a_texto().unwrap().as_bytes()).unwrap(),
        vacio
    );
}

#[test]
fn forma_estricta() {
    let base = texto_valido();
    type Esperado = fn(&ErrorDiario) -> bool;
    let casos: [(String, Esperado); 12] = [
        (base.replace("\"formato\": 1", "\"formato\": 2"), |e| {
            matches!(e, ErrorDiario::FormatoDesconocido { formato: 2 })
        }),
        (
            base.replace("\"fase\": \"colocado\"", "\"fase\": \"probando\""),
            |e| matches!(e, ErrorDiario::FaseDesconocida { .. }),
        ),
        (
            base.replace("\"fase\": \"colocado\"", "\"fase\": \"reposo\""),
            |e| matches!(e, ErrorDiario::OperacionIncoherente),
        ),
        (
            base.replace("\"mayor_vista\": \"5.1.0\"", "\"mayor_vista\": \"v5.1.0\""),
            |e| matches!(e, ErrorDiario::Campo(ErrorCampo::VersionNoCanonica { .. })),
        ),
        (
            base.replace("\"mayor_vista\": \"5.1.0\"", "\"mayor_vista\": 5"),
            |e| matches!(e, ErrorDiario::Campo(ErrorCampo::TipoErroneo { .. })),
        ),
        (
            base.replace("\"esquema_max\": 2", "\"esquema_max\": -1"),
            |e| matches!(e, ErrorDiario::Campo(ErrorCampo::FueraDeRango { .. })),
        ),
        (
            base.replace("\"esquema_max\": 2", "\"esquema_max\": 2.5"),
            |e| matches!(e, ErrorDiario::Campo(ErrorCampo::FueraDeRango { .. })),
        ),
        (
            base.replace("\"formato\": 1,", "\"formato\": 1, \"extra\": 0,"),
            |e| matches!(e, ErrorDiario::Campo(ErrorCampo::Desconocido { .. })),
        ),
        (base.replace("\"mayor_vista\": \"5.1.0\",", ""), |e| {
            matches!(e, ErrorDiario::Campo(ErrorCampo::Ausente { .. }))
        }),
        (base.replace(&h(2).to_string(), &h(1).to_string()), |e| {
            matches!(e, ErrorDiario::HuellasIguales)
        }),
        (
            base.replace(&format!("\"sha256\": \"{}\"", h(1)), "\"sha256\": \"AB\""),
            |e| matches!(e, ErrorDiario::Huella { .. }),
        ),
        ("[1]".to_string(), |e| {
            matches!(e, ErrorDiario::Campo(ErrorCampo::NoEsObjeto { .. }))
        }),
    ];
    for (texto, esperado) in casos {
        let e = Diario::leer(texto.as_bytes()).unwrap_err();
        assert!(esperado(&e), "{e:?}\n{texto}");
    }
    assert_eq!(Diario::leer(&[0xff, 0xfe]), Err(ErrorDiario::NoEsTexto));
    assert!(matches!(Diario::leer(b"{"), Err(ErrorDiario::Json(_))));
    let grande = vec![b' '; TOPE_DIARIO + 1];
    assert_eq!(Diario::leer(&grande), Err(ErrorDiario::DemasiadoGrande));
}

#[test]
fn conservados_repetidos_o_de_mas() {
    let uno = format!(
        r#"{{"version":"4.0.0","sha256":"{}","esquema_max":null,"copia":null}}"#,
        h(9)
    );
    let doble = format!(
        r#"{{"formato":1,"fase":"reposo","operacion":null,"restauracion":null,"base":null,"mayor_vista":null,"conservados":[{uno},{uno}]}}"#
    );
    assert!(matches!(
        Diario::leer(doble.as_bytes()),
        Err(ErrorDiario::ConservadoDuplicado { .. })
    ));
    let muchos: Vec<String> = (0..=MAX_CONSERVADOS)
        .map(|i| {
            format!(
                r#"{{"version":"4.0.{i}","sha256":"{}","esquema_max":null,"copia":null}}"#,
                h(9)
            )
        })
        .collect();
    let texto = format!(
        r#"{{"formato":1,"fase":"reposo","operacion":null,"restauracion":null,"base":null,"mayor_vista":null,"conservados":[{}]}}"#,
        muchos.join(",")
    );
    assert_eq!(
        Diario::leer(texto.as_bytes()),
        Err(ErrorDiario::DemasiadosConservados)
    );
}

#[test]
fn ciclo_completo_conserva_y_retira() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    d.anotar(&ruta, Fase::Colocando(op())).unwrap();
    assert!(d.conservados().is_empty());
    d.anotar(&ruta, Fase::Colocado(op())).unwrap();
    assert_eq!(d.conservado(v("5.0.0")).map(|c| c.huella), Some(h(1)));
    // Cada anotación queda en disco tal cual.
    assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d.clone()));
    d.anotar(&ruta, Fase::Volviendo(op())).unwrap();
    d.anotar(&ruta, Fase::Reposo).unwrap();
    assert!(
        d.conservado(v("5.0.0")).is_none(),
        "vuelve a ser el ejecutable"
    );
    assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d));
}

#[test]
fn anotar_la_misma_fase_no_hace_nada() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    d.anotar(&ruta, Fase::Reposo).unwrap();
    assert_eq!(
        Diario::abrir(&ruta),
        Lectura::Ausente,
        "ni siquiera escribe"
    );
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    assert_eq!(d.fase(), &Fase::Preparando(op()));
}

#[test]
fn tabla_de_transiciones() {
    let otra = Operacion::nueva(v("5.0.0"), h(1), v("5.2.0"), h(3)).unwrap();
    let fases = |o: Operacion| {
        [
            Fase::Reposo,
            Fase::Preparando(o),
            Fase::Colocando(o),
            Fase::Colocado(o),
            Fase::Volviendo(o),
        ]
    };
    let legales = [
        ("reposo", "preparando"),
        ("preparando", "colocando"),
        ("preparando", "reposo"),
        ("colocando", "colocado"),
        ("colocando", "reposo"),
        ("colocado", "reposo"),
        ("colocado", "volviendo"),
        ("volviendo", "reposo"),
    ];
    for desde in fases(op()) {
        for hacia in fases(op()) {
            let mut d = Diario::vacio();
            d.fase = desde;
            if let Fase::Volviendo(o) = desde {
                d.conservados.push(Conservado {
                    version: o.anterior(),
                    huella: o.huella_anterior(),
                    esquema_max: None,
                    copia: None,
                });
            }
            let par = (desde.nombre(), hacia.nombre());
            let r = d.transitar(hacia);
            assert_eq!(r.is_ok(), legales.contains(&par), "{par:?}: {r:?}");
            // Con otra operación, ningún paso entre fases con operación es legal.
            if desde.operacion().is_some() && hacia.operacion().is_some() && legales.contains(&par)
            {
                let mut d2 = Diario::vacio();
                d2.fase = desde;
                let Some(con_otra) = fases(otra).into_iter().find(|f| f.nombre() == par.1) else {
                    continue;
                };
                assert_eq!(
                    d2.transitar(con_otra),
                    Err(ErrorDiario::OperacionDistinta),
                    "{par:?}"
                );
            }
        }
    }
}

#[test]
fn vuelta_a_mano_exige_el_conservado_con_su_huella() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    let vuelta = Operacion::nueva(v("5.0.0"), h(1), v("5.1.0"), h(2)).unwrap();
    assert_eq!(
        d.anotar(&ruta, Fase::Volviendo(vuelta)),
        Err(ErrorDiario::SinConservado {
            version: v("5.0.0")
        })
    );
    for f in [
        Fase::Preparando(op()),
        Fase::Colocando(op()),
        Fase::Colocado(op()),
        Fase::Reposo,
    ] {
        d.anotar(&ruta, f).unwrap();
    }
    let otra_huella = Operacion::nueva(v("5.0.0"), h(7), v("5.1.0"), h(2)).unwrap();
    assert!(d.anotar(&ruta, Fase::Volviendo(otra_huella)).is_err());
    d.anotar(&ruta, Fase::Volviendo(vuelta)).unwrap();
}

#[test]
fn un_guardado_fallido_no_cambia_el_diario_en_memoria() {
    let c = Carpeta::nueva();
    // La carpeta del diario no existe: el guardado falla.
    let ruta = c.ruta().join("no-existe").join(FICHERO);
    let mut d = Diario::vacio();
    assert!(matches!(
        d.anotar(&ruta, Fase::Preparando(op())),
        Err(ErrorDiario::Io { .. })
    ));
    assert_eq!(d, Diario::vacio());
}

#[test]
fn retirar_conservado_solo_en_reposo() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    for f in [
        Fase::Preparando(op()),
        Fase::Colocando(op()),
        Fase::Colocado(op()),
    ] {
        d.anotar(&ruta, f).unwrap();
    }
    assert_eq!(
        d.retirar_conservado(v("5.0.0")),
        Err(ErrorDiario::FueraDeReposo)
    );
    d.anotar(&ruta, Fase::Reposo).unwrap();
    assert_eq!(d.retirar_conservado(v("5.0.0")), Ok(true));
    assert_eq!(d.retirar_conservado(v("5.0.0")), Ok(false));
}

#[test]
fn mayor_vista_y_retroceso() {
    let mut d = Diario::vacio();
    assert!(!d.es_retroceso(v("1.0.0")));
    d.registrar_vista(v("5.1.0"));
    d.registrar_vista(v("5.0.0"));
    assert_eq!(d.mayor_vista(), Some(v("5.1.0")));
    assert!(d.es_retroceso(v("5.0.9")));
    assert!(
        !d.es_retroceso(v("5.1.0")),
        "el reintento de la misma no es retroceso"
    );
    assert!(!d.es_retroceso(v("5.2.0")));
}

#[test]
fn abrir_lo_que_no_es_un_diario() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    assert_eq!(Diario::abrir(&ruta), Lectura::Ausente);
    for malo in [&b""[..], b"{\"formato\":1", b"null", &[0u8; 10]] {
        std::fs::write(&ruta, malo).unwrap();
        assert!(
            matches!(Diario::abrir(&ruta), Lectura::Ilegible(_)),
            "{malo:?}"
        );
    }
    std::fs::write(&ruta, vec![b' '; TOPE_DIARIO + 10]).unwrap();
    assert_eq!(
        Diario::abrir(&ruta),
        Lectura::Ilegible(ErrorDiario::DemasiadoGrande)
    );
    // Una carpeta en el sitio del fichero: error de E/S, no «ausente».
    std::fs::remove_file(&ruta).unwrap();
    std::fs::create_dir(&ruta).unwrap();
    assert!(matches!(Diario::abrir(&ruta), Lectura::Ilegible(_)));
}
