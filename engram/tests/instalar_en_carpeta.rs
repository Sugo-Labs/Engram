// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! `engram instalar --en <carpeta>` (primera instalación desde un ejecutable suelto) como PROCESO
//! en un cajón aislado (`comun::entorno`: hogar, temporal y base propios; ni el `.env`, ni el
//! demonio, ni la configuración de ningún cliente reales). El ejecutable suelto es una COPIA del
//! de la prueba fuera de toda raíz, como uno recién descargado.
//!
//! Se prueba: simulación sin `--apply`, instalación completa (raíz marcada, ejecutable idéntico
//! en `bin/`, datos de producto y relevo al `instalar` normal), idempotencia, negativa ante
//! contenido ajeno o un clon, la retoma tras un corte entre pasos (raíz marcada sin ejecutable),
//! `--ruta-por-defecto`, el anti-retroceso (E4 b) y el encadenado de `engram preparar` (E4 c).
//!
//! Ninguna prueba descarga un modelo ni sale a la red: las que aplican pasan `--sin-modelo`, y la
//! única que deja correr `preparar` lo hace con `HF_ENDPOINT` apuntado a un puerto sin servidor
//! (`comun::entorno`), de modo que la descarga falla al instante.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::permisos::{abrir_a_otros, entran_otros, permisos};
use comun::proceso::{nombre_exe, texto_de};
use engram_motor::cifra::Huella;
use engram_motor::config::Config;
use engram_motor::rutas::instalacion;
use engram_motor::servicio::PlataformaServicio;
use std::path::{Path, PathBuf};
use std::process::Output;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Cajón con el ejecutable SUELTO (fuera de toda raíz, como uno recién descargado).
struct Cajon {
    base: comun::cajon::Cajon,
    suelto: PathBuf,
}

impl Cajon {
    fn nuevo(nombre: &str) -> Self {
        let base = comun::cajon::Cajon::nuevo(nombre);
        let suelto = base.colocar(EXE, "descargas");
        Self { base, suelto }
    }

    fn destino(&self) -> PathBuf {
        self.base.cajon.join("instalada")
    }

    fn lanzar(&self, exe: &Path, args: &[&str]) -> Output {
        self.base.lanzar(exe, args)
    }

    /// `engram instalar --en <destino> <extra>` desde el ejecutable suelto.
    fn en(&self, extra: &[&str]) -> Output {
        let destino = self.destino();
        let mut args = vec!["instalar", "--en", destino.to_str().unwrap()];
        args.extend_from_slice(extra);
        self.lanzar(&self.suelto, &args)
    }
}

/// Nombres de lo que hay en `bin/`.
fn en_bin(raiz: &Path) -> Vec<String> {
    comun::proceso::nombres_en(&raiz.join("bin"))
}

#[test]
fn sin_apply_solo_cuenta_lo_que_haria() {
    let c = Cajon::nuevo("en-simula");
    let o = c.en(&[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("--apply"));
    assert!(!c.destino().exists(), "no debe crear nada sin --apply");
}

#[test]
fn apply_con_dry_run_es_un_error_de_uso_y_no_crea_nada() {
    // D-671: antes `--dry-run` ganaba en silencio; ahora la contradicción se rechaza con el código
    // de uso, sin llegar a mirar la carpeta.
    let c = Cajon::nuevo("en-dry-gana");
    let o = c.en(&["--apply", "--dry-run"]);
    assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("--apply y --dry-run no se combinan"),
        "{}",
        texto_de(&o)
    );
    assert!(
        !c.destino().exists(),
        "no debe crear nada: {}",
        texto_de(&o)
    );
}

