//! La tabla de ficheros incrustados del panel: ruta de URL → bytes → tipo, y de dónde sale cada uno.
//!
//! Es el único dueño de qué se sirve y con qué `Content-Type`. Los ficheros de la vista del mapa NO
//! se copian a `web/panel`: se incrustan desde su único dueño (la carpeta de la vista de la
//! extensión), de modo que un cambio en la vista llega a las dos superficies sin pasos manuales.
//!
//! El riesgo de una tabla escrita a mano es que diverja de las carpetas de origen (un fichero nuevo
//! que nadie incrusta); lo caza `la_tabla_coincide_con_las_carpetas`, que compara nombres y bytes.

/// Un fichero incrustado.
pub(super) struct Fichero {
    /// Ruta de URL relativa a `/panel/`.
    pub(super) ruta: &'static str,
    /// `Content-Type` (lista blanca: solo los tipos que el panel usa).
    pub(super) tipo: &'static str,
    /// Contenido.
    pub(super) bytes: &'static [u8],
    /// Ruta de origen relativa a la raíz del repositorio; solo la lee la prueba de la tabla.
    #[cfg(test)]
    pub(super) origen: &'static str,
}

/// Tipos de contenido de la lista blanca.
const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
/// `application/wasm` es obligatorio: el navegador solo compila en flujo (`instantiateStreaming`)
/// un módulo servido con ese tipo, y el pintor de la vista lo carga así.
#[cfg(pintor_incrustado)]
const WASM: &str = "application/wasm";

/// Carpeta de origen de la vista del mapa, relativa a la raíz del repositorio.
#[cfg(test)]
pub(super) const ORIGEN_VISTA: &str = "extension/vscode/src/grafo/vista";

macro_rules! fichero {
    ($ruta:expr, $tipo:expr, $origen:expr) => {
        Fichero {
            ruta: $ruta,
            tipo: $tipo,
            bytes: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../", $origen)),
            #[cfg(test)]
            origen: $origen,
        }
    };
}

/// Un fichero de `web/panel`: se sirve bajo su mismo nombre.
macro_rules! panel {
    ($nombre:literal, $tipo:expr) => {
        fichero!($nombre, $tipo, concat!("web/panel/", $nombre))
    };
}

/// Un fichero de la vista del mapa: se sirve bajo `mapa/`, desde la carpeta de la vista.
macro_rules! vista {
    ($nombre:literal, $tipo:expr) => {
        fichero!(
            concat!("mapa/", $nombre),
            $tipo,
            concat!("extension/vscode/src/grafo/vista/", $nombre)
        )
    };
}

/// Un fichero del módulo del pintor, que solo existe si se compiló antes que el motor (ver
/// `build.rs`).
#[cfg(pintor_incrustado)]
macro_rules! pintor {
    ($nombre:literal, $tipo:expr) => {
        fichero!(
            concat!("mapa/pintor/", $nombre),
            $tipo,
            concat!("extension/vscode/src/grafo/vista/pintor/", $nombre)
        )
    };
}

