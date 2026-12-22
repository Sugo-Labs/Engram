//! `engram importar`: importador puntual de memorias desde fuentes externas al corpus (porte de
//! `bin/import.js`). Es una operación humana, una vez, en un momento acotado: no sincroniza nada.
//! Sirve para fusionar el historial previo de un usuario (el `.md` de Claude, otro JSON) o para
//! trasladar un corpus entre máquinas pasando por un JSON legible.
//!
//! Por defecto SIMULA: lista lo que se importaría y no escribe; `--apply` ejecuta. Cada
//! candidata se embebe (el trigger, como documento) y se compara con el corpus: si ya hay una
//! memoria con similitud de trigger de al menos `--umbral` (0,85 por defecto, más laxo que el 0,92
//! de `remember`: aquí el trigger es el resumen humano del `.md`, no la copia del original) se
//! SALTA. Las nuevas se escriben por el mismo camino que `remember` (`almacen::memorias::alta`,
//! el `insertMemory` de Node), cada una en su transacción, de modo que un fallo suelto no
//! deshace las demás.
//!
//! Troceado: [`fuentes`] (un módulo por formato), `informe` (texto y JSON) y este módulo
//! (argumentos, reparto de candidatas y escritura).
//!
//! Códigos de salida (los de Node): 0 hecho o nada que hacer, 1 simulación con candidatas nuevas
//! (la señal para un CI de que hay trabajo), 2 error de uso, 3 error de ejecución (base, embebedor
//! o lectura, o una inserción de `--apply` que falla: D-620). Con una base que no existe sale con
//! 3 sin crearla (D-133).

pub mod fuentes;
mod informe;
#[cfg(test)]
mod pruebas;

use std::io::Write;
use std::path::PathBuf;

use crate::almacen::consola::{abrir_en, con_entorno_de_proceso, resolver_ruta, Entorno};
use crate::almacen::estadisticas::estadisticas;
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::recuperacion::candidatos_similares;
use crate::almacen::{Almacen, ModoAlmacen};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::captura::saneado::sanear_carga_de_memoria;
use crate::compat_js::{analizar_flotante_js, cortar_utf16};
use crate::json::{escribir_sangrado, Objeto, Valor};
use crate::rutas::directorio_personal;
use fuentes::{recolectar, Fuente};
use informe::{Informe, Nueva, Repetida};

/// Umbral de deduplicación si no se pide otro.
const UMBRAL_POR_DEFECTO: f64 = 0.85;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Sin `--apply`
/// solo simula.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "importar",
    "importa memorias de una fuente externa (simulación por defecto)",
)
.con_opciones(&[
    Opcion::bandera(
        "desde-claude",
        "Fuente: descubre los .md de ~/.claude/projects/*/memory/.",
    ),
    Opcion::valor("desde-md", "ruta", "Fuente: un .md suelto o una carpeta."),
    Opcion::valor(
        "desde-json",
        "archivo",
        "Fuente: array de pares atómicos (formato semilla).",
    ),
    Opcion::APPLY.ocultos(&["aplicar"]),
    Opcion::valor(
        "umbral",
        "n",
        "Umbral de deduplicación, en [0, 1] (por defecto 0.85).",
    ),
    Opcion::JSON,
    Opcion::DB,
])
.con_detalle("Hay que dar una fuente; si se dan varias, la última gana.")
.con_pie(
    "Códigos de salida:\n  0  OK, sin cambios pendientes (o --apply ejecutado)\n  1  Simulación con candidatas nuevas a añadir\n  2  Error de uso (argumentos inválidos)\n  3  Error de ejecución",
);

/// Argumentos ya analizados.
struct Argumentos {
    fuente: Option<Fuente>,
    aplicar: bool,
    umbral: f64,
    json: bool,
    db: Option<PathBuf>,
}

/// La ÚLTIMA fuente dada gana, como en `import.js`.
fn argumentos(l: &Leidos) -> Argumentos {
    let ruta = |o: &str| l.valor(o).unwrap_or_default().to_owned();
    let fuente = match l.ultima(&["desde-claude", "desde-md", "desde-json"]) {
        Some("desde-claude") => Some(Fuente::Claude),
        Some("desde-md") => Some(Fuente::Markdown(ruta("desde-md"))),
        Some("desde-json") => Some(Fuente::Json(ruta("desde-json"))),
        _ => None,
    };
    Argumentos {
        fuente,
        aplicar: l.hay("apply"),
        umbral: l
            .valor("umbral")
            .map_or(UMBRAL_POR_DEFECTO, analizar_flotante_js),
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    }
}

/// ¿Es un texto no vacío? (`!c.trigger` de Node, restringido a texto: ver D-166).
fn texto_valido<'a>(c: &'a Objeto, clave: &str) -> Option<&'a str> {
    match c.obtener(clave) {
        Some(Valor::Texto(t)) if !t.is_empty() => Some(t),
        _ => None,
    }
}

