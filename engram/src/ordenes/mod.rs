//! Órdenes de `engram` y su despachador.
//!
//! Una orden es una función de los argumentos que siguen a su nombre al código de
//! salida. El despachador es una tabla y no una cascada de `if`/`match` para que
//! añadir una orden sea añadir una fila, sin tocar lo existente.
//!
//! Cada fila lleva la [`Gramatica`] de su orden (el dueño de «cómo se leen los argumentos» es
//! `engram_motor::argumentos`): sin ella no compila, de ahí salen el nombre y el resumen del
//! índice de `engram --help`, y la prueba `engram/tests/ayuda_uniforme.rs` recorre la tabla
//! lanzando el ejecutable para exigir el contrato común (`--help` no hace nada, lo desconocido
//! sale con 2).

mod actualizar;
mod adn;
mod afinar;
mod almacen;
mod buscar;
mod cambiar_embebedor;
mod canario;
mod colmena;
mod coste;
mod demanda;
mod demonio;
mod desinstalar;
mod doctor;
mod evaluar;
mod hook;
mod importar;
mod instalar;
mod instalar_extension;
mod mcp;
mod medir_anclajes;
mod metamorficas;
mod panel;
mod preparar;
mod preparar_vscode;
mod puente;
mod pulso;
mod relevo;
mod servicio;
mod statusline;
mod verificar;

use engram_motor::actualizador::Version;
use engram_motor::argumentos::{indice, Gramatica};

/// Una orden de consola.
pub struct Orden {
    /// Su declaración: nombre, resumen, opciones y ayuda.
    pub gramatica: &'static Gramatica,
    /// Lógica: recibe los argumentos DESPUÉS del nombre y devuelve el código de salida. Lo primero
    /// que hace es leerlos con su [`Gramatica`] (la ayuda y el uso erróneo salen ahí).
    pub ejecutar: fn(&[String]) -> i32,
}

/// Órdenes disponibles, por orden alfabético.
pub const ORDENES: &[Orden] = &[
    Orden {
        gramatica: &engram_motor::consola::actualizar::GRAMATICA,
        ejecutar: actualizar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::adn::consola::GRAMATICA,
        ejecutar: adn::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::canario::orden_afinar::GRAMATICA,
        ejecutar: afinar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::almacen::consola::GRAMATICA,
        ejecutar: almacen::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::buscar::GRAMATICA,
        ejecutar: buscar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::cambiar_embebedor::GRAMATICA,
        ejecutar: cambiar_embebedor::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::canario::orden_canario::GRAMATICA,
        ejecutar: canario::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::colmena::GRAMATICA,
        ejecutar: colmena::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::hooks::coste_consola::GRAMATICA,
        ejecutar: coste::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::canario::orden_demanda::GRAMATICA,
        ejecutar: demanda::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::demonio::GRAMATICA,
        ejecutar: demonio::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::instalador::desinstalar::GRAMATICA,
        ejecutar: desinstalar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::doctor::GRAMATICA,
        ejecutar: doctor::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::evaluar::GRAMATICA,
        ejecutar: evaluar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::hooks::GRAMATICA,
        ejecutar: hook::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::importar::GRAMATICA,
        ejecutar: importar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::instalador::opciones::GRAMATICA,
        ejecutar: instalar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::instalador::orden_extension::GRAMATICA,
        ejecutar: instalar_extension::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::mcp::GRAMATICA,
        ejecutar: mcp::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::medir_anclajes::GRAMATICA,
        ejecutar: medir_anclajes::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::metamorficas::GRAMATICA,
        ejecutar: metamorficas::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::panel::GRAMATICA,
        ejecutar: panel::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::preparacion::opciones::GRAMATICA,
        ejecutar: preparar::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::instalador::vscode::GRAMATICA,
        ejecutar: preparar_vscode::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::puente::GRAMATICA,
        ejecutar: puente::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::canario::orden_pulso::GRAMATICA,
        ejecutar: pulso::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::relevo::consola::GRAMATICA,
        ejecutar: relevo::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::servicio::consola::GRAMATICA,
        ejecutar: servicio::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::hooks::linea_estado::GRAMATICA,
        ejecutar: statusline::ejecutar,
    },
    Orden {
        gramatica: &engram_motor::consola::verificar::GRAMATICA,
        ejecutar: verificar::ejecutar,
    },
];

/// Lo que cierra el índice de `engram --help`: lo que no es una orden.
const PIE_DEL_INDICE: &str = "\nOpciones:\n  -h, --help, --ayuda  Muestra esta ayuda y no hace nada más.\n  -V, --version        Muestra la versión.\n";

/// Reparte `args` (sin el nombre del programa) y devuelve el código de salida.
///
/// `--version` y `-V` imprimen la versión del espacio de trabajo; `--help`, `-h` y `--ayuda`, el
/// índice de órdenes por stdout (código 0, sin hacer nada más). Sin orden o con una desconocida:
/// mensaje por stderr y código 2, como el uso erróneo de cualquier orden.
pub fn despachar(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("engram {}", Version::texto_del_ejecutable());
            0
        }
        Some("--help") | Some("-h") | Some("--ayuda") => {
            print!("{}", ayuda());
            0
        }
        None => uso("falta la orden"),
        Some(nombre) => match ORDENES.iter().find(|o| o.gramatica.nombre == nombre) {
            Some(orden) => {
                let codigo = (orden.ejecutar)(&args[1..]);
                // Los avisos de valores del `.env` que el catálogo no admite salen una vez, al
                // acabar la orden (los de un demonio ya fueron a su registro y los de un hook al
                // suyo: aquí llegan vacíos).
                for aviso in engram_motor::config::drenar_avisos() {
                    eprintln!("{aviso}");
                }
                codigo
            }
            None => uso(&format!("orden desconocida `{nombre}`")),
        },
    }
}

