//! `engram evaluar`: banco de calidad del recall (porte de `bin/eval.js`).
//!
//! Mide la CALIDAD de recuperación (no la latencia) contra un conjunto curado de consultas con
//! verdad terreno (`tests/fixtures/golden-set.json`, el mismo fichero que lee Node). Es la red
//! anti-regresión de cualquier cambio de pesos, umbral, modelo o estrategia de embebido: congela
//! el comportamiento actual como línea base de cada modo y FALLA si una métrica retrocede.
//!
//! Es un CONSUMIDOR del motor: el recall entra por la misma puerta que usan las herramientas
//! ([`crate::consola::recuperar`]), los modelos por el [`Entorno`] y el reranker por el
//! [`Puntuador`]; aquí no hay puntuación, umbrales ni carga de modelos. Reparto por responsabilidad:
//! - `argumentos`: la línea de órdenes; `banco`: ficheros del banco y lectura del conjunto;
//! - `modos`: los caminos de recuperación y sus opciones; `ejecucion`: la medición;
//! - `metricas`: las fórmulas (único dueño); `informe`: la presentación;
//! - `linea_base`: congelar y comparar; `barrido`: el experimento del piso adaptativo.
//!
//! La medición corre sobre una COPIA de la base (el almacén escribe al abrir y el banco no puede
//! reescribir su propio corpus congelado), migrada al abrirla por el camino normal del almacén:
//! un corpus de `--db` puede ser de un esquema antiguo (el del banco v1 ya va en el esquema
//! vigente, embebido con Qwen: D-734). Sin `--db` se usa el corpus congelado del banco si
//! existe y, si no, el corpus vivo (abierto en solo lectura: `refresh` va apagado y el banco no
//! debe mutar lo que mide).
//!
//! Códigos de salida: 0 hecho o sin regresiones, 1 regresión o fallo de la medición, 2 error de
//! uso o conjunto golden ausente, 3 la base no existe.
//!
//! Puerta pública: [`ejecutar`] y [`ejecutar_proceso`].

mod argumentos;
mod banco;
mod barrido;
mod ejecucion;
mod informe;
mod linea_base;
mod metricas;
mod modos;
#[cfg(test)]
mod pruebas;

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::almacen::consola::{
    abrir_en, abrir_en_sin_anuncio, con_entorno_y_modelos_de_proceso, resolver_ruta, Entorno,
};
use crate::almacen::esquema::lateral;
use crate::almacen::estadisticas::estadisticas;
use crate::almacen::recuperacion::topics_distintos;
use crate::almacen::{Almacen, ModoAlmacen};
use crate::compat_js::analizar_flotante_js;
use crate::consola::base_temporal::{carpeta_de_copias, BaseTemporal};
use crate::json::escribir_sangrado;
use crate::recall::EntornoRecall;
use crate::reranker::ajustes::Ajustes;
use crate::reranker::proveedor::Puntuador;
pub use argumentos::GRAMATICA;
use argumentos::{analizar, Opciones};
use banco::{cargar_casos, es_del_banco, ruta_corpus, ruta_golden, ruta_linea_base};
use ejecucion::{evaluar, Medicion, Parametros};
use informe::{json_resultado, texto_informe, Contexto};
use linea_base::{comparar, congelar, Comparacion};
use modos::{resolver_hook, Modo};

/// `lesson_weight` del modo dual si el entorno no lo cambia (el calibrado).
const PESO_LECCION_POR_DEFECTO: f64 = 0.4;

/// Raíz del repositorio: la carpeta que contiene `data/`, donde viven los ficheros del banco.
fn raiz_del_repositorio(entorno: &Entorno<'_>) -> Option<PathBuf> {
    (entorno.dir_datos)()?.parent().map(Path::to_path_buf)
}

/// Un fallo de la medición por stderr; código 1.
fn fallo(err: &mut dyn Write, p: &crate::colores::Paleta, mensaje: &str) -> i32 {
    let _ = writeln!(err, "{}ERROR:{} {mensaje}", p.red, p.reset);
    1
}

