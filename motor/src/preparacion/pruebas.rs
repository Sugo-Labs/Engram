//! Pruebas de `engram preparar`: DIFERENCIAL contra `bin/setup.js` de Node (casos `preparar-*` de
//! `tests/datos/gen_consola.mjs`: salida, código y estado de las tablas después) y pruebas solo de
//! Rust (checkpoint, ajustes de la descarga, ayuda).
//!
//! Qué se normaliza al comparar y por qué (todo ello son divergencias documentadas, D-253): el
//! tiempo del calentamiento, la raíz de la instalación (cada ejecución usa una carpeta propia),
//! los textos que nombraban Node, `node_modules`, `sqlite-vec` o las órdenes `npm run …`, y los
//! párrafos de ayuda y atajos del paso 6. El resto de la salida —pasos 3, 4, 5, 5.5 y 7, los
//! bloques de configuración y las cifras— se compara BYTE A BYTE.
//!
//! DIFERENCIA DELIBERADA CON NODE (textos de ganchos al día): las comprobaciones de `SessionEnd`, `SubagentStop`, `PreCompact`, `PostModelSwitch` y el `Stop` de Antigravity dicen lo que hace hoy cada gancho. El oráculo se editó a propósito; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (nota tras un commit): el filtro de `PostToolUse` suma las consolas, Bash y PowerShell. El oráculo se editó a propósito en ese filtro; NO se regenera.

use super::{ejecutar, Opciones, Preparacion};
use crate::almacen::consola::banco::{estado_de, Banco, Caso};
use crate::almacen::consola::marcadores::Marcadores;
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::config::Config;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::instalador::consola::Consola;
use crate::instalador::entorno::{Entorno, Reloj};
use crate::red::http::Opciones as OpcionesRed;
use crate::tuberia::Plataforma;
use std::collections::HashMap;
use std::path::PathBuf;

/// Raíz, home y cwd temporales de un caso, con la raíz ya poblada (genoma y ficheros del caso).
pub(crate) struct Escenario {
    pub carpeta: Carpeta,
    pub raiz: PathBuf,
    pub home: PathBuf,
    pub cwd: PathBuf,
}

impl Escenario {
    /// Monta las carpetas y escribe el genoma del caso y sus ficheros (relativos a la carpeta del
    /// caso, como en Node: ahí vive el modelo falso).
    pub(crate) fn montar(banco: &Banco, c: &Caso) -> Escenario {
        let carpeta = Carpeta::nueva();
        let (raiz, home, cwd) = (
            carpeta.fichero("raiz"),
            carpeta.fichero("hogar"),
            carpeta.fichero("trabajo"),
        );
        for d in [&raiz, &home, &cwd] {
            std::fs::create_dir_all(d).expect("carpeta del escenario");
        }
        std::fs::create_dir_all(raiz.join("recursos")).expect("recursos");
        std::fs::write(
            raiz.join("recursos").join("adn.json"),
            banco.genoma(&c.genoma),
        )
        .expect("genoma");
        for (ruta, contenido, _) in &c.archivos {
            let destino = carpeta.fichero(ruta);
            std::fs::write(destino, contenido).expect("fichero del caso");
        }
        Escenario {
            carpeta,
            raiz,
            home,
            cwd,
        }
    }

    /// Marcadores de las rutas de este escenario, los mismos que lleva el oráculo de Node.
    pub(crate) fn marcadores(&self) -> Marcadores {
        Marcadores::nuevos()
            .con_ruta("@@raiz", &self.raiz)
            .con_ruta("@@dir", self.carpeta.ruta())
    }

    /// El entorno del instalador sobre este escenario, con las variables que dé el caso.
    pub(crate) fn entorno(&self, variables: HashMap<String, String>) -> Entorno {
        let raiz = self.raiz.to_string_lossy().into_owned();
        let plataforma = Plataforma::actual();
        let nombre = if plataforma == Plataforma::Windows {
            "engram.exe"
        } else {
            "engram"
        };
        Entorno {
            plataforma,
            home: self.home.to_string_lossy().into_owned(),
            cwd: self.cwd.to_string_lossy().into_owned(),
            cwd_origen: self.cwd.to_string_lossy().into_owned(),
            exe_actual: self
                .raiz
                .join("bin")
                .join(nombre)
                .to_string_lossy()
                .into_owned(),
            raiz,
            variables,
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            version: "0.0.0-prueba".to_owned(),
        }
    }
}

