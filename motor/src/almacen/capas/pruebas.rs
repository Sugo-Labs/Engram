//! Pruebas del registro de capas: validación de nombres, «cuándo» y patrones, tabla de
//! coincidencias (la parte pura, sin base), los vectores reales de la fase 0, el límite de pasos y
//! las escrituras transaccionales sobre un almacén temporal.

use super::*;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::pruebas_dominio::{abrir, T0};
use crate::error::MotivoCapas;

const ALTA_CRUDA: &str = "INSERT INTO capas (nombre, cuando, ficheros, creada_en, actualizada_en) VALUES (?1, ?2, ?3, 1, 1)";
const ALTA_PREFERENCIA: &str = "INSERT INTO memories (trigger, lesson, content_hash, created_at, updated_at, type, capa) VALUES ('t', 'l', ?1, 1, 1, 'preference', ?2)";

fn motivo(e: ErrorAlmacen) -> MotivoCapas {
    match e {
        ErrorAlmacen::Capas { motivo } => motivo,
        otro => panic!("se esperaba un error de capas y fue {otro:?}"),
    }
}

fn nombre(t: &str) -> NombreDeCapa {
    NombreDeCapa::nuevo(t).unwrap()
}

fn cuando(t: &str) -> CuandoDeCapa {
    CuandoDeCapa::nuevo(t).unwrap()
}

fn patrones(t: &[&str]) -> PatronesDeCapa {
    PatronesDeCapa::nuevos(t).unwrap()
}

fn capa(n: &str, ficheros: &[&str]) -> Capa {
    Capa {
        nombre: nombre(n),
        cuando: cuando("cuando toque"),
        ficheros: patrones(ficheros),
        creada_en: 1,
        actualizada_en: 1,
    }
}

fn casa(patron: &str, ruta: &str) -> bool {
    PatronDeFichero::nuevo(patron)
        .unwrap()
        .casa(&RutaNormalizada::nueva(ruta))
        .unwrap()
}

#[test]
fn nombres_validos_e_invalidos() {
    for bueno in ["rust", "php-js", "a", "0", "plugins-sugo", &"a".repeat(32)] {
        assert_eq!(NombreDeCapa::nuevo(bueno).unwrap().como_texto(), bueno);
    }
    let malos = [
        ("base", "reservado"),
        ("", "vacío"),
        (&"a".repeat(33), "33 caracteres"),
        ("Rust", "mayúscula"),
        ("php js", "espacio"),
        ("señal", "ñ"),
        ("a_b", "guion bajo"),
        ("a/b", "barra"),
    ];
    for (malo, que) in malos {
        assert!(
            matches!(
                motivo(NombreDeCapa::nuevo(malo).unwrap_err()),
                MotivoCapas::NombreInvalido { .. }
            ),
            "{que}: «{malo}» debió rechazarse"
        );
    }
}

#[test]
fn el_error_de_un_nombre_enorme_no_lo_arrastra_entero() {
    let enorme = "ñ".repeat(10_000);
    let MotivoCapas::NombreInvalido { nombre, .. } =
        motivo(NombreDeCapa::nuevo(&enorme).unwrap_err())
    else {
        panic!("variante inesperada");
    };
    assert!(nombre.chars().count() <= 65, "{}", nombre.chars().count());
}

#[test]
fn el_cuando_es_una_linea_no_vacia_de_hasta_200() {
    assert_eq!(
        cuando("  vas a escribir Rust  ").como_texto(),
        "vas a escribir Rust"
    );
    assert!(CuandoDeCapa::nuevo(&"x".repeat(200)).is_ok());
    for malo in [
        "",
        "   ",
        "\t \t",
        "dos\nlíneas",
        "cr\rlf",
        &"x".repeat(201),
    ] {
        assert!(
            matches!(
                motivo(CuandoDeCapa::nuevo(malo).unwrap_err()),
                MotivoCapas::CuandoInvalido { .. }
            ),
            "«{malo:?}» debió rechazarse"
        );
    }
}

#[test]
fn los_patrones_invalidos_se_rechazan() {
    assert!(PatronDeFichero::nuevo(&"a".repeat(200)).is_ok());
    for malo in ["", &"a".repeat(201), "src\\main.rs", "a\nb", "a\0b", "a\tb"] {
        assert!(
            matches!(
                motivo(PatronDeFichero::nuevo(malo).unwrap_err()),
                MotivoCapas::PatronInvalido { .. }
            ),
            "«{malo:?}» debió rechazarse"
        );
    }
}

