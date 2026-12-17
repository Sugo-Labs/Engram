//! Los procesos de UNA instalación 4.x: cuáles son, de qué clase y quién los lanzó.
//!
//! Dueño del catálogo de guiones de la 4.x que el relevo vigila y de su clase; la comparación de
//! rutas (ruta absoluta EXACTA bajo `<raíz>`, mayúsculas y barras según el sistema, argumento
//! entero) es de [`InstalacionNode::es_su_guion`] y aquí no se recalcula. Un proceso es de esa
//! instalación si UNO de sus argumentos es uno de estos guiones; un intérprete intermedio que solo
//! lo lleva dentro de un argumento (`bash -c "node <guion>"`) no lo es y muere con él.
//!
//! Clases y por qué cada una:
//! - [`Clase::Oido`]: `bin/hook-oido.js`, uno por sesión abierta de Claude Code. No guarda datos,
//!   pero reconecta con el demonio y lo vuelve a arrancar a los pocos segundos de pararlo: se
//!   cierra por PID antes de pararlo y se vuelve a buscar hasta que no queda ninguno.
//! - [`Clase::Demonio`]: `bin/engramd.js`. Tiene la base abierta: JAMÁS se mata; se le pide el cierre
//!   por su tubería. Solo se nombra si sigue vivo al final.
//! - [`Clase::Cliente`]: guiones de LARGA vida que mantiene un cliente o el usuario y que escriben en
//!   la base vieja sin pasar por la comprobación de la tubería del demonio:
//!   - `src/server.js`: el servidor MCP que cada cliente (Claude Code, Antigravity, Cursor, VS
//!     Code…) mantiene abierto mientras dura su sesión. Relanza el demonio en su siguiente llamada
//!     y, si no puede, escribe en la base en modo directo.
//!   - `bin/start-mcp-server.js`: lanzador que se queda vivo como padre de `src/server.js`.
//!   - `src/http-server.js` y `bin/panel.js`: el REST y el panel local, que abren la base.
//!   - `bin/hive.js`: `listen` es el respondedor 24/7 de la Colmena y abre la base; las demás
//!     subórdenes (`share`, `ask`…) son cortas pero también la tocan, así que esperar a que acaben
//!     es lo correcto.
//!
//!   Los hooks (`bin/hook-*.js` salvo el oído) y las herramientas por lotes (`import`, `reindex`…)
//!   no están: viven segundos o los lanza el usuario a mano, y lo que escriban lo detecta la
//!   comprobación final de la base. Un cliente NUNCA se cierra sin que lo pida el usuario
//!   (`--cerrar-clientes`): es su sesión de trabajo.
//!
//! Puerta pública: [`Procesos`], [`Clase`], [`Hallado`], [`de_la_instalacion`].

use super::hallazgo::InstalacionNode;
use crate::instalador::ordenes_propias::GUION_OIDO;
use crate::proceso::{padre_de, Proceso, ProcesoConOrden};
use std::path::{Path, PathBuf};

/// Los procesos del sistema vistos desde el relevo. Qué procesos son de ESA instalación lo decide
/// [`de_la_instalacion`], no quien implementa esto.
pub trait Procesos {
    /// Los procesos en marcha con su línea de órdenes; `None` si no se pudieron enumerar.
    fn listar(&self) -> Option<Vec<ProcesoConOrden>>;

    /// Termina `proceso` y confirma que ya no vive. `false` si sigue vivo.
    fn terminar(&self, proceso: Proceso) -> bool;
}

/// Qué es un proceso de la 4.x para el relevo (ver la cabecera del módulo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Proceso de escucha de una sesión: se cierra siempre.
    Oido,
    /// El demonio: nunca se mata.
    Demonio,
    /// Lo mantiene un cliente o el usuario: solo se cierra si él lo pide.
    Cliente,
}

/// Carpeta y nombre de cada guion vigilado, con su clase. El oído toma su nombre de su dueño, el
/// catálogo de órdenes propias del instalador.
const CATALOGO: [(&str, &str, Clase); 7] = [
    ("bin", GUION_OIDO, Clase::Oido),
    ("bin", "engramd.js", Clase::Demonio),
    ("src", "server.js", Clase::Cliente),
    ("bin", "start-mcp-server.js", Clase::Cliente),
    ("src", "http-server.js", Clase::Cliente),
    ("bin", "panel.js", Clase::Cliente),
    ("bin", "hive.js", Clase::Cliente),
];

/// Un proceso de la 4.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallado {
    /// Su identidad (PID e instante de arranque): con ella se termina, nunca solo con el número.
    pub proceso: Proceso,
    /// Su clase.
    pub clase: Clase,
    /// El guion, relativo a la raíz (`src/server.js`), para nombrarlo.
    pub guion: String,
    /// Nombre del programa que lo lanzó (`Code.exe`, `claude`…), si se sabe con certeza.
    pub padre: Option<String>,
}