#[test]
fn instala_desde_un_ejecutable_suelto_y_es_idempotente() {
    let c = Cajon::nuevo("en-apply");
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let raiz = c.destino();
    assert!(instalacion::es_raiz(&raiz), "raíz marcada");
    // El `instalar` relanzado corre con la carpeta de datos como carpeta de trabajo: está dentro de
    // la raíz y no se apunta (desinstalar «retiraría» de dentro de lo que borra).
    assert!(
        !raiz
            .join("data")
            .join(engram_motor::instalador::carpetas_cableadas::NOMBRE)
            .exists(),
        "la carpeta de trabajo de la primera instalación no debe apuntarse"
    );
    let colocado = raiz.join("bin").join(nombre_exe());
    assert_eq!(
        Huella::de_fichero(&colocado).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap(),
        "ejecutable idéntico"
    );
    assert!(raiz.join("recursos").join("adn.json").exists());
    assert_eq!(en_bin(&raiz), vec![nombre_exe()]);
    let marcador = std::fs::read(raiz.join("data").join(instalacion::NOMBRE_MARCADOR)).unwrap();

    // Repetir desde el suelto y desde el ya colocado (mismo fichero de origen y destino).
    for desde in [c.suelto.clone(), colocado.clone()] {
        let destino = raiz.to_str().unwrap().to_string();
        let o = c.lanzar(
            &desde,
            &["instalar", "--en", &destino, "--apply", "--sin-modelo"],
        );
        assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
        assert_eq!(
            en_bin(&raiz),
            vec![nombre_exe()],
            "sin restos ni duplicados"
        );
        assert_eq!(
            std::fs::read(raiz.join("data").join(instalacion::NOMBRE_MARCADOR)).unwrap(),
            marcador
        );
    }
}

#[test]
fn se_niega_ante_contenido_ajeno_y_ante_un_clon() {
    let c = Cajon::nuevo("en-ajeno");
    let raiz = c.destino();
    std::fs::create_dir_all(&raiz).unwrap();
    std::fs::write(raiz.join("mis-cosas.txt"), b"mio").unwrap();
    let o = c.en(&["--apply"]);
    assert_eq!(o.status.code(), Some(1), "{}", texto_de(&o));
    assert!(texto_de(&o).contains("no está vacía"), "{}", texto_de(&o));
    assert!(!raiz.join("bin").exists() && !raiz.join("data").exists());
    assert_eq!(std::fs::read(raiz.join("mis-cosas.txt")).unwrap(), b"mio");

    // Un clon de desarrollo, aunque lleve marcador, no se pisa.
    std::fs::remove_file(raiz.join("mis-cosas.txt")).unwrap();
    std::fs::write(
        raiz.join("package.json"),
        format!("{{\"name\":\"{}\"}}", engram_motor::rutas::NOMBRE_PAQUETE),
    )
    .unwrap();
    instalacion::marcar(&raiz).unwrap();
    let o = c.en(&["--apply"]);
    assert_eq!(o.status.code(), Some(1), "{}", texto_de(&o));
    assert!(texto_de(&o).contains("clon"), "{}", texto_de(&o));
    assert!(!raiz.join("bin").exists());
}

#[test]
fn retoma_tras_un_corte_entre_pasos() {
    // Corte tras marcar la raíz y crear `bin/`, antes de copiar el ejecutable.
    let c = Cajon::nuevo("en-corte");
    let raiz = c.destino();
    std::fs::create_dir_all(raiz.join("bin")).unwrap();
    instalacion::marcar(&raiz).unwrap();
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert_eq!(
        Huella::de_fichero(&raiz.join("bin").join(nombre_exe())).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap()
    );

    // Corte con un ejecutable de OTRA versión ya en `bin/`: se sustituye sin escribir encima.
    let c = Cajon::nuevo("en-corte-viejo");
    let raiz = c.destino();
    std::fs::create_dir_all(raiz.join("bin")).unwrap();
    instalacion::marcar(&raiz).unwrap();
    std::fs::write(raiz.join("bin").join(nombre_exe()), b"ejecutable a medias").unwrap();
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert_eq!(
        Huella::de_fichero(&raiz.join("bin").join(nombre_exe())).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap()
    );
}

