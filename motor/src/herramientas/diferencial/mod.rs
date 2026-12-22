//! Pruebas DIFERENCIALES de las herramientas contra los handlers REALES de Node: el arnés común y,
//! en sus submódulos, una prueba por oráculo ([`escritura`], P5; [`agenda`], P6; [`recall`], P7).
//! Los oráculos están CONGELADOS (ver [`congelado`]): cada prueba lee su `tests/datos/herramientas_*_node.json`
//! y NO lanza `node`. Ese JSON es ya el oráculo único: lo grabó `congelar_oraculo.mjs` a partir de
//! `gen_herramientas_*.mjs` (2026-12-10) y tras borrar Node se mantiene como los vectores del
//! instalador (D-369): se edita a propósito y se revisa el diff.
//!
//! Cada oráculo ejecutó `createApp(kernel).dispatch` sobre bases temporales, con el embebedor
//! sintético de `embebedor_sintetico.mjs` (aquí su gemelo [`EmbebedorSintetico`]; el de `recall`
//! además con el reranker sintético, gemelo [`RerankerSintetico`]), y guardó por llamada la
//! respuesta MCP, lo escrito por `stderr`, los eventos del canario, el estado de las tablas y, si el
//! caso tiene hogar, el contenido del espejo de preferencias. El arnés reconstruye la base inicial
//! de cada caso desde su volcado, la abre con el almacén de Rust, repite las
//! llamadas con [`super::ejecutar`] (reloj del paso como `ahora` y en el almacén, zona de la
//! cabecera), escribe los efectos como el demonio (espejo en un hogar TEMPORAL propio, jamás el
//! real) y exige, paso a paso: la respuesta MCP ENTERA, las líneas de registro, los eventos del
//! canario, el estado completo y el fichero del espejo byte a byte.
//!
//! Divergencias catalogadas que acepta: DA-2 (la similitud de una hermana de `related_to`, que
//! Node calcula sobre `vec_to_json`: se EMULA y la huella de la tabla debe coincidir al bit con la
//! emulación), DA-3 (Node deja huérfano el vector de la lesson al borrar una memoria; Rust no) y
//! los pasos marcados `dh` (DH-1, DH-2, DH-3): ahí se exige el mensaje y que la base de Rust NO
//! cambie. Esos pasos van al final de su caso.
//!
//! Normalización del canario: `rerank.ms` de `manual_recall` se compara como 0 en los dos lados
//! (Node lo mide con `Date.now()`, congelado por el arnés; Rust, con un reloj monótono).

// El oráculo de la agenda se grabó en Windows: el registro del espejo de preferencias cita su ruta
// con `\` tras el hogar. El de Linux y macOS no llegó a grabarse y ya no se puede sin Node (D-721):
// allí este diferencial no se compila.
#[cfg(windows)]
mod agenda;
pub(crate) mod congelado;
mod consulta;
pub(crate) mod dobles;
mod escritura;
mod recall;
mod reparacion;
// El oráculo de `health` se grabó en Windows (ejecutable `engram.exe`, rutas con `\`, carpetas
// `win32-x64` de VS Code): su mundo de ficheros solo existe así. El de Linux y macOS no llegó a grabarse
// y ya no se puede sin Node (D-721): allí este diferencial no se compila.
#[cfg(windows)]
pub(crate) mod salud;
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
pub(crate) mod textos;

