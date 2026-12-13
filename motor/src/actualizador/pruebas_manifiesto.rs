//! Pruebas del manifiesto: ida y vuelta, y cada forma de estar mal (campos de más o de menos,
//! tipos, números, huella, tamaño, nombre, duplicados, objetivo ausente o desconocido).

use super::manifiesto::*;
use super::objetivo::Objetivo;
use super::version::Version;
use crate::cifra::Huella;
use crate::json::{self, Valor};

const EMITIDO_MS: i64 = 1_796_551_200_000; // 2026-12-06T10:00:00.000Z

fn activo(objetivo: Objetivo, version: &Version, semilla: &[u8]) -> Activo {
    Activo {
        objetivo,
        nombre: objetivo.artefacto(version),
        bytes: 1000 + semilla.len() as u64,
        sha256: Huella::de_contenido(semilla),
    }
}

/// El manifiesto de referencia de las pruebas (también lo firman las de la firma y la publicación).
pub(super) fn base() -> Manifiesto {
    let v = Version::nueva(5, 0, 0);
    Manifiesto::nuevo(
        v,
        2,
        1,
        EMITIDO_MS,
        vec![
            activo(Objetivo::WindowsX86_64, &v, b"w"),
            activo(Objetivo::LinuxX86_64, &v, b"l"),
            activo(Objetivo::MacosAarch64, &v, b"m"),
        ],
    )
    .unwrap()
}

/// El manifiesto base como árbol JSON, para romperlo por un sitio concreto.
pub(super) fn arbol() -> Valor {
    json::leer(&base().a_texto().unwrap()).unwrap()
}

fn leer_arbol(v: &Valor) -> Result<Manifiesto, ErrorManifiesto> {
    Manifiesto::leer(json::escribir(v).unwrap().as_bytes())
}

fn raiz(v: &mut Valor) -> &mut json::Objeto {
    match v {
        Valor::Objeto(o) => o,
        _ => panic!("el árbol base es un objeto"),
    }
}

fn activo_mut(v: &mut Valor, i: usize) -> &mut json::Objeto {
    match raiz(v).obtener_mut("activos") {
        Some(Valor::Lista(l)) => match l.get_mut(i) {
            Some(Valor::Objeto(o)) => o,
            _ => panic!("el árbol base no tiene esa forma"),
        },
        _ => panic!("el árbol base no tiene esa forma"),
    }
}

fn con_raiz(f: impl FnOnce(&mut json::Objeto)) -> Result<Manifiesto, ErrorManifiesto> {
    let mut v = arbol();
    f(raiz(&mut v));
    leer_arbol(&v)
}

fn con_activo(f: impl FnOnce(&mut json::Objeto)) -> Result<Manifiesto, ErrorManifiesto> {
    let mut v = arbol();
    f(activo_mut(&mut v, 0));
    leer_arbol(&v)
}

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

#[test]
fn ida_y_vuelta_exacta() {
    let m = base();
    let t = m.a_texto().unwrap();
    let leido = Manifiesto::leer(t.as_bytes()).unwrap();
    assert_eq!(leido, m);
    // Escribir lo leído da los mismos bytes: lo que se firma es lo que se interpreta.
    assert_eq!(leido.a_texto().unwrap(), t);
    assert_eq!(leido.version(), Version::nueva(5, 0, 0));
    assert_eq!((leido.esquema(), leido.proto()), (2, 1));
    assert_eq!(leido.emitido_ms(), EMITIDO_MS);
    assert_eq!(leido.ignorados(), 0);
    assert_eq!(leido.activos().len(), 3);
}

#[test]
fn el_texto_de_referencia_se_lee() {
    // Forma documentada en la cabecera del módulo, escrita a mano y no por el escritor.
    let t = r#"{"version":"5.0.0","esquema":2,"proto":1,"emitido":"2026-12-06T10:00:00.000Z",
        "activos":[{"objetivo":"x86_64-unknown-linux-gnu","nombre":"engram-5.0.0-x86_64-unknown-linux-gnu",
        "bytes":4096,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}]}"#;
    let m = Manifiesto::leer(t.as_bytes()).unwrap();
    let a = m.activo_para(Objetivo::LinuxX86_64).unwrap();
    assert_eq!(a.bytes, 4096);
    assert_eq!(a.sha256, Huella::de_contenido(b""));
    assert_eq!(m.emitido_ms(), EMITIDO_MS);
}

