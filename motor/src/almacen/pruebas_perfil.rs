//! Perfil del embebedor al ABRIR el almacén (`ensureEmbedderProfile` de Node, D-574): sella lo que
//! falta, avisa si el sellado no es el activo y con `ENGRAM_EMBEDDER_STRICT=1` se niega a abrir.
//! Bases temporales, sin modelos.

use super::meta::{fijar_en, leer_en, texto_de_incompatibilidad};
use super::pruebas_comunes::{abrir, Carpeta};
use super::{Almacen, ModoAlmacen, Opciones, PerfilEmbebedor, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::error::ErrorAlmacen;

fn opciones(c: &Carpeta, modo: ModoAlmacen, estricto: bool) -> Opciones {
    let mut o = Opciones::nuevas(c.fichero("p.db"));
    o.modo = modo;
    o.estricto = estricto;
    o.reloj = || 1_780_000_000_000;
    o
}

/// Cambia un valor del sello con una conexión aparte, con el almacén ya cerrado.
fn tocar_sello(c: &Carpeta, clave: &str, valor: Option<&str>) {
    let conexion = abrir(&c.fichero("p.db"));
    match valor {
        Some(v) => fijar_en(&conexion, clave, v).unwrap(),
        None => {
            conexion
                .preparar("DELETE FROM corpus_meta WHERE key = ?1")
                .unwrap()
                .ejecutar(&[&clave])
                .unwrap();
        }
    }
}

fn sello(c: &Carpeta, clave: &str) -> Option<String> {
    leer_en(&abrir(&c.fichero("p.db")), clave).unwrap()
}

#[test]
fn la_primera_apertura_sella_el_perfil_y_no_avisa() {
    let c = Carpeta::nueva();
    let (_, informe) = Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap();
    assert!(informe.perfil_incompatible.is_empty());
    assert_eq!(informe.aviso_de_perfil(), None);
    assert_eq!(sello(&c, "embed_backend").as_deref(), Some("qwen-gguf"));
    assert_eq!(
        sello(&c, "embed_model").as_deref(),
        Some("Qwen3-Embedding-0.6B-Q8_0.gguf")
    );
    // Reabrir con el mismo perfil sigue sin avisar.
    let (_, informe) = Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, true)).unwrap();
    assert!(informe.perfil_incompatible.is_empty());
}

#[test]
fn un_perfil_distinto_avisa_con_el_texto_de_node_y_no_pisa_el_sello() {
    let c = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap());
    tocar_sello(&c, "embed_backend", Some("e5"));
    tocar_sello(&c, "embed_dim", Some("512"));
    let (_, informe) = Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap();
    assert_eq!(
        informe.perfil_incompatible,
        [
            "embed_backend: corpus=e5 vs activo=qwen-gguf".to_string(),
            format!(
                "embed_dim: corpus=512 vs activo={}",
                crate::embeddings::DIMENSION
            ),
        ]
    );
    let aviso = informe.aviso_de_perfil().unwrap();
    assert!(aviso.starts_with(
        "[engram] ⚠️ PERFIL DE EMBEBEDOR INCOMPATIBLE con el corpus:\n  embed_backend: corpus=e5 vs activo=qwen-gguf\n  "
    ));
    assert!(aviso.contains("silenciosamente corrupto"));
    assert_eq!(
        aviso,
        texto_de_incompatibilidad(&informe.perfil_incompatible)
    );
    assert_eq!(sello(&c, "embed_backend").as_deref(), Some("e5"));
}

#[test]
fn con_strict_un_perfil_distinto_impide_abrir_con_el_mismo_texto() {
    let c = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap());
    tocar_sello(&c, "embed_backend", Some("e5"));
    let e = Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, true))
        .err()
        .expect("STRICT se niega");
    let ErrorAlmacen::PerfilIncompatible { diferencias } = &e else {
        panic!("{e}");
    };
    assert_eq!(
        diferencias,
        &["embed_backend: corpus=e5 vs activo=qwen-gguf"]
    );
    assert_eq!(e.to_string(), texto_de_incompatibilidad(diferencias));
    // Y el sello no se ha tocado: la negativa no repara nada a escondidas.
    assert_eq!(sello(&c, "embed_backend").as_deref(), Some("e5"));
}

