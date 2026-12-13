//! Lógica PURA de la herramienta MCP `list_memories` (porte de `src/list-memories.js`).
//!
//! `list_memories` es una herramienta de INSPECCIÓN y auditoría (hermana de `stats`, `health` y
//! `repair`), NO el carril de contexto del agente (ese es `recall`). Tres funciones sin estado ni
//! E/S, para probarlas aisladas: normalizar los argumentos, proyectar cada fila al objeto que viaja
//! por el cable y construir la respuesta canónica a partir de los argumentos crudos de CUALQUIER
//! transporte (MCP por stdio o REST), de modo que el render compacto y la política de límite no
//! divergan entre ellos.
//!
//! La consulta al corpus se INYECTA (un cierre que recibe los filtros y devuelve las filas), como
//! hacía Node con `stats.listMemories`: así este módulo se prueba sin base de datos y el
//! almacén, cuando llegue, solo tiene que dar ese cierre.
//!
//! Las filas y los argumentos son [`Valor`] JSON porque son la forma del cable: el transporte
//! puede traer cualquier campo y la proyección solo copia los que existen.
//!
//! Puerta pública: [`LIMITE_PREDETERMINADO`], [`normalizar_argumentos_de_listado`],
//! [`proyectar_fila_de_listado`], [`construir_respuesta_de_listado`].

use crate::compat_js::iso_desde_ms;
use crate::error::ErrorListado;
use crate::json::{Objeto, Valor};

/// Límite por defecto BAJO: es una herramienta de inspección, no una fuente de contexto.
pub const LIMITE_PREDETERMINADO: f64 = 20.0;

/// Normaliza los argumentos de `list_memories`. Robustez agnóstica de cliente: algunos
/// (Antigravity, Gemini) anidan los parámetros bajo `options` en vez de pasarlos en la raíz, y si
/// no se desenvuelve el `limit: 5` del cliente se ignora en silencio y la herramienta cae al
/// valor por defecto. La raíz tiene prioridad sobre `options` cuando ambos traen la misma clave.
/// Un `options` que es una lista no es un envoltorio (desplegarla metería claves `0`, `1`... sin
/// efecto).
pub fn normalizar_argumentos_de_listado(args: &Valor) -> Valor {
    if let Some(Valor::Objeto(opciones)) = args.campo("options") {
        // `{ ...args.options, ...args }`: primero las de `options`, luego las de la raíz
        // (que pisan en su sitio y añaden el resto, incluida la propia clave `options`).
        let mut fusion = opciones.clone();
        if let Valor::Objeto(raiz) = args {
            for (k, v) in raiz.iter() {
                fusion.insertar(k, v.clone());
            }
        }
        return Valor::Objeto(fusion);
    }
    // `args || {}`: cualquier valor «falso» da un objeto vacío.
    if crate::compat_js::es_verdadero_js(args) {
        args.clone()
    } else {
        Valor::Objeto(Objeto::new())
    }
}

/// `new Date(x).toISOString()` de un campo numérico de la fila. Falla como el `RangeError` de
/// JavaScript si el valor no es un instante válido (`Date` admite ±8,64e15 ms).
fn fecha_iso(fila: &Valor, campo: &'static str) -> Result<String, ErrorListado> {
    match fila.campo(campo) {
        Some(Valor::Numero(ms)) if ms.is_finite() && ms.abs() <= 8.64e15 => {
            // `new Date(x)` trunca la parte fraccionaria (`TimeClip`).
            Ok(iso_desde_ms(ms.trunc() as i64))
        }
        _ => Err(ErrorListado::FechaInvalida { campo }),
    }
}

/// Copia a `destino` el campo `nombre` de `fila` si existe (un `undefined` de JavaScript no
/// sobrevive a `JSON.stringify`, así que una clave ausente se omite).
fn copiar(destino: &mut Objeto, fila: &Valor, nombre: &str) {
    if let Some(v) = fila.campo(nombre) {
        destino.insertar(nombre, v.clone());
    }
}

/// Proyecta una fila de memoria al objeto que viaja por el cable.
///
/// COMPACTO por defecto (id, trigger y metadatos): los cuerpos pesados (lección y evidencia)
/// inflan el contexto del cliente y eran lo que convertía un listado en una bomba de contexto.
/// Con `detallado` se incluyen. Misma filosofía que el render escalonado de `recall`: el coste es
/// el transporte, no el cálculo.
///
/// `visibility` y `type` llevan los MISMOS valores por defecto que la base de datos lee con
/// `COALESCE` (ausente o nulo: `private`, la visibilidad cerrada por defecto de la colmena, y
/// `memory`); el panel local los pinta como insignia y filtra por ellos sin volver a consultar.
///
/// # Errors
///
/// [`ErrorListado`] si un campo de fecha de la fila falta, no es numérico o cae fuera del rango de
/// `Date`.
pub fn proyectar_fila_de_listado(fila: &Valor, detallado: bool) -> Result<Valor, ErrorListado> {
    let mut o = Objeto::new();
    for campo in ["id", "topic", "sector", "project_scope", "trigger"] {
        copiar(&mut o, fila, campo);
    }
    let con_defecto = |campo: &str, defecto: &str| -> Valor {
        match fila.campo(campo) {
            Some(Valor::Texto(t)) if !t.is_empty() => Valor::Texto(t.clone()),
            // `m.visibility || 'private'`: cualquier valor «falso» cae al defecto; uno
            // verdadero que no sea texto viajaría tal cual.
            Some(v) if crate::compat_js::es_verdadero_js(v) => v.clone(),
            _ => Valor::Texto(defecto.to_string()),
        }
    };
    o.insertar("visibility", con_defecto("visibility", "private"));
    o.insertar("type", con_defecto("type", "memory"));
    o.insertar(
        "created_at_iso",
        Valor::Texto(fecha_iso(fila, "created_at")?),
    );
    o.insertar(
        "updated_at_iso",
        Valor::Texto(fecha_iso(fila, "updated_at")?),
    );
    copiar(&mut o, fila, "superseded_by");
    let superado_en = match fila.campo("superseded_at") {
        Some(v) if crate::compat_js::es_verdadero_js(v) => {
            Valor::Texto(fecha_iso(fila, "superseded_at")?)
        }
        _ => Valor::Nulo,
    };
    o.insertar("superseded_at_iso", superado_en);
    if detallado {
        for campo in ["lesson", "evidence", "source_path", "supersede_reason"] {
            copiar(&mut o, fila, campo);
        }
    }
    Ok(Valor::Objeto(o))
}