#[test]
fn activo_para_cada_objetivo_y_ausente() {
    let m = base();
    assert_eq!(
        m.activo_para(Objetivo::WindowsX86_64)
            .unwrap()
            .nombre
            .como_texto(),
        "engram-5.0.0-x86_64-pc-windows-msvc.exe"
    );
    assert_eq!(
        m.activo_para(Objetivo::LinuxAarch64),
        Err(ErrorManifiesto::SinActivoParaObjetivo {
            objetivo: "aarch64-unknown-linux-gnu"
        })
    );
}

#[test]
fn falta_cada_campo() {
    for c in ["version", "esquema", "proto", "emitido", "activos"] {
        let e = con_raiz(|o| {
            o.eliminar(c);
        })
        .unwrap_err();
        assert_eq!(e, ErrorManifiesto::CampoAusente { campo: c.into() }, "{c}");
    }
    for c in ["objetivo", "nombre", "bytes", "sha256"] {
        let e = con_activo(|o| {
            o.eliminar(c);
        })
        .unwrap_err();
        assert_eq!(
            e,
            ErrorManifiesto::CampoAusente {
                campo: format!("activos[0].{c}")
            },
            "{c}"
        );
    }
}

#[test]
fn sobra_un_campo_en_la_raiz_o_en_un_activo() {
    let e = con_raiz(|o| o.insertar("extra", Valor::Nulo)).unwrap_err();
    assert_eq!(
        e,
        ErrorManifiesto::CampoDesconocido {
            campo: "extra".into()
        }
    );
    let e = con_activo(|o| o.insertar("url", texto("https://x.test/f"))).unwrap_err();
    assert_eq!(
        e,
        ErrorManifiesto::CampoDesconocido {
            campo: "url".into()
        }
    );
}

#[test]
fn tipos_erroneos() {
    let casos: [(&str, Valor); 5] = [
        ("version", Valor::Numero(5.0)),
        ("esquema", texto("2")),
        ("proto", Valor::Booleano(true)),
        ("emitido", Valor::Numero(1.0)),
        ("activos", texto("nada")),
    ];
    for (c, mal) in casos {
        let e = con_raiz(|o| o.insertar(c, mal)).unwrap_err();
        assert_eq!(e, ErrorManifiesto::TipoErroneo { campo: c.into() }, "{c}");
    }
    let casos: [(&str, Valor); 4] = [
        ("objetivo", Valor::Nulo),
        ("nombre", Valor::Numero(0.0)),
        ("bytes", texto("10")),
        ("sha256", Valor::Lista(vec![])),
    ];
    for (c, mal) in casos {
        let e = con_activo(|o| o.insertar(c, mal)).unwrap_err();
        assert_eq!(
            e,
            ErrorManifiesto::TipoErroneo {
                campo: format!("activos[0].{c}")
            },
            "{c}"
        );
    }
    // Una entrada de `activos` que no es objeto, y una raíz que no lo es.
    let mut v = arbol();
    if let Some(Valor::Lista(l)) = raiz(&mut v).obtener_mut("activos") {
        l[0] = texto("no soy un objeto");
    }
    assert!(matches!(
        leer_arbol(&v),
        Err(ErrorManifiesto::NoEsObjeto { .. })
    ));
    assert!(matches!(
        Manifiesto::leer(b"[]"),
        Err(ErrorManifiesto::NoEsObjeto { .. })
    ));
}

#[test]
fn numeros_que_no_son_enteros_o_no_caben() {
    for (c, n) in [
        ("esquema", -1.0),
        ("esquema", 1.5),
        ("esquema", 4_294_967_296.0),
        ("proto", 1e300),
        ("proto", -0.5),
    ] {
        let e = con_raiz(|o| o.insertar(c, Valor::Numero(n))).unwrap_err();
        assert_eq!(e, ErrorManifiesto::NumeroFueraDeRango { campo: c.into() });
    }
    // Los extremos que sí caben.
    let m = con_raiz(|o| {
        o.insertar("esquema", Valor::Numero(0.0));
        o.insertar("proto", Valor::Numero(4_294_967_295.0));
    })
    .unwrap();
    assert_eq!((m.esquema(), m.proto()), (0, u32::MAX));
}

