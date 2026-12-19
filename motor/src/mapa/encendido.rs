//! Qué proyectos enciende una lista de carpetas en el mapa del corpus.
//!
//! Único dueño de esta regla. Una carpeta enciende: (1) el ámbito que le daría una sesión abierta
//! en ella, pedido a `tuberia::ambito` (variable `ENGRAM_PROJECT_SCOPE` y guarda del directorio
//! personal incluidas: no se reimplementa); (2) cada subcarpeta DIRECTA cuyo nombre case, por
//! clave de casado, con un proyecto del corpus (carpetas «cajón» como un workspace con un
//! proyecto por subcarpeta). Solo un nivel: el nombre de lo que cuelga más abajo no es del
//! proyecto abierto.
//!
//! La lectura de directorios es la única E/S del módulo y está acotada (reglas B.3): como mucho
//! [`MAX_CARPETAS`] carpetas de [`MAX_CARACTERES_RUTA`] caracteres, [`MAX_ENTRADAS`] entradas
//! leídas por carpeta y sin seguir enlaces simbólicos. Una carpeta inexistente o ilegible no
//! enciende nada y no es un error: la extensión puede mandar carpetas que ya no están.
//!
//! Puerta pública: [`encender`], [`Encendido`] y las constantes de tope.

use std::collections::BTreeSet;
use std::path::Path;

use crate::config::Config;
use crate::tuberia::{ambito_del_proceso, ContextoRutas, Plataforma};
use crate::vocabulario::clave::clave_de_casado;

/// Máximo de carpetas que se atienden por petición.
pub const MAX_CARPETAS: usize = 16;

/// Máximo de caracteres de una ruta; una más larga se ignora.
pub const MAX_CARACTERES_RUTA: usize = 1024;

/// Máximo de entradas leídas en cada carpeta.
pub const MAX_ENTRADAS: usize = 500;

/// Resultado de encender.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Encendido {
    /// Claves de casado de los proyectos encendidos, ordenadas.
    pub claves: BTreeSet<String>,
    /// Rutas ignoradas: pasan del tope de carpetas, del tope de largo o no son absolutas (una ruta
    /// relativa se resolvería contra el directorio del demonio, que no es el del usuario).
    pub rutas_ignoradas: usize,
    /// Carpetas cuyo listado se cortó en [`MAX_ENTRADAS`]: pueden quedar subproyectos sin ver.
    pub listados_truncados: usize,
}

/// Enciende los proyectos de `carpetas` entre los `proyectos` del corpus (claves de casado).
///
/// `config` aporta `ENGRAM_PROJECT_SCOPE` y el directorio personal, como en una sesión real; en
/// pruebas se le pasa un entorno explícito. Nunca falla: lo que no se puede leer no enciende nada.
pub fn encender(config: &Config, carpetas: &[String], proyectos: &BTreeSet<String>) -> Encendido {
    let mut salida = Encendido {
        rutas_ignoradas: carpetas.len().saturating_sub(MAX_CARPETAS),
        ..Encendido::default()
    };
    for carpeta in carpetas.iter().take(MAX_CARPETAS) {
        if carpeta.chars().count() > MAX_CARACTERES_RUTA || !Path::new(carpeta).is_absolute() {
            salida.rutas_ignoradas += 1;
            continue;
        }
        let contexto = ContextoRutas::nuevo(Plataforma::actual(), carpeta.as_str());
        if let Some(ambito) = ambito_del_proceso(config, &contexto) {
            let clave = clave_de_casado(&ambito);
            if proyectos.contains(&clave) {
                salida.claves.insert(clave);
            }
        }
        if listar_subproyectos(Path::new(carpeta), proyectos, &mut salida.claves) {
            salida.listados_truncados += 1;
        }
    }
    salida
}