/// Un texto opcional de la candidata: ausente, vacío o de otro tipo es `None` (el `|| null` de Node).
fn texto_opcional(c: &Objeto, clave: &str) -> Option<String> {
    texto_valido(c, clave).map(str::to_owned)
}

/// `c.importance ?? 0.5`: `Ok(None)` si falta o es `null`; `Err` es el tipo ajeno como texto.
fn rango(c: &Objeto, clave: &str) -> Result<Option<f64>, String> {
    match c.obtener(clave) {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Numero(n)) => Ok(Some(*n)),
        Some(otro) => Err(crate::compat_js::a_cadena_js(otro)),
    }
}

/// La memoria nueva de una candidata, con el vector del trigger y los metadatos de procedencia
/// de una importación (`imported` / `import-<fuente>` / `manual`).
fn memoria_nueva(c: &Objeto, vector: &[f32], fuente: &Fuente) -> Result<NuevaMemoria, String> {
    let importancia = rango(c, "importance")
        .map_err(|v| format!("insertMemory: importance={v} fuera de [0, 1]"))?;
    let volatilidad = rango(c, "volatility")
        .map_err(|v| format!("insertMemory: volatility={v} fuera de [0, 1]"))?;
    Ok(NuevaMemoria {
        trigger: texto_valido(c, "trigger").unwrap_or_default().to_owned(),
        lesson: texto_valido(c, "lesson").unwrap_or_default().to_owned(),
        evidence: texto_opcional(c, "evidence"),
        sector: Some(texto_opcional(c, "sector").unwrap_or_else(|| "agnóstico".to_owned())),
        topic: texto_opcional(c, "topic"),
        importance: importancia,
        volatility: volatilidad,
        generated_by_model: Some("imported".to_owned()),
        generated_by_client: Some(format!("import-{}", fuente.etiqueta())),
        generated_by_provider: Some("manual".to_owned()),
        // Un corpus trasladado conserva lo oculto. Lo que no se entiende cuenta como privado, igual
        // que en el gate de la Colmena.
        visibility: match c.obtener("visibility") {
            None | Some(Valor::Nulo) => None,
            Some(Valor::Texto(v)) if v == "team" => None,
            Some(_) => Some("private".to_owned()),
        },
        vector: vector.to_vec(),
        ..NuevaMemoria::default()
    })
}

/// Cómo se nombra una candidata en los avisos: su origen o el principio del trigger.
fn nombre_corto(c: &Objeto) -> String {
    texto_valido(c, "_source_name").map_or_else(
        || cortar_utf16(texto_valido(c, "trigger").unwrap_or(""), 0, 40).to_owned(),
        str::to_owned,
    )
}

/// Resultado de [`repartir`]: cada candidata cae en exactamente una de las tres.
struct Reparto {
    nuevas: Vec<Nueva>,
    repetidas: Vec<Repetida>,
    invalidas: Vec<Objeto>,
}

/// Reparte las candidatas en nuevas, repetidas e inválidas. Embeber es lo caro y va ANTES de
/// escribir nada: un fallo del embebedor a mitad deja la base como estaba.
fn repartir(
    candidatas: Vec<Objeto>,
    almacen: &mut Almacen,
    entorno: &Entorno<'_>,
    umbral: f64,
    err: &mut dyn Write,
) -> Result<Reparto, String> {
    let (mut nuevas, mut repetidas, mut invalidas) = (Vec::new(), Vec::new(), Vec::new());
    for mut c in candidatas {
        if texto_valido(&c, "trigger").is_none() || texto_valido(&c, "lesson").is_none() {
            invalidas.push(c);
            continue;
        }
        // Saneado defensivo: si la fuente arrastrara una fuga de serialización, se repara ANTES
        // de embeber (el vector se calcula sobre el trigger limpio).
        let saneado = sanear_carga_de_memoria(&Valor::Objeto(c.clone()));
        if saneado.reparada {
            if let Valor::Objeto(limpia) = saneado.carga {
                c = limpia;
            }
            let recuperados = if saneado.recuperados.is_empty() {
                "lesson".to_owned()
            } else {
                saneado.recuperados.join(", ")
            };
            let _ = writeln!(
                err,
                "[import] fuga saneada en \"{}\" (recuperados: {recuperados})",
                nombre_corto(&c)
            );
        }
        let trigger = texto_valido(&c, "trigger").unwrap_or_default().to_owned();
        let vector = entorno
            .documentos
            .vector_de_documento(&trigger)
            .map_err(|e| e.to_string())?;
        let casadas = almacen
            .leer(|l| candidatos_similares(l, &vector, 1, None, umbral))
            .map_err(|e| e.mensaje_cliente())?;
        match casadas.first() {
            Some(m) => repetidas.push(Repetida {
                datos: c,
                id: m.id.a_json(),
                similitud: m.similitud,
            }),
            None => nuevas.push(Nueva { datos: c, vector }),
        }
    }
    Ok(Reparto {
        nuevas,
        repetidas,
        invalidas,
    })
}

