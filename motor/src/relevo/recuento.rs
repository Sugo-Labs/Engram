//! Cuántas memorias de la 4.x NO están en la instalación nueva. Dueño único de esa cuenta y de SOLO
//! LECTURA sobre las dos bases: el origen se lee con la política de [`super::base`] (sin tocar ni un
//! byte de la carpeta de Node) y el destino se abre en solo lectura en su sitio.
//!
//! Lo usan el plan del relevo (una instalación nueva que ya tiene memorias no se toca: si a la 4.x
//! le quedan memorias que no están en ella, el relevo se detiene) y el sello del traslado
//! ([`super::sello`]), que lo responde después a quien lo pregunte.
//!
//! Clave: una memoria del origen ESTÁ en el destino si el destino tiene una fila con su mismo
//! `content_hash` O con su misma identidad (`id` y `created_at`).
//! - `content_hash` es estable entre la 4.x y la 5.0: la misma fórmula (SHA-256 de trigger, separador
//!   y lesson, `almacen::memorias::hash_de_contenido`) y la migración del esquema no lo reescribe.
//!   Es lo que reconoce el mismo contenido aunque los `id` difieran (una 5.0 instalada sin trasladar
//!   numera desde 1 como la 4.x).
//! - La identidad cubre lo que la 5.0 EDITA después de la copia (corregir una memoria, pisar un
//!   handoff), que cambia su hash pero conserva `id` y `created_at`. Dos altas distintas con el mismo
//!   `id` en cada lado (una en la 4.x y otra en la 5.0 tras la copia) no la comparten: su
//!   `created_at` difiere. Contrapartida asumida: lo que la 4.x edite después de la copia cuenta como
//!   presente (la memoria está, en su versión anterior).
//! - Con `desde_ms` (el instante anterior a la copia, que guarda el sello) solo se cuentan las del
//!   origen creadas desde entonces: lo que la 5.0 BORRA después de la copia no debe aparecer como
//!   «sin trasladar» para siempre. Sin sello (una 5.0 instalada sin trasladar) se cuentan todas.
//!
//! Sin sello, [`origen_como_al_copiar`] da la cuenta exacta cuando el origen no ha cambiado desde la
//! copia (huella de `memories` anotada por la migración del destino).
//!
//! Puerta pública: [`contar`], [`Recuento`], [`origen_como_al_copiar`].

use super::base;
use super::error::ErrorRelevo;
use crate::almacen::esquema::huella::huella_tabla;
use crate::almacen::esquema::huella_antes_de_migrar;
use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use std::collections::HashSet;
use std::path::Path;

/// Hash e identidad de cada memoria. `created_at` se normaliza a entero (la 4.x pudo guardar reales)
/// y los nulos se leen como vacío o cero para que una fila rara no tumbe la cuenta.
const FILAS: &str =
    "SELECT COALESCE(content_hash, ''), id, COALESCE(CAST(created_at AS INTEGER), 0) FROM memories";

/// Una memoria tal como la compara la cuenta.
struct Fila {
    hash: String,
    id: i64,
    creada: i64,
}

/// Qué tipos de fila entran en una cifra de [`Recuento::en_destino`] o de [`base::contar_registros`]:
/// TODAS las de `memories`. La validación posterior (`doctor`, vía las estadísticas del almacén)
/// cuenta otra cosa (deja fuera pendientes y traspasos de sesión), así que las dos cifras difieren
/// y la del relevo no puede llamarse «memorias» a secas.
pub const TIPOS_DE_REGISTRO: &str = "memorias, preferencias, pendientes y traspasos de sesión";

/// Cómo se dice al usuario una cifra que cuenta todas las filas de la base (con su singular).
pub fn registros(n: u64) -> String {
    let unidad = if n == 1 { "registro" } else { "registros" };
    format!("{n} {unidad} en total: {TIPOS_DE_REGISTRO}")
}