#[test]
fn version_no_valida_o_no_canonica() {
    for mala in ["5.0", "5.0.0-rc1", "", "05.0.0", "5.0.0 "] {
        let e = con_raiz(|o| o.insertar("version", texto(mala))).unwrap_err();
        assert!(matches!(e, ErrorManifiesto::Version(_)), "{mala:?}: {e}");
    }
    // `v5.0.0` es una versión pero no la forma canónica del manifiesto.
    let e = con_raiz(|o| o.insertar("version", texto("v5.0.0"))).unwrap_err();
    assert!(
        matches!(e, ErrorManifiesto::VersionNoCanonica { .. }),
        "{e}"
    );
}

#[test]
fn fecha_no_canonica() {
    for mala in [
        "2026-12-06",
        "2026-12-06T10:00:00Z",
        "2026-12-06T10:00:00.000+00:00",
        "2026-12-31T10:00:00.00Z",
        "2026-02-31T10:00:00.000Z",
        "ayer",
        "",
    ] {
        let e = con_raiz(|o| o.insertar("emitido", texto(mala))).unwrap_err();
        assert_eq!(e, ErrorManifiesto::FechaInvalida, "{mala:?}");
    }
}

#[test]
fn huella_malformada() {
    let buena = Huella::de_contenido(b"w").to_string();
    for mala in [
        "",
        &buena[..63],
        &format!("{buena}0"),
        &buena.to_uppercase(),
        &format!("{}g", &buena[..63]),
        &format!("0x{}", &buena[2..]),
    ] {
        let e = con_activo(|o| o.insertar("sha256", texto(mala))).unwrap_err();
        assert!(
            matches!(e, ErrorManifiesto::Huella { indice: 0, .. }),
            "{mala:?}: {e}"
        );
    }
}

#[test]
fn tamano_fuera_de_tope() {
    for malo in [0.0, TOPE_ACTIVO as f64 + 1.0, 9_007_199_254_740_991.0] {
        let e = con_activo(|o| o.insertar("bytes", Valor::Numero(malo))).unwrap_err();
        assert_eq!(
            e,
            ErrorManifiesto::TamanoFueraDeTope {
                indice: 0,
                bytes: malo as u64
            }
        );
    }
    // Más allá de lo que un `f64` cuenta exacto es un número fuera de rango, no un tamaño.
    let e = con_activo(|o| o.insertar("bytes", Valor::Numero(1e19))).unwrap_err();
    assert!(
        matches!(e, ErrorManifiesto::NumeroFueraDeRango { .. }),
        "{e}"
    );
    let e = con_activo(|o| o.insertar("bytes", Valor::Numero(10.5))).unwrap_err();
    assert!(
        matches!(e, ErrorManifiesto::NumeroFueraDeRango { .. }),
        "{e}"
    );
    // Los extremos válidos.
    for bien in [1.0, TOPE_ACTIVO as f64] {
        let m = con_activo(|o| o.insertar("bytes", Valor::Numero(bien))).unwrap();
        assert_eq!(m.activos()[0].bytes, bien as u64);
    }
}

#[test]
fn nombre_que_no_es_el_canonico_del_objetivo_y_la_version() {
    // Artefacto de otra versión, de otra plataforma, o un nombre cualquiera bajo el objetivo.
    for malo in [
        "engram-4.9.0-x86_64-pc-windows-msvc.exe",
        "engram-5.0.0-x86_64-unknown-linux-gnu",
        "engram-5.0.0-x86_64-pc-windows-msvc",
        "otra-cosa.exe",
    ] {
        let e = con_activo(|o| o.insertar("nombre", texto(malo))).unwrap_err();
        assert_eq!(
            e,
            ErrorManifiesto::NombreNoCanonico {
                objetivo: "x86_64-pc-windows-msvc"
            },
            "{malo}"
        );
    }
    // Nombres que ni siquiera son nombres de fichero.
    for malo in ["", "../engram.exe", "a/b", ".oculto", "a b"] {
        let e = con_activo(|o| o.insertar("nombre", texto(malo))).unwrap_err();
        assert!(
            matches!(e, ErrorManifiesto::Nombre { indice: 0, .. }),
            "{malo:?}: {e}"
        );
    }
}