/// Las variables del caso (los valores `@fichero` son rutas bajo la carpeta del escenario).
pub(crate) fn variables_del_caso(e: &Escenario, c: &Caso) -> HashMap<String, String> {
    c.env
        .iter()
        .map(|(k, v)| {
            let valor = match v.strip_prefix('@') {
                Some(r) => e.carpeta.fichero(r).to_string_lossy().into_owned(),
                None => v.clone(),
            };
            (k.clone(), valor)
        })
        .collect()
}

/// Sustituye el tiempo del calentamiento (` en 0.0s.`) por un marcador.
fn sin_tiempo(l: &str) -> String {
    if let Some(i) = l.rfind(" en ") {
        let cola = &l[i + 4..];
        if let Some(num) = cola.strip_suffix("s.") {
            if num.parse::<f64>().is_ok() {
                return format!("{} en <T>.", &l[..i]);
            }
        }
    }
    l.to_owned()
}

/// Neutraliza las líneas cuyo texto diverge a propósito (D-253) y deja el resto intacto.
fn neutralizar(texto: &str) -> String {
    let mut fuera = false;
    let mut v: Vec<String> = Vec::new();
    for l in texto.split('\n') {
        // El párrafo de atajos del paso 6 nombra las órdenes de Node; acaba en `permissions.allow`.
        if l.starts_with("  Atajo (Claude Code)") {
            fuera = true;
        }
        if l.starts_with("  permissions.allow") {
            fuera = false;
        }
        if fuera {
            continue;
        }
        let n = if l.starts_with("  Node.js:") || l.starts_with("  Motor: engram") {
            "  <MOTOR>".to_owned()
        } else if l.starts_with("  ✓ Node y node_modules") || l.starts_with("  ✓ Ejecutable propio")
        {
            "  <MOTOR-OK>".to_owned()
        } else if l.starts_with("[2/7] Motor nativo") {
            "[2/7] Motor nativo".to_owned()
        } else if l.starts_with("  ✓ SQLite") {
            "  <SQLITE-OK>".to_owned()
        } else if l.contains("la primera vez baja") {
            "  <DESCARGA>".to_owned()
        } else if l.starts_with("  ✅ Genoma ADN") || l.starts_with("  🟡 Genoma ADN") {
            "  Genoma ADN".to_owned()
        } else if l.starts_with("  Corpus vacío — correcto: el ADN") {
            "  <ADN>".to_owned()
        } else if l.starts_with("  Pega la config de arriba") || l.starts_with("  Más chequeos") {
            "  <PIE>".to_owned()
        } else {
            sin_tiempo(l)
        };
        v.push(n);
    }
    v.join("\n")
}

/// Compara la salida de Rust con la de Node tras normalizar ambas.
pub(crate) fn comparar_salida(caso: &Caso, rust: &str, marcadores: &Marcadores) {
    // El oráculo ya trae sus rutas con marcadores; las de Rust pasan por los mismos.
    let rust = marcadores.marcar(rust);
    crate::almacen::consola::banco::igual(
        &format!("{}: stdout", caso.nombre),
        &neutralizar(&rust),
        &neutralizar(&crate::herramientas::diferencial::textos::a_texto_de_rust(
            &caso.stdout,
        )),
    );
}

/// Ejecuta `preparar` sobre el escenario del caso y devuelve (código, stdout, ruta de la base).
fn correr(banco: &Banco, c: &Caso) -> (i32, String, Escenario, Option<(Carpeta, PathBuf)>) {
    correr_desde(banco, c, false)
}