/// El resultado de [`contar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recuento {
    /// Filas de `memories` en el destino (todas: memorias, preferencias, pendientes y traspasos de
    /// sesión). Se dice con [`registros`].
    pub en_destino: u64,
    /// Filas del origen que no están en el destino (con `desde_ms`, solo las creadas desde entonces).
    pub sin_trasladar: u64,
}

/// Cuenta las memorias de la base de origen `origen` que no están en `destino` (ver la cabecera).
/// `cuaderno` es una ruta temporal propia, en el volumen del destino, para la lectura del origen
/// por copia de bytes. Un origen sin base cuenta cero; un destino sin base, todas.
///
/// # Errors
/// Los de [`base::leer_origen`] si el origen no se puede leer, y [`ErrorRelevo::Destino`] si el
/// destino no es una base de Engram legible.
pub fn contar(
    origen: &Path,
    destino: &Path,
    cuaderno: &Path,
    desde_ms: Option<i64>,
) -> Result<Recuento, ErrorRelevo> {
    // El destino primero: si no se puede leer, copiar el origen al cuaderno sería trabajo perdido.
    let del_destino = if base::tiene_contenido(destino) {
        let c = Conexion::abrir(destino, ModoApertura::SoloLectura, Sincronizacion::Completa)
            .map_err(|e| destino_ilegible(destino, &e))?;
        filas(&c).map_err(|e| destino_ilegible(destino, &e))?
    } else {
        Vec::new()
    };
    let en_destino = del_destino.len() as u64;
    let hashes: HashSet<&str> = del_destino.iter().map(|f| f.hash.as_str()).collect();
    let identidades: HashSet<(i64, i64)> = del_destino.iter().map(|f| (f.id, f.creada)).collect();
    let del_origen = base::leer_origen(origen, cuaderno, |c| {
        filas(c).map_err(|e| ErrorRelevo::Base {
            detalle: e.to_string(),
        })
    })?
    .unwrap_or_default();
    let sin_trasladar = del_origen
        .iter()
        .filter(|f| desde_ms.is_none_or(|d| f.creada >= d))
        .filter(|f| !hashes.contains(f.hash.as_str()) && !identidades.contains(&(f.id, f.creada)))
        .count() as u64;
    Ok(Recuento {
        en_destino,
        sin_trasladar,
    })
}

/// ¿Siguen las memorias del origen EXACTAMENTE como cuando se copiaron a `destino`? Para un destino
/// sin sello que viene de un relevo anterior: la migración de su primera apertura anotó la huella
/// de `memories` de la copia ANTES de migrarla (`almacen::esquema::huella_antes_de_migrar`), que es
/// la del origen en el instante de la copia; se compara con la del origen hoy, calculada por el
/// mismo dueño (`almacen::esquema::huella::huella_tabla`) y leída en solo lectura. Si coinciden, a
/// la 4.x no le queda nada: lo que falte en el destino se borró allí (visto en real: una pendiente
/// cumplida contaba como «sin trasladar»). Cualquier duda (sin informe, otra base, error) es `false`
/// y manda la regla de [`contar`].
pub fn origen_como_al_copiar(origen: &Path, destino: &Path, cuaderno: &Path) -> bool {
    let Some(anotada) = huella_antes_de_migrar(destino, "memories") else {
        return false;
    };
    base::leer_origen(origen, cuaderno, |c| {
        huella_tabla(c, "memories").map_err(|e| ErrorRelevo::Base {
            detalle: e.to_string(),
        })
    })
    .ok()
    .flatten()
    .is_some_and(|hoy| hoy == anotada)
}

fn filas(c: &Conexion) -> Result<Vec<Fila>, crate::error::ErrorSqlite> {
    c.preparar(FILAS)?.filas(&[], |f| {
        Ok(Fila {
            hash: f.texto(0)?.to_string(),
            id: f.entero(1)?,
            creada: f.entero(2)?,
        })
    })
}