#[test]
fn una_capa_admite_32_patrones_y_no_33() {
    let treinta_y_dos: Vec<String> = (0..32).map(|i| format!("*.e{i}")).collect();
    assert_eq!(
        PatronesDeCapa::nuevos(&treinta_y_dos)
            .unwrap()
            .como_lista()
            .len(),
        32
    );
    let treinta_y_tres: Vec<String> = (0..33).map(|i| format!("*.e{i}")).collect();
    assert_eq!(
        motivo(PatronesDeCapa::nuevos(&treinta_y_tres).unwrap_err()),
        MotivoCapas::DemasiadosPatrones {
            maximo: 32,
            recibidos: 33
        }
    );
}

/// Tabla de coincidencias: `(patrón, ruta, ¿casa?)`. `**/` casa cero o más directorios (estilo
/// `.gitignore`); `**` sin barra detrás es «cualquier cosa, `/` incluida».
#[test]
fn tabla_de_coincidencias() {
    let tabla = [
        // Sin `/`: contra el nombre del fichero entero, sin distinguir mayúsculas ni barras.
        ("*.rs", r"C:\Users\x\proy\src\main.RS", true),
        ("*.rs", r"C:\Users\x\proy\src\main.rs.bak", false),
        ("*.rs", "main.rs", true),
        ("Cargo.toml", "c:/p/Cargo.toml", true),
        ("Cargo.toml", "c:/p/xCargo.toml", false),
        ("Cargo.toml", "c:/p/CARGO.TOML", true),
        ("Cargo.toml", "c:/p/Cargo.toml/otro.txt", false),
        // Con `/`: contra la ruta entera con `**/` implícito delante.
        ("src/**/*.php", "c:/web/src/a/b/c.php", true),
        ("src/**/*.php", "c:/web/src/a/c.php", true),
        ("src/**/*.php", "c:/web/src/c.php", true),
        ("src/**/*.php", "c:/web/xsrc/c.php", false),
        ("src/**/*.php", "src/a/c.php", true),
        ("src/*.rs", "c:/p/src/a.rs", true),
        ("src/*.rs", "c:/p/src/b/a.rs", false),
        ("src/*.rs", "c:/p/xsrc/a.rs", false),
        ("**/target/**", "c:/p/target/debug/x.d", true),
        ("**/*.rs", "main.rs", true),
        ("**/*.rs", "c:/p/a/b/c/main.rs", true),
        ("**/*.rs", "c:/p/main.rs.bak", false),
        ("src/**", "c:/p/src/a/b.txt", true),
        ("src/**", "c:/p/src/x", true),
        // `src/**` casa el directorio con su barra final y no la ruta `src` a secas: tras `src` el
        // patrón exige la `/`, aunque lo que sigue pueda ser vacío.
        ("src/**", "c:/p/src/", true),
        ("src/**", "c:/p/src", false),
        ("src/**", "c:/p/xsrc/a", false),
        ("a/**/b/**/c.rs", "a/b/c.rs", true),
        ("a/**/b/**/c.rs", "x/a/q/r/b/s/c.rs", true),
        ("a/**/b/**/c.rs", "a/c.rs", false),
        // `?` y `*` no cruzan `/`.
        ("x/s?a.rs", "c:/x/sXa.rs", true),
        ("x/s?a.rs", "c:/x/s/a.rs", false),
        ("a?c.rs", "abc.rs", true),
        ("a?c.rs", "ac.rs", false),
        ("*", "c:/x/y.txt", true),
        // Una racha de asteriscos es un solo `**`.
        ("***.rs", "c:/x/y/main.rs", true),
        // Todo lo que no es comodín es literal.
        ("a+b.rs", "aab.rs", false),
        ("a+b.rs", "a+b.rs", true),
        ("x.rs", "xArs", false),
        ("x.rs", "x.rs", true),
        ("(a)[b]{c}.txt", "(a)[b]{c}.txt", true),
        ("(a)[b]{c}.txt", "a b c.txt", false),
        ("a|b.rs", "a.rs", false),
        ("a|b.rs", "a|b.rs", true),
        ("^x$.rs", "x.rs", false),
        ("^x$.rs", "^x$.rs", true),
    ];
    for (patron, ruta, esperado) in tabla {
        assert_eq!(
            casa(patron, ruta),
            esperado,
            "patrón «{patron}» contra «{ruta}»"
        );
    }
}