/// Escribe las nuevas, cada una en su transacción; devuelve cuántas se insertaron. Un fallo
/// suelto se anota por `err` y no corta las demás.
fn insertar(
    nuevas: &[Nueva],
    fuente: &Fuente,
    almacen: &mut Almacen,
    err: &mut dyn Write,
) -> usize {
    let mut insertadas = 0;
    for n in nuevas {
        let resultado = memoria_nueva(&n.datos, &n.vector, fuente).and_then(|m| {
            almacen
                .escribir(|t| alta(t, &m))
                .map_err(|e| e.mensaje_cliente())
        });
        match resultado {
            Ok(_) => insertadas += 1,
            Err(e) => {
                let _ = writeln!(
                    err,
                    "[import] error insertando \"{}\": {e}",
                    nombre_corto(&n.datos)
                );
            }
        }
    }
    insertadas
}

/// Aborto de la orden con su código: el mensaje va a stderr con el prefijo de Node.
fn abortar(err: &mut dyn Write, codigo: i32, mensaje: &str) -> i32 {
    let _ = writeln!(err, "[import] {mensaje}");
    codigo
}

/// Ejecuta la orden.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => argumentos(&l),
        Err(codigo) => return codigo,
    };
    let Some(fuente) = a.fuente.clone() else {
        return GRAMATICA.rechazar(
            err,
            "debes indicar la fuente con --desde-claude, --desde-md <ruta> o --desde-json <archivo>",
        );
    };
    if !(a.umbral.is_finite() && (0.0..=1.0).contains(&a.umbral)) {
        return GRAMATICA.rechazar(err, "--umbral debe estar en [0, 1]");
    }

    // 1. Candidatas de la fuente. Sin ninguna no hace falta ni abrir la base.
    let hogar = directorio_personal(entorno.config).map(PathBuf::from);
    let candidatas = match recolectar(&fuente, hogar.as_deref(), err) {
        Ok(c) => c,
        Err(e) => return abortar(err, e.codigo, &e.mensaje),
    };
    if candidatas.is_empty() {
        let _ = writeln!(out, "No se han encontrado candidatas para importar.");
        return 0;
    }

    // 2. La base: solo se abre para escribir con `--apply`.
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let modo = if a.aplicar {
        ModoAlmacen::Mantenimiento
    } else {
        ModoAlmacen::SoloLectura
    };
    let (mut almacen, _) = match abrir_en(&ruta, modo, entorno) {
        Ok(x) => x,
        Err(e) => return abortar(err, 3, &format!("error: {}", e.mensaje_cliente())),
    };
    let base = match almacen.leer(|l| estadisticas(l, false)) {
        Ok(s) => s.total,
        Err(e) => return abortar(err, 3, &format!("error: {}", e.mensaje_cliente())),
    };
    let leidas = candidatas.len();
    let Reparto {
        nuevas,
        repetidas,
        invalidas,
    } = match repartir(candidatas, &mut almacen, entorno, a.umbral, err) {
        Ok(r) => r,
        Err(m) => return abortar(err, 3, &format!("error: {m}")),
    };
    let informe = Informe {
        fuente: fuente.clone(),
        umbral: a.umbral,
        aplicar: a.aplicar,
        memorias_en_corpus: base,
        leidas,
        nuevas,
        repetidas,
        invalidas,
    };

    // 3. Informe y, con `--apply`, las escrituras.
    if a.json {
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&informe.json()).unwrap_or_else(|_| "{}".to_owned())
        );
    } else {
        let _ = write!(out, "{}", informe.texto());
    }
    if a.aplicar && !informe.nuevas.is_empty() {
        let insertadas = insertar(&informe.nuevas, &fuente, &mut almacen, err);
        if !a.json {
            let _ = write!(
                out,
                "\n✅ Insertadas {insertadas} de {} memorias.\n",
                informe.nuevas.len()
            );
        }
        // Causa raíz: la salida era 0 aunque fallaran inserciones (Node igual) y un guion que
        // encadena `importar --apply` creía haberlo importado todo. Un fallo de inserción es un
        // error de ejecución (3), no el «hecho» del 0.
        if insertadas < informe.nuevas.len() {
            return 3;
        }
    }
    // Código 1: simulación con trabajo pendiente (la señal para un CI).
    i32::from(!a.aplicar && !informe.nuevas.is_empty())
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar(args, entorno, out, err))
}
