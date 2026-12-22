//! Prueba DIFERENCIAL de los eventos de hook contra los runners REALES de Node
//! (`tests/datos/gen_hooks_motor.mjs`).
//!
//! Oráculo CONGELADO: `tests/datos/hooks_motor_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_hooks_motor.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, apartado 2): las preferencias que inyectan los hooks y el espejo salen en orden estable (por «orden» y, a igualdad, por id ascendente), no con la última tocada primero como en Node. El oráculo se
//! editó a propósito en el commit de la fase 4; regenerarlo desde Node perdería ese cambio, así que
//! NO se regenera: si hay que tocarlo, se edita a mano revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (fase 3 de las capas, spec apartado 7.5): los textos que mandan al modelo a `get_preferences` (punteros de arranque y de subagentes, preámbulo y cabecera del espejo, y el reflejo adn-021 del ADN) hablan ahora de capas y de `set_preference` con repaso; ya no nombran `delete_preference`. El oráculo se editó a propósito sustituyendo solo esos textos; regenerarlo desde Node perdería el cambio, así que NO se regenera. Además la versión del genoma pasó de 1.27 a 1.28 (adn-013 y adn-021 llevan la nota v1.28 en su evidencia, convención del genoma: cada edición de una lección sube la versión): se editó a propósito esa cifra en el oráculo, y regenerarlo desde Node la perdería.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.2.0 (cosecha al arranque del subagente): `subagent-start` añade siempre, como primer bloque, la petición de cosecha de `subagente::TEXTO_COSECHA` y ya no consulta el corpus (sin recall del arranque). El oráculo se editó a propósito en los pasos de `subagent-start` (salida con la cosecha delante y sin el bloque de recall); regenerarlo desde Node perdería el cambio, así que NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (separador de secciones): entre secciones hay una línea en blanco antes del `---`, que Node no dejaba y sin la cual Markdown lo lee como subrayado de encabezado. El oráculo se editó a propósito en esos separadores; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.2.0 (reparto del bloque de arranque): entre los reflejos y el puntero hay UN solo separador (Node emitía dos); un arranque `resume` no repite los reflejos (la conversación reanudada ya los lleva); y sin handoff propio pero con vivos en otros ámbitos el bloque añade la línea que los nombra. El oráculo se editó a propósito en las salidas de `session-start` afectadas (el separador doble de los 29 pasos con reflejos, los reflejos del paso `resume` de `base-vacia` y la línea de handoff ajeno del paso 2 de `con-datos`); regenerarlo desde Node perdería el cambio, así que NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (el turno no espera a su medida): Node hacía el recall de sombra dentro del hook de turno; aquí el turno solo lo encarga y el demonio lo hace después de contestar. La prueba recoge el encargo y lo cumple al terminar el paso, y así salida, registro, canario y estado se comparan con el mismo oráculo, sin editarlo.
//!
//! El oráculo ejecutó `runUserPromptHook`, `runSessionStartHook`, `runSubagentStartHook` y
//! `runPostModelSwitchHook` sobre bases temporales con el embebedor sintético, el reloj congelado y la
//! zona fijada, y guarda por paso la salida ENTERA, el registro (`stderr` y `log`), las líneas del
//! canario sin `ts`, el estado de las tablas, el espejo de preferencias, los ficheros de cerrojo de la
//! carpeta temporal y los procesos que habría lanzado. Aquí se repite cada caso sobre la copia
//! inicial de su base con las mismas funciones que despacha el demonio y se exige, paso a paso, la
//! igualdad de todo lo anterior. El estado se compara completo (huellas de tabla, vectores).
//!
//! Lo que NO se compara y por qué:
//! - Los avisos de arranque (consultan la red y el estado del equipo): el oráculo los apaga con
//!   `ENGRAM_DISABLE_STARTUP_NOTICES=1`; su texto se cubre en `avisos`.
//! - El `client_id` sin declarar: Node lo deduce del entorno del demonio (D-115); el oráculo siempre
//!   lo declara salvo en `post-model-switch`, donde el valor por defecto es el mismo en los dos lados.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040. El bloque de reflejos y la versión se editaron a propósito en el oráculo; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (pendientes): ya no van en el bloque de arranque, sino con el primer mensaje, que Node no conoce. El oráculo se editó a propósito quitando esa sección de `session-start` y aquí se apaga lo nuevo (`ENGRAM_PENDIENTES_DISABLE`), que tiene sus propias pruebas en `pendientes`; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.

