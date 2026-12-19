// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! Una instalación SIN repositorio (solo el ejecutable en `<raíz>/bin/`, sin `package.json`)
//! tiene raíz y arranca; un ejecutable suelto, o en un `bin/` sin marcador, da un error claro.
//!
//! Todo ocurre en un cajón temporal aislado (`comun::entorno`): ni el hogar, ni el `.env`, ni la
//! base ni el demonio reales se tocan. El ejecutable bajo prueba se COPIA al cajón: lo que decide
//! la raíz es dónde está el binario en marcha.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::cajon::Cajon;
use comun::proceso::texto_de as texto;
use engram_motor::rutas::instalacion;
use std::path::{Path, PathBuf};

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Todo lo que hay bajo `dir` (rutas relativas, ordenadas, con el contenido de los ficheros), para
/// comparar el disco antes y después. Los ejecutables de `bin/` constan solo por el nombre.
fn instantanea(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    fn rec(base: &Path, dir: &Path, v: &mut Vec<(String, Option<Vec<u8>>)>) {
        let Ok(entradas) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entradas.flatten() {
            let ruta = e.path();
            let rel = ruta
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if ruta.is_dir() {
                v.push((format!("{rel}/"), None));
                rec(base, &ruta, v);
            } else if rel.starts_with("bin/") {
                v.push((rel, None));
            } else {
                v.push((rel, Some(std::fs::read(&ruta).unwrap())));
            }
        }
    }
    let mut v = Vec::new();
    rec(dir, dir, &mut v);
    v.sort();
    v
}

/// La sección «Paso 2 · Plan» de la salida de `instalar` (hasta el paso siguiente o el final).
fn seccion_plan(t: &str) -> String {
    let desde = t.find("Paso 2 \u{b7} Plan").unwrap();
    let resto = &t[desde..];
    let hasta = resto.find("Paso 3").unwrap_or(resto.len());
    resto[..hasta].to_string()
}

/// Instalación 5.0 fabricada: `<cajon>/raiz/bin/engram` + el marcador que escribe el instalador
/// (su único dueño es `instalacion::marcar`; la prueba no lo reescribe a mano).
fn instalacion_5(c: &Cajon) -> (PathBuf, PathBuf) {
    let exe = c.instalar(EXE);
    (c.raiz(), exe)
}

#[test]
fn una_instalacion_sin_repositorio_resuelve_su_raiz_y_materializa_los_datos() {
    let c = Cajon::nuevo("raiz-sin-repo");
    let (raiz, exe) = instalacion_5(&c);
    assert!(!raiz.join("package.json").exists());

    // `instalar` resuelve la raíz por el marcador y crea lo que el repositorio traía.
    let o = c.lanzar(&exe, &["instalar", "--apply", "--yes"]);
    assert!(o.status.success(), "{}", texto(&o));
    assert!(
        texto(&o).contains("Datos del producto: creado"),
        "{}",
        texto(&o)
    );
    // Byte a byte los del repositorio: una sola fuente.
    assert_eq!(
        std::fs::read(raiz.join("recursos").join("adn.json")).unwrap(),
        std::fs::read(comun::raiz_repo().join("recursos").join("adn.json")).unwrap()
    );
    let semilla = Path::new("data").join("anchors-qwen-gguf.default.json");
    assert_eq!(
        std::fs::read(raiz.join(&semilla)).unwrap(),
        std::fs::read(comun::raiz_repo().join(&semilla)).unwrap()
    );
    assert!(raiz.join(".env").exists(), "el .env va a la raíz resuelta");

    // `verificar` ve el genoma y compara el ejecutable de bin/ con el proceso en marcha.
    let v = texto(&c.lanzar(&exe, &["verificar"]));
    assert!(v.contains("Genoma ADN"), "{v}");
    assert!(v.contains("\u{2705} Genoma ADN"), "{v}");
    assert!(
        v.contains("\u{2705} Ejecutable de Engram (bin/engram)"),
        "{v}"
    );

    // `doctor` ya mira los modelos bajo la raíz de la instalación, no bajo `.`.
    let d = texto(&c.lanzar(&exe, &["doctor"]));
    assert!(
        d.contains(&raiz.join("data").to_string_lossy().into_owned()),
        "{d}"
    );

    // Un segundo `instalar` no vuelve a crear nada.
    let o = c.lanzar(&exe, &["instalar", "--apply", "--yes"]);
    assert!(o.status.success(), "{}", texto(&o));
    assert!(!texto(&o).contains("Datos del producto"), "{}", texto(&o));
}

