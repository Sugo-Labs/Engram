#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `engram colmena` contra el `bin/hive.js` REAL de Node.
//!
//! Oráculo CONGELADO: `tests/datos/colmena_consola_node.json` (lo graba `gen_colmena_consola.mjs`; es
//! un JSON versionado y la prueba no lanza `node`: solo lee el JSON). Se mantiene como los vectores
//! del instalador: se edita a propósito revisando el diff. Plataforma: independiente (los casos usan reloj y zona fijos, sin rutas de la máquina).
//!
//! `gen_colmena_consola.mjs` ejecuta Node en los casos que no necesitan red
//! (gate apagado, quién soy sin alta / vigente / caducada, baja con y sin alta, compartir y
//! retirar, errores de uso) con reloj y zona fijos y guarda código, salidas y si la identidad
//! existe después. Aquí se repiten con la orden de Rust, el mismo reloj y la misma identidad.
//!
//! Cada caso es IGUAL byte a byte o lleva una DIFERENCIA numerada (D-nnn) con el texto
//! exacto que Rust da en su lugar; la prueba falla si Node dejara de dar lo registrado (la
//! divergencia ya no existiría y habría que retirar el id). `compartir`/`ocultar` van contra un
//! demonio real de Rust sobre una base temporal con dos Sparks (ids 1 y 2), como la de Node.
//! Los casos con red (`join`, `ask`) los cubre `colmena_e2e/consola.rs` contra el bróker de prueba.

mod comun;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use comun::armado::Armado;
use comun::dir_temporal;
use comun::herramientas::{herramienta, UnCubo};
use engram_motor::cifra::{base64url_codificar, ClavePrivadaEd25519};
use engram_motor::colmena::identidad::Identidad;
use engram_motor::compat_js::ZonaHoraria;
use engram_motor::config::Config;
use engram_motor::consola::colmena::{
    ejecutar, ClienteDelDemonio, FalloDelDemonio, Mundo, PuertaDelDemonio,
};
use engram_motor::demonio::{Consultas, Documentos};
use engram_motor::json::{leer, Valor};

/// Sin demonio: las órdenes que no lo necesitan (o que cuentan que no hay) no deben fallar.
struct SinDemonio;

impl PuertaDelDemonio for SinDemonio {
    fn llamar(&self, _: &str, _: Valor, _: Duration, _: bool) -> Result<Valor, FalloDelDemonio> {
        Err(FalloDelDemonio::SinDemonio)
    }
}

fn referencia() -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/colmena_consola_node.json");
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (ver gen_colmena_consola.mjs): {e}",
            ruta.display()
        )
    });
    leer(&texto).unwrap()
}

fn texto<'a>(v: &'a Valor, c: &str) -> &'a str {
    v.campo(c).and_then(Valor::como_texto).unwrap()
}