#[test]
fn la_ruta_por_defecto_se_imprime_sin_escribir_nada() {
    let c = Cajon::nuevo("en-ruta");
    let destino = c.destino();
    // D-671: junto a `--en --apply` es una contradicción (antes «ganaba la consulta»): se rechaza
    // con el código de uso y tampoco se crea la carpeta pedida.
    let mezcla = c.lanzar(
        &c.suelto,
        &[
            "instalar",
            "--ruta-por-defecto",
            "--en",
            destino.to_str().unwrap(),
            "--apply",
        ],
    );
    assert_eq!(mezcla.status.code(), Some(2), "{}", texto_de(&mezcla));
    assert!(mezcla.stdout.is_empty() && !destino.exists());
    let o = c.lanzar(&c.suelto, &["instalar", "--ruta-por-defecto"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    // El entorno aislado solo trae el hogar del cajón: la carpeta sale de la misma tabla que usa
    // el producto, aplicada a ese hogar.
    let hogar = comun::entorno::hogar_de(&c.base.cajon)
        .to_string_lossy()
        .into_owned();
    let esperada = instalacion::carpeta_por_defecto_en(
        PlataformaServicio::del_sistema().unwrap(),
        &Config::desde_pares([("HOME", hogar.as_str()), ("USERPROFILE", hogar.as_str())]),
    )
    .unwrap();
    let salida = String::from_utf8_lossy(&o.stdout).into_owned();
    assert_eq!(
        salida.trim_end(),
        esperada.to_string_lossy(),
        "{}",
        texto_de(&o)
    );
    assert_eq!(salida.trim_end().lines().count(), 1, "una sola línea");
    assert!(!destino.exists() && !esperada.exists(), "no escribe nada");
}

/// Copia de `origen` con la versión de cabecera (`CARGO_PKG_VERSION`) cambiada por otra mayor y
/// del mismo largo (primer dígito a 9): un ejecutable «instalado más nuevo» sin compilar otro.
fn con_version_mayor(origen: &Path, destino: &Path) {
    let actual = env!("CARGO_PKG_VERSION");
    assert!(
        !actual.starts_with('9'),
        "la prueba necesita un primer dígito menor que 9"
    );
    let mayor = format!("9{}", &actual[1..]);
    // El parcheo de bytes tiene su dueño único en `comun::version`.
    // `write` crea el fichero con el modo por defecto (sin permiso de ejecución en Unix): primero
    // `copy` para heredar el modo del ejecutable de origen y después `write`, que lo conserva al
    // sobrescribir un fichero ya existente.
    std::fs::copy(origen, destino).unwrap();
    std::fs::write(destino, comun::version::con_version(origen, actual, &mayor)).unwrap();
}

#[test]
fn no_retrocede_un_ejecutable_instalado_mas_nuevo() {
    let c = Cajon::nuevo("en-retroceso");
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));

    // La instalada pasa a declarar una versión mayor; el ejecutable suelto es la semilla vieja.
    let raiz = c.destino();
    let instalado = raiz.join("bin").join(nombre_exe());
    std::fs::remove_file(&instalado).unwrap();
    con_version_mayor(&c.suelto, &instalado);
    let nuevo = c.lanzar(&instalado, &["--version"]);
    assert!(
        String::from_utf8_lossy(&nuevo.stdout).starts_with("engram 9."),
        "el ejecutable parcheado debe declarar la versión mayor: {}",
        texto_de(&nuevo)
    );
    let antes = Huella::de_fichero(&instalado).unwrap();
    let marcador = std::fs::read(raiz.join("data").join(instalacion::NOMBRE_MARCADOR)).unwrap();

    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(texto_de(&o).contains("más nueva"), "{}", texto_de(&o));
    assert_eq!(
        Huella::de_fichero(&instalado).unwrap(),
        antes,
        "no se copia"
    );
    assert_eq!(en_bin(&raiz), vec![nombre_exe()], "sin restos");
    assert_eq!(
        std::fs::read(raiz.join("data").join(instalacion::NOMBRE_MARCADOR)).unwrap(),
        marcador
    );
}

