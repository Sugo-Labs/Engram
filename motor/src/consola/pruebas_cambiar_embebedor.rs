//! Prueba DIFERENCIAL de `engram cambiar-embebedor` contra `bin/use-embedder.js` de Node (casos
//! `embebedor-*` de `tests/datos/gen_consola.mjs`): camino feliz sobre bases de 0, 1, 14 y 55
//! memorias, backend explícito y en mayúsculas, desconocido, `.env` previo con y sin las
//! variables y fallo del embebedor en el primer y el segundo lote.
//!
//! Se compara salida, código y, tras ejecutar: el estado de las tablas de la base, la copia
//! `.bak` (el estado PREVIO exacto, no el reindexado), el `.env` y el fichero de anclajes. El GGUF
//! es un fichero de mentira ya colocado (`raiz_previa`): con él en su sitio la orden no abre red,
//! como `resolveModelFile` de Node.
//!
//! Difiere de Node, y la prueba lo traduce: los textos con nombres de Rust (`engram medir-anclajes`)
//! y el `.env`, que Rust escribe con el servicio del catálogo (reemplaza la línea en su sitio; si
//! la clave es nueva la añade bajo un banner fechado) y Node reescribe entero; por eso se comparan
//! los valores efectivos y la conservación de las demás líneas, no los bytes. Un fallo a mitad en
//! Node muere con traza; Rust cuenta qué quedó hecho y cómo volver, que es lo que se comprueba.
//! Los anclajes con azar se comparan por propiedad (ver `pruebas_medir_anclajes`).

use std::path::{Path, PathBuf};

use super::cambiar_embebedor;
use super::pruebas_medir_anclajes::{comparar_fichero, sin_claves_d580};
use crate::almacen::consola::banco::{
    con_raiz_de_prueba, estado_de, estado_tras_reindexar, igual, montar_raiz, reindexadas_en,
    Banco, Caso,
};
use crate::almacen::consola::marcadores::Marcadores;
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::escritor_env::valor_de_clave;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::instalador::orden_en_path::orden_del_proceso;

const VAR_BACKEND: &str = "ENGRAM_EMBEDDING_BACKEND";
const VAR_MODELO: &str = "ENGRAM_QWEN_GGUF";

fn vacia() -> crate::config::Config {
    crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([])
}

/// Configuración con el GGUF de mentira declarado como origen propio. Con la URI por defecto, un
/// fichero ajeno en el sitio del modelo oficial se rechaza por su huella (lo que debe ocurrir con
/// un modelo puesto a mano); estas pruebas no ejercitan eso sino el flip de embebedor.
fn con_modelo_propio() -> crate::config::Config {
    crate::config::Config::desde_pares([(
        "ENGRAM_QWEN_GGUF_URI",
        "hf:prueba/modelo/Qwen3-Embedding-0.6B-Q8_0.gguf",
    )])
}

/// Los argumentos de Node más `--db`.
fn argumentos(ruta: &Path, args_de_node: &[String]) -> Vec<String> {
    let mut v = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    v.extend(args_de_node.iter().cloned());
    v
}

/// El texto de Node con los nombres de Rust.
fn a_nombres_de_rust(t: &str) -> String {
    crate::herramientas::diferencial::textos::a_texto_de_rust(t)
}

/// Las copias `<base>.bak-*` que quedaron junto a la base, como `@@base.bak-...`.
fn copias(ruta: &Path) -> Vec<PathBuf> {
    let prefijo = format!("{}.bak-", ruta.file_name().unwrap().to_str().unwrap());
    let mut v: Vec<PathBuf> = std::fs::read_dir(ruta.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefijo))
        })
        .collect();
    v.sort();
    v
}

/// Lo que dice el `.env` de Node tras ejecutar (el oráculo ya lo guarda con marcadores).
fn env_de_node(c: &Caso) -> Option<String> {
    c.raiz_tras
        .iter()
        .find(|(k, _)| k == ".env")
        .and_then(|(_, v)| v.clone())
}