#[test]
fn objetivo_repetido() {
    let mut v = arbol();
    let copia = match raiz(&mut v).obtener("activos") {
        Some(Valor::Lista(l)) => l[0].clone(),
        _ => panic!("el árbol base no tiene esa forma"),
    };
    if let Some(Valor::Lista(l)) = raiz(&mut v).obtener_mut("activos") {
        l.push(copia);
    }
    assert_eq!(
        leer_arbol(&v).unwrap_err(),
        ErrorManifiesto::ActivoDuplicado {
            objetivo: "x86_64-pc-windows-msvc"
        }
    );
}

#[test]
fn activos_vacios_demasiados_o_solo_desconocidos() {
    let e = con_raiz(|o| o.insertar("activos", Valor::Lista(vec![]))).unwrap_err();
    assert_eq!(e, ErrorManifiesto::SinActivos);
    let e = con_raiz(|o| {
        let desconocido = |i: usize| {
            json::objeto([
                ("objetivo", texto(&format!("riscv64-futuro-{i}"))),
                ("nombre", texto("x.bin")),
                ("bytes", Valor::Numero(1.0)),
                ("sha256", texto(&Huella::de_contenido(b"z").to_string())),
            ])
        };
        o.insertar(
            "activos",
            Valor::Lista((0..=MAX_ACTIVOS).map(desconocido).collect()),
        );
    })
    .unwrap_err();
    assert_eq!(
        e,
        ErrorManifiesto::DemasiadosActivos {
            entradas: MAX_ACTIVOS + 1
        }
    );
}

#[test]
fn objetivo_desconocido_se_valida_y_se_cuenta_pero_no_se_guarda() {
    let nuevo = |bytes: f64, sha: &str| {
        json::objeto([
            ("objetivo", texto("riscv64-unknown-linux-gnu")),
            ("nombre", texto("engram-5.0.0-riscv64-unknown-linux-gnu")),
            ("bytes", Valor::Numero(bytes)),
            ("sha256", texto(sha)),
        ])
    };
    let buena = Huella::de_contenido(b"r").to_string();
    let con = |extra: Valor| {
        let mut v = arbol();
        if let Some(Valor::Lista(l)) = raiz(&mut v).obtener_mut("activos") {
            l.push(extra);
        }
        leer_arbol(&v)
    };
    let m = con(nuevo(10.0, &buena)).unwrap();
    assert_eq!(m.ignorados(), 1);
    assert_eq!(m.activos().len(), 3);
    // Descartarlo no lo exime de la forma: huella o tamaño malos siguen siendo error.
    assert!(matches!(
        con(nuevo(10.0, "no-es-huella")),
        Err(ErrorManifiesto::Huella { indice: 3, .. })
    ));
    assert!(matches!(
        con(nuevo(0.0, &buena)),
        Err(ErrorManifiesto::TamanoFueraDeTope { indice: 3, .. })
    ));
    // Y una tripleta con mayúsculas o espacios no es una tripleta.
    for mala in ["", "RISCV", "riscv 64", "a/b", &"a".repeat(65)] {
        let e = con_activo(|o| o.insertar("objetivo", texto(mala))).unwrap_err();
        assert_eq!(
            e,
            ErrorManifiesto::ObjetivoMalFormado { indice: 0 },
            "{mala:?}"
        );
    }
}

#[test]
fn si_solo_trae_desconocidos_no_sirve_a_nadie() {
    let e = con_raiz(|o| {
        o.insertar(
            "activos",
            Valor::Lista(vec![json::objeto([
                ("objetivo", texto("riscv64-unknown-linux-gnu")),
                ("nombre", texto("x.bin")),
                ("bytes", Valor::Numero(1.0)),
                ("sha256", texto(&Huella::de_contenido(b"z").to_string())),
            ])]),
        );
    })
    .unwrap_err();
    assert_eq!(e, ErrorManifiesto::SinActivos);
}

