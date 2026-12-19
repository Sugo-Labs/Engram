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

// ── Huella oficial del modelo por defecto y avisos de red ────────────────────────────────────
// El «oficial» de estas pruebas es un fichero de unos bytes: la lógica es la misma que con el GGUF
// real, solo cambian URI, huella y tamaño (se inyectan en `asegurar_contra`).

use crate::cifra::Huella;
use crate::modelos::oficial::Oficial;
use crate::modelos::sello::ruta_sello;

const URI_OFICIAL: &str = "hf:u/r/f.gguf";

/// Descriptor oficial de unos datos de prueba, con la huella reconocible.
fn oficial_de_prueba(datos: &[u8]) -> Oficial {
    Oficial {
        uri: URI_OFICIAL,
        huella: Box::leak(Huella::de_contenido(datos).to_string().into_boxed_str()),
        bytes: datos.len() as u64,
    }
}

/// URI por defecto (la oficial) servida por un espejo local: el caso «oficial + espejo».
fn con_espejo(puerto: u16) -> Config {
    Config::desde_pares([
        ("ENGRAM_RERANKER_GGUF_URI", URI_OFICIAL.to_string()),
        ("MODEL_ENDPOINT", format!("http://127.0.0.1:{puerto}")),
    ])
}

type Salida = (Result<(PathBuf, Resultado), ErrorDescarga>, Vec<String>);

fn bajar_contra(config: &Config, c: &Carpeta, oficial: &Oficial) -> Salida {
    let mut lineas = Vec::new();
    let r = asegurar_contra(
        Modelo::Reranker,
        oficial,
        config,
        c.ruta(),
        &Opciones::default(),
        &mut |l| lineas.push(l.to_string()),
    );
    (r, lineas)
}

fn sirve(datos: Vec<u8>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
    servidor(1, move |_, _| {
        respuesta(
            "200 OK",
            &format!("Content-Length: {}\r\n", datos.len()),
            &datos,
        )
    })
}

#[test]
fn con_la_huella_oficial_el_modelo_se_descarga_y_queda_sellado() {
    let c = Carpeta::nueva();
    let datos = cuerpo(3000);
    let (p, h) = sirve(datos.clone());
    let (r, _) = bajar_contra(&con_espejo(p), &c, &oficial_de_prueba(&datos));
    let (ruta, res) = r.unwrap();
    assert!(matches!(res, Resultado::Descargado { bytes: 3000, .. }));
    assert_eq!(std::fs::read(&ruta).unwrap(), datos);
    assert!(
        ruta_sello(&ruta).is_file(),
        "lo verificado al bajar se sella"
    );
    h.join().unwrap();
}

#[test]
fn una_descarga_con_otra_huella_se_descarta_y_dice_que_se_reintente() {
    let c = Carpeta::nueva();
    let esperado = cuerpo(3000);
    // Mismo tamaño y distinto contenido: lo que serviría un espejo que sirve otra cosa.
    let servido: Vec<u8> = esperado.iter().map(|b| b ^ 0x5a).collect();
    let (p, h) = sirve(servido);
    let (r, _) = bajar_contra(&con_espejo(p), &c, &oficial_de_prueba(&esperado));
    let e = r.unwrap_err();
    assert!(matches!(e, ErrorDescarga::DescargaDistinta { .. }), "{e}");
    let texto = e.to_string();
    assert!(texto.contains("no es el esperado"), "{texto}");
    assert!(texto.contains("intentarlo"), "{texto}");
    let destino = destino_por_defecto(&c);
    assert!(!destino.exists());
    assert!(!crate::red::descarga::ruta_parcial(&destino).exists());
    h.join().unwrap();
}

#[test]
fn un_origen_propio_no_se_verifica_y_se_avisa() {
    let c = Carpeta::nueva();
    let datos = cuerpo(2000);
    let (p, h) = sirve(datos.clone());
    // Otra URI distinta de la oficial: el usuario eligió el origen.
    let (r, lineas) = bajar_contra(
        &con_uri(p, "/mio.gguf"),
        &c,
        &oficial_de_prueba(b"otra cosa"),
    );
    let (ruta, _) = r.unwrap();
    assert_eq!(std::fs::read(&ruta).unwrap(), datos);
    assert!(
        lineas.iter().any(|l| l.contains("Sin verificar")),
        "{lineas:?}"
    );
    assert!(!ruta_sello(&ruta).exists());
    h.join().unwrap();
}