/// Las entradas REALES de Claude Code capturadas en la fase 0 (`tool_input.file_path`, absoluta y
/// con `\`): el caso para el que existe el freno.
#[test]
fn rutas_reales_de_los_vectores_de_la_fase_0() {
    let carpeta = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engram/tests/vectores/entradas_reales");
    for (fichero, termina_en) in [
        ("pretooluse-write-principal.json", "prueba.rs"),
        ("pretooluse-edit-subagente.json", "peon.rs"),
    ] {
        let texto = std::fs::read_to_string(carpeta.join(fichero)).unwrap();
        let entrada = json::leer(&texto).unwrap();
        let ruta = entrada
            .campo("tool_input")
            .and_then(|t| t.campo("file_path"))
            .and_then(Valor::como_texto)
            .unwrap();
        assert!(ruta.contains('\\') && ruta.ends_with(termina_en), "{ruta}");
        assert!(casa("*.rs", ruta), "{fichero}");
        assert!(!casa("Cargo.toml", ruta), "{fichero}");
        assert!(casa("**/scratchpad/**/*.rs", ruta), "{fichero}");
    }
}

#[test]
fn un_patron_o_una_ruta_hostiles_agotan_el_limite_sin_colgarse() {
    // Muchos `*` separados por un literal sobre una ruta larga que casi casa: retroceso
    // polinómico de grado alto, que sin tope tardaría una eternidad.
    let patron = PatronDeFichero::nuevo("*a*a*a*a*a*a*a*a*a*b").unwrap();
    let ruta = RutaNormalizada::nueva(&format!("dir/{}", "a".repeat(5_000)));
    let inicio = std::time::Instant::now();
    let error = patron.casa(&ruta).unwrap_err();
    assert!(
        matches!(
            motivo(error),
            MotivoCapas::LimiteDePasos {
                limite: patron::LIMITE_PASOS,
                ..
            }
        ),
        "se esperaba el límite de pasos"
    );
    assert!(
        inicio.elapsed() < std::time::Duration::from_secs(5),
        "tardó {:?}",
        inicio.elapsed()
    );
}

#[test]
fn con_el_registro_vacio_ninguna_ruta_delata_nada() {
    assert!(delatadas_por(&[], r"C:\Users\x\proy\src\main.rs")
        .unwrap()
        .is_empty());
    // Capas sin freno (lista vacía de patrones) tampoco delatan nada.
    let sin_freno = [capa("notas", &[])];
    assert!(delatadas_por(&sin_freno, "c:/p/main.rs")
        .unwrap()
        .is_empty());
}

#[test]
fn varias_capas_delatadas_salen_en_orden_y_sin_repetir() {
    // Dos patrones de `rust` casan con la misma ruta: la capa sale UNA vez.
    let capas = [
        capa("php", &["*.php"]),
        capa("rust", &["*.rs", "src/*.rs"]),
        capa("sugo", &["src/*.rs", "*.rs"]),
        capa("web", &["*.html"]),
    ];
    let delatadas = delatadas_por(&capas, r"C:\p\src\main.rs").unwrap();
    let nombres: Vec<&str> = delatadas.iter().map(NombreDeCapa::como_texto).collect();
    assert_eq!(nombres, ["rust", "sugo"]);
}