#[test]
fn entrada_que_no_es_un_manifiesto() {
    let grande = vec![b' '; TOPE_MANIFIESTO + 1];
    assert_eq!(
        Manifiesto::leer(&grande).unwrap_err(),
        ErrorManifiesto::DemasiadoGrande {
            bytes: TOPE_MANIFIESTO + 1
        }
    );
    // Justo en el tope no es «demasiado grande» (aunque sea JSON inválido).
    assert!(!matches!(
        Manifiesto::leer(&vec![b' '; TOPE_MANIFIESTO]),
        Err(ErrorManifiesto::DemasiadoGrande { .. })
    ));
    assert_eq!(
        Manifiesto::leer(&[0xff, 0xfe, b'{']).unwrap_err(),
        ErrorManifiesto::NoEsTexto
    );
    for malo in ["", "{", "{\"version\":", "null", "5", "{} x"] {
        assert!(Manifiesto::leer(malo.as_bytes()).is_err(), "{malo:?}");
    }
    // Un objeto vacío: falta el primer campo.
    assert!(matches!(
        Manifiesto::leer(b"{}"),
        Err(ErrorManifiesto::CampoAusente { .. })
    ));
}

#[test]
fn nuevo_rechaza_lo_mismo_que_el_lector() {
    let v = Version::nueva(5, 0, 0);
    let w = activo(Objetivo::WindowsX86_64, &v, b"w");
    let ok = |a: Vec<Activo>, ms: i64| Manifiesto::nuevo(v, 2, 1, ms, a);
    assert_eq!(
        ok(vec![], EMITIDO_MS).unwrap_err(),
        ErrorManifiesto::SinActivos
    );
    assert!(matches!(
        ok(vec![w.clone(), w.clone()], EMITIDO_MS),
        Err(ErrorManifiesto::ActivoDuplicado { .. })
    ));
    let mut otro = w.clone();
    otro.nombre = Objetivo::LinuxX86_64.artefacto(&v);
    assert!(matches!(
        ok(vec![otro], EMITIDO_MS),
        Err(ErrorManifiesto::NombreNoCanonico { .. })
    ));
    let mut cero = w.clone();
    cero.bytes = 0;
    assert!(matches!(
        ok(vec![cero], EMITIDO_MS),
        Err(ErrorManifiesto::TamanoFueraDeTope { .. })
    ));
    assert_eq!(
        ok(vec![w.clone()], i64::MAX).unwrap_err(),
        ErrorManifiesto::FechaInvalida
    );
    assert!(ok(vec![w], 0).is_ok());
}

// ---------------------------------------------------------------------------------------------
// VSIX de la extensión de VS Code como activos `vsix-<destino>`.
// ---------------------------------------------------------------------------------------------

fn vsix(objetivo: Objetivo, version: &Version, semilla: &[u8]) -> Activo {
    Activo {
        objetivo,
        nombre: objetivo.vsix(version),
        bytes: 2000 + semilla.len() as u64,
        sha256: Huella::de_contenido(semilla),
    }
}

/// Los cinco ejecutables y las cinco VSIX: lo que publicará una release completa.
fn completo() -> Manifiesto {
    let v = Version::nueva(5, 0, 0);
    let ejecutables = Objetivo::TODOS
        .iter()
        .map(|o| activo(*o, &v, o.tripleta().as_bytes()))
        .collect();
    let extensiones = Objetivo::TODOS
        .iter()
        .map(|o| vsix(*o, &v, o.destino_vsix().as_bytes()))
        .collect();
    Manifiesto::con_extensiones(v, 2, 1, EMITIDO_MS, ejecutables, extensiones).unwrap()
}

fn arbol_completo() -> Valor {
    json::leer(&completo().a_texto().unwrap()).unwrap()
}

fn lista_de_activos(v: &mut Valor) -> &mut Vec<Valor> {
    match raiz(v).obtener_mut("activos") {
        Some(Valor::Lista(l)) => l,
        _ => panic!("el árbol no tiene lista de activos"),
    }
}

