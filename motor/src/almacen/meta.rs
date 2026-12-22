//! `corpus_meta`: pares clave/valor POR CORPUS (perfil del embebedor sellado, fórmula de riqueza,
//! dial de profundidad autorregulado, descartes de la cosecha). Porte de `getMeta`, `setMeta`,
//! `sealEmbedderProfile` y `ensureEmbedderProfile` de `db.js:183-262`.
//!
//! Por qué vive aquí y no repartido: antes de este módulo el esquema (`arreglos.rs`, sello de la
//! riqueza) y la migración de vectores (`vectores.rs`, comparación del perfil) tenían cada uno su
//! propia constante `SELECT value FROM corpus_meta`. Una sola lectura y una sola escritura evitan
//! que dos sentencias del mismo dominio diverjan (p. ej. en cómo tratan un `value` NULL, que aquí
//! equivale a «sin sello», como `getMeta` de Node).
//!
//! Dos niveles: `leer_en` y `fijar_en` trabajan sobre la conexión porque el esquema las necesita
//! antes de que exista un [`Almacen`](super::Almacen); [`leer`] y [`fijar`] son la puerta de las
//! operaciones normales.
//!
//! Puerta pública: [`leer`], [`fijar`], [`borrar`], [`sellar_perfil`], [`asegurar_perfil`],
//! [`texto_de_incompatibilidad`] y las crate-locales
//! `leer_en`, `fijar_en` y `diferencias_de_perfil`.

use super::esquema::PerfilEmbebedor;
use super::sqlite::Conexion;
use super::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;

/// `getMeta` (`db.js:206`). Es la misma que `Retrieval.readPersistedAutoDepthAlpha`,
/// `health` y el resto de lecturas puntuales de Node.
const LEER: &str = "SELECT value FROM corpus_meta WHERE key = ?1";
/// `setMeta` / `sealEmbedderProfile` / `ensureEmbedderProfile` (`db.js:192`, `:222`, `:254`) y el
/// sello de `hook-runners.js:705`: upsert idempotente.
const FIJAR: &str = "INSERT INTO corpus_meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value";

const BORRAR: &str = "DELETE FROM corpus_meta WHERE key = ?1";

/// Valor de `clave`, o `None` si no existe o es NULL (`getMeta` no distingue las dos cosas).
pub(crate) fn leer_en(c: &Conexion, clave: &str) -> Result<Option<String>, ErrorAlmacen> {
    Ok(c.preparar(LEER)?
        .una(&[&clave], |f| {
            f.opcional(0, |f, i| f.texto(i).map(str::to_owned))
        })?
        .flatten())
}

/// Upsert de `clave`. El llamador decide la transacción.
pub(crate) fn fijar_en(c: &Conexion, clave: &str, valor: &str) -> Result<(), ErrorAlmacen> {
    c.preparar(FIJAR)?.ejecutar(&[&clave, &valor])?;
    Ok(())
}

/// Lee un valor de `corpus_meta` (`getMeta`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn leer(l: &Lectura<'_>, clave: &str) -> Result<Option<String>, ErrorAlmacen> {
    leer_en(l.conexion(), clave)
}

/// Escribe un valor de `corpus_meta` (`setMeta`; Node hace `String(value)`, aquí el llamador pasa
/// ya el texto).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn fijar(t: &mut Transaccion<'_>, clave: &str, valor: &str) -> Result<(), ErrorAlmacen> {
    fijar_en(t.conexion(), clave, valor)
}

/// Quita `clave` de `corpus_meta`; si no está, no hace nada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn borrar(t: &mut Transaccion<'_>, clave: &str) -> Result<(), ErrorAlmacen> {
    t.conexion().preparar(BORRAR)?.ejecutar(&[&clave])?;
    Ok(())
}