#[test]
fn un_sello_nulo_o_ausente_se_rellena_y_no_cuenta_como_diferencia() {
    let c = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap());
    tocar_sello(&c, "embed_dtype", None);
    tocar_sello(&c, "embed_model", Some("otro.gguf"));
    tocar_sello(&c, "embed_model", None);
    let (_, informe) = Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, true)).unwrap();
    assert!(informe.perfil_incompatible.is_empty());
    assert_eq!(sello(&c, "embed_dtype").as_deref(), Some("gguf-q8"));
}

#[test]
fn en_solo_lectura_compara_pero_no_sella() {
    let c = Carpeta::nueva();
    drop(Almacen::abrir(opciones(&c, ModoAlmacen::Demonio, false)).unwrap());
    tocar_sello(&c, "embed_backend", Some("e5"));
    tocar_sello(&c, "embed_dtype", None);
    let (_, informe) = Almacen::abrir(opciones(&c, ModoAlmacen::SoloLectura, false)).unwrap();
    assert_eq!(
        informe.perfil_incompatible,
        ["embed_backend: corpus=e5 vs activo=qwen-gguf"]
    );
    assert_eq!(sello(&c, "embed_dtype"), None, "solo lectura no escribe");
}

#[test]
fn el_perfil_activo_y_la_severidad_salen_de_la_configuracion() {
    let vacia = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    assert_eq!(PerfilEmbebedor::desde_config(&vacia), PERFIL_POR_DEFECTO);
    let en_blanco = Config::desde_pares([("ENGRAM_QWEN_GGUF", "")]);
    assert_eq!(
        PerfilEmbebedor::desde_config(&en_blanco),
        PERFIL_POR_DEFECTO
    );
    let otro = Config::desde_pares([("ENGRAM_QWEN_GGUF", "modelos/mio.gguf")]);
    let p = PerfilEmbebedor::desde_config(&otro);
    assert_eq!(p.modelo, "mio.gguf");
    assert_eq!(
        (p.backend, p.dtype),
        (PERFIL_POR_DEFECTO.backend, PERFIL_POR_DEFECTO.dtype)
    );
    let con = |v: &str| {
        Opciones::nuevas("x.db")
            .segun_config(&Config::desde_pares([("ENGRAM_EMBEDDER_STRICT", v)]))
            .estricto
    };
    assert!(con("1"));
    // Node compara con `=== '1'`: ni `true` ni `on` ni vacío.
    assert!(!con("true") && !con("on") && !con(""));
    assert!(!Opciones::nuevas("x.db").segun_config(&vacia).estricto);
}

#[test]
fn un_corpus_sellado_con_otro_nombre_de_gguf_solo_casa_con_esa_configuracion() {
    let c = Carpeta::nueva();
    let config = Config::desde_pares([
        ("ENGRAM_QWEN_GGUF", "/ruta/mio.gguf"),
        ("ENGRAM_EMBEDDER_STRICT", "1"),
    ]);
    let con = |config: &Config| {
        let mut o = opciones(&c, ModoAlmacen::Demonio, true).segun_config(config);
        o.reloj = || 1_780_000_000_000;
        o
    };
    drop(Almacen::abrir(con(&config)).unwrap());
    assert_eq!(sello(&c, "embed_model").as_deref(), Some("mio.gguf"));
    assert!(Almacen::abrir(con(&config)).is_ok());
    let sin_modelo = Config::desde_pares([("ENGRAM_EMBEDDER_STRICT", "1")]);
    assert!(matches!(
        Almacen::abrir(con(&sin_modelo)).err(),
        Some(ErrorAlmacen::PerfilIncompatible { .. })
    ));
}
