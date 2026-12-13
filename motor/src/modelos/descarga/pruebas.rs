//! Pruebas de la descarga del modelo que le tocan a este módulo: la URL que sale de una URI. La
//! mecánica de descargar (parcial, huella, reanudación) se prueba donde vive, en
//! [`crate::red::descarga`].

use super::*;

#[test]
fn uri_de_hugging_face_a_url() {
    let vacia = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    assert_eq!(
        url_de_uri("hf:Qwen/Qwen3-Embedding-0.6B-GGUF/Qwen3-Embedding-0.6B-Q8_0.gguf", &vacia).unwrap(),
        "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/main/Qwen3-Embedding-0.6B-Q8_0.gguf?download=true"
    );
    assert_eq!(
        url_de_uri("hf:u/r/sub dir/f.gguf#dev", &vacia).unwrap(),
        "https://huggingface.co/u/r/resolve/dev/sub%20dir/f.gguf?download=true"
    );
    let con = |k: &str, v: &str| Config::desde_pares([(k, v)]);
    assert!(
        url_de_uri("hf:u/r/f.gguf", &con("HF_ENDPOINT", "https://espejo.test/"))
            .unwrap()
            .starts_with("https://espejo.test/u/r/resolve/main/")
    );
    // MODEL_ENDPOINT manda sobre HF_ENDPOINT y una URL inválida se ignora.
    let dos = Config::desde_pares([
        ("MODEL_ENDPOINT", "no-es-url"),
        ("HF_ENDPOINT", "http://a.test"),
    ]);
    assert!(url_de_uri("hf:u/r/f.gguf", &dos)
        .unwrap()
        .starts_with("http://a.test/u/"));
    assert_eq!(
        url_de_uri("https://x.test/m.gguf", &vacia).unwrap(),
        "https://x.test/m.gguf"
    );
    for mala in ["", "hf:u/r", "hf:/r/f", "ftp://x", "u/r/f"] {
        assert!(url_de_uri(mala, &vacia).is_err(), "{mala}");
    }
}

// ── Descarga de los dos modelos por el mismo camino (D-570) ──────────────────────────────────
// Sin red real ni modelos reales: servidor HTTP local y un «modelo» de unos pocos bytes.

use crate::almacen::pruebas_comunes::Carpeta;
use crate::red::descarga::pruebas::{cuerpo, respuesta, servidor};
use crate::red::descarga::ErrorDescarga as ErrorFichero;

const NOMBRE_RERANKER: &str = "bge-reranker-v2-m3-Q8_0.gguf";

/// Configuración con la URI del reranker apuntando al servidor local.
fn con_uri(puerto: u16, ruta: &str) -> Config {
    Config::desde_pares([(
        "ENGRAM_RERANKER_GGUF_URI",
        format!("http://127.0.0.1:{puerto}{ruta}"),
    )])
}

fn destino_por_defecto(c: &Carpeta) -> PathBuf {
    c.fichero("data").join("models").join(NOMBRE_RERANKER)
}

fn bajar_reranker(config: &Config, c: &Carpeta) -> Result<(PathBuf, Resultado), ErrorDescarga> {
    asegurar(
        Modelo::Reranker,
        config,
        c.ruta(),
        &Opciones::default(),
        &mut |_| {},
    )
}

#[test]
fn el_reranker_se_baja_si_falta_con_la_uri_del_entorno() {
    let c = Carpeta::nueva();
    let datos = cuerpo(4000);
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let (ruta, r) = bajar_reranker(&con_uri(p, "/espejo/reranker.gguf"), &c).unwrap();
    assert_eq!(ruta, destino_por_defecto(&c));
    assert_eq!(
        r,
        Resultado::Descargado {
            bytes: 4000,
            reanudados: 0
        }
    );
    assert_eq!(std::fs::read(&ruta).unwrap(), datos);
    // La URI del entorno manda: el servidor vio ESA ruta y no la de Hugging Face.
    let cabezas = h.join().unwrap();
    assert!(
        cabezas[0].starts_with("GET /espejo/reranker.gguf "),
        "{}",
        cabezas[0]
    );
}

#[test]
fn un_reranker_ya_presente_no_se_rebaja_ni_se_toca() {
    let c = Carpeta::nueva();
    let destino = destino_por_defecto(&c);
    std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
    std::fs::write(&destino, b"modelo-de-antes").unwrap();
    // Puerto sin nadie escuchando: si se intentara la red, fallaría.
    let (ruta, r) = bajar_reranker(&con_uri(1, "/x.gguf"), &c).unwrap();
    assert_eq!(r, Resultado::YaPresente);
    assert_eq!(std::fs::read(ruta).unwrap(), b"modelo-de-antes");
}