#[test]
fn registro_en_la_base_crear_leer_listar_y_delatar() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    assert!(a
        .leer(|l| capas_que_delata(l, "c:/p/main.rs"))
        .unwrap()
        .is_empty());
    a.escribir(|t| {
        crear_capa(
            t,
            &nombre("rust"),
            &cuando("vas a tocar Rust"),
            &patrones(&["*.rs", "Cargo.toml"]),
        )?;
        crear_capa(
            t,
            &nombre("php-js"),
            &cuando("vas a tocar PHP"),
            &patrones(&["*.php"]),
        )?;
        crear_capa(t, &nombre("notas"), &cuando("sin freno"), &patrones(&[]))
    })
    .unwrap();
    let listadas = a.leer(listar_capas).unwrap();
    let orden: Vec<&str> = listadas.iter().map(|c| c.nombre.como_texto()).collect();
    assert_eq!(orden, ["notas", "php-js", "rust"]);
    let rust = a.leer(|l| leer_capa(l, &nombre("rust"))).unwrap().unwrap();
    assert_eq!(rust.cuando.como_texto(), "vas a tocar Rust");
    assert_eq!(
        rust.ficheros
            .como_lista()
            .iter()
            .map(PatronDeFichero::como_texto)
            .collect::<Vec<_>>(),
        ["*.rs", "Cargo.toml"]
    );
    assert_eq!((rust.creada_en, rust.actualizada_en), (T0, T0));
    assert!(a.leer(|l| leer_capa(l, &nombre("nada"))).unwrap().is_none());
    let delatadas = a.leer(|l| capas_que_delata(l, r"C:\p\Cargo.toml")).unwrap();
    assert_eq!(delatadas, [nombre("rust")]);
    assert!(a
        .leer(|l| capas_que_delata(l, "c:/p/lib.js"))
        .unwrap()
        .is_empty());
}

#[test]
fn crear_una_capa_duplicada_falla() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    a.escribir(|t| crear_capa(t, &nombre("rust"), &cuando("x"), &patrones(&[])))
        .unwrap();
    let e = a
        .escribir(|t| crear_capa(t, &nombre("rust"), &cuando("otra"), &patrones(&[])))
        .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoCapas::Existe {
            nombre: "rust".into()
        }
    );
}

#[test]
fn retocar_cambia_lo_pedido_y_actualiza_la_fecha() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    a.escribir(|t| {
        crear_capa(t, &nombre("rust"), &cuando("antes"), &patrones(&["*.rs"]))?;
        // Retrasa la fecha para que se vea que el retoque la pone al día.
        t.conexion()
            .ejecutar("UPDATE capas SET actualizada_en = 1")?;
        Ok(())
    })
    .unwrap();
    a.escribir(|t| {
        retocar_capa(
            t,
            &nombre("rust"),
            &CambiosDeCapa {
                cuando: Some(cuando("después")),
                ficheros: None,
            },
        )
    })
    .unwrap();
    let c = a.leer(|l| leer_capa(l, &nombre("rust"))).unwrap().unwrap();
    assert_eq!(c.cuando.como_texto(), "después");
    assert_eq!(
        c.ficheros.como_lista().len(),
        1,
        "los patrones no se tocaron"
    );
    assert_eq!((c.creada_en, c.actualizada_en), (T0, T0));

    a.escribir(|t| {
        retocar_capa(
            t,
            &nombre("rust"),
            &CambiosDeCapa {
                cuando: None,
                ficheros: Some(patrones(&[])),
            },
        )
    })
    .unwrap();
    let c = a.leer(|l| leer_capa(l, &nombre("rust"))).unwrap().unwrap();
    assert_eq!(c.cuando.como_texto(), "después");
    assert!(c.ficheros.como_lista().is_empty());

    let sin_nada = a
        .escribir(|t| retocar_capa(t, &nombre("rust"), &CambiosDeCapa::default()))
        .unwrap_err();
    assert_eq!(motivo(sin_nada), MotivoCapas::SinCambios);
    let ausente = a
        .escribir(|t| {
            retocar_capa(
                t,
                &nombre("fantasma"),
                &CambiosDeCapa {
                    cuando: Some(cuando("x")),
                    ficheros: None,
                },
            )
        })
        .unwrap_err();
    assert_eq!(
        motivo(ausente),
        MotivoCapas::NoExiste {
            nombre: "fantasma".into()
        }
    );
}

#[test]
fn si_la_transaccion_se_deshace_no_queda_nada() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let r: Result<(), ErrorAlmacen> = a.escribir(|t| {
        crear_capa(t, &nombre("rust"), &cuando("x"), &patrones(&["*.rs"]))?;
        crear_capa(t, &nombre("php"), &cuando("y"), &patrones(&[]))?;
        Err(ErrorAlmacen::regla("fallo forzado al final del plan"))
    });
    assert!(r.is_err());
    assert!(a.leer(listar_capas).unwrap().is_empty());
}