/// El `.env` conserva las líneas que no son las dos variables y las dos valen lo mismo que en Node
/// (la ruta del modelo, con la raíz marcada en las dos).
fn comprobar_env(c: &Caso, raiz: &Carpeta, marcadores: &Marcadores) {
    let Some(node) = env_de_node(c) else {
        return;
    };
    let rust =
        marcadores.marcar(&std::fs::read_to_string(raiz.fichero(".env")).expect("el .env existe"));
    for k in [VAR_BACKEND, VAR_MODELO] {
        assert_eq!(
            valor_de_clave(&rust, k),
            valor_de_clave(&node, k),
            "{}: valor de {k} en el .env\n--rust--\n{rust}\n--node--\n{node}",
            c.nombre
        );
    }
    // El banner fechado con que Rust anota una clave nueva es suyo; lo demás (comentarios y
    // variables ajenas) se conserva igual que en Node.
    let ajenas = |t: &str| -> Vec<String> {
        t.lines()
            .filter(|l| {
                !l.starts_with(VAR_BACKEND)
                    && !l.starts_with(VAR_MODELO)
                    && !l.trim().is_empty()
                    && !l.starts_with("# ── Ajustado desde el panel")
            })
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        ajenas(&rust),
        ajenas(&node),
        "{}: líneas ajenas del .env",
        c.nombre
    );
}

#[test]
fn cambiar_embebedor_da_lo_mismo_que_use_embedder_js() {
    let banco = Banco::cargar();
    for c in banco.casos("cambiar-embebedor") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let raiz = montar_raiz(&c);
        let marcadores = Marcadores::nuevos()
            .con_ruta("@@base", &ruta)
            .con_ruta("@@raiz", raiz.ruta());
        let antes = estado_de(&ruta);
        let args = argumentos(&ruta, &c.args);
        let (codigo, out, err) = con_raiz_de_prueba(
            &con_modelo_propio(),
            raiz.ruta(),
            c.reloj,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |e, o, er| cambiar_embebedor::ejecutar(&args, e, o, er),
        );
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);

        // Salida: la de Node con los nombres de Rust. En el fallo, Node muere con traza y Rust
        // cuenta el estado; en el backend desconocido el texto es de cada una.
        let out_rust = marcadores.marcar(&out);
        let esperado = a_nombres_de_rust(&c.stdout).replace(
            "engram medir-anclajes",
            &orden_del_proceso(raiz.ruta(), "medir-anclajes"),
        );
        igual(
            &format!("{}: stdout", c.nombre),
            &out_rust,
            &marcadores.marcar(&esperado),
        );
        if c.nombre.ends_with("backend-desconocido") {
            assert!(err.contains("qwen-GGUF-only"), "{}: {err}", c.nombre);
        } else if c.codigo != 0 {
            assert!(
                err.contains("ERROR en el paso 4") && err.contains("Lo que ya está hecho"),
                "{}: {err}",
                c.nombre
            );
            assert!(
                err.contains("Para volver atrás") && err.contains(".bak-"),
                "{}: sin camino de vuelta: {err}",
                c.nombre
            );
        } else {
            assert_eq!(err, "", "{}: stderr", c.nombre);
        }

        // Copias: las mismas que Node y con el estado PREVIO (la copia se hace antes de migrar,
        // sellar o reindexar).
        let hechas: Vec<String> = copias(&ruta)
            .iter()
            .map(|p| marcadores.marcar(&p.to_string_lossy()))
            .collect();
        assert_eq!(hechas, c.copias, "{}: copias", c.nombre);
        for copia in copias(&ruta) {
            let d = diferencias(&antes, &estado_de(&copia));
            assert!(
                d.is_empty(),
                "{}: la copia no es el estado previo: {d:?}",
                c.nombre
            );
        }

        // Base tras ejecutar.
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        // Lo reindexado conserva su fila en Rust (ver `banco::estado_tras_reindexar`).
        let rust = estado_tras_reindexar(&ruta, &node, reindexadas_en(&out), c.reloj);
        let d = diferencias(&node, &rust);
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);

        // `.env` y anclajes.
        comprobar_env(&c, &raiz, &marcadores);
        let escrito = std::fs::read_to_string(raiz.fichero("data/anchors-qwen-gguf.json")).ok();
        let node_anclajes = c
            .raiz_tras
            .iter()
            .find(|(k, _)| k == "data/anchors-qwen-gguf.json")
            .and_then(|(_, v)| v.clone());
        assert_eq!(
            escrito.is_some(),
            node_anclajes.is_some(),
            "{}: ¿fichero de anclajes?",
            c.nombre
        );
        if let (Some(r), Some(n)) = (escrito, node_anclajes) {
            let determinista = ["una", "dos"].contains(&c.base.as_deref().unwrap());
            comparar_fichero(&c.nombre, &r, &n, determinista, true);
        }
    }
}

