//! Prueba DIFERENCIAL de `engram coste` contra `bin/context-cost.js` y `bin/boot-cost.js` de Node
//! (casos de `tests/datos/gen_consola.mjs`: transcripts sintéticos con hora de modificación fija,
//! genomas sintéticos y bases vacía y con datos). Zona UTC+2 fija en los dos lados.

use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use super::coste_consola::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::instalador::orden_en_path::orden_del_proceso;

/// Escribe los ficheros del caso bajo `dir` (los de `proyecto/` en la carpeta de transcripts del
/// proyecto `/trabajo.x`) con su hora de modificación.
fn escribir_archivos(dir: &std::path::Path, archivos: &[(String, String, i64)]) {
    for (ruta, contenido, mtime) in archivos {
        let destino = match ruta.strip_prefix("proyecto/") {
            Some(resto) => dir.join(".claude/projects/-trabajo-x").join(resto),
            None => dir.join("fuera").join(ruta),
        };
        std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
        std::fs::write(&destino, contenido).unwrap();
        let f = std::fs::File::options().write(true).open(&destino).unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_millis(*mtime as u64))
            .unwrap();
    }
}

#[test]
fn coste_da_lo_mismo_que_context_cost_y_boot_cost() {
    let banco = Banco::cargar();
    for c in banco.casos("coste") {
        let dir = Carpeta::nueva();
        let hogar = dir.fichero("hogar");
        std::fs::create_dir_all(&hogar).unwrap();
        escribir_archivos(&hogar, &c.archivos);
        let raiz = Carpeta::nueva();
        std::fs::create_dir_all(raiz.fichero("recursos")).unwrap();
        std::fs::write(raiz.fichero("recursos/adn.json"), banco.genoma(&c.genoma)).unwrap();
        let base = c.base.as_deref().map(|b| banco.montar_base(b));
        let ruta_bd = base.as_ref().map(|(_, r)| r.clone());

        let arranque = c.nombre.starts_with("arranque");
        let mut args: Vec<String> = c
            .args
            .iter()
            .map(|a| match a.strip_prefix('@') {
                Some(rel) => hogar.join("fuera").join(rel).display().to_string(),
                None => a.clone(),
            })
            .collect();
        if arranque {
            args.insert(0, "--arranque".to_owned());
        }
        let r = || Ok::<PathBuf, String>(raiz.fichero(""));
        let bd = || ruta_bd.clone().ok_or_else(|| "sin base".to_owned());
        let entorno = Entorno {
            hogar: hogar.clone(),
            cwd: "/trabajo.x".to_owned(),
            zona: ZonaHoraria::Fija { minutos: 120 },
            paleta: Paleta::SIN_COLOR,
            raiz: &r,
            ruta_bd: &bd,
            config: &Config::default(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo = ejecutar_con(&args, &entorno, &mut out, &mut err);
        assert_eq!(
            codigo,
            c.codigo,
            "{}: código; stderr: {}",
            c.nombre,
            String::from_utf8_lossy(&err)
        );
        igual(
            &format!("{}: stdout", c.nombre),
            &String::from_utf8(out).unwrap(),
            &c.stdout,
        );
    }
}

/// La orden que se pide teclear viene de su dueño: con `engram` fuera del PATH, la ruta completa.
#[test]
fn coste_sin_transcripts_dicta_la_orden_tal_como_se_teclea_aqui() {
    let hogar = Carpeta::nueva();
    let raiz = Carpeta::nueva();
    let r = || Ok::<PathBuf, String>(raiz.fichero(""));
    let bd = || Err::<PathBuf, String>("sin base".to_owned());
    let entorno = Entorno {
        hogar: hogar.fichero(""),
        cwd: "/trabajo.x".to_owned(),
        zona: ZonaHoraria::Fija { minutos: 0 },
        paleta: Paleta::SIN_COLOR,
        raiz: &r,
        ruta_bd: &bd,
        config: &Config::default(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    ejecutar_con(&[], &entorno, &mut out, &mut err);
    let err = String::from_utf8(err).unwrap();
    let coste = orden_del_proceso(&raiz.fichero(""), "coste <ruta.jsonl>");
    assert!(err.contains(&coste), "{err}");
}

#[test]
fn coste_rechaza_usos_incorrectos() {
    let r = || Err::<PathBuf, String>("sin raíz".to_owned());
    let entorno = Entorno {
        hogar: PathBuf::new(),
        cwd: String::new(),
        zona: ZonaHoraria::Fija { minutos: 0 },
        paleta: Paleta::SIN_COLOR,
        raiz: &r,
        ruta_bd: &r,
        config: &Config::default(),
    };
    for args in [
        vec!["--json"],
        vec!["--rara"],
        vec!["--last"],
        vec!["--last", "x"],
        vec!["--arranque", "a.jsonl"],
        vec!["--db", "x"],
    ] {
        let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            ejecutar_con(&args, &entorno, &mut out, &mut err),
            2,
            "{args:?}"
        );
    }
    // `--arranque` sin genoma: falla con código 1.
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        ejecutar_con(&["--arranque".to_owned()], &entorno, &mut out, &mut err),
        1
    );
}