/// El `embedder_id` que la Colmena anuncia (`#deriveEmbedderId` de `hive-node.js`):
/// `"{backend}:{modelo}:{dimensión}"` leído del SELLO del corpus, no del entorno. Lo que importa
/// para emparejar nodos es el espacio vectorial GUARDADO, y el sello es su único dueño. Una clave
/// sin sellar cuenta como texto vacío (como `?? ''` de Node), de modo que un corpus aún sin sellar
/// da `::`.
///
/// # Errors
/// [`ErrorAlmacen`] si falla la lectura.
pub fn id_de_embebedor(l: &Lectura<'_>) -> Result<String, ErrorAlmacen> {
    let parte = |clave: &str| leer(l, clave).map(Option::unwrap_or_default);
    Ok(format!(
        "{}:{}:{}",
        parte("embed_backend")?,
        parte("embed_model")?,
        parte("embed_dim")?
    ))
}

/// Las cuatro claves del perfil con sus valores activos (`activeEmbedderProfile`, `db.js:163`).
fn claves_de_perfil(perfil: &PerfilEmbebedor) -> [(&'static str, String); 4] {
    [
        ("embed_backend", perfil.backend.to_owned()),
        ("embed_model", perfil.modelo.to_string()),
        ("embed_dtype", perfil.dtype.to_owned()),
        ("embed_dim", perfil.dimension.to_string()),
    ]
}

/// El aviso de `ensureEmbedderProfile` (`db.js:267`) con las diferencias que lo causan: el MISMO
/// texto sirve de aviso al abrir y de mensaje del error con `ENGRAM_EMBEDDER_STRICT`, así que su
/// único dueño es este módulo. Cambia solo el remedio: `npm run reindex` es aquí
/// `engram almacen reindexar` (D-574).
pub fn texto_de_incompatibilidad(diferencias: &[String]) -> String {
    format!(
        "[engram] ⚠️ PERFIL DE EMBEBEDOR INCOMPATIBLE con el corpus:\n  {}\n  El recall con un embebedor distinto al del corpus es silenciosamente corrupto. Reindexa (engram almacen reindexar) o restaura el perfil correcto.",
        diferencias.join("\n  ")
    )
}

/// Diferencias entre el perfil sellado y el de este ejecutable, con el texto de Node
/// (`ensureEmbedderProfile`, `db.js:272`). Una clave sin sellar (o NULL) no es diferencia: Node
/// la sella en su primera apertura asumiendo el perfil activo, y aquí no hay nada que comparar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn diferencias_de_perfil(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
) -> Result<Vec<String>, ErrorAlmacen> {
    let mut diferencias = Vec::new();
    for (clave, activo) in claves_de_perfil(perfil) {
        if let Some(v) = leer_en(c, clave)?.filter(|v| *v != activo) {
            diferencias.push(format!("{clave}: corpus={v} vs activo={activo}"));
        }
    }
    Ok(diferencias)
}

/// Sobrescribe el perfil sellado con el activo (`sealEmbedderProfile`): lo llama el reindexado
/// tras reembeber, cuando el corpus pasa legítimamente a otro espacio de vectores. En la misma
/// transacción retira las `vec0` que quedaran declaradas (D-734, ver
/// `esquema::retirar_vec0_sustituidas`): sellar sin retirarlas las haría pasar por compatibles.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite o la retirada de las `vec0`.
pub fn sellar_perfil(
    t: &mut Transaccion<'_>,
    perfil: &PerfilEmbebedor,
) -> Result<(), ErrorAlmacen> {
    for (clave, valor) in claves_de_perfil(perfil) {
        fijar_en(t.conexion(), clave, &valor)?;
    }
    // Con el sello nuevo, las `vec0` conservadas de otro embebedor parecerían compatibles y la
    // siguiente apertura las absorbería encima de los vectores nuevos (D-734): se retiran aquí.
    super::esquema::retirar_vec0_sustituidas(t.conexion())?;
    Ok(())
}