use super::canario_turno::registrar_turno;
use super::zona::zona_del_usuario;
use super::{
    post_model_switch, session_start, subagent_start, user_prompt, EntornoEvento, Entrada,
};
use crate::almacen::diferencial::estado::{diferencias, Diferencia, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::herramientas::diferencial::congelado::cargar;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::diferencial::texto;
use crate::herramientas::diferencial::textos::a_texto_de_rust_de;
use crate::herramientas::EntornoHerramientas;
use crate::json::{Objeto, Valor};
use crate::recall::anclajes::umbrales_organicos;
use crate::sincro::bloquear;
use crate::tuberia::ContextoRutas;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Lo comparado, para exigir cobertura.
#[derive(Debug, Default)]
struct Cobertura {
    pasos: usize,
    con_salida: usize,
    con_registro: usize,
    con_canario: usize,
    con_candados: usize,
    con_espejo: usize,
    lanzados: usize,
}

/// El entorno de un paso: la base común del oráculo más lo que fije el paso, con las rutas
/// TEMPORALES de Rust (registro del canario, hogar del espejo, carpeta de cerrojos).
fn config_del_paso(paso: &Valor, canario: &Path, hogar: &Path) -> Config {
    let mut v: Vec<(String, String)> = vec![
        (
            "ENGRAM_HOOK_LOG".into(),
            canario.to_string_lossy().into_owned(),
        ),
        ("ENGRAM_DISABLE_STARTUP_NOTICES".into(), "1".into()),
        ("ENGRAM_PENDIENTES_DISABLE".into(), "1".into()),
        ("ENGRAM_DISABLE_UPDATE_CHECK".into(), "1".into()),
        ("ENGRAM_TZ".into(), "Etc/GMT-2".into()),
        ("ENGRAM_PREFS_MIRROR".into(), "1".into()),
        (
            "ENGRAM_PREFS_MIRROR_HOME".into(),
            hogar.to_string_lossy().into_owned(),
        ),
    ];
    let extra = paso.campo("env").and_then(Valor::como_objeto).unwrap();
    for (k, x) in extra.iter() {
        v.retain(|(c, _)| c != k);
        v.push((k.to_string(), x.como_texto().unwrap().to_string()));
    }
    Config::desde_pares(v)
}

/// Igualdad de textos que, al fallar, enseña SOLO el entorno de la primera diferencia: las salidas
/// de los hooks miden miles de caracteres y un volcado entero oculta dónde divergen.
fn igual(real: &str, esperado: &str, lugar: &str) {
    if real == esperado {
        return;
    }
    let i = real
        .chars()
        .zip(esperado.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let trozo = |t: &str| {
        t.chars()
            .skip(i.saturating_sub(60))
            .take(200)
            .collect::<String>()
    };
    panic!(
        "{lugar}: primera diferencia en el carácter {i} (Rust {} / Node {})
  Rust: {:?}
  Node: {:?}",
        real.chars().count(),
        esperado.chars().count(),
        trozo(real),
        trozo(esperado)
    );
}

/// Nombres de los ficheros de una carpeta, ordenados.
fn nombres(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    n.sort();
    n
}

/// Las líneas del canario sin `ts` (el instante lo fija el reloj congelado, pero se normaliza igual).
fn canario_sin_ts(ruta: &Path) -> Vec<Valor> {
    std::fs::read_to_string(ruta)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let Valor::Objeto(o) = crate::json::leer(l).unwrap() else {
                panic!("línea del canario que no es un objeto: {l}");
            };
            let mut sin = Objeto::new();
            for (k, v) in o.iter().filter(|(k, _)| *k != "ts") {
                sin.insertar(k, v.clone());
            }
            Valor::Objeto(sin)
        })
        .collect()
}