/// Monta una base de `datos`, una raíz con el GGUF de mentira y corre la orden con `args`.
fn correr_sobre_datos(
    banco: &Banco,
    con_modelo: bool,
    args: &[&str],
) -> (i32, String, String, Carpeta, Carpeta, PathBuf) {
    let (carpeta, ruta) = banco.montar_base("datos");
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data/models")).unwrap();
    if con_modelo {
        std::fs::write(
            raiz.fichero("data/models/Qwen3-Embedding-0.6B-Q8_0.gguf"),
            "gguf-de-mentira",
        )
        .unwrap();
    }
    let mut a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    a.extend(["--db".to_owned(), ruta.to_str().unwrap().to_owned()]);
    let (c, out, err) = con_raiz_de_prueba(
        &con_modelo_propio(),
        raiz.ruta(),
        1_780_003_600_000,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
    );
    (c, out, err, carpeta, raiz, ruta)
}

#[test]
fn cambiar_embebedor_ayuda_argumentos_invalidos_y_base_ausente() {
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data")).unwrap();
    let ejecutar = |args: &[&str]| {
        let a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        con_raiz_de_prueba(
            &vacia(),
            raiz.ruta(),
            0,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
        )
    };
    let (c, out, _) = ejecutar(&["--ayuda"]);
    assert_eq!(c, 0);
    assert!(out.contains("engram cambiar-embebedor"), "{out}");
    let (c, out, err) = ejecutar(&["--nada"]);
    assert_eq!(c, 2);
    assert!(
        out.is_empty() && err.contains("--nada") && err.contains("--help"),
        "{out}{err}"
    );
    // Base inexistente: sale con 3 SIN bajar el modelo, tocar el .env ni dejar copia.
    let inexistente = raiz.fichero("no-existe.db");
    let (c, out, _) = ejecutar(&["--db", inexistente.to_str().unwrap()]);
    assert_eq!(c, 3);
    assert!(!out.contains("1/4"), "no debe empezar a trabajar: {out}");
    assert!(!inexistente.exists(), "la orden no debe crear la base");
    assert!(!raiz.fichero(".env").exists());
    assert!(!raiz.fichero("data/models").exists());
}

#[test]
fn cambiar_embebedor_sin_modelo_y_sin_red_falla_en_el_paso_1_sin_tocar_nada() {
    // Sin el GGUF, el paso 1 intentaría bajarlo: una URI imposible lo hace fallar de inmediato y
    // sin red. Nada se ha hecho todavía: ni copia, ni `.env`, ni cambios en la base.
    let banco = Banco::cargar();
    let (carpeta, ruta) = banco.montar_base("datos");
    let antes = estado_de(&ruta);
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data")).unwrap();
    let config = crate::config::Config::desde_pares([("ENGRAM_QWEN_GGUF_URI", "no-es-una-uri")]);
    let a = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    let (c, _out, err) = con_raiz_de_prueba(
        &config,
        raiz.ruta(),
        1_780_003_600_000,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
    );
    assert_eq!(c, 1, "{err}");
    assert!(
        err.contains("ERROR en el paso 1") && err.contains("nada"),
        "{err}"
    );
    assert!(copias(&ruta).is_empty(), "no debe haber copia");
    assert!(!raiz.fichero(".env").exists(), "no debe haber .env");
    assert!(diferencias(&antes, &estado_de(&ruta)).is_empty());
    drop(carpeta);
}