/// `ensureEmbedderProfile`: sella las claves que falten (o sean NULL) con el perfil activo y
/// devuelve las que ya estaban selladas con otro valor, con el texto de Node. Avisar o negarse
/// (`ENGRAM_EMBEDDER_STRICT`) es decisión del llamador.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o el sellado en SQLite.
pub fn asegurar_perfil(
    t: &mut Transaccion<'_>,
    perfil: &PerfilEmbebedor,
) -> Result<Vec<String>, ErrorAlmacen> {
    let mut diferencias = Vec::new();
    for (clave, activo) in claves_de_perfil(perfil) {
        match leer_en(t.conexion(), clave)? {
            None => fijar_en(t.conexion(), clave, &activo)?,
            Some(v) if v != activo => {
                diferencias.push(format!("{clave}: corpus={v} vs activo={activo}"));
            }
            Some(_) => {}
        }
    }
    Ok(diferencias)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};

    fn almacen(c: &Carpeta) -> Almacen {
        Almacen::abrir(Opciones {
            ruta: c.fichero("m.db"),
            perfil: PERFIL_POR_DEFECTO,
            estricto: false,
            sincronizacion: Sincronizacion::Normal,
            modo: ModoAlmacen::Demonio,
            reloj: || 1_780_000_000_000,
        })
        .unwrap()
        .0
    }

    #[test]
    fn leer_y_fijar_son_un_upsert_y_un_valor_nulo_cuenta_como_ausente() {
        let c = Carpeta::nueva();
        let mut a = almacen(&c);
        assert_eq!(a.leer(|l| leer(l, "k")).unwrap(), None);
        a.escribir(|t| fijar(t, "k", "uno")).unwrap();
        a.escribir(|t| fijar(t, "k", "dos")).unwrap();
        assert_eq!(a.leer(|l| leer(l, "k")).unwrap(), Some("dos".into()));
        a.escribir(|t| {
            t.conexion()
                .preparar("INSERT INTO corpus_meta(key, value) VALUES ('nulo', NULL)")?
                .ejecutar(&[])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(a.leer(|l| leer(l, "nulo")).unwrap(), None);
    }

    #[test]
    fn el_id_de_embebedor_sale_del_sello_y_lo_sin_sellar_es_vacio() {
        let c = Carpeta::nueva();
        let mut a = almacen(&c);
        a.escribir(|t| {
            t.conexion()
                .preparar("DELETE FROM corpus_meta WHERE key LIKE 'embed_%'")?
                .ejecutar(&[])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(a.leer(id_de_embebedor).unwrap(), "::");
        a.escribir(|t| sellar_perfil(t, &PERFIL_POR_DEFECTO))
            .unwrap();
        let id = a.leer(id_de_embebedor).unwrap();
        assert_eq!(
            id,
            format!(
                "{}:{}:{}",
                PERFIL_POR_DEFECTO.backend, PERFIL_POR_DEFECTO.modelo, PERFIL_POR_DEFECTO.dimension
            )
        );
    }

    #[test]
    fn asegurar_sella_lo_que_falta_y_avisa_de_lo_distinto() {
        let c = Carpeta::nueva();
        let mut a = almacen(&c);
        a.escribir(|t| {
            fijar(t, "embed_backend", "otro")?;
            let dif = asegurar_perfil(t, &PERFIL_POR_DEFECTO)?;
            assert_eq!(dif, vec!["embed_backend: corpus=otro vs activo=qwen-gguf"]);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            a.leer(|l| leer(l, "embed_dtype")).unwrap(),
            Some("gguf-q8".into())
        );
        // El sello distinto no se pisa; `sellar_perfil` sí lo reescribe.
        assert_eq!(
            a.leer(|l| leer(l, "embed_backend")).unwrap(),
            Some("otro".into())
        );
        a.escribir(|t| sellar_perfil(t, &PERFIL_POR_DEFECTO))
            .unwrap();
        assert_eq!(
            a.leer(|l| leer(l, "embed_backend")).unwrap(),
            Some("qwen-gguf".into())
        );
        let dif = a
            .escribir(|t| asegurar_perfil(t, &PERFIL_POR_DEFECTO))
            .unwrap();
        assert!(dif.is_empty());
    }
}
