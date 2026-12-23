//! Diferencial de `health` (P8) contra `tests/datos/gen_herramientas_salud.mjs`. Solo en Windows: el
//! oráculo se grabó allí (ver `mod.rs`).
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_salud_node.json`, grabado con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_salud.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador: se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (fase 3 de las capas, spec apartado 7.5): los textos que mandan al modelo a `get_preferences` (punteros de arranque y de subagentes, preámbulo y cabecera del espejo, y el reflejo adn-021 del ADN) hablan ahora de capas y de `set_preference` con repaso; ya no nombran `delete_preference`. El oráculo se editó a propósito sustituyendo solo esos textos; regenerarlo desde Node perdería el cambio, así que NO se regenera. Además la versión del genoma pasó de 1.27 a 1.28 (adn-013 y adn-021 llevan la nota v1.28 en su evidencia, convención del genoma: cada edición de una lección sube la versión): se editó a propósito esa cifra en el oráculo, y regenerarlo desde Node la perdería.
//!
//! DIFERENCIA DELIBERADA CON NODE (despedida del oído): el texto de `hook_session_end` dice lo que hace hoy el gancho (ya no hay telemetría de cierre). El oráculo se editó a propósito; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (textos de ganchos al día): las comprobaciones de `SubagentStop`, `PreCompact`, `PostModelSwitch` y el `Stop` de Antigravity dicen lo que hace hoy cada gancho. El oráculo se editó a propósito; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (qué carga cada gancho): los textos del genoma, de las preferencias, del gancho de turno y de `SessionStart` dicen lo que se carga hoy en cada sesión y lo que se pide por capas o bajo demanda. El oráculo se editó a propósito en esas frases; NO se regenera.
//!
//! Cada caso del oráculo trae una base, un hogar y una carpeta de trabajo sintéticos y la respuesta
//! de Node. Aquí se reconstruye esa misma base desde su volcado y se restaura el mundo de ficheros
//! (con la carpeta de la prueba y la raíz del repositorio en lugar de las marcas de ruta), se abre la base
//! con el almacén de Rust y se arma el MISMO mundo (hogar,
//! carpeta de trabajo, raíz del repositorio, entorno, ejecutable del caso con el doble que lee su
//! contenido como salida de `--version`), así que se compara la respuesta MCP ENTERA sin traducir
//! rutas. Los casos con divergencia catalogada (backend activo y ruta del modelo) exigen igualdad
//! en todo menos en la comprobación que diverge, y en esa la forma de Rust.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040. La versión y el recuento de `health` se editaron a propósito en el oráculo; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.

use super::congelado::{cargar, raiz_repo};
use super::dobles::{
    EmbebedorSintetico, PresupuestoDePrueba, RerankerSintetico, SesionDePrueba,
    PREFERENCIAS_DE_PRUEBA,
};
use super::{ejecutar, Contexto, EntornoHerramientas, Herramienta};
use super::{texto, SinColmena};
use crate::actualizador::intercambio::comprobacion::version_declarada;
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::demonio::sesiones::Ambito;
use crate::espejo_preferencias::id_corpus;
use crate::json::{self, Valor};
use crate::rutas::{Rutas, MODELO_EMBEBEDOR};
use crate::salud::Mundo;
use crate::tuberia::usuario::nombre_usuario;
use crate::tuberia::ContextoRutas;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// El informe que lleva una respuesta MCP de `health`.
fn informe(respuesta: &Valor) -> Valor {
    let t = texto(
        &respuesta.campo("content").unwrap().como_lista().unwrap()[0],
        "text",
    );
    json::leer(t).unwrap()
}

/// Como [`informe`] para la respuesta de Node, con los textos de [`super::textos::TEXTOS_DIVERGENTES`] ya traducidos a
/// los de Rust (se traduce el JSON entero: detalles, rótulos y los resúmenes `fails`/`warns`).
fn informe_de_node(respuesta: &Valor) -> Valor {
    let t = texto(
        &respuesta.campo("content").unwrap().como_lista().unwrap()[0],
        "text",
    );
    json::leer(&super::textos::a_texto_de_rust(t)).unwrap()
}

/// DIVERGENCIA DELIBERADA (5.1.0): `hooks_migrar` es FALLO en Rust cuando alguna orden sigue
/// lanzando Node, y el oráculo congelado lo tiene en `warn`. Esa orden arranca la 4.x, que guarda en
/// su base vieja (no hay fusión de corpus): la memoria queda partida sin que nadie lo note. El
/// oráculo NO se edita (es el de Node): se traduce aquí el informe de Node al contrato de Rust,
/// subiendo esa comprobación de `warn` a `fail` y rehaciendo con el MISMO criterio de Node `ok`,
/// `summary`, `fails` y `warns` (los cuatro derivan de los estados de las comprobaciones).
fn con_migracion_en_fallo(mut informe: Valor) -> Valor {
    let mut checks = informe
        .campo("checks")
        .and_then(Valor::como_lista)
        .unwrap()
        .to_vec();
    for c in &mut checks {
        if texto(c, "id") == "hooks_migrar" && texto(c, "status") == "warn" {
            if let Valor::Objeto(o) = c {
                o.insertar("status", Valor::Texto("fail".to_string()));
            }
        }
    }
    let con_estado = |estado: &str| {
        checks
            .iter()
            .filter(|c| texto(c, "status") == estado)
            .collect::<Vec<_>>()
    };
    let (fallos, avisos) = (con_estado("fail"), con_estado("warn"));
    let ids = |v: &[&Valor]| {
        Valor::Lista(
            v.iter()
                .map(|c| Valor::Texto(texto(c, "id").to_string()))
                .collect(),
        )
    };
    let rotulos = |v: &[&Valor]| {
        v.iter()
            .map(|c| texto(c, "label").to_string())
            .collect::<Vec<_>>()
            .join("; ")
    };
    let resumen = if !fallos.is_empty() {
        format!("❌ FALTA: {}", rotulos(&fallos))
    } else if avisos.is_empty() {
        "✅ TODO EN VERDE".to_string()
    } else {
        format!(
            "OK con {} aviso(s) menor(es): {}",
            avisos.len(),
            rotulos(&avisos)
        )
    };
    let (ok, ids_fallos, ids_avisos) = (fallos.is_empty(), ids(&fallos), ids(&avisos));
    if let Valor::Objeto(o) = &mut informe {
        o.insertar("ok", Valor::Booleano(ok));
        o.insertar("summary", Valor::Texto(resumen));
        o.insertar("fails", ids_fallos);
        o.insertar("warns", ids_avisos);
        o.insertar("checks", Valor::Lista(checks));
    }
    informe
}

/// La comprobación `id` de un informe.
fn comprobacion<'a>(informe: &'a Valor, id: &str) -> &'a Valor {
    informe
        .campo("checks")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .find(|c| c.campo("id").and_then(Valor::como_texto) == Some(id))
        .unwrap_or_else(|| panic!("sin la comprobación {id}"))
}

/// Las comprobaciones de un informe sin `fuera` (las de una divergencia catalogada).
fn sin(informe: &Valor, fuera: &str) -> Vec<Valor> {
    informe
        .campo("checks")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .filter(|c| c.campo("id").and_then(Valor::como_texto) != Some(fuera))
        .cloned()
        .collect()
}

/// Caso del oráculo que diverge por el anclaje en uso: con el modo orgánico encendido y solo el
/// anclaje semilla en `data/`, Node avisa de que no hay anclajes y Rust, que mira lo que el recall usa,
/// dice que sí. El oráculo no lo marca (su guion no se regenera), así que se reconoce por nombre.
const CASO_D366: &str = "organico-qwen";

/// Divergencia con Node: el remedio ejecutable. Node manda `{"kind":"script","value":"npm run …"}`
/// (un texto que la extensión tecleaba en un shell); Rust manda la orden de `engram` como
/// argumentos (`{"kind":"orden","args":[…]}`), porque sin repositorio de Node no existe `npm`. Cada
/// texto de Node tiene su orden de Rust fija en esta tabla (texto, argumentos); los textos van ya
/// traducidos por [`super::textos::TEXTOS_DIVERGENTES`], que se aplica a la respuesta de Node antes de compararla.
const REMEDIOS_D579: [(&str, &[&str]); 4] = [
    ("engram instalar --apply", &["instalar", "--apply"]),
    (
        "engram cambiar-embebedor qwen-gguf",
        &["cambiar-embebedor", "qwen-gguf"],
    ),
    ("engram almacen reindexar", &["almacen", "reindexar"]),
    (
        "engram actualizar --recuperar",
        &["actualizar", "--recuperar"],
    ),
];

/// Quita de los dos informes el `fix` de cada comprobación cuyo remedio es un `script` en Node,
/// tras exigir que el de Rust sea la orden que fija [`REMEDIOS_D579`]. Todo lo demás (incluidos
/// los remedios de tipo `tool`) se sigue comparando tal cual. `ajenas` son las comprobaciones que
/// ya divergen por otra razón catalogada (backend activo y ruta del modelo) y se cotejan aparte.
/// Un remedio de más o de menos en Rust deja la diferencia en pie y la prueba cae.
fn sin_remedios_de_d579(node: &Valor, rust: &Valor, ajenas: &[&str]) -> (Valor, Valor) {
    let comprobaciones = |i: &Valor| {
        i.campo("checks")
            .and_then(Valor::como_lista)
            .unwrap()
            .to_vec()
    };
    let (mut de_node, mut de_rust) = (comprobaciones(node), comprobaciones(rust));
    assert_eq!(de_node.len(), de_rust.len(), "número de comprobaciones");
    for (n, r) in de_node.iter_mut().zip(de_rust.iter_mut()) {
        let id = texto(n, "id").to_string();
        if ajenas.contains(&id.as_str()) {
            continue;
        }
        let Some(fix) = n.campo("fix").filter(|f| texto(f, "kind") == "script") else {
            continue;
        };
        let (_, args) = REMEDIOS_D579
            .iter()
            .find(|(t, _)| *t == texto(fix, "value"))
            .unwrap_or_else(|| panic!("remedio de Node sin orden declarada en «{id}»"));
        let fix_rust = r
            .campo("fix")
            .unwrap_or_else(|| panic!("«{id}» sin remedio en Rust"));
        assert_eq!(texto(fix_rust, "kind"), "orden", "«{id}»");
        let argumentos: Vec<&str> = fix_rust
            .campo("args")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(|a| a.como_texto().unwrap())
            .collect();
        assert_eq!(&argumentos, args, "«{id}»");
        assert!(fix_rust.campo("value").is_none(), "«{id}»");
        for c in [n, r] {
            if let Valor::Objeto(o) = c {
                o.eliminar("fix");
            }
        }
    }
    let con = |i: &Valor, checks: Vec<Valor>| {
        let mut nuevo = i.clone();
        if let Valor::Objeto(o) = &mut nuevo {
            o.insertar("checks", Valor::Lista(checks));
        }
        nuevo
    };
    (con(node, de_node), con(rust, de_rust))
}

/// El mundo del caso, el mismo que vio Node.
fn mundo_del_caso(caso: &Valor, config: Config) -> Mundo {
    let ruta_bd = texto(caso, "ruta_bd");
    Mundo {
        config,
        raiz: raiz_repo(),
        hogar: Some(PathBuf::from(texto(caso, "hogar"))),
        cwd: PathBuf::from(texto(caso, "cwd")),
        corpus: id_corpus(
            &ContextoRutas::del_proceso(),
            &nombre_usuario().unwrap(),
            ruta_bd,
        ),
        ejecutable: PathBuf::from(texto(caso, "exe")),
        version_esperada: caso
            .campo("repo")
            .and_then(Valor::como_texto)
            .map(str::to_string),
        // Node no audita la extensión de los editores (comprobación nueva de Rust).
        revisa_extension_de_editor: false,
        // Ni lo que queda de la 4.x tras un traslado (comprobaciones nuevas de Rust).
        revisa_traslado: false,
        proyectos_extra: Vec::new(),
        traslado: Arc::new(|_: &Path| crate::salud::mundo::Traslado::SinSello),
        // Ni el arranque automático de Windows (comprobación nueva de Rust).
        arranque: Arc::new(|| crate::salud::arranque::Arranque::SinProblema),
        // Ni la medición de los turnos (no la hay en Node: medía dentro del turno).
        medicion: Arc::new(|| None),
        // Ni los permisos de la carpeta (comprobación nueva de Rust).
        permisos: Arc::new(Vec::new),
        base_en_disco_de_windows: None,
        // El doble de `ejecutable_sintetico.mjs`: el contenido hace de salida de `--version`.
        version_de: Arc::new(|r: &Path| {
            std::fs::read(r)
                .ok()
                .and_then(|b| version_declarada(&String::from_utf8_lossy(&b)))
        }),
    }
}

/// El `embed_backend` sellado en el fichero (o `None` si no existe el fichero, la tabla o la clave).
fn leer_sello(ruta: &Path) -> Option<String> {
    let c = crate::almacen::sqlite::Conexion::abrir(
        ruta,
        crate::almacen::sqlite::ModoApertura::SoloLectura,
        Sincronizacion::Normal,
    )
    .ok()?;
    crate::almacen::meta::leer_en(&c, "embed_backend").ok()?
}

#[test]
fn health_como_el_de_node() {
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("salud");
    std::fs::create_dir_all(&dir).unwrap();
    let referencia = cargar("herramientas_salud_node.json", &dir);
    let casos = referencia
        .campo("casos")
        .and_then(Valor::como_lista)
        .unwrap();
    let (mut comparadas, mut divergentes, mut fallos, mut avisos) = (0, 0, 0, 0);
    for caso in casos {
        let nombre = texto(caso, "nombre");
        let ahora = caso.campo("ahora").and_then(Valor::como_numero).unwrap() as i64;
        fijar_reloj(ahora);
        let ruta_bd = PathBuf::from(texto(caso, "ruta_bd"));
        // El oráculo llama a `health` sobre un fichero que NO pasó por `openDatabase`; Rust sella el
        // perfil al abrir y borraría el estado «sin sello» que el caso quiere comparar. Se
        // anota antes y se restaura después para que ambos lados diagnostiquen el mismo fichero.
        let sin_sello = leer_sello(&ruta_bd).is_none();
        let (mut almacen, _) = Almacen::abrir(Opciones {
            ruta: ruta_bd,
            perfil: PERFIL_POR_DEFECTO,
            estricto: false,
            sincronizacion: Sincronizacion::Normal,
            modo: ModoAlmacen::Demonio,
            reloj: reloj_del_arnes,
        })
        .unwrap();
        if sin_sello {
            almacen
                .escribir(|t| {
                    t.conexion()
                        .preparar("DELETE FROM corpus_meta WHERE key LIKE 'embed_%'")?
                        .ejecutar(&[])?;
                    Ok(())
                })
                .unwrap();
        }
        let base = Mutex::new(almacen);
        let env = caso.campo("env").and_then(Valor::como_objeto).unwrap();
        let hogar = texto(caso, "hogar").to_string();
        // El directorio personal del caso entra por la variable, como en el demonio.
        let config = Config::desde_pares(
            env.iter()
                .map(|(k, v)| (k.to_string(), v.como_texto().unwrap().to_string()))
                .chain(["USERPROFILE", "HOME"].map(|k| (k.to_string(), hogar.clone()))),
        );
        let entorno = EntornoHerramientas::nuevo(&config, None, None)
            .con_salud(mundo_del_caso(caso, config.clone()));
        let presupuesto = PresupuestoDePrueba {
            maximo: 10,
            verdad_minima: 12,
            aplicados: Cell::new(0),
        };
        let sesion = SesionDePrueba::default();
        let existe = |r: &str| Path::new(r).exists();
        let mut cx = Contexto {
            base: &base,
            documentos: &EmbebedorSintetico,
            consultas: &EmbebedorSintetico,
            reranker: &RerankerSintetico,
            colmena: &SinColmena,
            sesion: &sesion,
            preferencias: &PREFERENCIAS_DE_PRUEBA,
            entorno: &entorno,
            ambito: &Ambito::SinInformar,
            origen: &Default::default(),
            presupuesto: &presupuesto,
            existe: &existe,
            ahora,
            efectos: Default::default(),
        };
        let rust = ejecutar(Herramienta::Health, &mut cx, None).a_mcp();
        assert!(cx.efectos.registro.is_empty() && cx.efectos.canario.is_empty());
        assert_eq!(
            texto(caso, "registro"),
            "",
            "registro de Node en «{nombre}»"
        );
        let node = caso.campo("respuesta").unwrap();
        let divergencia = caso.campo("divergencia").and_then(Valor::como_texto);
        let ajenas: &[&str] = match divergencia {
            Some("D-112") => &["backend", "modelo"],
            Some("D-113") => &["modelo"],
            None if nombre == CASO_D366 => &["anclajes"],
            _ => &[],
        };
        let de_node = informe_de_node(node);
        let cuenta = |i: &Valor, campo: &str| {
            i.campo(campo)
                .and_then(Valor::como_lista)
                .map_or(0, <[Valor]>::len)
        };
        // La cobertura cuenta lo que dice Node, antes de la divergencia de `hooks_migrar`.
        fallos += cuenta(&de_node, "fails");
        avisos += cuenta(&de_node, "warns");
        let (i_node, i_rust) =
            sin_remedios_de_d579(&con_migracion_en_fallo(de_node), &informe(&rust), ajenas);
        match divergencia {
            None if nombre != CASO_D366 => {
                // La respuesta entera salvo el texto del informe (los remedios ya van cotejados arriba): el
                // sobre MCP, sin más campos que `content` de un solo bloque de texto.
                assert_eq!(i_rust, i_node, "informe de «{nombre}»");
                for r in [&rust, node] {
                    assert_eq!(
                        r.como_objeto().map(|o| o.len()),
                        Some(1),
                        "sobre de «{nombre}»"
                    );
                    assert_eq!(
                        r.campo("content")
                            .and_then(Valor::como_lista)
                            .map(<[Valor]>::len),
                        Some(1)
                    );
                }
                comparadas += 1;
            }
            Some("D-112") => {
                // Node toma `e5` sin la variable; Rust, el backend del dueño.
                for id in ["backend", "modelo"] {
                    assert_ne!(comprobacion(&i_rust, id), comprobacion(&i_node, id));
                }
                let backend = comprobacion(&i_rust, "backend");
                assert_eq!(
                    backend.campo("detail").and_then(Valor::como_texto),
                    Some("corpus vacío; activo=qwen-gguf (se sella al primer remember)")
                );
                let sin_dos = |i: &Valor| {
                    sin(i, "backend")
                        .into_iter()
                        .filter(|c| c.campo("id").and_then(Valor::como_texto) != Some("modelo"))
                        .collect::<Vec<_>>()
                };
                assert_eq!(sin_dos(&i_rust), sin_dos(&i_node), "«{nombre}»");
                divergentes += 1;
            }
            Some("D-113") => {
                // Node: «sin GGUF» sin la variable; Rust mira la ruta por defecto del dueño.
                let defecto = Rutas::desde_raiz(raiz_repo()).modelo_embebedor(None);
                let esperado = if defecto.exists() {
                    format!("GGUF presente ({MODELO_EMBEBEDOR})")
                } else {
                    texto(comprobacion(&i_node, "modelo"), "detail").to_string()
                };
                assert_eq!(
                    texto(comprobacion(&i_rust, "modelo"), "detail"),
                    esperado,
                    "«{nombre}»"
                );
                assert_eq!(sin(&i_rust, "modelo"), sin(&i_node, "modelo"), "«{nombre}»");
                divergentes += 1;
            }
            // Solo queda `organico-qwen` (el resto de `None` lo atiende el brazo de arriba).
            None => {
                // Node: sin el medido, «NO-OP»; Rust: el semilla del repositorio está en uso.
                assert_eq!(texto(comprobacion(&i_node, "anclajes"), "status"), "warn");
                let rust_anclajes = comprobacion(&i_rust, "anclajes");
                assert_eq!(texto(rust_anclajes, "status"), "ok");
                assert_eq!(
                    texto(rust_anclajes, "detail"),
                    "anchors-qwen-gguf.default.json presente"
                );
                assert_eq!(
                    sin(&i_rust, "anclajes"),
                    sin(&i_node, "anclajes"),
                    "«{nombre}»"
                );
                divergentes += 1;
            }
            Some(otra) => panic!("divergencia desconocida en «{nombre}»: {otra}"),
        }
    }
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    assert!(
        comparadas >= 13 && divergentes == 3,
        "{comparadas}/{divergentes}"
    );
    assert!(
        fallos >= 8 && avisos >= 60,
        "{fallos} fallos, {avisos} avisos"
    );
    eprintln!(
        "diferencial de health: {} casos ({comparadas} idénticos, {divergentes} divergencias catalogadas), {fallos} fallos y {avisos} avisos en los informes de Node",
        casos.len()
    );
}