#[test]
fn un_genoma_editado_no_se_pisa() {
    let c = Cajon::nuevo("raiz-genoma-editado");
    let (raiz, exe) = instalacion_5(&c);
    assert!(c
        .lanzar(&exe, &["instalar", "--apply", "--yes"])
        .status
        .success());
    let ruta = raiz.join("recursos").join("adn.json");
    let editado = format!("{}\n", std::fs::read_to_string(&ruta).unwrap());
    std::fs::write(&ruta, &editado).unwrap();
    assert!(c
        .lanzar(&exe, &["instalar", "--apply", "--yes"])
        .status
        .success());
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), editado);
}

#[test]
fn si_falta_el_genoma_la_lectura_lo_dice_y_instalar_lo_repone() {
    let c = Cajon::nuevo("raiz-sin-genoma");
    let (raiz, exe) = instalacion_5(&c);
    // Sin fichero: la lectura falla y lo dice, no lee nada incrustado a escondidas.
    let a = c.lanzar(&exe, &["adn"]);
    assert_eq!(a.status.code(), Some(1), "{}", texto(&a));
    assert!(
        texto(&a).contains("no se pudo cargar el genoma"),
        "{}",
        texto(&a)
    );
    assert!(!raiz.join("recursos").join("adn.json").exists());
    // La simulación avisa y no escribe.
    let s = c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]);
    assert!(
        texto(&s).contains("Faltan datos del producto"),
        "{}",
        texto(&s)
    );
    assert!(!raiz.join("recursos").join("adn.json").exists());
    // Aplicar lo repone.
    assert!(c
        .lanzar(&exe, &["instalar", "--apply", "--yes"])
        .status
        .success());
    assert!(c.lanzar(&exe, &["adn"]).status.success());
}

/// D-704: el modo interactivo no escribe nada antes de confirmar. Con «n» el disco queda tal cual.
#[test]
fn interactivo_con_no_no_deja_nada_nuevo_en_disco() {
    let c = Cajon::nuevo("raiz-interactivo-no");
    let (raiz, exe) = instalacion_5(&c);
    let antes = instantanea(&raiz);
    // GPU apagada como en el banco del instalador: el plan que se confirma incluye la decisión de
    // la GPU, así que el sondeo ocurre ANTES del «no» (legítimo), y en una máquina con NVIDIA el
    // controlador deja su caché en `$HOME/.nv`, que aquí es el hogar aislado que se exige vacío.
    let o = c.lanzar_con(
        &exe,
        &["instalar"],
        &[("ENGRAM_GPU", "off")],
        Some("s\n\n\nn\n".as_bytes()),
    );
    assert!(o.status.success(), "{}", texto(&o));
    assert!(
        texto(&o).contains("Faltan datos del producto"),
        "{}",
        texto(&o)
    );
    assert!(texto(&o).contains("No se ha tocado nada"), "{}", texto(&o));
    assert!(!raiz.join("recursos").exists());
    assert_eq!(instantanea(&raiz), antes, "un «no» no puede escribir nada");
    // El hogar aislado (donde se cablearía el cliente) queda vacío.
    assert!(instantanea(&c.cajon.join("hogar")).is_empty());
}