/// Añade a `claves` los proyectos cuyo nombre tiene una subcarpeta directa de `carpeta`.
/// Devuelve `true` si el listado se cortó en el tope. `file_type` de la entrada no sigue enlaces:
/// un enlace simbólico a una carpeta no cuenta como carpeta.
fn listar_subproyectos(
    carpeta: &Path,
    proyectos: &BTreeSet<String>,
    claves: &mut BTreeSet<String>,
) -> bool {
    let Ok(lectura) = std::fs::read_dir(carpeta) else {
        return false;
    };
    for (leidas, entrada) in lectura.enumerate() {
        if leidas == MAX_ENTRADAS {
            return true;
        }
        let Ok(entrada) = entrada else { continue };
        if !entrada.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let clave = clave_de_casado(&entrada.file_name().to_string_lossy());
        if proyectos.contains(&clave) {
            claves.insert(clave);
        }
    }
    false
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::rutas::clave_directorio_personal;
    use std::fs;
    use std::path::PathBuf;

    fn proyectos(nombres: &[&str]) -> BTreeSet<String> {
        nombres.iter().map(|n| clave_de_casado(n)).collect()
    }

    fn crear(base: &Path, relativa: &str) -> PathBuf {
        let d = base.join(relativa);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn texto(p: &Path) -> String {
        p.to_string_lossy().into_owned()
    }

    /// Entorno aislado: ni el del equipo ni su directorio personal real.
    fn entorno(home: &Path) -> Config {
        Config::desde_pares([(clave_directorio_personal(Plataforma::actual()), texto(home))])
    }

    #[test]
    fn una_carpeta_con_el_nombre_del_proyecto_lo_enciende_sin_importar_caja_ni_acentos() {
        let t = Carpeta::nueva();
        let home = crear(t.ruta(), "casa");
        let carpeta = crear(t.ruta(), "Camión-Ñu");
        let r = encender(
            &entorno(&home),
            &[texto(&carpeta)],
            &proyectos(&["camion-nu", "otro"]),
        );
        assert_eq!(r.claves, proyectos(&["camion-nu"]));
        assert_eq!(r.rutas_ignoradas, 0);
    }

    #[test]
    fn una_carpeta_cajon_enciende_solo_subcarpetas_directas() {
        let t = Carpeta::nueva();
        let home = crear(t.ruta(), "casa");
        let cajon = crear(t.ruta(), "cajon");
        crear(&cajon, "Alfa");
        crear(&cajon, "intermedia/beta");
        fs::write(cajon.join("gamma"), b"un fichero no es carpeta").unwrap();
        let r = encender(
            &entorno(&home),
            &[texto(&cajon)],
            &proyectos(&["alfa", "beta", "gamma", "delta"]),
        );
        assert_eq!(r.claves, proyectos(&["alfa"]));
    }

    #[test]
    fn la_carpeta_personal_una_ruta_inexistente_y_la_lista_vacia_no_encienden_nada() {
        let t = Carpeta::nueva();
        // La carpeta personal se llama como un proyecto del corpus: la guarda la ignora.
        let home = crear(t.ruta(), "alfa");
        let todos = proyectos(&["alfa"]);
        let cfg = entorno(&home);
        assert_eq!(
            encender(&cfg, &[texto(&home)], &todos),
            Encendido::default()
        );
        let falsa = t.ruta().join("no-existe");
        assert_eq!(
            encender(&cfg, &[texto(&falsa)], &todos),
            Encendido::default()
        );
        assert_eq!(encender(&cfg, &[], &todos), Encendido::default());
    }

    #[test]
    fn el_ambito_del_entorno_manda_como_en_una_sesion() {
        let t = Carpeta::nueva();
        let home = crear(t.ruta(), "casa");
        let carpeta = crear(t.ruta(), "cualquiera");
        let cfg = Config::desde_pares([
            (
                clave_directorio_personal(Plataforma::actual()),
                texto(&home),
            ),
            ("ENGRAM_PROJECT_SCOPE", "Forzado".to_owned()),
        ]);
        let r = encender(&cfg, &[texto(&carpeta)], &proyectos(&["forzado"]));
        assert_eq!(r.claves, proyectos(&["forzado"]));
    }

    #[test]
    fn los_topes_se_ignoran_y_se_cuentan() {
        let t = Carpeta::nueva();
        let home = crear(t.ruta(), "casa");
        let buena = crear(t.ruta(), "alfa");
        let todos = proyectos(&["alfa"]);
        let cfg = entorno(&home);

        // Más de 16 rutas: las sobrantes no se atienden aunque fueran buenas.
        let mut rutas = vec![texto(&home); MAX_CARPETAS];
        rutas.push(texto(&buena));
        let r = encender(&cfg, &rutas, &todos);
        assert!(r.claves.is_empty());
        assert_eq!(r.rutas_ignoradas, 1);

        // Ruta demasiado larga y ruta relativa.
        let larga = format!("{}/{}", texto(t.ruta()), "x".repeat(MAX_CARACTERES_RUTA));
        let r = encender(&cfg, &[larga, "alfa".to_owned(), texto(&buena)], &todos);
        assert_eq!(r.rutas_ignoradas, 2);
        assert_eq!(r.claves, todos);
    }

    #[test]
    fn el_listado_se_corta_en_el_tope_y_lo_dice() {
        let t = Carpeta::nueva();
        let home = crear(t.ruta(), "casa");
        let cajon = crear(t.ruta(), "cajon");
        for i in 0..=MAX_ENTRADAS {
            crear(&cajon, &format!("c{i:04}"));
        }
        let r = encender(&entorno(&home), &[texto(&cajon)], &proyectos(&["no-esta"]));
        assert_eq!(r.listados_truncados, 1);
    }
}