/// Un manifiesto con cinco ejecutables y cinco VSIX se lee, devuelve ambas listas y se escribe
/// con la MISMA forma canónica de siempre (los cuatro campos de cada activo, ejecutables
/// primero): sin campo nuevo.
#[test]
fn cinco_ejecutables_y_cinco_vsix_ida_y_vuelta() {
    let m = completo();
    let texto = m.a_texto().unwrap();
    let leido = Manifiesto::leer(texto.as_bytes()).unwrap();
    assert_eq!(leido, m);
    assert_eq!(leido.a_texto().unwrap(), texto);
    assert_eq!((leido.activos().len(), leido.extensiones().len()), (5, 5));
    assert_eq!(leido.ignorados(), 0);
    for o in Objetivo::TODOS {
        assert_eq!(
            leido.extension_para(o).unwrap().nombre.como_texto(),
            format!("sugo-engram-{}-5.0.0.vsix", o.destino_vsix())
        );
        assert_eq!(
            leido.activo_para(o).unwrap().nombre,
            o.artefacto(&Version::nueva(5, 0, 0))
        );
    }
    // Forma: la raíz con sus cinco campos y cada activo con sus cuatro, también las VSIX.
    let arbol = arbol_completo();
    assert_eq!(raiz(&mut arbol.clone()).len(), 5);
    let mut arbol = arbol;
    let lista = lista_de_activos(&mut arbol);
    assert_eq!(lista.len(), 10);
    for (i, entrada) in lista.iter().enumerate() {
        let o = entrada.como_objeto().unwrap();
        let claves: Vec<&str> = o.iter().map(|(c, _)| c).collect();
        assert_eq!(claves, ["objetivo", "nombre", "bytes", "sha256"], "{i}");
        let objetivo = o.obtener("objetivo").unwrap().como_texto().unwrap();
        assert_eq!(objetivo.starts_with("vsix-"), i >= 5, "{objetivo}");
    }
}

/// Lo firmado y servido por el camino de confianza (`verificar`) devuelve las dos listas.
#[test]
fn verificar_acepta_un_manifiesto_con_vsix() {
    use super::firma::FirmaPublicada;
    use super::pruebas_canal::{clave, llavero};
    let texto = completo().a_texto().unwrap();
    let firma = FirmaPublicada::firmar(texto.as_bytes(), &clave(1)).a_texto();
    let v = Manifiesto::verificar(texto.as_bytes(), firma.as_bytes(), &llavero(1)).unwrap();
    assert_eq!(v.manifiesto(), &completo());
    assert_eq!(v.manifiesto().extensiones().len(), 5);
}

/// Tabla de VSIX que el lector rechaza: nombre de otra versión, de otro destino, uno cualquiera,
/// y un duplicado. Todas bajo un `objetivo` conocido, así que no pueden esconderse como ignoradas.
#[test]
fn vsix_mal_nombrada_o_duplicada_se_rechaza() {
    let destino = Objetivo::LinuxX86_64.destino_vsix();
    let casos: [(&str, ErrorManifiesto); 4] = [
        (
            "sugo-engram-linux-x64-4.9.0.vsix",
            ErrorManifiesto::ExtensionNoCanonica { destino },
        ),
        (
            "sugo-engram-win32-x64-5.0.0.vsix",
            ErrorManifiesto::ExtensionNoCanonica { destino },
        ),
        (
            "otra-cosa.vsix",
            ErrorManifiesto::ExtensionNoCanonica { destino },
        ),
        // Un nombre de fichero válido pero con el del EJECUTABLE: no es la VSIX.
        (
            "engram-5.0.0-x86_64-unknown-linux-gnu",
            ErrorManifiesto::ExtensionNoCanonica { destino },
        ),
    ];
    for (nombre, esperado) in casos {
        let mut a = arbol_completo();
        // Índice 6 = VSIX de Linux x86_64 (cinco ejecutables, luego Windows, Linux...).
        match lista_de_activos(&mut a).get_mut(6) {
            Some(Valor::Objeto(o)) => o.insertar("nombre", texto(nombre)),
            _ => panic!("el árbol no tiene esa forma"),
        }
        assert_eq!(leer_arbol(&a).unwrap_err(), esperado, "{nombre}");
    }
    // Nombres que ni siquiera son nombres de fichero siguen siendo `Nombre`.
    let mut a = arbol_completo();
    match lista_de_activos(&mut a).get_mut(6) {
        Some(Valor::Objeto(o)) => o.insertar("nombre", texto("../x.vsix")),
        _ => panic!("el árbol no tiene esa forma"),
    }
    assert!(matches!(
        leer_arbol(&a),
        Err(ErrorManifiesto::Nombre { indice: 6, .. })
    ));
    // Dos VSIX del mismo destino.
    let mut a = arbol_completo();
    let copia = lista_de_activos(&mut a)[6].clone();
    lista_de_activos(&mut a).push(copia);
    assert_eq!(
        leer_arbol(&a).unwrap_err(),
        ErrorManifiesto::ExtensionDuplicada { destino }
    );
}