#[test]
fn un_fichero_a_mano_correcto_se_sella_y_la_segunda_pasada_no_lo_relee() {
    let c = Carpeta::nueva();
    let datos = cuerpo(2500);
    let destino = destino_por_defecto(&c);
    std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
    std::fs::write(&destino, &datos).unwrap();
    let oficial = oficial_de_prueba(&datos);
    // Puerto sin nadie: la red no debe abrirse.
    let (r, lineas) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert_eq!(r.unwrap().1, Resultado::YaPresente);
    assert!(
        lineas.iter().any(|l| l.contains("Comprobando")),
        "{lineas:?}"
    );
    assert!(ruta_sello(&destino).is_file());
    let (r, lineas) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert_eq!(r.unwrap().1, Resultado::YaPresente);
    assert!(
        !lineas.iter().any(|l| l.contains("Comprobando")),
        "con sello vigente no se relee el modelo: {lineas:?}"
    );
}

/// Líneas de aviso de un modelo presente que no es el oficial.
fn avisos(lineas: &[String]) -> Vec<&String> {
    lineas
        .iter()
        .filter(|l| l.contains("no es el oficial"))
        .collect()
}

#[test]
fn un_fichero_a_mano_distinto_avisa_sigue_y_no_se_borra() {
    for tam in [2500usize, 77] {
        let c = Carpeta::nueva();
        let esperado = cuerpo(2500);
        let destino = destino_por_defecto(&c);
        std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
        // Mismo tamaño (obliga a leer) y tamaño distinto (se ve sin leer).
        let ajeno: Vec<u8> = cuerpo(tam).iter().map(|b| b ^ 0x33).collect();
        std::fs::write(&destino, &ajeno).unwrap();
        let (r, lineas) = bajar_contra(&con_espejo(1), &c, &oficial_de_prueba(&esperado));
        // Sigue: quien actualiza con su modelo de siempre no se queda sin preparar.
        assert_eq!(r.unwrap().1, Resultado::YaPresente);
        let a = avisos(&lineas);
        assert_eq!(a.len(), 1, "{lineas:?}");
        assert!(a[0].contains("ENGRAM_RERANKER_GGUF_URI"), "{}", a[0]);
        assert!(a[0].contains("bórralo"), "{}", a[0]);
        assert!(a[0].contains("almacen reindexar"), "{}", a[0]);
        assert_eq!(std::fs::read(&destino).unwrap(), ajeno, "no se toca");
    }
}

#[test]
fn un_fichero_distinto_avisa_en_cada_pasada_pero_no_se_relee() {
    let c = Carpeta::nueva();
    let esperado = cuerpo(2500);
    let destino = destino_por_defecto(&c);
    std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
    let ajeno: Vec<u8> = esperado.iter().map(|b| b ^ 0x33).collect();
    std::fs::write(&destino, &ajeno).unwrap();
    let oficial = oficial_de_prueba(&esperado);
    let (_, primera) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert!(
        primera.iter().any(|l| l.contains("Comprobando")),
        "{primera:?}"
    );
    assert_eq!(avisos(&primera).len(), 1);
    let (r, segunda) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert_eq!(r.unwrap().1, Resultado::YaPresente);
    assert!(
        !segunda.iter().any(|l| l.contains("Comprobando")),
        "con «no coincide» sellado no se relee: {segunda:?}"
    );
    assert_eq!(avisos(&segunda).len(), 1, "{segunda:?}");
}

