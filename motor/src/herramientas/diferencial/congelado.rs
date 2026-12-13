//! Dueño de los ORÁCULOS CONGELADOS de Node: lo que las pruebas diferenciales del motor leen en
//! lugar de lanzar `node`. Cada `tests/datos/<x>_node.json` lo grabó `congelar_oraculo.mjs` (retirado
//! con Node, D-724, como los generadores; ejecutaba el generador `gen_<x>.mjs` una vez y empaquetaba
//! su `referencia.json`, las bases iniciales
//! como volcados y, si hace falta, el árbol de ficheros del caso); desde entonces el JSON ES el
//! oráculo y se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff, ya sin Node.
//!
//! [`cargar`] deja en una carpeta de la prueba lo mismo que dejaba el generador en vivo
//! (`<caso>-inicial.db` o la `ruta_bd` del caso, y el mundo de ficheros) y devuelve la referencia
//! con las marcas de ruta sustituidas por las de esta máquina, así que las pruebas conservan su
//! cuerpo y solo cambian de dónde sale la referencia.
//!
//! Marcas (las escribe el empaquetador, ver su cabecera): `{{RAIZ}}`/`{{REPO}}` son la carpeta de
//! la prueba y la raíz del repositorio; sus formas `:esc` (barras de JSON duplicadas, para las
//! rutas dentro de un texto JSON), `:esc2` (cuadruplicadas: un JSON dentro de un texto JSON) y `:fwd`
//! (barras normales) existen porque la misma ruta se escribe de esas maneras en los textos de Node. `{{CORPUS}}` es el id de corpus del caso
//! (hash de usuario y ruta de la base): depende del usuario del sistema, así que el fichero no lo
//! trae y aquí se calcula con el dueño ([`corpus_del_proceso`]), el mismo que usa el código
//! probado. Que Rust y Node den el MISMO hash lo cubre el diferencial de la tubería, no este.

use crate::almacen::pruebas_comunes::{construir_en, leer_referencia};
use crate::espejo_preferencias::corpus_del_proceso;
use crate::json::{Objeto, Valor};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Raíz del repositorio (la `PROJECT_ROOT` de Node en los oráculos).
pub(crate) fn raiz_repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Las marcas de ruta con los valores de esta máquina (`padre`: la carpeta que contiene al repositorio).
#[derive(Clone)]
struct Marcas {
    raiz: String,
    repo: String,
    padre: String,
    corpus: Option<String>,
}

impl Marcas {
    /// Sustituye todas las marcas de `texto`. `{{CORPUS}}` sin id (base sin ruta persistente)
    /// queda tal cual: el caso que lo use debe fallar a la vista, no inventar un id.
    fn en(&self, texto: &str) -> String {
        let mut t = texto.to_string();
        for (marca, ruta) in [
            ("RAIZ", &self.raiz),
            ("REPO", &self.repo),
            ("PADRE", &self.padre),
        ] {
            t = t
                .replace(
                    &format!("{{{{{marca}:esc2}}}}"),
                    &ruta.replace('\\', "\\\\\\\\"),
                )
                .replace(&format!("{{{{{marca}:esc}}}}"), &ruta.replace('\\', "\\\\"))
                .replace(&format!("{{{{{marca}:fwd}}}}"), &ruta.replace('\\', "/"))
                .replace(&format!("{{{{{marca}}}}}"), ruta);
        }
        match &self.corpus {
            Some(c) => t.replace("{{CORPUS}}", c),
            None => t,
        }
    }

    /// El valor con las marcas sustituidas en cada texto (las claves no llevan marcas).
    fn en_valor(&self, v: &Valor) -> Valor {
        match v {
            Valor::Texto(t) => Valor::Texto(self.en(t)),
            Valor::Lista(l) => Valor::Lista(l.iter().map(|x| self.en_valor(x)).collect()),
            Valor::Objeto(o) => Valor::Objeto(Objeto::desde_pares(
                o.iter()
                    .map(|(k, x)| (k.to_string(), self.en_valor(x)))
                    .collect(),
            )),
            otro => otro.clone(),
        }
    }
}