/// [`correr`] como si la orden la lanzara el instalador (`--desde-instalador`) cuando
/// `desde_instalador`.
fn correr_desde(
    banco: &Banco,
    c: &Caso,
    desde_instalador: bool,
) -> (i32, String, Escenario, Option<(Carpeta, PathBuf)>) {
    let e = Escenario::montar(banco, c);
    let base = c.base.as_deref().map(|b| banco.montar_base(b));
    let mut variables = variables_del_caso(&e, c);
    if let Some((_, ruta)) = &base {
        variables.insert("MCP_MEMORY_DB".into(), ruta.to_string_lossy().into_owned());
    }
    let entorno = e.entorno(variables.clone());
    let config = Config::desde_pares(variables);
    fijar_reloj(c.reloj);
    let p = Preparacion {
        entorno: &entorno,
        config: &config,
        consultas: &EmbebedorSintetico,
        documentos: &EmbebedorSintetico,
        red: OpcionesRed::default(),
        reloj: reloj_del_arnes,
    };
    let (mut consola, memoria) = Consola::en_memoria();
    // La lectura de argumentos es de `crate::argumentos`: la ayuda sale antes de ejecutar nada y
    // lo desconocido se rechaza (Node lo ignoraba, D-670).
    let opciones = match crate::preparacion::opciones::GRAMATICA.analizar(&c.args) {
        crate::argumentos::Lectura::Leidos(l) => Opciones::de(&l),
        crate::argumentos::Lectura::Ayuda(texto) => return (0, texto, e, base),
        crate::argumentos::Lectura::Uso { motivo, .. } => return (2, motivo, e, base),
    };
    let opciones = Opciones {
        desde_instalador,
        ..opciones
    };
    let codigo = ejecutar(&opciones, &p, &mut consola);
    (codigo, memoria.texto(), e, base)
}

/// Causa raíz: la primera instalación mostraba dos validaciones y un «pega estos bloques» que el
/// instalador ya había cableado. Lanzada por el instalador, `preparar` no imprime ni lo uno ni lo
/// otro y numera los pasos que ejecuta; a mano sigue igual (la prueba de paridad lo fija).
#[test]
fn desde_el_instalador_no_pega_bloques_ni_valida() {
    let banco = Banco::cargar();
    let c = banco
        .casos("preparar")
        .into_iter()
        .find(|c| c.nombre == "preparar-vacia")
        .expect("caso");
    let (codigo, a_mano, _, _) = correr_desde(&banco, &c, false);
    assert_eq!(codigo, 0, "{a_mano}");
    assert_eq!(a_mano.matches("Validación de la instalación").count(), 1);
    assert!(a_mano.contains("pega estos bloques"), "{a_mano}");
    let (codigo, out, _, _) = correr_desde(&banco, &c, true);
    assert_eq!(codigo, 0, "{out}");
    assert!(!out.contains("pega estos bloques"), "{out}");
    assert!(!out.contains("Validación de la instalación"), "{out}");
    assert!(!out.contains("/7]"), "{out}");
    assert!(out.contains("[6/6] Backfill del corpus"), "{out}");
}

#[test]
fn preparar_da_lo_mismo_que_setup_js() {
    let banco = Banco::cargar();
    for c in banco.casos("preparar") {
        let (codigo, out, e, base) = correr(&banco, &c);
        // D-670: lo desconocido es un error de uso (2) en todas las órdenes; `setup.js` lo ignoraba.
        if c.nombre == "preparar-bandera-desconocida-se-ignora" {
            assert_eq!(codigo, 2, "{}: {out}", c.nombre);
            assert!(out.contains("--nada"), "{}: {out}", c.nombre);
            continue;
        }
        assert_eq!(codigo, c.codigo, "{}: código\n{out}", c.nombre);
        // La ayuda es un texto propio (D-253): solo se exige que salga con 0 y sea la de Rust.
        if c.args.iter().any(|a| a == "-h" || a == "--help") {
            assert!(out.contains("engram preparar"), "{}: {out}", c.nombre);
            continue;
        }
        comparar_salida(&c, &out, &e.marcadores());
        if let (Some(node), Some((_, ruta))) = (c.estado.as_ref(), base.as_ref()) {
            let node = Estado::de_json(node).expect("estado de Node");
            let d = diferencias(&node, &estado_de(ruta));
            assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
        }
    }
}