use super::SinColmena;
use super::{ejecutar, Contexto, EntornoHerramientas, Herramienta, Respuesta};
use crate::almacen::diferencial::da2::{Libro, TABLA_HERMANAS};
use crate::almacen::diferencial::emulacion::{
    aplicar_exposicion_de_node, igualar_tipo_del_alta, ultimo_id,
};
use crate::almacen::diferencial::estado::{diferencias, Diferencia, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, Espacio, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::catalogo::entorno_de_node::{traducir, Traduccion};
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::demonio::sesiones::Ambito;
use crate::espejo_preferencias::{id_corpus, regenerar};
use crate::hooks::canario::CAMPO_FUENTE;
use crate::json::{self, Valor};
use crate::recall::anclajes::{resumen_de, umbrales_organicos};
use crate::recall::umbrales_organicos::{derivar_umbrales, Umbrales};
use crate::sincro::bloquear;
use crate::tuberia::usuario::nombre_usuario;
use crate::tuberia::ContextoRutas;
use dobles::{
    EmbebedorSintetico, PresupuestoDePrueba, RerankerSintetico, SesionDePrueba,
    PREFERENCIAS_DE_PRUEBA,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Recuento de lo comparado, para exigir cobertura al final.
#[derive(Debug, Default)]
struct Cobertura {
    pasos: usize,
    errores: usize,
    dh: usize,
    da2: usize,
    da3: usize,
    /// Pasos cuya tabla `memories` solo difería por el `type = 'memory'` del alta (D-728).
    tipo_del_alta: usize,
    /// Exposiciones que Node contaba de más y el arnés aplicó a la base (D-730).
    exposicion_de_node: usize,
    /// Pasos con un valor sin equivalente cuya respuesta no se compara (D-731).
    respuesta_sin_equivalente: usize,
    registro: usize,
    canario: usize,
    espejo: usize,
    por_herramienta: std::collections::BTreeMap<&'static str, usize>,
}

/// Carga el oráculo congelado `fichero` en una carpeta temporal y repite todos sus casos; devuelve
/// lo comparado para que cada prueba exija su cobertura. La zona horaria es la de la cabecera
/// (`zona_minutos`, fijada en Node con `TZ`); sin ella, UTC (las herramientas de P5 no la usan).
fn correr(fichero: &str) -> Cobertura {
    correr_sin_los_casos(fichero, &[])
}

/// Como [`correr`], saltándose los casos de `excluidos` (por nombre): los que ejercen una herramienta
/// que Node tiene y Rust ha retirado o cambiado a propósito, y que por eso ya no tienen gemelo
/// que comparar. Quien excluye dice el porqué en su sitio.
fn correr_sin_los_casos(fichero: &str, excluidos: &[&str]) -> Cobertura {
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("herramientas");
    std::fs::create_dir_all(&dir).unwrap();
    let referencia = congelado::cargar(fichero, &dir);
    let minutos = referencia
        .campo("cabecera")
        .and_then(|c| c.campo("zona_minutos"))
        .and_then(Valor::como_numero)
        .unwrap_or(0.0) as i32;
    let zona = ZonaHoraria::Fija { minutos };
    let datos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data");
    let mut cob = Cobertura::default();
    for caso in referencia
        .campo("casos")
        .and_then(Valor::como_lista)
        .unwrap()
    {
        if excluidos.contains(&texto(caso, "nombre")) {
            continue;
        }
        reproducir(caso, &dir, &datos, zona, &mut cob);
    }
    cob
}

/// La respuesta de Node con los textos que divergen a propósito ya traducidos (D-585, D-588:
/// órdenes de `npm`/`node` que Rust dice con las de `engram`). Se traduce el JSON serializado con
/// la tabla única [`textos::TEXTOS_DIVERGENTES`]: ninguno de sus sustitutos de respuestas lleva caracteres que JSON escape (la fila D-701 lleva saltos de línea reales: solo casa con texto crudo, como el de la unidad systemd).
fn a_respuesta_de_rust(v: &Valor) -> Valor {
    let t = json::escribir(v).unwrap();
    json::leer(&textos::a_texto_de_rust(&t)).unwrap()
}

/// Divergencia deliberada: `pending add` termina su texto con «\n📝 Detalle: …» (si lo hay) y la
/// petición de contárselo al usuario, y `pending edit` añade `detail` y `reviewed` a su JSON, para que se vea lo que quedó guardado (Node no lo enseñaba, y un
/// detalle mal nombrado se perdía sin rastro). Se quita aquí, en el lado de Rust, para seguir
/// comparando el resto de la respuesta con las grabaciones de Node, que no se tocan.
pub(crate) fn sin_lo_que_anade_pending(h: Herramienta, r: Respuesta) -> Respuesta {
    if h != Herramienta::Pending {
        return r;
    }
    match r {
        Respuesta::Texto(t) => {
            let corte = t
                .find("\n📝 Detalle: ")
                .or_else(|| t.find("\n\nDíselo al usuario en una línea."));
            Respuesta::Texto(t[..corte.unwrap_or(t.len())].to_string())
        }
        Respuesta::Json(Valor::Objeto(mut o)) => {
            o.eliminar("detail");
            o.eliminar("reviewed");
            Respuesta::Json(Valor::Objeto(o))
        }
        otra => otra,
    }
}

/// `pending done` exige `proof` y Node no la conocía: se añade a los `done` de la grabación que traen
/// un id, para seguir comparando lo que hacen. La exigencia tiene su prueba en `agenda`.
fn con_la_prueba_que_exige_done(h: Herramienta, args: &Valor) -> Option<Valor> {
    let es_done = h == Herramienta::Pending && args.campo("op")?.como_texto() == Some("done");
    let Valor::Objeto(o) = args else { return None };
    es_done.then(|| {
        let mut o = o.clone();
        o.insertar("proof", Valor::Texto("lo dice la grabación".to_string()));
        Valor::Objeto(o)
    })
}

pub(crate) fn texto<'a>(v: &'a Valor, campo: &str) -> &'a str {
    v.campo(campo).and_then(Valor::como_texto).unwrap()
}