/// Construye la respuesta canónica de `list_memories` a partir de los argumentos crudos de
/// CUALQUIER transporte. FUENTE ÚNICA: normaliza los argumentos (desenvuelve `options`), fija el
/// límite por defecto, consulta el corpus mediante `listar` y proyecta cada fila (compacta por
/// defecto, completa con `verbose`).
///
/// Los filtros de colmena y tipo (`visibility`, `type`) se pasan tal cual a `listar`, que los
/// aplica con `COALESCE` para que una base sin valor en la columna se lea con su valor cerrado por
/// defecto (`private`, `memory`).
///
/// `listar` puede fallar (la consulta al corpus lanza en Node y el despacho lo convierte en
/// `Error en tool list_memories: …`): su error se propaga tal cual, y el de la proyección se
/// convierte al mismo tipo.
///
/// # Errors
/// El de `listar`, o [`ErrorListado::FechaInvalida`] si una fila trae una fecha que no es un
/// instante válido.
pub fn construir_respuesta_de_listado<F, E>(args_crudos: &Valor, listar: F) -> Result<Valor, E>
where
    F: FnOnce(&Objeto) -> Result<Vec<Valor>, E>,
    E: From<ErrorListado>,
{
    let a = normalizar_argumentos_de_listado(args_crudos);
    let detallado = a.campo("verbose") == Some(&Valor::Booleano(true));
    let mut filtros = Objeto::new();
    for campo in ["sector", "topic", "project_scope", "visibility", "type"] {
        copiar(&mut filtros, &a, campo);
    }
    // Límite de inspección BAJO: esta superficie NO es fuente de contexto.
    filtros.insertar(
        "limit",
        a.campo("limit")
            .cloned()
            .unwrap_or(Valor::Numero(LIMITE_PREDETERMINADO)),
    );
    for campo in ["offset", "include_superseded", "only_superseded"] {
        copiar(&mut filtros, &a, campo);
    }
    let incluir_superados = filtros.obtener("include_superseded") == Some(&Valor::Booleano(true));
    let solo_superados = filtros.obtener("only_superseded") == Some(&Valor::Booleano(true));
    let memorias: Vec<Valor> = listar(&filtros)?
        .iter()
        .map(|m| proyectar_fila_de_listado(m, detallado))
        .collect::<Result<_, _>>()?;
    let mut o = Objeto::new();
    o.insertar("count", Valor::Numero(memorias.len() as f64));
    o.insertar("verbose", Valor::Booleano(detallado));
    o.insertar("include_superseded", Valor::Booleano(incluir_superados));
    o.insertar("only_superseded", Valor::Booleano(solo_superados));
    o.insertar("memories", Valor::Lista(memorias));
    Ok(Valor::Objeto(o))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn desenvuelve_options_y_la_raiz_manda() {
        let a = leer(r#"{"limit":3,"options":{"limit":9,"topic":"t"}}"#).unwrap();
        let n = normalizar_argumentos_de_listado(&a);
        assert_eq!(n.campo("limit"), Some(&Valor::Numero(3.0)));
        assert_eq!(n.campo("topic"), Some(&Valor::Texto("t".into())));
        let vacio = normalizar_argumentos_de_listado(&Valor::Nulo);
        assert!(vacio.como_objeto().is_some_and(Objeto::is_empty));
    }

    #[test]
    fn la_fila_compacta_lleva_los_valores_por_defecto() {
        let fila = leer(r#"{"id":1,"trigger":"t","created_at":0,"updated_at":86400000}"#).unwrap();
        let p = proyectar_fila_de_listado(&fila, false).unwrap();
        assert_eq!(p.campo("visibility"), Some(&Valor::Texto("private".into())));
        assert_eq!(p.campo("type"), Some(&Valor::Texto("memory".into())));
        assert_eq!(
            p.campo("created_at_iso"),
            Some(&Valor::Texto("1970-01-01T00:00:00.000Z".into()))
        );
        assert_eq!(p.campo("superseded_at_iso"), Some(&Valor::Nulo));
        assert!(p.campo("lesson").is_none());
    }
}