/// Deja en `dir` el mundo de ficheros congelado (`mundo`: carpetas, ficheros de texto o `hex` y las
/// fechas de modificación puestas a mano, que el canario de `health` lee). Lo que cuelga de la
/// carpeta de un caso (su primer segmento) usa las marcas de ESE caso: su espejo de preferencias
/// lleva el id de corpus de su base.
fn restaurar_mundo(mundo: &[Valor], general: &Marcas, de_caso: &[(&str, Marcas)], dir: &Path) {
    for e in mundo {
        let relativa = e.campo("ruta").and_then(Valor::como_texto).unwrap();
        let primero = relativa.split('/').next().unwrap_or("");
        let marcas = de_caso
            .iter()
            .find(|(n, _)| *n == primero)
            .map_or(general, |(_, m)| m);
        let ruta = dir.join(relativa);
        if e.campo("carpeta").is_some() {
            std::fs::create_dir_all(&ruta).unwrap();
            continue;
        }
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        let bytes = match e.campo("texto").and_then(Valor::como_texto) {
            Some(t) => marcas.en(t).into_bytes(),
            None => {
                crate::cifra::hex_decodificar(e.campo("hex").and_then(Valor::como_texto).unwrap())
                    .unwrap()
            }
        };
        std::fs::write(&ruta, bytes).unwrap();
        if let Some(ms) = e.campo("mtime_ms").and_then(Valor::como_numero) {
            let f = std::fs::OpenOptions::new().write(true).open(&ruta).unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_millis(ms as u64))
                .unwrap();
        }
    }
}

/// Carga `tests/datos/<fichero>` (un oráculo congelado) y deja en `dir` lo que el generador dejaba:
/// la base de cada caso reconstruida desde su volcado en `dir/<fichero_bd>` y el mundo de ficheros.
/// Devuelve la referencia con las marcas de ruta sustituidas (`{{RAIZ}}` = `dir`).
///
/// # Panics
/// Es código de pruebas: un fichero ausente o mal formado hace fallar la prueba que lo pide.
pub(crate) fn cargar(fichero: &str, dir: &Path) -> Valor {
    let crudo = leer_referencia(fichero);
    let repo = raiz_repo();
    let general = Marcas {
        raiz: dir.to_string_lossy().into_owned(),
        repo: repo.to_string_lossy().into_owned(),
        padre: repo.parent().unwrap().to_string_lossy().into_owned(),
        corpus: None,
    };
    let crudos = crudo.campo("casos").and_then(Valor::como_lista).unwrap();
    // El id de corpus sale de la `ruta_bd` ya restituida (la ruta que verá el código probado); un
    // caso sin `ruta_bd` no tiene espejo ni id.
    let marcas: Vec<(&str, Marcas)> = crudos
        .iter()
        .map(|caso| {
            let corpus = caso
                .campo("ruta_bd")
                .and_then(Valor::como_texto)
                .and_then(|r| corpus_del_proceso(Path::new(&general.en(r))).unwrap());
            (
                caso.campo("nombre").and_then(Valor::como_texto).unwrap(),
                Marcas {
                    corpus,
                    ..general.clone()
                },
            )
        })
        .collect();
    if let Some(mundo) = crudo.campo("mundo").and_then(Valor::como_lista) {
        restaurar_mundo(mundo, &general, &marcas, dir);
    }
    let mut casos = Vec::new();
    for (caso, (_, m)) in crudos.iter().zip(&marcas) {
        let fichero_bd = dir.join(
            caso.campo("fichero_bd")
                .and_then(Valor::como_texto)
                .unwrap(),
        );
        std::fs::create_dir_all(fichero_bd.parent().unwrap()).unwrap();
        construir_en(&fichero_bd, caso.campo("volcado").unwrap());
        // El volcado ya está en disco: no se arrastra por la referencia que ven las pruebas.
        let Valor::Objeto(o) = m.en_valor(caso) else {
            panic!("caso del oráculo congelado que no es un objeto");
        };
        casos.push(Valor::Objeto(Objeto::desde_pares(
            o.iter()
                .filter(|(k, _)| *k != "volcado" && *k != "fichero_bd")
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )));
    }
    let mut referencia = Objeto::new();
    if let Some(c) = crudo.campo("cabecera") {
        referencia.insertar("cabecera", c.clone());
    }
    referencia.insertar("casos", Valor::Lista(casos));
    Valor::Objeto(referencia)
}