/// El ámbito que informó el canal en el caso.
/// Divergencia D-580: con los anclajes cortos del semilla el suelo y los esfuerzos del `recall`
/// (`Umbrales::recall`) dejan de ser los de Node. Este diferencial compara el `recall` entero con
/// el oráculo, así que aquí el bloque `recall` se rehace con las fórmulas de Node (A1/A2 largos del
/// semilla, sin cortos) y el resto de los umbrales se deja como los entrega el producto. Lo propio
/// de D-580 (suelo corto y corte relativo) lo cubren `recall::anclajes`, `piso_adaptativo` y
/// `herramientas::recall::argumentos`. Es un arreglo de la PRUEBA: el producto no tiene modo paridad.
fn sin_d580(u: Option<Umbrales>, datos: &Path) -> Option<Umbrales> {
    let u = u?;
    let semilla = std::fs::read_to_string(datos.join("anchors-qwen-gguf.default.json")).ok()?;
    let v = json::leer(&semilla).ok()?;
    let a1 = resumen_de(v.campo("A1_ruido")?)?;
    let a2 = resumen_de(v.campo("A2_relevante")?)?;
    Some(Umbrales {
        recall: derivar_umbrales(&a1, &a2, None, None).recall,
        ..u
    })
}

fn ambito_de(scope: &Valor) -> Ambito {
    match texto(scope, "tipo") {
        "sin-informar" => Ambito::SinInformar,
        "sin-proyecto" => Ambito::SinProyecto,
        "proyecto" => Ambito::Proyecto(texto(scope, "valor").to_string()),
        otro => panic!("ámbito desconocido en la referencia: {otro}"),
    }
}

/// D-731: pasos (caso, número) cuyo entorno lleva un valor que el catálogo no admite y SIN valor
/// equivalente dentro de su rango, así que su respuesta y su evento del canario no se pueden
/// comparar con los de Node:
/// `ENGRAM_RERANK_TRUNC=5` («reranker», paso 10) recortaba cada documento a 5 caracteres antes de
/// reordenar; el catálogo exige al menos 64 y Rust usa el de por defecto. El estado sí se compara:
/// la exposición que contaba Node no depende del orden del reranker (ver D-730).
const RESPUESTA_SIN_EQUIVALENTE: [(&str, usize); 1] = [("reranker", 10)];

/// `Config` con las variables de entorno del paso (traducidas por `catalogo::entorno_de_node`,
/// D-731) y el hogar TEMPORAL del espejo de Rust (siempre: ninguna prueba puede llegar al
/// `~/.claude` real).
fn config_del_paso(paso: &Valor, hogar: &Path) -> Config {
    let env = paso.campo("env").and_then(Valor::como_objeto).unwrap();
    // Un paso con un valor sin equivalente lo cataloga aparte `RESPUESTA_SIN_EQUIVALENTE`: aquí
    // llega como si faltara y ese paso no compara respuesta.
    let como_rust = |k: &str, v: &str| match traducir(k, v) {
        Traduccion::Texto(t) => t,
        Traduccion::NoComparable => String::new(),
    };
    Config::desde_pares(
        env.iter()
            .map(|(k, v)| (k.to_string(), como_rust(k, v.como_texto().unwrap())))
            .chain([(
                "ENGRAM_PREFS_MIRROR_HOME".to_string(),
                hogar.to_string_lossy().into_owned(),
            )]),
    )
}

