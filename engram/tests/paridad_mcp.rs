//! Pruebas del servidor MCP (`engram mcp`) de extremo a extremo, sobre el arnés `paridad/mcp.rs`.
//! Familias:
//! - VECTORES de protocolo contra el demonio falso (rápido, determinista): `initialize` con cada
//!   versión, esquemas, descartes, ids, mensajes grandes, concurrencia, cancelación, prompts y la
//!   caída y vuelta del demonio. Cada vector guarda la salida de `node src/server.js` (última pasada
//!   en vivo, 0 diferencias) y lo que cada servidor envía al demonio.
//! - VECTORES REALES contra el demonio real (el de Rust; se grabaron con el de Node)
//!   con herramientas baratas.
//!   Desde la 5.1.0 el bloque del ADN de `mcp-reales.json` se editó a propósito: «v1.27» pasó a «v1.28» y las lecciones adn-013 y adn-021 son las nuevas (cada edición de una lección sube la versión del genoma). Las tres diferencias que quedan en este vector son de entorno (`pending add` embebe y sin el modelo no puede); regrabarlo desde Node perdería el cambio.
//! - VECTORES LENTOS (`#[ignore]`): `remember` + `recall`, que cargan el modelo de embeddings.
//! - PROPIAS: sin demonio y con `ENGRAM_DAEMON=0`, donde Node tenía un modo directo que no se
//!   porta: valores esperados a mano.
//!
//! El servidor de Node ya no existe, así que los vectores no se regeneran: son el acta congelada.
//! Las pruebas se SERIALIZAN: cada sesión arranca procesos y, en las reales, un demonio que abre
//! su base.
//!
//! Lentas: `cargo test --release -p engram --test paridad_mcp -- --ignored`.
//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `health` y `get_adn` citan el genoma donde está, `recursos/adn.json`. `mcp-reales.json` se editó a propósito en esas dos frases; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE: las descripciones de `recall` y `mark_useful` no presumen un gancho que inyecte Sparks. `mcp-reales.json` se editó a propósito en esas dos frases.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040, y la descripción de `set_preference` remite a la guía del genoma. `mcp-reales.json` se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (vida de los pendientes): la descripción y los parámetros de `pending` son otros; también el aviso de operación desconocida y el final de un alta. `mcp-reales.json` se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (lectura por partes): la descripción de `get_preferences` y su parámetro `parte` son nuevos. `mcp-reales.json` se editó a propósito en esos textos; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (prompts): se sirve también `engram-limpia`. `mcp.json` se editó a propósito en las respuestas de `prompts/list`; NO se regenera.

mod paridad;

use paridad::comun::serie;
use paridad::mcp::{comprobar_vectores, config_con_stats, ejecutar, pet, Sesion};
use paridad::Demonio;

/// Reproduce un fichero de vectores contra Rust y exige 0 diferencias.
fn exigir_vectores(archivo: &str) {
    let _g = serie();
    let (fallos, total) = comprobar_vectores(archivo);
    assert!(total >= 1, "{archivo}: sin vectores guardados");
    assert!(
        fallos.is_empty(),
        "{archivo}: {} fallos de {total}:
{}",
        fallos.len(),
        fallos.join(
            "
"
        )
    );
}

#[test]
fn vectores_de_protocolo() {
    exigir_vectores("mcp.json");
}

#[test]
fn vectores_con_demonio_real() {
    // Sus vectores hacen `pending add`, que embebe y por tanto carga el modelo: sin el fichero y con la
    // renuncia explícita (integración continua) se omite con aviso; sin renuncia falla como el resto.
    if paridad::omitir_sin_modelo_embebedor("vectores_con_demonio_real") {
        return;
    }
    exigir_vectores("mcp-reales.json");
}

#[test]
#[ignore = "carga el modelo de embeddings (decenas de segundos); ver la cabecera del fichero"]
fn vectores_lentos_remember_recall() {
    exigir_vectores("mcp-lentos.json");
}