/// Todos los ficheros servidos. El orden de carga de los scripts de la vista NO lo fija esta
/// tabla: lo fija la página que los enlaza (y una prueba lo cruza con la lista de la extensión).
pub(super) const FICHEROS: &[Fichero] = &[
    panel!("index.html", HTML),
    panel!("panel.css", CSS),
    panel!("panel.js", JS),
    panel!("paginacion.js", JS),
    panel!("panel-mapa.js", JS),
    panel!("panel-bloqueo.js", JS),
    panel!("panel-sesion.js", JS),
    // La página del mapa y su anfitrión web son de web/panel/mapa; el resto de `mapa/` es la vista.
    fichero!("mapa/index.html", HTML, "web/panel/mapa/index.html"),
    fichero!(
        "mapa/anfitrion-web.js",
        JS,
        "web/panel/mapa/anfitrion-web.js"
    ),
    vista!("arranque.js", JS),
    vista!("camara.js", JS),
    vista!("dibujo.js", JS),
    vista!("estilo.js", JS),
    vista!("etiqueta.js", JS),
    vista!("geometria.js", JS),
    vista!("interaccion.js", JS),
    vista!("leyenda.js", JS),
    vista!("luces.js", JS),
    vista!("mapa.js", JS),
    vista!("modelo.js", JS),
    vista!("paleta.js", JS),
    vista!("pintor.js", JS),
    vista!("pintorGpu.js", JS),
    vista!("puente.js", JS),
    vista!("mapa.css", CSS),
    #[cfg(pintor_incrustado)]
    pintor!("engram_pintor.js", JS),
    #[cfg(pintor_incrustado)]
    pintor!("engram_pintor_bg.wasm", WASM),
];

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn raiz() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// Nombres de los ficheros (no carpetas) de una carpeta del repositorio.
    fn ficheros_de(carpeta: &Path) -> Vec<String> {
        let mut nombres: Vec<String> = fs::read_dir(carpeta)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().unwrap().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        nombres.sort();
        nombres
    }

    /// La tabla y las carpetas de origen coinciden en nombres y bytes: `web/panel` y la carpeta de
    /// la vista (cada una con lo suyo), más el módulo del pintor solo si está compilado.
    #[test]
    fn la_tabla_coincide_con_las_carpetas() {
        for carpeta in ["web/panel", "web/panel/mapa", ORIGEN_VISTA] {
            let en_tabla = |f: &&Fichero| Path::new(f.origen).parent() == Some(Path::new(carpeta));
            let mut esperados: Vec<String> = FICHEROS
                .iter()
                .filter(en_tabla)
                .map(|f| {
                    Path::new(f.origen)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            esperados.sort();
            assert_eq!(
                ficheros_de(&raiz().join(carpeta)),
                esperados,
                "fichero de {carpeta} sin incrustar (o sobrante)"
            );
        }
        for f in FICHEROS {
            assert_eq!(
                fs::read(raiz().join(f.origen)).unwrap(),
                f.bytes,
                "{}",
                f.ruta
            );
        }
    }

    /// Cada URL de la tabla es única y cuelga de su sitio: lo de `web/panel` en la raíz del panel,
    /// la página y el anfitrión del mapa, la vista y el pintor bajo `mapa/`.
    #[test]
    fn las_rutas_son_unicas_y_siguen_a_su_origen() {
        let mut vistas = std::collections::HashSet::new();
        for f in FICHEROS {
            assert!(vistas.insert(f.ruta), "ruta repetida: {}", f.ruta);
            let esperada = if let Some(r) = f.origen.strip_prefix("web/panel/") {
                r.to_string()
            } else if let Some(r) = f.origen.strip_prefix(&format!("{ORIGEN_VISTA}/")) {
                format!("mapa/{r}")
            } else {
                panic!("origen desconocido: {}", f.origen);
            };
            assert_eq!(f.ruta, esperada);
        }
    }

    /// Todo script de la vista que enumera la extensión (`SCRIPTS_VISTA`, su único dueño del orden)
    /// y su hoja de estilos están en la tabla: si la extensión añade un script y nadie lo incrusta,
    /// el mapa del panel arrancaría sin él.
    #[test]
    fn la_tabla_incluye_todo_script_de_la_vista_de_la_extension() {
        let fuente =
            fs::read_to_string(raiz().join("extension/vscode/src/grafo/grafoPanel.js")).unwrap();
        let lista = fuente
            .split("const SCRIPTS_VISTA = [")
            .nth(1)
            .and_then(|r| r.split(']').next())
            .unwrap();
        let scripts: Vec<&str> = lista.split('\'').skip(1).step_by(2).collect();
        assert!(scripts.len() >= 15, "no se leyó SCRIPTS_VISTA: {scripts:?}");
        for s in scripts.iter().copied().chain(["mapa.css"]) {
            assert!(
                FICHEROS.iter().any(|f| f.ruta == format!("mapa/{s}")),
                "{s} no está en la tabla"
            );
        }
    }
}