/// El hogar del espejo de un caso en el lado de Rust, preparado como el de Node (carpeta
/// `.claude` y espejo inicial), y la ruta del hogar de Node (para traducir sus mensajes).
fn preparar_hogar(caso: &Valor, dir: &Path, nombre: &str) -> (PathBuf, Option<String>) {
    let hogar = dir.join(format!("rust-hogar-{nombre}"));
    std::fs::create_dir_all(&hogar).unwrap();
    let Some(h) = caso.campo("hogar") else {
        return (hogar, None);
    };
    if h.campo("claude") == Some(&Valor::Booleano(true)) {
        std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    }
    if let Some(inicial) = h.campo("espejo").and_then(Valor::como_texto) {
        std::fs::write(espejo_de(&hogar), inicial).unwrap();
    }
    (hogar, Some(texto(h, "ruta").to_string()))
}

/// Ruta del espejo dentro de un hogar.
fn espejo_de(hogar: &Path) -> PathBuf {
    hogar.join(".claude").join(crate::rutas::BASENAME_ESPEJO)
}

/// Divergencia catalogada de `d`, si lo es: DA-3 (vector de lesson que Node deja huérfano y Rust
/// borra) o DA-2 (la tabla de hermanas de Rust, con las similitudes de Node emuladas, tiene
/// EXACTAMENTE la huella de Node).
pub(crate) fn catalogada(
    d: &Diferencia,
    node: &Estado,
    da2: Option<&(u64, String)>,
) -> Option<&'static str> {
    match d {
        Diferencia::Vector {
            espacio: Espacio::Lesson,
            id,
            node: Some(_),
            rust: None,
        } if node.huerfanos[1].contains(id) => Some("DA-3"),
        Diferencia::Tabla {
            tabla,
            node: Some(n),
            ..
        } if tabla == TABLA_HERMANAS && Some(n) == da2 => Some("DA-2"),
        _ => None,
    }
}

/// El evento del canario como lo escribe Node, sin `ts` ni `pid`.
fn evento_como_node(e: &super::EventoCanario) -> Valor {
    let mut o = json::Objeto::new();
    o.insertar(CAMPO_FUENTE, Valor::Texto(e.fuente.to_string()));
    for (k, v) in e.carga.iter() {
        o.insertar(k, v.clone());
    }
    sin_ms_de_rerank(Valor::Objeto(o))
}

/// El evento con `rerank.ms` a 0 (ver la cabecera).
fn sin_ms_de_rerank(mut evento: Valor) -> Valor {
    if let Valor::Objeto(o) = &mut evento {
        if let Some(Valor::Objeto(mut r)) = o.obtener("rerank").cloned() {
            r.insertar("ms", Valor::Numero(0.0));
            o.insertar("rerank", Valor::Objeto(r));
        }
    }
    evento
}