/// Sin demonio no hay modo directo: el servidor sigue vivo, contesta con un error claro
/// y se cierra limpio con la entrada. Con `ENGRAM_DAEMON=0` ni siquiera contacta.
#[test]
fn propios_sin_demonio() {
    let _g = serie();
    let base = |nombre: &str| {
        Sesion::nueva(nombre, Demonio::Ninguno)
            .envia(&pet("1", "ping", None))
            .envia(&pet("2", "tools/list", None))
            .envia(&pet(
                "3",
                "tools/call",
                Some(r#"{"name":"stats","arguments":{}}"#),
            ))
            .envia(&pet("4", "prompts/list", None))
            .espera(4)
    };
    for s in [
        base("sin-demonio"),
        base("kill-switch").con_env("ENGRAM_DAEMON", "0"),
    ] {
        let o = ejecutar(&s);
        assert_eq!(
            o.codigo,
            Some(0),
            "[{}] debe salir limpio: {:?}",
            s.nombre,
            o.stderr
        );
        assert_eq!(o.lineas.len(), 4, "[{}] {:?}", s.nombre, o.lineas);
        // Las respuestas inmediatas salen antes que las del demonio: se busca por id.
        let por_id = |id: u32| {
            o.lineas
                .iter()
                .find(|l| {
                    l.contains(&format!("\"id\":{id}}}")) || l.contains(&format!("\"id\":{id},"))
                })
                .unwrap_or_else(|| panic!("[{}] falta la respuesta {id}: {:?}", s.nombre, o.lineas))
                .clone()
        };
        assert_eq!(por_id(1), r#"{"result":{},"jsonrpc":"2.0","id":1}"#);
        assert!(
            por_id(2).starts_with(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":""#)
                && por_id(2).contains("daemon") == (s.nombre == "sin-demonio")
                && por_id(2).contains("ENGRAM_DAEMON=0") == (s.nombre == "kill-switch"),
            "[{}] {}",
            s.nombre,
            por_id(2)
        );
        assert!(
            por_id(3).contains(r#""isError":true"#)
                && por_id(3).contains("[engram] no se pudo contactar con el daemon (sin_daemon)"),
            "[{}] {}",
            s.nombre,
            por_id(3)
        );
        assert!(
            por_id(4).starts_with(r#"{"result":{"prompts":["#),
            "{}",
            por_id(4)
        );
    }
}

/// `ENGRAM_DAEMON=0` no contacta con el demonio aunque haya uno vivo: su registro queda vacío.
#[test]
fn propios_kill_switch_no_contacta() {
    let _g = serie();
    let s = Sesion::nueva("kill-switch-con-demonio", Demonio::Falso("{}".to_string()))
        .envia(&pet("1", "tools/list", None))
        .espera(1)
        .con_env("ENGRAM_DAEMON", "0");
    let o = ejecutar(&s);
    assert_eq!(o.peticiones, None, "no debía llegar nada al demonio");
    assert!(o.lineas[0].contains("ENGRAM_DAEMON=0"), "{:?}", o.lineas);
}

/// Al cerrarse la entrada el servidor sale con 0, también con un demonio vivo.
#[test]
fn cierre_de_entrada_es_limpio_con_demonio() {
    let _g = serie();
    let s = Sesion::nueva("cierre", Demonio::Falso("{}".to_string()))
        .envia(&pet("1", "ping", None))
        .espera(1);
    let o = ejecutar(&s);
    assert_eq!(o.codigo, Some(0));
    assert_eq!(o.lineas, vec![r#"{"result":{},"jsonrpc":"2.0","id":1}"#]);
}

/// Quién apunta un pendiente y desde dónde lo sabe el demonio porque lo dice cada llamada: la carpeta de
/// trabajo de este proceso y el nombre que dio el cliente en `initialize` (antes de él, `null`).
#[test]
fn cada_llamada_dice_la_carpeta_y_el_programa() {
    let _g = serie();
    let llamada = r#"{"name":"stats","arguments":{}}"#;
    let s = Sesion::nueva("canal", Demonio::Falso(config_con_stats(None, "ok")))
        .envia(&pet("1", "tools/call", Some(llamada)))
        .espera(1)
        .envia(&pet(
            "2",
            "initialize",
            Some(r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"claude-code","version":"1"}}"#),
        ))
        .espera(2)
        .envia(&pet("3", "tools/call", Some(llamada)))
        .espera(3);
    let o = ejecutar(&s);
    let params: Vec<_> = o
        .peticiones
        .as_deref()
        .unwrap()
        .lines()
        .map(|l| engram_motor::json::leer(l).unwrap())
        .filter(|v| v.campo("metodo").and_then(|m| m.como_texto()) == Some("tool.call"))
        .map(|v| v.campo("params").unwrap().clone())
        .collect();
    let texto = |i: usize, k: &str| params[i].campo(k).unwrap().como_texto().map(str::to_owned);
    assert_eq!(params.len(), 2, "{:?}", o.peticiones);
    assert_eq!(texto(0, "client_id"), None);
    assert_eq!(texto(1, "client_id").as_deref(), Some("claude-code"));
    let carpeta = std::path::PathBuf::from(texto(1, "client_cwd").unwrap());
    assert!(carpeta.join("Cargo.toml").is_file(), "{carpeta:?}");
}

// ---------------------------------------------------------------------------
// Concurrencia: lo que SÍ es contrato
// ---------------------------------------------------------------------------

/// Líneas de salida de una sesión de cinco peticiones pipelineadas con dos llamadas lentas.
fn sesion_concurrente() -> Sesion {
    let cfg = config_con_stats(Some(1500), "lento");
    let llamada = r#"{"name":"stats","arguments":{}}"#;
    Sesion::nueva("concurrente-por-id", Demonio::Falso(cfg))
        .envia(&pet("1", "tools/call", Some(llamada)))
        .envia(&pet("2", "ping", None))
        .envia(&pet("3", "tools/list", None))
        .envia(&pet("4", "tools/call", Some(llamada)))
        .envia(&pet("5", "prompts/list", None))
        .espera(5)
}

/// Identificador numérico de una línea de respuesta, o `None` si no es JSON o no lo trae.
fn id_de(linea: &str) -> Option<u64> {
    let v = engram_motor::json::leer(linea).ok()?;
    v.campo("id")?.como_numero().map(|n| n as u64)
}

/// El contrato de la concurrencia, que es lo que `peticiones-concurrentes` quería probar:
/// (1) llegan las cinco respuestas, cada una como línea JSON íntegra (ninguna perdida ni
/// mezclada con otra), y (2) las rápidas no esperan a las lentas (no hay bloqueo de cabecera:
/// las dos llamadas de 1,5 s salen las últimas).
///
/// Lo que NO es contrato, y por eso no se exige, es el orden relativo entre las rápidas: la
/// respuesta de `tools/list` (3) sale tras un viaje al demonio en su hilo y la de
/// `prompts/list` (5) sale en el hilo lector en cuanto llega su línea; cuál va antes depende de
/// si la línea 5 entra en la misma lectura de la tubería que la 3 o en una posterior (es lo que
/// hacía fallar esporádicamente el vector estricto). JSON-RPC casa respuestas por `id`.
#[test]
fn concurrencia_no_pierde_ni_mezcla_y_las_rapidas_no_esperan() {
    let _g = serie();
    let o = ejecutar(&sesion_concurrente());
    assert_eq!(o.codigo, Some(0), "{:?}", o.stderr);
    let ids: Vec<Option<u64>> = o.lineas.iter().map(|l| id_de(l)).collect();
    assert!(
        ids.iter().all(Option::is_some),
        "línea que no es una respuesta íntegra: {:?}",
        o.lineas
    );
    let mut ordenados: Vec<u64> = ids.iter().flatten().copied().collect();
    ordenados.sort_unstable();
    assert_eq!(ordenados, vec![1, 2, 3, 4, 5], "{:?}", o.lineas);
    let mut cola: Vec<u64> = ids.iter().flatten().skip(3).copied().collect();
    cola.sort_unstable();
    assert_eq!(
        cola,
        vec![1, 4],
        "las lentas deben salir las últimas: {ids:?}"
    );
}

fn observado(lineas: &[&str]) -> paridad::mcp::Observado {
    paridad::mcp::Observado {
        lineas: lineas.iter().map(|l| (*l).to_string()).collect(),
        codigo: Some(0),
        peticiones: None,
        stderr: String::new(),
        cajon: std::path::PathBuf::new(),
    }
}

/// El comparador por `id` acepta cualquier permutación pero rechaza una respuesta perdida, una
/// repetida y dos respuestas mezcladas en una línea: sin esto, relajar el orden del vector
/// abriría un hueco de cobertura.
#[test]
fn el_comparador_por_id_acepta_permutaciones_y_rechaza_perdidas_y_mezclas() {
    let s = Sesion::nueva("cmp", Demonio::Ninguno);
    let a = r#"{"result":{},"jsonrpc":"2.0","id":1}"#;
    let b = r#"{"result":{"x":1},"jsonrpc":"2.0","id":2}"#;
    let c = r#"{"result":{"y":2},"jsonrpc":"2.0","id":3}"#;
    let esperado = observado(&[a, b, c]);
    assert!(paridad::mcp::comparar(&s, &esperado, &observado(&[c, a, b])).is_ok());
    assert!(paridad::mcp::comparar(&s, &esperado, &observado(&[a, b])).is_err());
    assert!(paridad::mcp::comparar(&s, &esperado, &observado(&[a, b, c, c])).is_err());
    let mezcla = format!("{}{}", &b[..20], &c[20..]);
    assert!(paridad::mcp::comparar(&s, &esperado, &observado(&[a, &mezcla, c])).is_err());
}