/// Escribe la identidad del caso con el mismo node_id, caducidad, alta y panel que la de Node.
fn sembrar_identidad(ruta: &Path, id: &Valor, panel: &str, t0: i64) {
    let exp = id.campo("exp_s").and_then(Valor::como_numero).unwrap() as i64;
    let carnet = format!(
        "{}.{}.{}",
        base64url_codificar(br#"{"alg":"EdDSA","kid":"k"}"#),
        base64url_codificar(format!(r#"{{"sub":"nodo-a","exp":{exp}}}"#).as_bytes()),
        base64url_codificar(&[7u8; 64])
    );
    Identidad::nueva(
        texto(id, "node_id"),
        panel,
        ClavePrivadaEd25519::desde_semilla([3; 32]),
        &carnet,
        t0,
        None,
    )
    .unwrap()
    .guardar(ruta)
    .unwrap();
}

/// Lo que Rust da en lugar de Node: `(id de la diferencia, código, stdout, stderr)`.
type Diferencia = (&'static str, i32, &'static str, &'static str);

/// Las diferencias deliberadas, por caso. El resto de casos son IGUALES.
fn diferencia(nombre: &str) -> Option<Diferencia> {
    Some(match nombre {
        "quien-sin-alta" => ("D-462", 0, "[hive] este nodo no está dado de alta. Ejecuta `engram colmena unir <clave>`.\n", ""),
        "quien-caducado" => ("D-463", 0,
            "[hive] nodo nodo-a — carnet caduca 2026-05-28 22:26:35 (alta 2026-05-28 22:26:40).\n[hive] panel: https://panel.ejemplo.test\n[hive] carnet CADUCADO: se renueva solo al arrancar el enlace (el demonio). Si no se renueva, revisa que este equipo llegue al panel y que la hora del sistema sea correcta.\n", ""),
        "quien-con-token-manual" => ("D-464", 0,
            "[hive] aviso: ENGRAM_HIVE_ID_TOKEN ya no se usa (solo se admite el carnet del alta); se ignora.\n[hive] nodo nodo-a — carnet caduca 2026-05-28 22:56:40 (alta 2026-05-28 22:26:40).\n[hive] panel: https://panel.ejemplo.test\n[hive] carnet VIGENTE (le quedan 1799 s; se renueva solo mientras el nodo esté en marcha).\n", ""),
        "salir-con-alta" => ("D-465", 0,
            "[hive] identidad del nodo borrada (dado de baja localmente). Para revocarlo de verdad, hazlo también en el panel.\n[hive] no hay demonio en marcha: la colmena se conectará cuando arranque (engram demonio).\n", ""),
        // El uso erróneo lo dice `engram_motor::argumentos` en su forma común (stderr, código
        // 2, la línea que remite a `--help` y nada por stdout).
        "compartir-sin-ids" => ("D-670", 2, "", "engram colmena compartir: falta el argumento <id>\nprueba `engram colmena compartir --help`\n"),
        "orden-desconocida" => ("D-670", 2, "", "engram colmena: suborden desconocida «bailar»\nprueba `engram colmena --help`\n"),
        "preguntar-sin-texto" => ("D-670", 2, "", "engram colmena preguntar: falta el argumento <texto>\nprueba `engram colmena preguntar --help`\n"),
        // Los ids son enteros positivos exactos; `abc` es error de uso y no llega al demonio
        // (Node lo descartaba en silencio y compartía solo el 2).
        "compartir-con-basura" => ("D-715", 2, "", "engram colmena compartir: id no válido («abc»): se esperan enteros positivos exactos
prueba `engram colmena compartir --help`
"),
        // DIFERENCIA DELIBERADA CON NODE: los textos dicen quién puede leer lo compartido y que
        // ocultar no borra copias, y las dos órdenes valen con la Colmena apagada.
        "compartir-dos" => ("D-743", 0, "2 Spark(s) compartidos con la Colmena (visibility='team'): los puede leer cualquiera de tu empresa en la Colmena, salvo los bloqueos entre grupos que ponga su administrador.\n", ""),
        "compartir-con-inexistente" => ("D-743", 0, "1 Spark(s) compartidos con la Colmena (visibility='team'): los puede leer cualquiera de tu empresa en la Colmena, salvo los bloqueos entre grupos que ponga su administrador.\n", "[hive] aviso: 1 id(s) no se tocaron (no existen o no son Sparks tipo 'memory').\n"),
        "ocultar-dos" => ("D-743", 0, "2 Spark(s) devueltos a privado (visibility='private'). Ocultar un Spark no borra las copias que otros ya hayan recibido.\n", ""),
        "unir-sin-clave" => ("D-670", 2, "", "engram colmena unir: falta el argumento <clave>\nprueba `engram colmena unir --help`\n"),
        "unir-sin-panel" => ("D-466", 1, "", "[hive] error: falta la URL del panel; define ENGRAM_HIVE_PANEL_URL o pásala con --panel <url>.\n"),
        _ => return None,
    })
}

/// Orden de Node → orden de Rust (`engram colmena <…>`): los mismos argumentos, con otro nombre.
fn traducir(args: &[String]) -> Vec<String> {
    args.iter()
        .map(|a| match a.as_str() {
            "whoami" => "quien",
            "leave" => "salir",
            "share" => "compartir",
            "unshare" => "ocultar",
            "ask" => "preguntar",
            "join" => "unir",
            otro => otro,
        })
        .map(str::to_owned)
        .collect()
}

/// Un demonio real con dos Sparks (ids 1 y 2), el mismo corpus que la base de los casos de Node.
fn demonio_con_dos() -> Armado {
    let mut a = Armado::nuevo("colmena-consola-dif");
    let raiz = a.dir.clone();
    a.arrancar_con(|o| {
        o.raiz = raiz;
        o.documentos = Documentos(Arc::new(UnCubo));
        o.consultas = Consultas(Arc::new(UnCubo));
    });
    let mut c = a.cruda_autenticada();
    for (i, t) in ["uno", "dos"].iter().enumerate() {
        let args = format!(
            r#"{{"trigger":"Situación {t}","lesson":"Lección {t}","evidence":"e","force":true}}"#
        );
        let (m, error) = herramienta(&mut c, 1.0 + i as f64, "S", "remember", &args);
        assert!(!error, "{m}");
    }
    a
}

#[test]
fn las_ordenes_de_colmena_dan_lo_de_node_o_su_diferencia_numerada() {
    let r = referencia();
    let cab = r.campo("cabecera").unwrap();
    let reloj = cab.campo("reloj").and_then(Valor::como_numero).unwrap() as i64;
    let t0 = cab.campo("t0").and_then(Valor::como_numero).unwrap() as i64;
    assert_eq!(reloj, reloj_del_oraculo(), "el reloj de la cabecera cambió");
    let panel = texto(cab, "panel");
    let casos = r.campo("casos").and_then(Valor::como_lista).unwrap();
    assert!(casos.len() >= 16);

    let dir = dir_temporal("colmena-consola-ident");
    let _limpieza = comun::Limpieza(dir.clone());
    let armado = demonio_con_dos();

    for caso in casos {
        let nombre = texto(caso, "nombre");
        let args: Vec<String> = caso
            .campo("args")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(|a| a.como_texto().unwrap().to_owned())
            .collect();
        let pares: Vec<(String, String)> = match caso.campo("env") {
            Some(Valor::Objeto(o)) => o
                .iter()
                .map(|(k, v)| (k.to_owned(), v.como_texto().unwrap().to_owned()))
                .collect(),
            _ => vec![],
        };
        let config = Config::desde_pares(pares.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let ruta: PathBuf = dir.join(format!("{nombre}.json"));
        if let Some(id @ Valor::Objeto(_)) = caso.campo("identidad") {
            sembrar_identidad(&ruta, id, panel, t0);
        }
        let con_base = caso.campo("base") == Some(&Valor::Booleano(true));
        let real = ClienteDelDemonio {
            ruta_bd: &armado.bd,
            config: &armado.config,
        };
        let mundo = Mundo {
            config: &config,
            ruta_identidad: ruta.clone(),
            ahora_ms: || 0,
            zona: ZonaHoraria::Fija { minutos: 120 },
            dispositivo: None,
            demonio: if con_base { &real } else { &SinDemonio },
            // Solo lo pide el alta que sale bien, y aquí ninguna llega a la red.
            compartidas: &|| Err("sin contar".to_owned()),
            // El nombre a secas: la tabla de divergencias compara los textos enteros.
            orden: &|resto| format!("engram {resto}"),
        };
        // El reloj es un puntero a función: se fija por el único valor que usan todos los casos.
        let mundo = Mundo {
            ahora_ms: reloj_del_oraculo,
            ..mundo
        };
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let codigo = ejecutar(&traducir(&args), &mundo, &mut o, &mut e);
        let (o, e) = (String::from_utf8(o).unwrap(), String::from_utf8(e).unwrap());

        let node_codigo = caso.campo("codigo").and_then(Valor::como_numero).unwrap() as i32;
        let (esperado, node_o, node_e) = (
            diferencia(nombre),
            texto(caso, "stdout"),
            texto(caso, "stderr"),
        );
        match esperado {
            None => {
                assert_eq!(
                    (codigo, o.as_str(), e.as_str()),
                    (node_codigo, node_o, node_e),
                    "{nombre}"
                );
            }
            Some((id, cod, so, se)) => {
                // Node sigue dando lo que justifica la divergencia, y Rust da lo declarado.
                assert_ne!(
                    (node_codigo, node_o, node_e),
                    (cod, so, se),
                    "{nombre} ({id}) ya no diverge"
                );
                assert_eq!(
                    (codigo, o.as_str(), e.as_str()),
                    (cod, so, se),
                    "{nombre} ({id})"
                );
            }
        }
        let existe = caso.campo("identidad_tras") == Some(&Valor::Booleano(true));
        assert_eq!(ruta.exists(), existe, "{nombre}: identidad tras la orden");
    }
}

/// `Date.now()` congelado del oráculo (`reloj` de la cabecera: T0 + 1 s).
fn reloj_del_oraculo() -> i64 {
    1_780_000_001_000
}