#[test]
fn cambiar_embebedor_el_fallo_a_mitad_dice_como_volver_y_la_copia_lo_permite() {
    // Fallo en el reindexado: la copia ya existe y el `.env` ya cambió. El aviso nombra los
    // valores PREVIOS del `.env` y la copia abierta es el estado previo de la base.
    let banco = Banco::cargar();
    let c = banco
        .casos("cambiar-embebedor")
        .into_iter()
        .find(|c| c.nombre == "embebedor-falla-en-el-segundo-lote")
        .expect("caso de fallo");
    let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
    let raiz = montar_raiz(&c);
    std::fs::write(
        raiz.fichero(".env"),
        "ENGRAM_EMBEDDING_BACKEND=otro\nENGRAM_QWEN_GGUF=/viejo/modelo.gguf\n",
    )
    .unwrap();
    let antes = estado_de(&ruta);
    let args = argumentos(&ruta, &[]);
    let (codigo, _out, err) = con_raiz_de_prueba(
        &con_modelo_propio(),
        raiz.ruta(),
        c.reloj,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&args, e, o, er),
    );
    assert_eq!(codigo, 1, "{err}");
    assert!(
        err.contains("ENGRAM_EMBEDDING_BACKEND=otro y ENGRAM_QWEN_GGUF=/viejo/modelo.gguf"),
        "falta la vuelta atrás del .env: {err}"
    );
    let repetir = orden_del_proceso(raiz.ruta(), "cambiar-embebedor");
    assert!(
        err.contains(&format!("vuelve a ejecutar `{repetir}`")),
        "{err}"
    );
    let copia = copias(&ruta);
    assert_eq!(copia.len(), 1);
    assert!(diferencias(&antes, &estado_de(&copia[0])).is_empty());
    // Y el `.env` quedó cambiado (la orden NO lo deshace por su cuenta: lo dice).
    let env = std::fs::read_to_string(raiz.fichero(".env")).unwrap();
    assert_eq!(
        valor_de_clave(&env, VAR_BACKEND).as_deref(),
        Some("qwen-gguf")
    );
}

#[test]
fn cambiar_embebedor_es_idempotente() {
    // Misma hora y la copia anterior retirada (su nombre lleva la fecha y se pisaría): reindexar
    // un corpus ya reindexado deja las tablas, los vectores y el `.env` como estaban. Con otra
    // hora cambiarían solo las marcas de tiempo del reindexado, que es lo esperable.
    let banco = Banco::cargar();
    let (c, _out, err, _carpeta, raiz, ruta) = correr_sobre_datos(&banco, true, &[]);
    assert_eq!(c, 0, "{err}");
    let tras_la_primera = estado_de(&ruta);
    let env1 = std::fs::read_to_string(raiz.fichero(".env")).unwrap();
    let anclajes1 = std::fs::read_to_string(raiz.fichero("data/anchors-qwen-gguf.json")).unwrap();
    for copia in copias(&ruta) {
        std::fs::remove_file(copia).unwrap();
    }
    let a = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    let (c, _out, err) = con_raiz_de_prueba(
        &con_modelo_propio(),
        raiz.ruta(),
        1_780_003_600_000,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
    );
    assert_eq!(c, 0, "{err}");
    assert_eq!(copias(&ruta).len(), 1);
    let d = diferencias(&tras_la_primera, &estado_de(&ruta));
    assert!(
        d.is_empty(),
        "reindexar dos veces debe dar el mismo estado: {d:?}"
    );
    assert_eq!(env1, std::fs::read_to_string(raiz.fichero(".env")).unwrap());
    let anclajes2 = std::fs::read_to_string(raiz.fichero("data/anchors-qwen-gguf.json")).unwrap();
    // Los anclajes llevan azar (A1): solo se exige que sigan siendo un fichero bien formado.
    // El «Node» de esta comparación es la primera ejecución de Rust: ya trae las claves de los
    // anclajes cortos, que `comparar_fichero` quita del fichero de Rust y no del de referencia.
    comparar_fichero(
        "segunda ejecución",
        &anclajes2,
        &sin_claves_d580(&anclajes1),
        false,
        true,
    );
}