impl Hallado {
    /// «PID 123 (src/server.js, lanzado por Code.exe)»: cómo se nombra en los mensajes.
    pub fn describir(&self) -> String {
        match &self.padre {
            Some(p) => format!("PID {} ({}, lanzado por {p})", self.proceso.pid, self.guion),
            None => format!("PID {} ({})", self.proceso.pid, self.guion),
        }
    }
}

/// Los procesos de `lista` que son de la instalación `nodo`, con su clase.
pub fn de_la_instalacion(nodo: &InstalacionNode, lista: &[ProcesoConOrden]) -> Vec<Hallado> {
    let guiones: Vec<(PathBuf, Clase)> = CATALOGO
        .iter()
        .map(|(carpeta, nombre, clase)| (Path::new(carpeta).join(nombre), *clase))
        .collect();
    lista
        .iter()
        .filter_map(|p| {
            let (relativo, clase) = guiones
                .iter()
                .find(|(relativo, _)| p.argumentos.iter().any(|a| nodo.es_su_guion(a, relativo)))?;
            Some(Hallado {
                proceso: p.proceso,
                clase: *clase,
                guion: relativo.to_string_lossy().replace('\\', "/"),
                padre: padre_de(lista, p).and_then(nombre_del_programa),
            })
        })
        .collect()
}

/// Nombre del programa de un proceso (el del primer argumento, sin carpeta).
fn nombre_del_programa(p: &ProcesoConOrden) -> Option<String> {
    let programa = p.argumentos.first()?;
    // Las dos barras: una línea de Windows puede llegar a un listado de Unix y al revés en pruebas.
    let nombre = programa.rsplit(['/', '\\']).next()?.trim();
    (!nombre.is_empty()).then(|| nombre.to_string())
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::hallazgo::{buscar, pruebas::fabricar, Pistas};

    /// Un proceso de una lista de juguete.
    pub(crate) fn proceso(pid: u32, argumentos: &[&str]) -> ProcesoConOrden {
        ProcesoConOrden {
            proceso: Proceso {
                pid,
                arranque: None,
            },
            argumentos: argumentos.iter().map(|a| (*a).to_string()).collect(),
            padre: None,
        }
    }

    /// Ruta absoluta de un guion de `raiz` como texto de una línea de órdenes.
    pub(crate) fn guion(raiz: &Path, relativo: &str) -> String {
        raiz.join(relativo).to_string_lossy().into_owned()
    }

    fn nodo(raiz: &Path) -> InstalacionNode {
        fabricar(raiz, "4.22.0");
        buscar(&Pistas {
            indicada: Some(raiz.to_path_buf()),
            ..Pistas::default()
        })
        .encontradas
        .remove(0)
    }

    #[test]
    fn cada_guion_de_la_instalacion_tiene_su_clase_y_lo_ajeno_no_cuenta() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("nodo");
        let n = nodo(&raiz);
        let otra = c.fichero("otra");
        let mut cliente = proceso(5, &["node", &guion(&raiz, "src/server.js")]);
        cliente.padre = Some(1);
        let lista = vec![
            proceso(1, &["C:\\Programas\\Code\\Code.exe", "--algo"]),
            proceso(2, &["node", &guion(&raiz, "bin/hook-oido.js")]),
            proceso(3, &["node", &guion(&raiz, "bin/engramd.js")]),
            proceso(
                4,
                &[
                    "bash",
                    "-c",
                    &format!("node {}", guion(&raiz, "src/server.js")),
                ],
            ),
            cliente,
            proceso(6, &["node", &guion(&otra, "src/server.js")]),
            proceso(7, &["node", "src/server.js"]),
            proceso(8, &["node", &guion(&raiz, "bin/start-mcp-server.js")]),
            proceso(9, &["node", &guion(&raiz, "src/http-server.js")]),
            proceso(10, &["node", &guion(&raiz, "bin/panel.js"), "--no-open"]),
            proceso(11, &["node", &guion(&raiz, "bin/hive.js"), "listen"]),
            proceso(12, &["node", &guion(&raiz, "bin/hook-stop.js")]),
        ];
        let h = de_la_instalacion(&n, &lista);
        let resumen: Vec<(u32, Clase, &str)> = h
            .iter()
            .map(|x| (x.proceso.pid, x.clase, x.guion.as_str()))
            .collect();
        assert_eq!(
            resumen,
            [
                (2, Clase::Oido, "bin/hook-oido.js"),
                (3, Clase::Demonio, "bin/engramd.js"),
                (5, Clase::Cliente, "src/server.js"),
                (8, Clase::Cliente, "bin/start-mcp-server.js"),
                (9, Clase::Cliente, "src/http-server.js"),
                (10, Clase::Cliente, "bin/panel.js"),
                (11, Clase::Cliente, "bin/hive.js"),
            ]
        );
        assert_eq!(
            h[2].describir(),
            "PID 5 (src/server.js, lanzado por Code.exe)"
        );
        assert_eq!(h[0].describir(), "PID 2 (bin/hook-oido.js)");
    }
}