#[test]
fn preparar_nunca_escribe_en_los_ficheros_del_cliente() {
    // Imprime los bloques; mutar `~/.claude.json` o `settings.json` a ciegas es otra orden.
    let banco = Banco::cargar();
    let c = banco
        .casos("preparar")
        .into_iter()
        .find(|c| c.nombre == "preparar-vacia")
        .expect("caso");
    let (codigo, _, e, _) = correr(&banco, &c);
    assert_eq!(codigo, 0);
    assert!(!e.home.join(".claude.json").exists());
    assert!(!e.home.join(".claude").exists());
    assert!(!e.raiz.join(".vscode").exists());
}

#[test]
fn preparar_con_modelo_ausente_y_url_invalida_aborta_con_1() {
    let banco = Banco::cargar();
    let c = banco
        .casos("preparar")
        .into_iter()
        .find(|c| c.nombre == "preparar-solo-modelo")
        .expect("caso");
    let e = Escenario::montar(&banco, &c);
    let mut variables = HashMap::new();
    variables.insert(
        "ENGRAM_QWEN_GGUF".to_owned(),
        e.carpeta
            .fichero("no-existe.gguf")
            .to_string_lossy()
            .into_owned(),
    );
    variables.insert(
        "ENGRAM_QWEN_GGUF_URI".to_owned(),
        "esto-no-es-una-uri".to_owned(),
    );
    let entorno = e.entorno(variables.clone());
    let config = Config::desde_pares(variables);
    let p = Preparacion {
        entorno: &entorno,
        config: &config,
        consultas: &EmbebedorSintetico,
        documentos: &EmbebedorSintetico,
        red: OpcionesRed::default(),
        reloj: reloj_del_arnes,
    };
    let (mut consola, memoria) = Consola::en_memoria();
    let opciones = Opciones {
        solo_modelo: true,
        ..Opciones::default()
    };
    assert_eq!(ejecutar(&opciones, &p, &mut consola), 1);
    let out = memoria.texto();
    assert!(out.contains("setup abortado"), "{out}");
    assert!(
        !e.carpeta.fichero("no-existe.gguf").exists(),
        "no debe dejar fichero a medias"
    );
}

#[test]
fn preparar_descarga_el_modelo_ausente_de_un_servidor_local() {
    // La URI del modelo sale de la configuración (aquí un servidor local): nada de internet.
    use crate::red::descarga::pruebas::{cuerpo, respuesta, servidor};
    let banco = Banco::cargar();
    let c = banco
        .casos("preparar")
        .into_iter()
        .find(|c| c.nombre == "preparar-solo-modelo")
        .expect("caso");
    let e = Escenario::montar(&banco, &c);
    let datos = cuerpo(7000);
    let d = datos.clone();
    let (puerto, hilo) = servidor(1, move |_, _| {
        respuesta(
            "200 OK",
            &format!(
                "Content-Length: {}
",
                d.len()
            ),
            &d,
        )
    });
    let destino = e.carpeta.fichero("modelos").join("m.gguf");
    let mut variables = HashMap::new();
    variables.insert(
        "ENGRAM_QWEN_GGUF".to_owned(),
        destino.to_string_lossy().into_owned(),
    );
    variables.insert(
        "ENGRAM_QWEN_GGUF_URI".to_owned(),
        format!("http://127.0.0.1:{puerto}/m.gguf"),
    );
    let entorno = e.entorno(variables.clone());
    let config = Config::desde_pares(variables);
    let p = Preparacion {
        entorno: &entorno,
        config: &config,
        consultas: &EmbebedorSintetico,
        documentos: &EmbebedorSintetico,
        red: OpcionesRed::default(),
        reloj: reloj_del_arnes,
    };
    let (mut consola, memoria) = Consola::en_memoria();
    let opciones = Opciones {
        solo_modelo: true,
        ..Opciones::default()
    };
    assert_eq!(
        ejecutar(&opciones, &p, &mut consola),
        0,
        "{}",
        memoria.texto()
    );
    let out = memoria.texto();
    assert!(out.contains("Modelo descargado"), "{out}");
    assert_eq!(std::fs::read(&destino).expect("el modelo quedó"), datos);
    hilo.join().expect("el servidor atendió una sola petición");
}