#[test]
fn cambiar_embebedor_resella_el_perfil_de_un_corpus_de_otro_embebedor() {
    // El caso que justifica la orden: el corpus estaba sellado con OTRO embebedor. Tras ella, el
    // perfil debe ser el activo. Las bases de Node ya llevan el perfil por defecto, así que esto
    // no lo ve el diferencial: sin esta prueba, olvidar el re-sellado pasaría inadvertido.
    let banco = Banco::cargar();
    let (_carpeta, ruta) = banco.montar_base("datos");
    {
        let c = crate::almacen::pruebas_comunes::abrir(&ruta);
        crate::almacen::meta::fijar_en(&c, "embed_backend", "otro").unwrap();
        crate::almacen::meta::fijar_en(&c, "embed_model", "modelo-viejo").unwrap();
    }
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data/models")).unwrap();
    std::fs::write(
        raiz.fichero("data/models/Qwen3-Embedding-0.6B-Q8_0.gguf"),
        "gguf-de-mentira",
    )
    .unwrap();
    let a = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    let (codigo, _out, err) = con_raiz_de_prueba(
        &con_modelo_propio(),
        raiz.ruta(),
        1_780_003_600_000,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
    );
    assert_eq!(codigo, 0, "{err}");
    let c = crate::almacen::pruebas_comunes::abrir(&ruta);
    assert_eq!(
        crate::almacen::meta::leer_en(&c, "embed_backend")
            .unwrap()
            .as_deref(),
        Some("qwen-gguf")
    );
    assert_ne!(
        crate::almacen::meta::leer_en(&c, "embed_model")
            .unwrap()
            .as_deref(),
        Some("modelo-viejo")
    );
}

#[test]
fn cambiar_embebedor_la_copia_es_el_estado_previo_sin_migrar() {
    // Abrir el corpus para escribir migra el esquema: la copia debe hacerse ANTES, para que sea el
    // camino de vuelta exacto. Con una base de Node sin migrar se ve: la copia conserva la versión
    // de esquema de entonces y la base de trabajo ya es la nueva. (Con una base ya migrada las dos
    // coinciden y un orden equivocado pasaría inadvertido.)
    let banco = Banco::cargar();
    let (_carpeta, ruta) = banco.montar_base_sin_migrar("datos");
    let version_de = |p: &Path| {
        let c = crate::almacen::pruebas_comunes::abrir(p);
        crate::almacen::esquema::leer_version(&c).unwrap()
    };
    let previa = version_de(&ruta);
    let raiz = Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data/models")).unwrap();
    std::fs::write(
        raiz.fichero("data/models/Qwen3-Embedding-0.6B-Q8_0.gguf"),
        "gguf-de-mentira",
    )
    .unwrap();
    let a = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    let (codigo, _out, err) = con_raiz_de_prueba(
        &con_modelo_propio(),
        raiz.ruta(),
        1_780_003_600_000,
        &EmbebedorSintetico,
        &EmbebedorSintetico,
        |e, o, er| cambiar_embebedor::ejecutar(&a, e, o, er),
    );
    assert_eq!(codigo, 0, "{err}");
    let copia = copias(&ruta);
    assert_eq!(copia.len(), 1);
    assert_eq!(
        version_de(&copia[0]),
        previa,
        "la copia debe ser la base sin migrar"
    );
    assert!(
        version_de(&ruta) > previa,
        "la base de trabajo debe haberse migrado (premisa de la prueba)"
    );
}