#[test]
fn si_el_fichero_distinto_cambia_se_recalcula() {
    let c = Carpeta::nueva();
    let esperado = cuerpo(2500);
    let destino = destino_por_defecto(&c);
    std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
    let ajeno: Vec<u8> = esperado.iter().map(|b| b ^ 0x33).collect();
    std::fs::write(&destino, &ajeno).unwrap();
    let oficial = oficial_de_prueba(&esperado);
    bajar_contra(&con_espejo(1), &c, &oficial).0.unwrap();
    // El usuario pone el oficial (mismo tamaño que el ajeno): el sello viejo no puede valer.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&destino, &esperado).unwrap();
    let (r, lineas) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert_eq!(r.unwrap().1, Resultado::YaPresente);
    assert!(
        lineas.iter().any(|l| l.contains("Comprobando")),
        "{lineas:?}"
    );
    assert!(avisos(&lineas).is_empty(), "{lineas:?}");
    // Y ahora queda sellado como verificado: la siguiente pasada calla y no relee.
    let (_, otra) = bajar_contra(&con_espejo(1), &c, &oficial);
    assert!(otra.is_empty(), "{otra:?}");
}

#[test]
fn con_una_ruta_elegida_por_el_usuario_el_fichero_presente_no_se_verifica() {
    let c = Carpeta::nueva();
    let otro = c.fichero("otro").join("mio.gguf");
    std::fs::create_dir_all(otro.parent().unwrap()).unwrap();
    std::fs::write(&otro, b"mi propio modelo").unwrap();
    let config = Config::desde_pares([
        ("ENGRAM_RERANKER_GGUF", otro.to_string_lossy().into_owned()),
        ("ENGRAM_RERANKER_GGUF_URI", URI_OFICIAL.to_string()),
    ]);
    let (r, _) = bajar_contra(&config, &c, &oficial_de_prueba(&cuerpo(500)));
    assert_eq!(r.unwrap().1, Resultado::YaPresente);
}

#[test]
fn sin_conexion_y_con_proxy_en_el_entorno_se_explican_las_dos_salidas() {
    let c = Carpeta::nueva();
    let config = Config::desde_pares([
        ("ENGRAM_RERANKER_GGUF_URI", "http://127.0.0.1:1/x.gguf"),
        (
            "HTTPS_PROXY",
            "http://usuario:clave-secreta@proxy.test:3128",
        ),
    ]);
    let (r, _) = bajar_contra(&config, &c, &oficial_de_prueba(b"x"));
    let e = r.unwrap_err();
    assert!(matches!(e, ErrorDescarga::Proxy { .. }), "{e}");
    let texto = e.to_string();
    assert!(texto.contains("proxy"), "{texto}");
    assert!(texto.contains("MODEL_ENDPOINT"), "{texto}");
    assert!(texto.contains("ENGRAM_RERANKER_GGUF_URI"), "{texto}");
    assert!(texto.contains(NOMBRE_RERANKER), "{texto}");
    assert!(texto.contains("engram preparar"), "{texto}");
    assert!(
        !texto.contains("clave-secreta"),
        "la variable no se imprime"
    );
}

#[test]
fn sin_proxy_en_el_entorno_el_fallo_de_conexion_no_cambia() {
    let c = Carpeta::nueva();
    let (r, _) = bajar_contra(&con_uri(1, "/x.gguf"), &c, &oficial_de_prueba(b"x"));
    let e = r.unwrap_err();
    assert!(
        matches!(e, ErrorDescarga::Fichero(ErrorFichero::Red(_))),
        "{e}"
    );
    assert!(!e.to_string().to_lowercase().contains("proxy"));
}

/// Causa raíz: con la huella oficial mal escrita en el programa, la descarga seguía como si fuera un
/// origen propio («sin verificar») y daba por bueno cualquier fichero. Ahora falla cerrado, antes de
/// tocar la red o el disco.
#[test]
fn una_huella_oficial_mal_escrita_no_degrada_a_sin_verificar() {
    let c = Carpeta::nueva();
    let rota = Oficial {
        uri: URI_OFICIAL,
        huella: "no-es-una-huella",
        bytes: 10,
    };
    let (r, lineas) = bajar_contra(&con_espejo(1), &c, &rota);
    let e = r.unwrap_err();
    assert!(
        matches!(e, ErrorDescarga::HuellaOficialInvalida { .. }),
        "{e}"
    );
    assert!(
        e.to_string().contains("no se descarga sin verificar"),
        "{e}"
    );
    assert!(
        lineas.iter().all(|l| !l.contains("Descargando")),
        "{lineas:?}"
    );
    assert!(!destino_por_defecto(&c).exists());
}