/// Un ejecutable señuelo (declara una versión mayor) en una carpeta en la que entran otras cuentas:
/// si se le preguntara la versión, la instalación se pararía por «más nueva». Y sin `--apply` los
/// permisos quedan como estaban.
#[test]
fn en_una_carpeta_abierta_no_se_ejecuta_lo_que_hay_en_bin() {
    let c = Cajon::nuevo("en-senuelo");
    let raiz = c.destino();
    let instalado = comun::cajon::instalar_en(&raiz, EXE);
    con_version_mayor(&c.suelto, &instalado);
    abrir_a_otros(&raiz);
    let senuelo = Huella::de_fichero(&instalado).unwrap();
    let vigilados = [
        raiz.clone(),
        raiz.join("bin"),
        instalado.clone(),
        raiz.join("data"),
    ];
    let antes: Vec<String> = vigilados.iter().map(|r| permisos(r)).collect();

    let o = c.en(&[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let t = texto_de(&o);
    assert!(!t.contains("más nueva"), "se ha ejecutado: {t}");
    assert!(
        t.contains("no se ejecuta para preguntarle la versión"),
        "{t}"
    );
    assert!(
        t.contains("Otras cuentas de este equipo pueden entrar"),
        "{t}"
    );
    assert_eq!(Huella::de_fichero(&instalado).unwrap(), senuelo);
    let despues: Vec<String> = vigilados.iter().map(|r| permisos(r)).collect();
    assert_eq!(antes, despues, "sin --apply no se cambia ningún permiso");

    let o = c.en(&["--apply", "--sin-modelo"]);
    let t = texto_de(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(!t.contains("más nueva"), "se ha ejecutado: {t}");
    assert_eq!(
        Huella::de_fichero(&instalado).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap(),
        "el señuelo se sustituye"
    );
    assert!(!entran_otros(&raiz), "la carpeta queda cerrada: {t}");
    let cerrada = t.find("ahora solo entras tú").expect("dice que la cierra");
    let colocado = t.find("Ejecutable colocado").expect("lo coloca");
    assert!(
        cerrada < colocado,
        "se cierra antes de escribir en ella: {t}"
    );
    #[cfg(windows)]
    assert!(!entran_otros(&instalado));
}

#[test]
fn sin_modelo_no_prepara_y_lo_dice_en_la_simulacion() {
    let c = Cajon::nuevo("en-sin-modelo");
    let o = c.en(&["--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(texto_de(&o).contains("--sin-modelo"), "{}", texto_de(&o));
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(
        !texto_de(&o).contains("Preparando la base"),
        "{}",
        texto_de(&o)
    );
}

#[test]
fn sin_red_la_instalacion_se_queda_hecha_y_sale_con_el_codigo_de_sin_modelo() {
    let c = Cajon::nuevo("en-sin-red");
    let o = c.en(&["--apply"]);
    // El modelo no se pudo bajar (puerto sin servidor): la instalación queda hecha, pero el código
    // es el propio de «instalado, falta el modelo» (ni 0 ni un fallo).
    assert_eq!(
        o.status.code(),
        Some(engram_motor::instalador::primera::SALIDA_SIN_MODELO),
        "{}",
        texto_de(&o)
    );
    let t = texto_de(&o);
    assert!(t.contains("Preparando la base"), "{t}");
    assert!(t.contains("no terminó"), "{t}");
    assert!(
        t.contains("preparar"),
        "debe dar la orden de reintento: {t}"
    );
    let raiz = c.destino();
    assert!(instalacion::es_raiz(&raiz));
    assert_eq!(
        Huella::de_fichero(&raiz.join("bin").join(nombre_exe())).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap()
    );
    assert!(!raiz
        .join("data")
        .join("models")
        .join(engram_motor::rutas::MODELO_RERANKER)
        .exists());
}

#[test]
fn reinstalar_sustituye_un_genoma_anterior_y_guarda_el_que_habia() {
    let c = Cajon::nuevo("en-genoma");
    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let raiz = c.destino();
    let ruta = raiz.join("recursos").join("adn.json");
    let incrustado = std::fs::read(&ruta).unwrap();
    let viejo = br#"{"version":"1.28","referencia":[],"reflejos":[]}"#;
    std::fs::write(&ruta, viejo).unwrap();
    let copias = || -> Vec<String> {
        comun::proceso::nombres_en(&raiz.join("recursos"))
            .into_iter()
            .filter(|n| n.starts_with("adn.json.pre-"))
            .collect()
    };

    // La simulación lo dice y no escribe; tanto el relanzado como la orden instalada igual.
    let instalado = raiz.join("bin").join(nombre_exe());
    for o in [
        c.en(&[]),
        c.lanzar(&instalado, &["instalar", "--dry-run", "--yes"]),
    ] {
        assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
        assert!(
            texto_de(&o).contains("(1.28) es anterior"),
            "{}",
            texto_de(&o)
        );
        assert_eq!(std::fs::read(&ruta).unwrap(), viejo);
        assert!(copias().is_empty());
    }

    let o = c.lanzar(&instalado, &["instalar", "--apply", "--yes"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(
        texto_de(&o).contains("genoma ADN 1.28 sustituido"),
        "{}",
        texto_de(&o)
    );
    assert_eq!(std::fs::read(&ruta).unwrap(), incrustado);
    let una = copias();
    assert_eq!(una.len(), 1, "{una:?}");
    assert_eq!(
        std::fs::read(raiz.join("recursos").join(&una[0])).unwrap(),
        viejo
    );

    let o = c.en(&["--apply", "--sin-modelo"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert_eq!(copias(), una);
}