/// Un `vsix-<destino>` que este ejecutable no conoce (un destino añadido después) se valida en
/// forma y se cuenta entre los ignorados, como una tripleta desconocida: no rompe el manifiesto
/// ni entra en las listas.
#[test]
fn vsix_de_destino_desconocido_se_ignora() {
    let mut a = arbol_completo();
    let extra = json::objeto([
        ("objetivo", texto("vsix-riscv64-futuro")),
        ("nombre", texto("sugo-engram-riscv64-futuro-5.0.0.vsix")),
        ("bytes", Valor::Numero(10.0)),
        ("sha256", texto(&Huella::de_contenido(b"r").to_string())),
    ]);
    lista_de_activos(&mut a).push(extra);
    let m = leer_arbol(&a).unwrap();
    assert_eq!(m.ignorados(), 1);
    assert_eq!((m.activos().len(), m.extensiones().len()), (5, 5));
    // Sigue pasando por el filtro de forma: una huella mala es error aunque se vaya a ignorar.
    match lista_de_activos(&mut a).last_mut() {
        Some(Valor::Objeto(o)) => o.insertar("sha256", texto("no-es-huella")),
        _ => panic!("el árbol no tiene esa forma"),
    }
    assert!(matches!(
        leer_arbol(&a),
        Err(ErrorManifiesto::Huella { indice: 10, .. })
    ));
}

#[test]
fn vsix_sin_ejecutables_no_sirve_a_nadie_y_la_ausente_se_dice() {
    // Solo VSIX: sin ejecutable no hay release que sirva.
    let v = Version::nueva(5, 0, 0);
    let e = Manifiesto::con_extensiones(
        v,
        2,
        1,
        EMITIDO_MS,
        vec![],
        vec![vsix(Objetivo::WindowsX86_64, &v, b"w")],
    )
    .unwrap_err();
    assert_eq!(e, ErrorManifiesto::SinActivos);
    // Un manifiesto sin VSIX lee bien y no trae ninguna.
    let m = base();
    assert!(m.extensiones().is_empty());
    assert_eq!(
        m.extension_para(Objetivo::WindowsX86_64),
        Err(ErrorManifiesto::SinExtensionParaObjetivo {
            destino: "win32-x64"
        })
    );
    // El manifiesto de referencia no cambia de bytes por existir las VSIX.
    assert!(!m.a_texto().unwrap().contains("vsix"));
}

#[test]
fn con_extensiones_rechaza_lo_mismo_que_el_lector() {
    let v = Version::nueva(5, 0, 0);
    let w = activo(Objetivo::WindowsX86_64, &v, b"w");
    let x = vsix(Objetivo::WindowsX86_64, &v, b"x");
    let ok = |e: Vec<Activo>| Manifiesto::con_extensiones(v, 2, 1, EMITIDO_MS, vec![w.clone()], e);
    assert!(ok(vec![x.clone()]).is_ok());
    assert_eq!(
        ok(vec![x.clone(), x.clone()]).unwrap_err(),
        ErrorManifiesto::ExtensionDuplicada {
            destino: "win32-x64"
        }
    );
    let mut otra_version = x.clone();
    otra_version.nombre = Objetivo::WindowsX86_64.vsix(&Version::nueva(5, 0, 1));
    assert_eq!(
        ok(vec![otra_version]).unwrap_err(),
        ErrorManifiesto::ExtensionNoCanonica {
            destino: "win32-x64"
        }
    );
    // El nombre del EJECUTABLE no vale como VSIX y el de la VSIX no vale como ejecutable.
    let mut cruzado = x.clone();
    cruzado.nombre = w.nombre.clone();
    assert!(matches!(
        ok(vec![cruzado]),
        Err(ErrorManifiesto::ExtensionNoCanonica { .. })
    ));
    let mut cruzado = w.clone();
    cruzado.nombre = x.nombre.clone();
    assert!(matches!(
        Manifiesto::nuevo(v, 2, 1, EMITIDO_MS, vec![cruzado]),
        Err(ErrorManifiesto::NombreNoCanonico { .. })
    ));
    let mut cero = x.clone();
    cero.bytes = 0;
    assert_eq!(
        ok(vec![cero]).unwrap_err(),
        ErrorManifiesto::TamanoFueraDeTope {
            indice: 1,
            bytes: 0
        }
    );
    // El tope de entradas cuenta ejecutables y VSIX juntos: 5 + 5 caben, 1 + 32 no.
    let muchas: Vec<Activo> = (0..MAX_ACTIVOS).map(|_| x.clone()).collect();
    assert_eq!(
        ok(muchas).unwrap_err(),
        ErrorManifiesto::DemasiadosActivos {
            entradas: MAX_ACTIVOS + 1
        }
    );
}