/// Monta `preparar --warmup-only` con el embebedor ya en su sitio y las variables de reranker
/// dadas; devuelve (código, salida, contenido del reranker si quedó en disco; la carpeta del escenario
/// se borra al salir, por eso se lee aquí).
fn preparar_solo_modelo_con(reranker: &[(&str, String)]) -> (i32, String, Option<Vec<u8>>) {
    let banco = Banco::cargar();
    let c = banco
        .casos("preparar")
        .into_iter()
        .find(|c| c.nombre == "preparar-solo-modelo")
        .expect("caso");
    let e = Escenario::montar(&banco, &c);
    let embebedor = e.carpeta.fichero("modelos").join("m.gguf");
    let reordenador = e.carpeta.fichero("modelos").join("r.gguf");
    std::fs::create_dir_all(embebedor.parent().expect("padre")).expect("carpeta");
    std::fs::write(&embebedor, b"ya esta").expect("embebedor");
    let mut variables = HashMap::new();
    variables.insert(
        "ENGRAM_QWEN_GGUF".to_owned(),
        embebedor.to_string_lossy().into_owned(),
    );
    variables.insert(
        "ENGRAM_RERANKER_GGUF".to_owned(),
        reordenador.to_string_lossy().into_owned(),
    );
    for (k, v) in reranker {
        variables.insert((*k).to_owned(), v.clone());
    }
    let entorno = e.entorno(variables.clone());
    let config = Config::desde_pares(variables);
    let p = Preparacion {
        entorno: &entorno,
        config: &config,
        consultas: &EmbebedorSintetico,
        documentos: &EmbebedorSintetico,
        red: OpcionesRed::default(),
        reloj: reloj_del_arnes,
    };
    let (mut consola, memoria) = Consola::en_memoria();
    let opciones = Opciones {
        solo_modelo: true,
        ..Opciones::default()
    };
    let codigo = ejecutar(&opciones, &p, &mut consola);
    (codigo, memoria.texto(), std::fs::read(&reordenador).ok())
}

#[test]
fn preparar_baja_el_reranker_si_el_interruptor_lo_permite() {
    use crate::red::descarga::pruebas::{cuerpo, respuesta, servidor};
    let datos = cuerpo(5000);
    let d = datos.clone();
    let (puerto, hilo) = servidor(1, move |_, _| {
        respuesta("200 OK", &format!("Content-Length: {}\r\n", d.len()), &d)
    });
    let (codigo, out, destino) = preparar_solo_modelo_con(&[
        ("ENGRAM_RERANKER", "1".to_owned()),
        (
            "ENGRAM_RERANKER_GGUF_URI",
            format!("http://127.0.0.1:{puerto}/r.gguf"),
        ),
    ]);
    assert_eq!(codigo, 0, "{out}");
    assert!(out.contains("Reordenador listo"), "{out}");
    assert_eq!(destino.expect("el reranker quedó"), datos);
    hilo.join().expect("una sola petición");
}

#[test]
fn preparar_no_baja_el_reranker_apagado_ni_sin_interruptor() {
    // Sin servidor: si intentara bajarlo, fallaría con aviso y la salida lo delataría.
    for valor in [Some("0"), None] {
        let extra: Vec<(&str, String)> = valor
            .map(|v| ("ENGRAM_RERANKER", v.to_owned()))
            .into_iter()
            .collect();
        let (codigo, out, destino) = preparar_solo_modelo_con(&extra);
        assert_eq!(codigo, 0, "{out}");
        assert!(
            !out.contains("Reordenador") && !out.contains("reranker"),
            "{out}"
        );
        assert!(destino.is_none());
    }
}

#[test]
fn un_fallo_al_bajar_el_reranker_avisa_y_no_tumba_la_preparacion() {
    // Puerto cerrado: la descarga falla de inmediato, sin red real.
    let (codigo, out, destino) = preparar_solo_modelo_con(&[
        ("ENGRAM_RERANKER", "1".to_owned()),
        (
            "ENGRAM_RERANKER_GGUF_URI",
            "http://127.0.0.1:1/r.gguf".to_owned(),
        ),
    ]);
    assert_eq!(codigo, 0, "{out}");
    assert!(out.contains("No se pudo dejar el reranker"), "{out}");
    assert!(
        out.contains("Modelo operativo") && out.contains("Modelo listo"),
        "{out}"
    );
    assert!(destino.is_none());
}
