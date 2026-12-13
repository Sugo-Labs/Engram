//! Prueba DIFERENCIAL de `engram adn` contra `bin/get-adn.js` y `bin/init.js` de Node: los casos
//! los genera `tests/datos/gen_consola.mjs` (genomas sintéticos, bases vacía y con datos).

use std::path::PathBuf;

use super::consola::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::config::Config;

/// Traduce los argumentos de Node a los de Rust: `init.js` es `--preferencias`.
fn traducir(script_init: bool, args: &[String]) -> Vec<String> {
    let mut v: Vec<String> = args.to_vec();
    if script_init {
        v.push("--preferencias".to_owned());
    }
    v
}

#[test]
fn adn_da_lo_mismo_que_get_adn_e_init() {
    let banco = Banco::cargar();
    // Los casos de `adn` mezclan los dos scripts: se distinguen por el nombre del caso.
    for c in banco.casos("adn") {
        let raiz = Carpeta::nueva();
        std::fs::create_dir_all(raiz.fichero("recursos")).unwrap();
        std::fs::write(raiz.fichero("recursos/adn.json"), banco.genoma(&c.genoma)).unwrap();
        let (carpeta_bd, ruta_bd) = match &c.base {
            Some(b) => {
                let (carpeta, ruta) = banco.montar_base(b);
                (Some(carpeta), Some(ruta))
            }
            None => (None, None),
        };
        let con_prefs = c.nombre.starts_with("adn-prefs");
        let raiz_ruta = raiz.fichero("");
        let r = || Ok::<PathBuf, String>(raiz_ruta.clone());
        let bd = || ruta_bd.clone().ok_or_else(|| "sin base".to_owned());
        let reloj = || c.reloj;
        let entorno = Entorno {
            raiz: &r,
            ruta_bd: &bd,
            reloj: &reloj,
            config: &Config::default(),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let codigo = ejecutar_con(&traducir(con_prefs, &c.args), &entorno, &mut out, &mut err);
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
        drop(carpeta_bd);
    }
}

#[test]
fn adn_rechaza_argumentos_desconocidos_y_sin_base_falla() {
    let raiz = Carpeta::nueva();
    let r = || Ok::<PathBuf, String>(raiz.fichero(""));
    let bd = || Err("sin base".to_owned());
    let reloj = || 0;
    let entorno = Entorno {
        raiz: &r,
        ruta_bd: &bd,
        reloj: &reloj,
        config: &Config::default(),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        ejecutar_con(&["--rara".to_owned()], &entorno, &mut out, &mut err),
        2
    );
    assert!(String::from_utf8_lossy(&err).contains("--rara"));
    // Sin genoma legible: código 1 con el mensaje del cargador.
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(ejecutar_con(&[], &entorno, &mut out, &mut err), 1);
    assert!(out.is_empty());
}