/// Uso erróneo del propio `engram` (no de una orden): mismo formato y código que `Gramatica::rechazar`.
fn uso(motivo: &str) -> i32 {
    eprintln!("engram: {motivo}\nprueba `engram --help`");
    2
}

/// El índice de órdenes, generado de sus declaraciones.
fn ayuda() -> String {
    let gramaticas: Vec<&Gramatica> = ORDENES.iter().map(|o| o.gramatica).collect();
    indice("engram", &gramaticas, PIE_DEL_INDICE)
}

#[cfg(test)]
mod pruebas {
    use super::{ayuda, ORDENES};
    use engram_motor::argumentos::Lectura;

    /// Dos órdenes con el mismo nombre harían que la segunda no se alcanzara nunca.
    #[test]
    fn los_nombres_de_las_ordenes_no_se_repiten() {
        let mut nombres: Vec<&str> = ORDENES.iter().map(|o| o.gramatica.nombre).collect();
        nombres.sort_unstable();
        let total = nombres.len();
        nombres.dedup();
        assert_eq!(nombres.len(), total);
    }

    /// El índice es el que la prueba de tabla del ejecutable lee: cada orden en su fila.
    #[test]
    fn el_indice_lista_cada_orden_una_vez() {
        let t = ayuda();
        for o in ORDENES {
            let fila = format!(
                "
  {}  ",
                o.gramatica.nombre
            );
            assert_eq!(t.matches(&fila).count(), 1, "{}", o.gramatica.nombre);
        }
    }

    /// Los nombres antiguos de «escribir de verdad», «simular» y «confirmar sin preguntar» siguen
    /// valiendo, como el oficial, en cada orden que los tenía, y la ayuda de esa orden solo anuncia
    /// el oficial: guiones y hábitos previos no se rompen y la ayuda no enseña dos nombres por idea.
    /// (`almacen cosecha --aplicar <ids>` es otra idea, con lista, y no entra aquí.)
    #[test]
    fn los_nombres_antiguos_son_alias_ocultos_de_los_oficiales() {
        let casos: [(&[&str], &str, &str); 6] = [
            (&["almacen", "grafo"], "--simular", "dry-run"),
            (&["almacen", "reparar"], "--simular", "dry-run"),
            (&["afinar"], "--seco", "dry-run"),
            (&["pulso"], "--simulacro", "dry-run"),
            (&["importar"], "--aplicar", "apply"),
            (&["actualizar"], "--si", "yes"),
        ];
        for (orden, antiguo, oficial) in casos {
            let g = ORDENES
                .iter()
                .find(|o| o.gramatica.nombre == orden[0])
                .map(|o| o.gramatica)
                .expect("la orden existe");
            let sub: Vec<String> = orden[1..].iter().map(|a| (*a).to_owned()).collect();
            let con = |extra: &str| [sub.clone(), vec![extra.to_owned()]].concat();
            match g.analizar(&con(antiguo)) {
                Lectura::Leidos(l) => assert!(l.hay(oficial), "{orden:?} {antiguo}"),
                otro => panic!("{orden:?} {antiguo} no se lee: {otro:?}"),
            }
            match g.analizar(&con("--help")) {
                Lectura::Ayuda(t) => assert!(
                    t.contains(&format!("--{oficial}"))
                        && t.split(|c: char| c.is_whitespace() || c == ',')
                            .all(|p| p != antiguo),
                    "{orden:?}: la ayuda anuncia el antiguo o no el oficial:\n{t}"
                ),
                otro => panic!("{orden:?} --help: {otro:?}"),
            }
        }
    }

    /// Las invocaciones que hacen los clientes que no controlamos (la extensión de VS Code, el
    /// instalador y los hooks) se leen sin error: rechazar lo desconocido no puede romperlas.
    /// Fuentes: `extension/core/index.js`, `extension/vscode/src/{actualizarPlan,instalacionPlan}.js` y
    /// `instalador::ordenes_propias` (lo que se escribe en la configuración de cada cliente).
    #[test]
    fn las_invocaciones_de_los_clientes_se_leen_sin_error() {
        let casos: [&[&str]; 17] = [
            &["puente"],
            &["mcp"],
            &["statusline"],
            &["hook", "stop"],
            &["hook", "session-start"],
            &["doctor", "--json"],
            &["servicio", "status", "--json"],
            &["actualizar", "--comprobar", "--json"],
            &["actualizar", "--si", "--json"],
            &["actualizar", "--recuperar", "--si", "--json"],
            &["actualizar", "--recuperar"],
            &["actualizar", "--extension", "--json", "--version", "5.0.1"],
            &["actualizar", "--extension", "--destino", "d", "--json"],
            &["actualizar", "--diario", "--json"],
            &["instalar", "--ruta-por-defecto"],
            &["instalar", "--en", "carpeta", "--apply"],
            &["instalar", "--apply", "--desde", "ws"],
        ];
        for args in casos {
            let orden = ORDENES.iter().find(|o| o.gramatica.nombre == args[0]);
            let resto: Vec<String> = args[1..].iter().map(|a| (*a).to_owned()).collect();
            match orden.map(|o| o.gramatica.analizar(&resto)) {
                Some(Lectura::Leidos(_)) => {}
                otro => panic!("{args:?} no se lee: {otro:?}"),
            }
        }
    }
}