/// D-704: confirmar con «s» deja el mismo resultado que `--apply`.
#[test]
fn interactivo_con_si_equivale_a_apply() {
    let a = Cajon::nuevo("raiz-interactivo-si");
    let (raiz_a, exe_a) = instalacion_5(&a);
    let o = a.lanzar_con(&exe_a, &["instalar"], &[], Some("s\n\n\ns\n".as_bytes()));
    assert!(o.status.success(), "{}", texto(&o));
    assert!(
        texto(&o).contains("Datos del producto: creado"),
        "{}",
        texto(&o)
    );

    let b = Cajon::nuevo("raiz-interactivo-apply");
    let (raiz_b, exe_b) = instalacion_5(&b);
    assert!(b.lanzar(&exe_b, &["instalar", "--apply"]).status.success());
    // Dos cosas legítimamente distintas entre ejecuciones se neutralizan: la marca «Generado:» del
    // `.env` (lleva la hora) y la ruta ABSOLUTA de cada cajón, que el registro
    // `data/carpetas-cableadas.json` guarda a propósito (en JSON las barras de Windows van
    // escapadas, `\\`, de ahí las tres variantes). Lo que queda es lo que la instalación decide.
    let neutra =
        |cajon: &Path, v: Vec<(String, Option<Vec<u8>>)>| -> Vec<(String, Option<String>)> {
            let plana = cajon.to_string_lossy().into_owned();
            let escapada = plana.replace('\\', "\\\\");
            let barras = plana.replace('\\', "/");
            v.into_iter()
                .map(|(r, c)| {
                    let texto = c.map(|b| {
                        String::from_utf8_lossy(&b)
                            .lines()
                            .filter(|l| !l.starts_with("# Generado:"))
                            .map(|l| {
                                l.replace(&escapada, "<CAJON>")
                                    .replace(&plana, "<CAJON>")
                                    .replace(&barras, "<CAJON>")
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    });
                    (r, texto)
                })
                .collect()
        };
    assert_eq!(
        neutra(&a.cajon, instantanea(&raiz_a)),
        neutra(&b.cajon, instantanea(&raiz_b))
    );
}

/// D-704: el plan sale idéntico con los datos del producto ausentes que con ellos presentes.
#[test]
fn el_plan_es_el_mismo_con_los_datos_ausentes_o_presentes() {
    let c = Cajon::nuevo("raiz-plan-igual");
    let (raiz, exe) = instalacion_5(&c);
    let ausentes = texto(&c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]));
    assert!(!raiz.join("recursos").exists());
    std::fs::create_dir_all(raiz.join("recursos")).unwrap();
    std::fs::copy(
        comun::raiz_repo().join("recursos").join("adn.json"),
        raiz.join("recursos").join("adn.json"),
    )
    .unwrap();
    let semilla = Path::new("data").join("anchors-qwen-gguf.default.json");
    std::fs::create_dir_all(raiz.join("data")).unwrap();
    std::fs::copy(comun::raiz_repo().join(&semilla), raiz.join(&semilla)).unwrap();
    let presentes = texto(&c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]));
    assert!(!presentes.contains("Faltan datos"), "{presentes}");
    assert_eq!(seccion_plan(&ausentes), seccion_plan(&presentes));
}

#[test]
fn un_ejecutable_suelto_da_un_error_claro_sin_panico() {
    let c = Cajon::nuevo("raiz-suelto");
    let exe = c.colocar(EXE, "descargas");
    let o = c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]);
    let t = texto(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("no se encontró la raíz de Engram"), "{t}");
    assert!(t.contains("data/engram-raiz.json"), "{t}");
    assert!(!t.contains("panicked"), "{t}");
}

/// Fallo inyectado: aceptar como raíz el padre de CUALQUIER `bin/`. Un ejecutable en un `bin/`
/// sin marcador (como `/usr/local/bin` o `~/.cargo/bin`) no es una instalación.
#[test]
fn el_padre_de_un_bin_sin_marcador_no_es_raiz() {
    let c = Cajon::nuevo("raiz-bin-ajeno");
    let exe = c.colocar(EXE, "usr-local/bin");
    let o = c.lanzar(&exe, &["instalar", "--apply", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", texto(&o));
    assert!(
        texto(&o).contains("no se encontró la raíz"),
        "{}",
        texto(&o)
    );
    // Y no se escribió nada fuera de lo suyo.
    assert!(!c.cajon.join("usr-local").join("data").exists());
    assert!(!c.cajon.join("usr-local").join("recursos").exists());
}

/// Un marcador que no está en el padre inmediato de `bin/` no sirve (p. ej. el ejecutable en
/// `<raíz>/bin/hondo/`).
#[test]
fn el_marcador_solo_vale_para_el_padre_inmediato_de_bin() {
    let c = Cajon::nuevo("raiz-hondo");
    instalacion::marcar(&c.cajon.join("raiz")).unwrap();
    let exe = c.colocar(EXE, "raiz/bin/hondo");
    let o = c.lanzar(&exe, &["instalar", "--dry-run", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", texto(&o));
}

/// El repositorio de desarrollo se comporta como siempre: raíz por `package.json`, sin marcador.
#[test]
fn el_repositorio_de_desarrollo_sigue_resolviendose_por_package_json() {
    let c = Cajon::nuevo("raiz-repo");
    let o = c.lanzar(Path::new(EXE), &["instalar", "--dry-run", "--yes"]);
    assert!(o.status.success(), "{}", texto(&o));
    let t = texto(&o);
    assert!(!t.contains("Faltan datos del producto"), "{t}");
}