/// Repite un caso y lo compara paso a paso.
fn reproducir(caso: &Valor, dir: &Path, datos: &Path, zona: ZonaHoraria, cob: &mut Cobertura) {
    let nombre = texto(caso, "nombre");
    let (hogar, hogar_node) = preparar_hogar(caso, dir, nombre);
    // El dueño del espejo es el corpus de NODE (su ruta de base), para que la cabecera coincida.
    let corpus = caso
        .campo("ruta_bd")
        .and_then(Valor::como_texto)
        .and_then(|r| id_corpus(&ContextoRutas::del_proceso(), &nombre_usuario().unwrap(), r));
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
    let mut previo_rust = estado_rust(&base);
    // Las altas del caso quedan por encima de este id (D-728).
    let id_inicial = ultimo_id(&bloquear(&base)).unwrap();
    let d = diferencias(&node, &previo_rust);
    assert!(d.is_empty(), "estado inicial de «{nombre}»: {d:?}");

    let ambito = ambito_de(caso.campo("scope").unwrap());
    let auto = caso.campo("auto").unwrap();
    let limite = |c: &str| auto.campo(c).and_then(Valor::como_numero).unwrap() as u32;
    let presupuesto = PresupuestoDePrueba {
        maximo: limite("max"),
        verdad_minima: limite("verdad_minima"),
        aplicados: Cell::new(0),
    };
    let existe = |r: &str| Path::new(r).exists();
    let sesion = SesionDePrueba::default();
    let mut libro = Libro::default();
    let mut en_dh = false;
    for (i, paso) in caso
        .campo("pasos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .enumerate()
    {
        let h = Herramienta::desde_nombre(texto(paso, "herramienta")).unwrap();
        let lugar = format!("«{nombre}» paso {} ({})", i + 1, h.nombre());
        let reloj = paso.campo("reloj").and_then(Valor::como_numero).unwrap() as i64;
        fijar_reloj(reloj);
        let config = config_del_paso(paso, &hogar);
        let local = paso
            .campo("local")
            .and_then(Valor::como_texto)
            .map(str::to_string);
        let entorno = EntornoHerramientas::nuevo(
            &config,
            sin_d580(umbrales_organicos(&config, datos), datos).as_ref(),
            local,
        )
        .con_zona(zona)
        .con_anclajes(datos.to_path_buf());
        let mut cx = Contexto {
            base: &base,
            documentos: &EmbebedorSintetico,
            consultas: &EmbebedorSintetico,
            reranker: &RerankerSintetico,
            colmena: &SinColmena,
            sesion: &sesion,
            preferencias: &PREFERENCIAS_DE_PRUEBA,
            entorno: &entorno,
            ambito: &ambito,
            origen: &Default::default(),
            presupuesto: &presupuesto,
            existe: &existe,
            ahora: reloj,
            efectos: Default::default(),
        };
        let sin_args = paso.campo("sin_args") == Some(&Valor::Booleano(true));
        let args = if sin_args { None } else { paso.campo("args") };
        let con_prueba = args.and_then(|a| con_la_prueba_que_exige_done(h, a));
        let args = con_prueba.as_ref().or(args);
        // `set_preference` ya no guarda una preferencia suelta (5.1.0): el estado que Node dejó se
        // reproduce con el alta de siempre y la respuesta no se compara (ver `emular_alta_de_node`).
        let respuesta = if h == Herramienta::SetPreference {
            emular_alta_de_node(&base, args)
        } else {
            ejecutar(h, &mut cx, args)
        };
        // H1: lo único que Rust añade a propósito a la respuesta de `pending add`/`edit` es el
        // detalle guardado; se comparan las dos respuestas sin él (la prueba propia del detalle
        // vive en `agenda::pendientes`).
        let respuesta_comparable = sin_lo_que_anade_pending(h, respuesta.clone());
        // El efecto del espejo, escrito como lo escribe el demonio: su línea va al registro.
        if let Some(conjunto) = cx.efectos.espejo.take() {
            if let Some(linea) =
                regenerar(&config, corpus.as_deref(), &conjunto).linea_de_registro()
            {
                cx.efectos.registro.push(linea);
            }
        }
        let espejo_rust = std::fs::read_to_string(espejo_de(&hogar)).ok();
        node.aplicar_delta(paso.campo("estado").unwrap()).unwrap();
        // D-730: la exposición que Node contaba de más se aplica a la base antes de comparar.
        cob.exposicion_de_node += aplicar_exposicion_de_node(&mut bloquear(&base)).unwrap();
        let rust = estado_rust(&base);
        *cob.por_herramienta.entry(h.nombre()).or_default() += 1;
        cob.pasos += 1;

        if let Some(dh) = paso.campo("dh").and_then(Valor::como_texto) {
            // Divergencia catalogada: el mensaje de Rust y su base intacta. Lo que haga Node
            // después ya no es comparable (su base cambió), por eso estos pasos van al final.
            let node_r = paso.campo("respuesta").unwrap();
            let esperado = match paso.campo("mensaje_rust").and_then(Valor::como_texto) {
                Some(m) => m.to_string(),
                None => texto(
                    &node_r.campo("content").unwrap().como_lista().unwrap()[0],
                    "text",
                )
                .to_string(),
            };
            assert_eq!(respuesta, Respuesta::Error(esperado), "{dh} en {lugar}");
            assert!(
                rust.mismos_datos(&previo_rust),
                "{dh} en {lugar}: Rust escribió"
            );
            assert!(
                cx.efectos.registro.is_empty() && cx.efectos.canario.is_empty(),
                "{lugar}"
            );
            assert!(
                cx.efectos.espejo.is_none(),
                "{dh} en {lugar}: pidió el espejo"
            );
            en_dh = true;
            cob.dh += 1;
            continue;
        }
        assert!(
            !en_dh,
            "{lugar}: un paso comparable tras uno `dh` (deben ir al final)"
        );
        let sin_equivalente = h == Herramienta::SetPreference
            || RESPUESTA_SIN_EQUIVALENTE
                .iter()
                .any(|(c, n)| *c == nombre && *n == i + 1);
        if sin_equivalente {
            // D-731: Rust descarta el valor y responde con el de por defecto; no hay respuesta de
            // Node con la que compararla, pero el estado sí se compara (abajo).
            cob.respuesta_sin_equivalente += 1;
        } else {
            assert_eq!(
                respuesta_comparable.a_mcp(),
                a_respuesta_de_rust(paso.campo("respuesta").unwrap()),
                "respuesta en {lugar}"
            );
        }
        cob.errores += usize::from(respuesta.es_error());
        let registro: String = cx
            .efectos
            .registro
            .iter()
            .map(|l| format!("{l}\n"))
            .collect();
        // Los mensajes del espejo citan su ruta: la de Node se traduce a la del hogar de Rust.
        let registro_node = match &hogar_node {
            Some(h) => texto(paso, "registro").replace(h.as_str(), &hogar.to_string_lossy()),
            None => texto(paso, "registro").to_string(),
        };
        let registro_node = textos::a_texto_de_rust(&registro_node);
        assert_eq!(registro, registro_node, "registro en {lugar}");
        assert_eq!(
            espejo_rust.as_deref(),
            paso.campo("espejo").and_then(Valor::como_texto),
            "espejo en {lugar}"
        );
        cob.espejo += usize::from(espejo_rust.is_some());
        cob.registro += usize::from(!registro.is_empty());
        let canario: Vec<Valor> = cx.efectos.canario.iter().map(evento_como_node).collect();
        let canario_node: Vec<Valor> = paso
            .campo("canario")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .cloned()
            .map(sin_ms_de_rerank)
            .collect();
        // El evento del canario lleva los ids en el orden servido: tampoco es comparable ahí.
        if !sin_equivalente {
            assert_eq!(canario, canario_node, "canario en {lugar}");
        }
        cob.canario += cx.efectos.canario.len();
        let da2 = {
            let mut a = bloquear(&base);
            libro.revisar_hermanas(&mut a).unwrap();
            libro.huella(&a).unwrap()
        };
        // `rust` sigue intacto para el paso siguiente (`previo_rust`); la comparación con Node usa
        // la copia con el tipo del alta igualado si esa es su única diferencia en `memories`.
        let mut comparable = rust.clone();
        if igualar_tipo_del_alta(&node, &mut comparable, &bloquear(&base), id_inicial).unwrap() {
            cob.tipo_del_alta += 1;
        }
        let (aceptadas, resto): (Vec<Diferencia>, Vec<Diferencia>) =
            diferencias(&node, &comparable)
                .into_iter()
                .partition(|d| catalogada(d, &node, da2.as_ref()).is_some());
        assert!(
            resto.is_empty(),
            "estado tras {lugar}:\n{}",
            resto
                .iter()
                .map(Diferencia::describir)
                .collect::<Vec<_>>()
                .join("\n")
        );
        for d in &aceptadas {
            match catalogada(d, &node, da2.as_ref()) {
                Some("DA-2") => cob.da2 += 1,
                _ => cob.da3 += 1,
            }
        }
        previo_rust = rust;
    }
}

/// Reproduce en la base de Rust el EFECTO de un `set_preference` de Node (crear o tocar por
/// contenido) para los pasos de los oráculos que lo usan solo como preparación de un estado que
/// otra herramienta (`stats`, `list_memories`...) mira después. Desde la 5.1.0 la herramienta
/// `set_preference` propone y confirma un plan, así que no tiene gemelo en Node: lo que se
/// compara en esos pasos es el ESTADO resultante, no la respuesta. La respuesta devuelta es un
/// marcador vacío que quien llama no compara.
fn emular_alta_de_node(base: &Mutex<Almacen>, args: Option<&Valor>) -> Respuesta {
    let a = args.unwrap();
    let (trigger, lesson) = (texto(a, "trigger"), texto(a, "lesson"));
    bloquear(base)
        .escribir(|t| crate::almacen::preferencias::guardar_preferencia(t, trigger, lesson))
        .unwrap();
    Respuesta::Texto(String::new())
}