#[test]
fn retirar_falla_si_queda_una_preferencia_en_la_capa() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    a.escribir(|t| {
        crear_capa(t, &nombre("rust"), &cuando("x"), &patrones(&[]))?;
        t.conexion()
            .preparar(ALTA_PREFERENCIA)?
            .ejecutar(&[&"h1", &"rust"])?;
        // Una preferencia de la base (capa NULL) no cuenta para ninguna capa.
        t.conexion()
            .preparar(ALTA_PREFERENCIA)?
            .ejecutar(&[&"h2", &crate::almacen::sqlite::Nulo])?;
        Ok(())
    })
    .unwrap();
    let e = a
        .escribir(|t| retirar_capa(t, &nombre("rust")))
        .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoCapas::EnUso {
            nombre: "rust".into(),
            preferencias: 1
        }
    );
    assert_eq!(a.leer(listar_capas).unwrap().len(), 1, "la capa sigue ahí");

    // Con la preferencia movida a la base, ya se puede retirar; retirar otra vez es un error.
    a.escribir(|t| {
        t.conexion().ejecutar("UPDATE memories SET capa = NULL")?;
        retirar_capa(t, &nombre("rust"))
    })
    .unwrap();
    assert!(a.leer(listar_capas).unwrap().is_empty());
    let e = a
        .escribir(|t| retirar_capa(t, &nombre("rust")))
        .unwrap_err();
    assert_eq!(
        motivo(e),
        MotivoCapas::NoExiste {
            nombre: "rust".into()
        }
    );
}

#[test]
fn una_fila_corrupta_da_error_con_tipo_y_se_puede_reparar_retocandola() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let corruptas: [(&str, &str, &str); 7] = [
        ("rota", "cuando", "esto no es json"),
        ("rota", "cuando", r#"{"a": 1}"#),
        ("rota", "cuando", "[1, 2]"),
        ("rota", "cuando", r#"["a\\b"]"#),
        ("rota", "cuando", r#"[""]"#),
        ("MAL NOMBRE", "cuando", "[]"),
        ("rota", "", "[]"),
    ];
    for (n, c, f) in corruptas {
        a.escribir(|t| {
            t.conexion().ejecutar("DELETE FROM capas")?;
            t.conexion().preparar(ALTA_CRUDA)?.ejecutar(&[&n, &c, &f])?;
            Ok(())
        })
        .unwrap();
        let e = a.leer(listar_capas).unwrap_err();
        assert!(
            matches!(motivo(e), MotivoCapas::FilaCorrupta { .. }),
            "{n} {c} {f}"
        );
        let e = a.leer(|l| capas_que_delata(l, "c:/p/main.rs")).unwrap_err();
        assert!(matches!(motivo(e), MotivoCapas::FilaCorrupta { .. }));
    }

    // Un `ficheros` desmesurado se rechaza sin llegar a interpretarlo.
    let enorme = format!("[\"{}\"]", "a".repeat(70_000));
    a.escribir(|t| {
        t.conexion().ejecutar("DELETE FROM capas")?;
        t.conexion()
            .preparar(ALTA_CRUDA)?
            .ejecutar(&[&"rota", &"cuando", &enorme])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        motivo(a.leer(listar_capas).unwrap_err()),
        MotivoCapas::FilaCorrupta { .. }
    ));

    // Retocar no lee la fila dañada: la repara.
    a.escribir(|t| {
        retocar_capa(
            t,
            &nombre("rota"),
            &CambiosDeCapa {
                cuando: None,
                ficheros: Some(patrones(&["*.rs"])),
            },
        )
    })
    .unwrap();
    assert_eq!(a.leer(listar_capas).unwrap().len(), 1);
}

/// Varios `**/` encadenados sobre una ruta larga que NO casa: retroceso polinómico de grado alto.
/// Debe terminar (con `false` o, si agota el presupuesto, con `LimiteDePasos`), nunca colgarse.
#[test]
fn varios_doble_asterisco_encadenados_terminan_dentro_del_limite() {
    let patron = PatronDeFichero::nuevo("**/a/**/a/**/a/**/a/**/a/**/a/**/b").unwrap();
    let ruta = RutaNormalizada::nueva(&"a/".repeat(2_000));
    let inicio = std::time::Instant::now();
    match patron.casa(&ruta) {
        Ok(casa) => assert!(!casa),
        Err(e) => assert!(matches!(motivo(e), MotivoCapas::LimiteDePasos { .. })),
    }
    assert!(
        inicio.elapsed() < std::time::Duration::from_secs(5),
        "tardó {:?}",
        inicio.elapsed()
    );
}