#[test]
fn los_eventos_de_hook_son_los_de_node() {
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("eventos");
    std::fs::create_dir_all(&dir).unwrap();
    let referencia = cargar("hooks_motor_node.json", &dir);
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let datos = raiz.join("data");
    let mut cob = Cobertura::default();
    for caso in referencia
        .campo("casos")
        .and_then(Valor::como_lista)
        .unwrap()
    {
        reproducir(caso, &dir, &raiz, &datos, &mut cob);
    }
    assert!(cob.pasos >= 50, "{cob:?}");
    assert!(
        cob.con_salida >= 30 && cob.con_registro >= 1 && cob.con_canario >= 8,
        "{cob:?}"
    );
    assert!(
        cob.con_candados >= 3 && cob.con_espejo >= 5 && cob.lanzados >= 1,
        "{cob:?}"
    );
    eprintln!("diferencial de eventos de hook: {cob:?}");
}

fn reproducir(caso: &Valor, dir: &Path, raiz: &Path, datos: &Path, cob: &mut Cobertura) {
    let nombre = texto(caso, "nombre");
    let hogar = dir.join(format!("rust-hogar-{nombre}"));
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let canario = dir.join(format!("rust-canario-{nombre}.jsonl"));
    let espejo = hogar.join(".claude").join(crate::rutas::BASENAME_ESPEJO);
    let ruta_node = PathBuf::from(texto(caso, "ruta_bd"));
    // Los casos comparten carpeta de base: cada uno empieza sin los candados del anterior.
    let candados = crate::tuberia::extremo::carpeta_de_los_hooks(
        &ContextoRutas::del_proceso(),
        &ruta_node.to_string_lossy(),
    );
    let _ = std::fs::remove_dir_all(&candados);
    fijar_reloj(1_780_000_000_000);
    let (almacen, _) = Almacen::abrir(Opciones {
        ruta: dir.join(format!("{nombre}-inicial.db")),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: reloj_del_arnes,
    })
    .unwrap();
    let base = Mutex::new(almacen);
    let estado_rust = |b: &Mutex<Almacen>| Estado::de_almacen(&bloquear(b)).unwrap();
    let mut node = Estado::de_json(caso.campo("inicial").unwrap()).unwrap();
    let d = diferencias(&node, &estado_rust(&base));
    assert!(d.is_empty(), "estado inicial de «{nombre}»: {d:?}");

    for (i, paso) in caso
        .campo("pasos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .enumerate()
    {
        let evento = texto(paso, "evento");
        let lugar = format!("«{nombre}» paso {} ({evento})", i + 1);
        let reloj = paso.campo("reloj").and_then(Valor::como_numero).unwrap() as i64;
        fijar_reloj(reloj);
        // El canario de cada paso empieza vacío, como el de Node.
        let _ = std::fs::remove_file(&canario);
        let config = config_del_paso(paso, &canario, &hogar);
        let herramientas =
            EntornoHerramientas::nuevo(&config, umbrales_organicos(&config, datos).as_ref(), None);
        let lanzados = Cell::new(0_usize);
        let afinador = || lanzados.set(lanzados.get() + 1);
        let encargada = RefCell::new(None);
        let medidor = |medida| {
            assert!(
                encargada.replace(Some(medida)).is_none(),
                "dos medidas en un turno"
            );
        };
        let e = EntornoEvento::nuevo(
            &base,
            &herramientas,
            &config,
            raiz,
            &ruta_node,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            reloj,
            zona_del_usuario(&config, reloj),
        )
        .con_afinador(&afinador)
        .con_medidor(&medidor);
        let texto_o_nada = |c: &str| {
            paso.campo(c)
                .and_then(Valor::como_texto)
                .map(str::to_string)
        };
        let (client_id, client_surface) =
            (texto_o_nada("client_id"), texto_o_nada("client_surface"));
        let sesion = paso.campo("session_id").filter(|v| **v != Valor::Nulo);
        let entrada = Entrada {
            payload: paso.campo("payload").filter(|v| **v != Valor::Nulo),
            session_id: sesion,
            client_id: client_id.as_deref(),
            client_surface: client_surface.as_deref(),
            client_scope: None,
        };
        let salida = match evento {
            "user-prompt" => user_prompt(&e, &entrada),
            "session-start" => session_start(&e, &entrada),
            "subagent-start" => subagent_start(&e, &entrada),
            "post-model-switch" => post_model_switch(&e, &entrada),
            otro => panic!("evento desconocido en la referencia: {otro}"),
        };
        if let Some(medida) = encargada.take() {
            assert_eq!(medida.ahora, reloj, "el instante es el del turno");
            if let Err(m) = registrar_turno(&e, &medida.prompt, &|| true) {
                e.avisar(format!("[engram hook] log fallo: {m}"));
            }
        }
        let esperado = paso
            .campo("salida")
            .and_then(|s| s.campo("output"))
            .and_then(Valor::como_texto)
            .unwrap();
        let esperado = a_texto_de_rust_de("pendientes", esperado);
        igual(&salida, &esperado, &format!("salida en {lugar}"));
        let registro: String = e.registro().iter().map(|l| format!("{l}\n")).collect();
        igual(
            &registro,
            texto(paso, "registro"),
            &format!("registro en {lugar}"),
        );
        let canario_rust = canario_sin_ts(&canario);
        let canario_node: Vec<Valor> = paso
            .campo("canario")
            .and_then(Valor::como_lista)
            .unwrap()
            .to_vec();
        assert_eq!(canario_rust, canario_node, "canario en {lugar}");
        assert_eq!(
            std::fs::read_to_string(&espejo).ok().as_deref(),
            paso.campo("espejo").and_then(Valor::como_texto),
            "espejo en {lugar}"
        );
        let candados_node: Vec<String> = paso
            .campo("candados")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(|c| c.como_texto().unwrap().to_string())
            .collect();
        assert_eq!(nombres(&candados), candados_node, "candados en {lugar}");
        let lanzados_node = paso
            .campo("lanzados")
            .and_then(Valor::como_lista)
            .unwrap()
            .len();
        assert_eq!(lanzados.get(), lanzados_node, "afinador en {lugar}");
        node.aplicar_delta(paso.campo("estado").unwrap()).unwrap();
        // D-730: el recall de sombra del canario ya no cuenta exposición (no sirve nada); la que
        // Node contaba se aplica a la base antes de comparar.
        crate::almacen::diferencial::emulacion::aplicar_exposicion_de_node(&mut bloquear(&base))
            .unwrap();
        let resto: Vec<Diferencia> = diferencias(&node, &estado_rust(&base));
        assert!(
            resto.is_empty(),
            "estado tras {lugar}:\n{}",
            resto
                .iter()
                .map(Diferencia::describir)
                .collect::<Vec<_>>()
                .join("\n")
        );
        cob.pasos += 1;
        cob.con_salida += usize::from(!salida.is_empty());
        cob.con_registro += usize::from(!registro.is_empty());
        cob.con_canario += usize::from(!canario_rust.is_empty());
        cob.con_candados += usize::from(!candados_node.is_empty());
        cob.con_espejo += usize::from(paso.campo("espejo").is_some_and(|v| *v != Valor::Nulo));
        cob.lanzados += lanzados_node;
    }
}