#[test]
fn la_ruta_del_entorno_decide_donde_se_deja_el_reranker() {
    let c = Carpeta::nueva();
    let otro = c.fichero("otro").join("r.gguf");
    let datos = cuerpo(100);
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let config = Config::desde_pares([
        ("ENGRAM_RERANKER_GGUF", otro.to_string_lossy().into_owned()),
        (
            "ENGRAM_RERANKER_GGUF_URI",
            format!("http://127.0.0.1:{p}/r"),
        ),
    ]);
    let (ruta, _) = bajar_reranker(&config, &c).unwrap();
    assert_eq!(ruta, otro);
    assert_eq!(std::fs::read(&otro).unwrap(), datos);
    assert!(!destino_por_defecto(&c).exists());
    h.join().unwrap();
}

#[test]
fn un_corte_a_media_descarga_no_deja_el_nombre_final_y_se_reanuda() {
    let c = Carpeta::nueva();
    let datos = cuerpo(6000);
    let d = datos.clone();
    // Anuncia 6000 bytes y cierra tras 2500: el fallo inyectado.
    let (p, h) = servidor(1, move |_, _| {
        respuesta(
            "200 OK",
            &format!("Content-Length: {}\r\n", d.len()),
            &d[..2500],
        )
    });
    let config = con_uri(p, "/r.gguf");
    let destino = destino_por_defecto(&c);
    let e = bajar_reranker(&config, &c).unwrap_err();
    assert!(
        matches!(e, ErrorDescarga::Fichero(ErrorFichero::Red(_))),
        "{e}"
    );
    h.join().unwrap();
    assert!(
        !destino.exists(),
        "el nombre final solo existe con el modelo entero"
    );
    let parcial = crate::red::descarga::ruta_parcial(&destino);
    assert_eq!(std::fs::metadata(&parcial).unwrap().len(), 2500);

    // El siguiente intento continúa con un rango y deja el modelo completo.
    let d = datos.clone();
    let (p, h) = servidor(1, move |_, cabeza| {
        assert!(cabeza.contains("Range: bytes=2500-"), "{cabeza}");
        respuesta(
            "206 Partial Content",
            &format!(
                "Content-Range: bytes 2500-5999/6000\r\nContent-Length: {}\r\n",
                d.len() - 2500
            ),
            &d[2500..],
        )
    });
    let (_, r) = bajar_reranker(&con_uri(p, "/r.gguf"), &c).unwrap();
    assert_eq!(
        r,
        Resultado::Descargado {
            bytes: 6000,
            reanudados: 2500
        }
    );
    assert_eq!(std::fs::read(&destino).unwrap(), datos);
    h.join().unwrap();
}

#[test]
fn las_uri_por_defecto_son_las_del_catalogo_y_una_vacia_cuenta_como_ausente() {
    let vacia = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    assert_eq!(
        Modelo::Reranker.uri(&vacia),
        "hf:gpustack/bge-reranker-v2-m3-GGUF/bge-reranker-v2-m3-Q8_0.gguf"
    );
    assert_eq!(
        Modelo::Embebedor.uri(&vacia),
        "hf:Qwen/Qwen3-Embedding-0.6B-GGUF/Qwen3-Embedding-0.6B-Q8_0.gguf"
    );
    let en_blanco = Config::desde_pares([("ENGRAM_RERANKER_GGUF_URI", "")]);
    assert_eq!(
        Modelo::Reranker.uri(&en_blanco),
        Modelo::Reranker.uri(&vacia)
    );
    // Cada modelo lee SU variable: la del reranker no afecta al embebedor.
    assert_eq!(
        Modelo::Embebedor.uri(&Config::desde_pares([(
            "ENGRAM_RERANKER_GGUF_URI",
            "hf:a/b/c"
        )])),
        Modelo::Embebedor.uri(&vacia)
    );
}

#[test]
fn una_uri_invalida_del_reranker_falla_sin_tocar_la_red() {
    let c = Carpeta::nueva();
    let config = Config::desde_pares([("ENGRAM_RERANKER_GGUF_URI", "no-es-una-uri")]);
    let e = bajar_reranker(&config, &c).unwrap_err();
    assert!(matches!(e, ErrorDescarga::UriNoValida(_)), "{e}");
    assert!(!destino_por_defecto(&c).exists());
}