/// Nombre de fichero de una ruta, para el rótulo del corpus.
fn nombre_de(ruta: &Path) -> String {
    ruta.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// `--snapshot-corpus`: congela el corpus VIVO como fixture del banco. La copia es la de la API de
/// copia en caliente de SQLite (coherente con el WAL abierto y sin parar al demonio).
fn congelar_corpus(
    o: &Opciones,
    raiz: &Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let fixture = ruta_corpus(raiz, o.banco);
    let origen = match resolver_ruta(None, entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let (mut vivo, _) = match abrir_en(&origen, ModoAlmacen::SoloLectura, entorno) {
        Ok(x) => x,
        Err(e) => return fallo(err, p, &e.mensaje_cliente()),
    };
    // `copia` no pisa un destino existente. Antes se retiraba el fixture anterior y SE COPIABA
    // DESPUÉS: si la copia fallaba (disco lleno, demonio escribiendo) el banco congelado se perdía
    // sin remedio. Ahora se copia a un nombre aparte y solo con la copia hecha y verificada
    // sustituye al anterior (el renombrado reemplaza el destino en todas las plataformas).
    let nuevo = lateral(&fixture, ".nuevo");
    if let Err(e) = std::fs::remove_file(&nuevo).or_else(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Ok(()),
        _ => Err(e),
    }) {
        return fallo(err, p, &e.to_string());
    }
    if let Err(e) = vivo.copia(&nuevo) {
        return fallo(err, p, &e.mensaje_cliente());
    }
    if let Err(e) = crate::escritura_atomica::renombrar_duradero(&nuevo, &fixture) {
        let _ = std::fs::remove_file(&nuevo);
        return fallo(err, p, &e.to_string());
    }
    drop(vivo);
    // El recuento se lee de una copia: abrir el fixture recién congelado en sitio dejaría sus
    // `-wal`/`-shm` en `tests/fixtures` (un fichero congelado nunca se abre en sitio).
    let copias = carpeta_de_copias((entorno.dir_datos)().as_deref(), &fixture);
    let copia = match BaseTemporal::copiar_congelada(&copias, &fixture, "evaluar") {
        Ok(c) => c,
        Err(m) => return fallo(err, p, &m),
    };
    let n = match abrir_en(copia.ruta(), ModoAlmacen::SoloLectura, entorno)
        .and_then(|(mut a, _)| a.leer(|l| estadisticas(l, false)))
    {
        Ok(s) => s.total,
        Err(e) => return fallo(err, p, &e.mensaje_cliente()),
    };
    let banco = o.banco.nombre();
    let _ = writeln!(
        out,
        "{}Corpus-fixture del eval ({banco}) congelado en {} ({n} memorias activas).{}",
        p.green,
        fixture.display(),
        p.reset
    );
    let _ = writeln!(
        out,
        "{}Ahora re-congela los baselines contra el fixture:\n  for m in pure hook dual rrf banded whiten; do engram evaluar --golden {banco} --mode $m --update-baseline; done{}",
        p.dim, p.reset
    );
    0
}

/// Ejecuta la orden con `args` (lo que sigue a `evaluar`). `reranker` solo se usa con `--rerank`.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    reranker: &dyn Puntuador,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let o = match GRAMATICA.leer(args, out, err) {
        Ok(l) => match analizar(&l, entorno.config) {
            Ok(o) => o,
            Err(motivo) => return GRAMATICA.rechazar(err, &motivo),
        },
        Err(codigo) => return codigo,
    };
    let dir_datos = (entorno.dir_datos)();
    let hook = match resolver_hook(entorno.config, dir_datos.as_deref()) {
        Ok(h) => h,
        Err(m) => return fallo(err, p, &m),
    };
    let Some(raiz) = raiz_del_repositorio(entorno) else {
        return fallo(
            err,
            p,
            "no se localiza la raíz del repositorio (tests/fixtures)",
        );
    };
    if o.instantanea {
        return congelar_corpus(&o, &raiz, entorno, out, err);
    }

    // Conjunto golden.
    let ruta_conjunto = ruta_golden(&raiz, o.banco);
    if !ruta_conjunto.exists() {
        let _ = writeln!(
            err,
            "{}No existe el golden set: {}{}",
            p.red,
            ruta_conjunto.display(),
            p.reset
        );
        return 2;
    }
    let casos = match cargar_casos(&ruta_conjunto) {
        Ok(c) => c,
        Err(m) => return fallo(err, p, &m),
    };

    // Corpus: el congelado del banco por defecto (gate estable); `--live` fuerza el vivo.
    let congelado = ruta_corpus(&raiz, o.banco);
    let medida_sobre: Option<PathBuf> = match &o.db {
        Some(d) => Some(d.clone()),
        None if !o.vivo && congelado.exists() => Some(congelado),
        None => None,
    };
    // `_copia` va declarada antes que el almacén: al salir se cierra el almacén y después se borra.
    let (_copia, mut almacen): (Option<BaseTemporal>, Almacen) = match &medida_sobre {
        Some(ruta) => {
            let ruta = match resolver_ruta(Some(ruta), entorno, err) {
                Ok(r) => r,
                Err(_) => return 3,
            };
            // El corpus del banco es un fichero congelado y versionado: se copian sus bytes sin
            // abrirlo en sitio (abrirlo dejaba `-wal`/`-shm` en `tests/fixtures`). Cualquier otra
            // `--db` puede ser una base viva y va por la copia en caliente.
            let copias = carpeta_de_copias(dir_datos.as_deref(), &ruta);
            let copia = if es_del_banco(&raiz, &ruta) {
                BaseTemporal::copiar_congelada(&copias, &ruta, "evaluar")
            } else {
                BaseTemporal::copiar(&copias, &ruta, "evaluar")
            };
            let copia = match copia {
                Ok(c) => c,
                Err(m) => return fallo(err, p, &m),
            };
            // Sin anuncio de migración: la base migrada es la copia temporal, no la del usuario,
            // y la línea nombraría una copia previa que se borra al acabar.
            match abrir_en_sin_anuncio(copia.ruta(), ModoAlmacen::Mantenimiento, entorno) {
                Ok((a, _)) => (Some(copia), a),
                Err(e) => return fallo(err, p, &e.mensaje_cliente()),
            }
        }
        None => {
            let ruta = match resolver_ruta(None, entorno, err) {
                Ok(r) => r,
                Err(_) => return 3,
            };
            match abrir_en(&ruta, ModoAlmacen::SoloLectura, entorno) {
                Ok((a, _)) => (None, a),
                Err(e) => return fallo(err, p, &e.mensaje_cliente()),
            }
        }
    };
    let etiqueta_corpus = medida_sobre.as_deref().map(nombre_de);
    let ahora = (entorno.reloj)();
    let entorno_recall =
        EntornoRecall::nuevo(entorno.config.clone(), (entorno.umbrales_organicos)());
    let peso_leccion = entorno
        .config
        .texto("ENGRAM_EVAL_LESSON_WEIGHT")
        .filter(|t| !t.is_empty())
        .map_or(PESO_LECCION_POR_DEFECTO, analizar_flotante_js);

    // Los topics del corpus solo los pide el modo hook (detección léxica de los activos); se leen
    // antes de prestar el almacén a la medición.
    let topics = if o.modo == Modo::Hook {
        match almacen.leer(|l| topics_distintos(l, false)) {
            Ok(t) => t,
            Err(e) => return fallo(err, p, &e.mensaje_cliente()),
        }
    } else {
        Vec::new()
    };
    let mut medicion = Medicion {
        almacen: &mut almacen,
        consultas: entorno.consultas,
        entorno: &entorno_recall,
        ahora,
    };

    if let Some(b) = &o.barrido {
        let resumen = match barrido::barrer(&mut medicion, &casos, &hook, &o, b, peso_leccion) {
            Ok(r) => r,
            Err(m) => return fallo(err, p, &m),
        };
        if o.json {
            let v = barrido::json_barrido(&resumen, b.objetivo);
            let _ = writeln!(out, "{}", escribir_sangrado(&v).unwrap_or_default());
        } else {
            let _ = write!(
                out,
                "{}",
                barrido::texto_barrido(p, &o, b.objetivo, etiqueta_corpus.as_deref(), &resumen)
            );
        }
        return 0;
    }

    let parametros = Parametros {
        modo: o.modo,
        k: o.k,
        candidatos: o.candidatos,
        peso_leccion,
        hook: &hook,
        reordenado: o.reordenado,
        ajustes_rerank: Ajustes::desde_config(entorno.config),
    };
    let resultado = match evaluar(&mut medicion, &casos, reranker, &topics, &parametros) {
        Ok(r) => r,
        Err(m) => return fallo(err, p, &m),
    };

    if o.json {
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&json_resultado(&resultado)).unwrap_or_default()
        );
        return 0;
    }
    // El rótulo enseña el valor que de verdad se usa (D-731), no el texto crudo del `.env`.
    let componentes = entorno
        .config
        .numero("ENGRAM_WHITEN_K")
        .map(crate::json::numero_a_texto)
        .unwrap_or_default();
    let contexto = Contexto {
        paleta: p,
        opciones: &o,
        peso_leccion,
        umbral_hook: hook.umbral,
        componentes_blanqueo: &componentes,
        corpus: etiqueta_corpus.as_deref(),
    };
    let _ = write!(out, "{}", texto_informe(&contexto, &resultado));

    let ruta_base = ruta_linea_base(&raiz, o.modo, o.banco);
    if o.actualizar {
        if let Err(m) = congelar(&ruta_base, &resultado, &o, hook.umbral, ahora) {
            return fallo(err, p, &m);
        }
        let _ = writeln!(
            out,
            "\n{}Baseline ({}) congelado en {}{}",
            p.green,
            o.modo.nombre(),
            ruta_base.display(),
            p.reset
        );
        return 0;
    }
    match comparar(&ruta_base, &resultado) {
        Err(m) => fallo(err, p, &m),
        Ok(Comparacion::SinBase) => {
            let _ = writeln!(
                out,
                "\n{}No hay baseline congelado para el modo '{}'. Ejecuta --update-baseline para crearlo.{}",
                p.yellow,
                o.modo.nombre(),
                p.reset
            );
            0
        }
        Ok(Comparacion::Limpia { generada }) => {
            let _ = writeln!(
                out,
                "\n{}✅ Sin regresiones frente al baseline {} ({generada}).{}",
                p.green,
                o.modo.nombre(),
                p.reset
            );
            0
        }
        Ok(Comparacion::Regresion(regresiones)) => {
            let _ = writeln!(
                out,
                "\n{}❌ REGRESIÓN detectada (modo {}):{}",
                p.red,
                o.modo.nombre(),
                p.reset
            );
            for r in regresiones {
                let _ = writeln!(out, "   - {r}");
            }
            1
        }
    }
}

/// Punto de entrada del ejecutable: el entorno real, los modelos del proceso y sus flujos.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_y_modelos_de_proceso(|entorno, modelos, out, err| {
        ejecutar(args, entorno, &*modelos.reranker, out, err)
    })
}