fn destino_ilegible(destino: &Path, e: &dyn std::fmt::Display) -> ErrorRelevo {
    ErrorRelevo::Destino {
        motivo: format!(
            "no se puede leer la base de la instalación nueva ({}): {e}",
            destino.display()
        ),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::base::pruebas::base_de_node;

    fn alta(ruta: &Path, id: i64, hash: &str, creada: i64) {
        Conexion::abrir(ruta, ModoApertura::LecturaEscritura, Sincronizacion::Normal)
            .unwrap()
            .preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 't', 'l', ?2, ?3, ?3, NULL)")
            .unwrap()
            .ejecutar(&[&id, &hash, &creada])
            .unwrap();
    }

    fn cambiar_hash(ruta: &Path, id: i64, hash: &str) {
        Conexion::abrir(ruta, ModoApertura::LecturaEscritura, Sincronizacion::Normal)
            .unwrap()
            .preparar("UPDATE memories SET content_hash = ?1 WHERE id = ?2")
            .unwrap()
            .ejecutar(&[&hash, &id])
            .unwrap();
    }

    fn rutas(c: &Carpeta) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let (o, d) = (c.fichero("nodo"), c.fichero("nueva"));
        std::fs::create_dir_all(&o).unwrap();
        std::fs::create_dir_all(&d).unwrap();
        (
            o.join("memories.db"),
            d.join("memories.db"),
            d.join("cuaderno.db"),
        )
    }

    #[test]
    fn cuenta_lo_que_falta_por_hash_o_identidad_sin_tocar_el_origen() {
        let c = Carpeta::nueva();
        let (o, d, cu) = rutas(&c);
        // Origen: h1..h4 con id 1..4 y creada 0.
        base_de_node(&o, 4);
        // Destino: la copia (h1, h2), h3 editada en la 5.0 (otro hash, misma identidad) y un alta
        // propia de la 5.0 con el id 4 que en el origen es otra memoria.
        base_de_node(&d, 3);
        cambiar_hash(&d, 3, "h3-editada");
        alta(&d, 4, "propia", 99);
        let bytes = std::fs::read(&o).unwrap();
        let r = contar(&o, &d, &cu, None).unwrap();
        assert_eq!(
            r,
            Recuento {
                en_destino: 4,
                sin_trasladar: 1
            },
            "solo h4 falta: la editada conserva su identidad y la propia no tapa la h4"
        );
        assert_eq!(std::fs::read(&o).unwrap(), bytes, "el origen no cambia");
        assert!(!cu.exists(), "el cuaderno se borra");
    }

    #[test]
    fn con_instante_de_copia_solo_cuenta_lo_creado_desde_entonces() {
        let c = Carpeta::nueva();
        let (o, d, cu) = rutas(&c);
        base_de_node(&o, 3);
        alta(&o, 10, "nueva-en-la-4x", 5_000);
        // El destino perdió h2 (borrada en la 5.0 tras la copia): con instante no cuenta.
        base_de_node(&d, 1);
        alta(&d, 3, "h3", 0);
        assert_eq!(contar(&o, &d, &cu, None).unwrap().sin_trasladar, 2);
        assert_eq!(contar(&o, &d, &cu, Some(1_000)).unwrap().sin_trasladar, 1);
    }

    #[test]
    fn sin_base_de_origen_no_falta_nada_y_sin_destino_faltan_todas() {
        let c = Carpeta::nueva();
        let (o, d, cu) = rutas(&c);
        base_de_node(&d, 2);
        assert_eq!(
            contar(&o, &d, &cu, None).unwrap(),
            Recuento {
                en_destino: 2,
                sin_trasladar: 0
            }
        );
        base_de_node(&o, 3);
        std::fs::remove_file(&d).unwrap();
        assert_eq!(contar(&o, &d, &cu, None).unwrap().sin_trasladar, 3);
    }

    #[test]
    fn un_destino_ilegible_es_un_error_del_destino() {
        let c = Carpeta::nueva();
        let (o, d, cu) = rutas(&c);
        base_de_node(&o, 1);
        std::fs::write(&d, "esto no es sqlite ".repeat(40)).unwrap();
        assert!(matches!(
            contar(&o, &d, &cu, None),
            Err(ErrorRelevo::Destino { .. })
        ));
    }
}