/// COMPATIBILIDAD HACIA ATRÁS. Lector de referencia con las reglas exactas que tenían los
/// clientes ya construidos ANTES de existir las VSIX: de cada activo, forma estricta (cuatro
/// campos, tripleta de `[a-z0-9_.-]` de 1 a 64, nombre de artefacto, tamaño en rango, huella) y,
/// si el `objetivo` no es una de las cinco tripletas, se CUENTA como ignorado. Está escrito aquí
/// a propósito, sin reutilizar el lector nuevo: un cliente ya publicado no cambia aunque cambie
/// el lector. Si esta prueba cae, un manifiesto con VSIX rompería a esos clientes.
fn lector_anterior(bytes: &[u8]) -> Result<(Vec<String>, usize), String> {
    let raiz = json::leer(std::str::from_utf8(bytes).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let o = raiz.como_objeto().ok_or("no es objeto")?;
    if o.len() != 5 {
        return Err("campos de la raíz".into());
    }
    let lista = o
        .obtener("activos")
        .and_then(Valor::como_lista)
        .ok_or("sin activos")?;
    let (mut conocidos, mut ignorados) = (Vec::new(), 0usize);
    for entrada in lista {
        let a = entrada.como_objeto().ok_or("activo no es objeto")?;
        if a.len() != 4 {
            return Err("campos del activo".into());
        }
        let campo = |c: &str| a.obtener(c).and_then(Valor::como_texto).ok_or("campo");
        let objetivo = campo("objetivo")?;
        let tripleta = !objetivo.is_empty()
            && objetivo.len() <= 64
            && objetivo
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b));
        if !tripleta {
            return Err("objetivo mal formado".into());
        }
        super::objetivo::NombreArtefacto::leer(campo("nombre")?).map_err(|e| e.to_string())?;
        Huella::leer(campo("sha256")?).map_err(|e| e.to_string())?;
        let bytes = a
            .obtener("bytes")
            .and_then(Valor::como_numero)
            .ok_or("bytes")?;
        if !(1.0..=TOPE_ACTIVO as f64).contains(&bytes) {
            return Err("tamaño".into());
        }
        if Objetivo::desde_tripleta(objetivo).is_some() {
            conocidos.push(objetivo.to_string());
        } else {
            ignorados += 1;
        }
    }
    if conocidos.is_empty() {
        return Err("sin activos conocidos".into());
    }
    Ok((conocidos, ignorados))
}

#[test]
fn el_lector_anterior_acepta_el_manifiesto_con_vsix_y_solo_las_ignora() {
    let con = completo().a_texto().unwrap();
    let (conocidos, ignorados) = lector_anterior(con.as_bytes()).unwrap();
    // Los cinco ejecutables siguen siendo lo único que ve, y las cinco VSIX son «ignorados».
    let esperados: Vec<String> = Objetivo::TODOS
        .iter()
        .map(|o| o.tripleta().to_string())
        .collect();
    assert_eq!(conocidos, esperados);
    assert_eq!(ignorados, 5);
    // Y quitar las VSIX deja exactamente el manifiesto de antes: nada más cambió.
    let mut sin = arbol_completo();
    lista_de_activos(&mut sin).truncate(5);
    let (conocidos, ignorados) = lector_anterior(json::escribir(&sin).unwrap().as_bytes()).unwrap();
    assert_eq!((conocidos, ignorados), (esperados, 0));
}
