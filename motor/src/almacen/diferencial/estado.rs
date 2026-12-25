//! ESTADO de una base tal como lo compara el arnés: qué hay en cada tabla de datos y en cada
//! espacio vectorial, sin guardar los datos (el fichero de referencia pesa lo que pesan las
//! huellas) pero con la precisión justa para señalar QUÉ cambió.
//!
//! Qué lo compone (el MISMO formato que escribe `capturarEstado` de `comun_guion.mjs`):
//! - `tablas`: recuento y SHA-256 por tabla de datos, con la codificación de `esquema/huella.rs`
//!   (incluye el `rowid`, así que un orden distinto de filas se ve);
//! - `secuencias`: contadores de `AUTOINCREMENT` (un contador distinto reutilizaría ids);
//! - `vectores`: por espacio y por id, los 16 primeros hex del SHA-256 de los bytes del vector.
//!   Es lo que permite decir «el vector del id 5 difiere en un bit» o «falta el del id 12» y, a
//!   la vez, reconocer la divergencia DA-3 por id;
//! - `huerfanos`: ids con vector y sin fila en `memories`. En Node existen (F-1: `deleteMemory`
//!   no borra el vector de la lesson); en Rust la cascada del esquema los impide.
//!
//! En el fichero de referencia el estado completo es el INICIAL; cada paso trae solo lo que
//! cambió respecto al anterior ([`Estado::aplicar_delta`]), que es lo que mantiene el fichero
//! pequeño.

use std::collections::{BTreeMap, BTreeSet};

use super::{entero, ErrorArnes};
use crate::almacen::esquema::huella::{codificar_fila, huellas_de_tablas, secuencias};
use crate::almacen::esquema::{capas, trafico_colmena, vida_pendientes, Espacio};
use crate::almacen::sqlite::Conexion;
use crate::cifra::{hex_codificar, sha256, Sha256};
use crate::error::ErrorAlmacen;
use crate::json::Valor as Json;

/// Hex que se guardan del SHA-256 de un vector (64 bits: de sobra para distinguir un bit).
const HEX_DE_VECTOR: usize = 16;

/// Huella de `memories` con la codificación de `esquema/huella.rs` pero SOLO sobre las columnas que
/// Node conoce (MIG-3): las de la migración 3 se añaden al final con `ALTER`, así que el resto, en
/// el mismo orden, es exactamente lo que hashea Node. Sin esto, dos columnas nuevas cambiarían la
/// huella de cada paso y taparían cualquier divergencia real de la tabla.
pub(super) fn huella_de_memories_como_node(c: &Conexion) -> Result<(u64, String), ErrorAlmacen> {
    let columnas: Vec<String> = c
        .preparar("SELECT name FROM pragma_table_info('memories')")?
        .filas(&[], |f| f.texto(0).map(str::to_owned))?
        .into_iter()
        .filter(|n| !capas::NOMBRES_DE_COLUMNAS.contains(&n.as_str()))
        .collect();
    // Los nombres salen de la propia base (no de un tercero) y se entrecomillan.
    let lista = columnas
        .iter()
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("SELECT rowid, {lista} FROM memories ORDER BY rowid");
    let mut h = Sha256::new();
    let filas = c
        .preparar_sin_cache(&sql)?
        .filas(&[], |f| codificar_fila(f, &mut h))?
        .len() as u64;
    Ok((filas, hex_codificar(&h.finalizar())))
}
const VECTORES_TRIGGER: &str =
    "SELECT memory_id, embedding FROM memory_vectors_trigger ORDER BY memory_id";
const VECTORES_LESSON: &str =
    "SELECT memory_id, embedding FROM memory_vectors_lesson ORDER BY memory_id";
/// ¿Hay alguna memoria activa sin vector de trigger? (Candidata que hace fallar la reflexión de
/// Node; ver DA-12 del catálogo.)
const ACTIVAS_SIN_VECTOR: &str = "SELECT EXISTS (SELECT 1 FROM memories m WHERE m.superseded_by IS NULL AND NOT EXISTS (SELECT 1 FROM memory_vectors_trigger v WHERE v.memory_id = m.id))";
// Un LEFT JOIN y no `NOT IN`: es el recuento honesto de vectores sin memoria aunque la cascada
// del esquema los impida, que es justo lo que la prueba debe poder ver si alguien la rompe.
const HUERFANOS_TRIGGER: &str = "SELECT v.memory_id FROM memory_vectors_trigger v LEFT JOIN memories m ON m.id = v.memory_id WHERE m.id IS NULL ORDER BY v.memory_id";
const HUERFANOS_LESSON: &str = "SELECT v.memory_id FROM memory_vectors_lesson v LEFT JOIN memories m ON m.id = v.memory_id WHERE m.id IS NULL ORDER BY v.memory_id";

/// ¿Hay alguna memoria activa sin vector de trigger?
pub(super) fn hay_activas_sin_vector(c: &Conexion) -> Result<bool, ErrorAlmacen> {
    Ok(c.preparar(ACTIVAS_SIN_VECTOR)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0)
        != 0)
}

/// Índice de un espacio en las matrices de [`Estado`] (el orden de [`Espacio::TODOS`]).
pub(crate) fn indice(e: Espacio) -> usize {
    match e {
        Espacio::Trigger => 0,
        Espacio::Lesson => 1,
    }
}

/// Espacio de un nombre del fichero de referencia.
fn espacio_de(nombre: &str) -> Option<Espacio> {
    Espacio::TODOS.into_iter().find(|e| e.etiqueta() == nombre)
}

/// Estado de una base (ver la cabecera del módulo).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Estado {
    /// Tabla de datos -> (filas, huella hex).
    pub tablas: BTreeMap<String, (u64, String)>,
    /// Tabla -> valor de `sqlite_sequence`.
    pub secuencias: BTreeMap<String, i64>,
    /// Por espacio: id -> huella corta del vector.
    pub vectores: [BTreeMap<i64, String>; 2],
    /// Por espacio: ids con vector y sin memoria.
    pub huerfanos: [BTreeSet<i64>; 2],
}

/// Una diferencia entre el estado de Node y el de Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Diferencia {
    /// Una tabla de datos: recuento y huella.
    Tabla {
        tabla: String,
        node: Option<(u64, String)>,
        rust: Option<(u64, String)>,
    },
    /// Un contador de `AUTOINCREMENT`.
    Secuencia {
        tabla: String,
        node: Option<i64>,
        rust: Option<i64>,
    },
    /// El vector de un id en un espacio.
    Vector {
        espacio: Espacio,
        id: i64,
        node: Option<String>,
        rust: Option<String>,
    },
}

/// Identidad de lo que difiere, para seguirlo de un paso al siguiente.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Clave {
    Tabla(String),
    Secuencia(String),
    Vector(usize, i64),
}

impl Diferencia {
    /// Qué es lo que difiere.
    pub(crate) fn clave(&self) -> Clave {
        match self {
            Diferencia::Tabla { tabla, .. } => Clave::Tabla(tabla.clone()),
            Diferencia::Secuencia { tabla, .. } => Clave::Secuencia(tabla.clone()),
            Diferencia::Vector { espacio, id, .. } => Clave::Vector(indice(*espacio), *id),
        }
    }

    /// Texto para un informe.
    pub(crate) fn describir(&self) -> String {
        match self {
            Diferencia::Tabla { tabla, node, rust } => {
                format!("tabla {tabla}: Node {node:?}, Rust {rust:?}")
            }
            Diferencia::Secuencia { tabla, node, rust } => {
                format!("contador de {tabla}: Node {node:?}, Rust {rust:?}")
            }
            Diferencia::Vector {
                espacio,
                id,
                node,
                rust,
            } => format!(
                "vector {} del id {id}: Node {node:?}, Rust {rust:?}",
                espacio.etiqueta()
            ),
        }
    }
}

impl Estado {
    /// Captura el estado de una base ya migrada (con las tablas `memory_vectors_*`). Solo LEE.
    pub(crate) fn capturar(c: &Conexion) -> Result<Estado, ErrorAlmacen> {
        let mut e = Estado::default();
        // MIG-3: Node no tiene las tablas de las capas ni las dos columnas nuevas de `memories`; se
        // compara lo que Node conoce, exacto, y lo que añade la migración 3 lo cubren sus pruebas.
        // MIG-4: lo mismo con las dos tablas de la vida de los pendientes; MIG-5, con la del tráfico.
        for h in huellas_de_tablas(c)? {
            if capas::TABLAS.contains(&h.tabla)
                || vida_pendientes::TABLAS.contains(&h.tabla)
                || trafico_colmena::TABLAS.contains(&h.tabla)
            {
                continue;
            }
            let (filas, huella) = if h.tabla == "memories" {
                huella_de_memories_como_node(c)?
            } else {
                (h.filas, hex_codificar(&h.huella))
            };
            e.tablas.insert(h.tabla.to_owned(), (filas, huella));
        }
        e.secuencias = secuencias(c)?.into_iter().collect();
        for (esp, vectores, huerfanos) in [
            (Espacio::Trigger, VECTORES_TRIGGER, HUERFANOS_TRIGGER),
            (Espacio::Lesson, VECTORES_LESSON, HUERFANOS_LESSON),
        ] {
            let filas = c.preparar(vectores)?.filas(&[], |f| {
                let h = hex_codificar(&sha256(f.bytes(1)?));
                Ok((f.entero(0)?, h[..HEX_DE_VECTOR].to_owned()))
            })?;
            e.vectores[indice(esp)] = filas.into_iter().collect();
            e.huerfanos[indice(esp)] = c
                .preparar(huerfanos)?
                .filas(&[], |f| f.entero(0))?
                .into_iter()
                .collect();
        }
        Ok(e)
    }

    /// Captura el estado de un almacén abierto (para arneses de fuera del almacén, que no ven su
    /// conexión). Solo LEE.
    pub(crate) fn de_almacen(a: &crate::almacen::Almacen) -> Result<Estado, ErrorAlmacen> {
        Estado::capturar(&a.conexion)
    }

    /// Estado COMPLETO de su JSON (el `inicial` de una base).
    pub(crate) fn de_json(j: &Json) -> Result<Estado, ErrorArnes> {
        let mut e = Estado::default();
        e.aplicar_delta(j)?;
        Ok(e)
    }

    /// Aplica un estado parcial (lo que cambió en un paso): lo que trae SUSTITUYE a lo anterior;
    /// lo que no trae queda como estaba.
    pub(crate) fn aplicar_delta(&mut self, d: &Json) -> Result<(), ErrorArnes> {
        if let Some(Json::Objeto(o)) = d.campo("tablas") {
            for (tabla, v) in o.iter() {
                let filas = entero(super::requerido(v, "filas")?, "filas")?;
                let huella = super::texto(v, "huella")?.to_owned();
                self.tablas.insert(tabla.to_owned(), (filas as u64, huella));
            }
        }
        if let Some(Json::Objeto(o)) = d.campo("secuencias") {
            for (tabla, v) in o.iter() {
                self.secuencias.insert(tabla.to_owned(), entero(v, tabla)?);
            }
        }
        if let Some(Json::Objeto(o)) = d.campo("vectores") {
            for (nombre, l) in o.iter() {
                let esp = espacio_de(nombre).ok_or_else(|| {
                    ErrorArnes::Formato(format!("espacio desconocido «{nombre}»"))
                })?;
                let mut mapa = BTreeMap::new();
                for par in l.como_lista().unwrap_or(&[]) {
                    let par = par.como_lista().unwrap_or(&[]);
                    let (id, h) = match par {
                        [id, h] => (entero(id, "id de vector")?, h.como_texto()),
                        _ => {
                            return Err(ErrorArnes::Formato("vector sin forma [id, huella]".into()))
                        }
                    };
                    mapa.insert(
                        id,
                        h.ok_or_else(|| ErrorArnes::Formato("huella de vector sin texto".into()))?
                            .to_owned(),
                    );
                }
                self.vectores[indice(esp)] = mapa;
            }
        }
        if let Some(Json::Objeto(o)) = d.campo("huerfanos") {
            for (nombre, l) in o.iter() {
                let esp = espacio_de(nombre).ok_or_else(|| {
                    ErrorArnes::Formato(format!("espacio desconocido «{nombre}»"))
                })?;
                let mut ids = BTreeSet::new();
                for id in l.como_lista().unwrap_or(&[]) {
                    ids.insert(entero(id, "id huérfano")?);
                }
                self.huerfanos[indice(esp)] = ids;
            }
        }
        // Un delta mal escrito (por ejemplo `tablas` como lista) sería ignorado en silencio y el
        // estado «no cambiaría»: se exige que lo que haya sea una lista o un objeto conocido.
        for (campo, valido) in [
            ("tablas", d.campo("tablas")),
            ("secuencias", d.campo("secuencias")),
            ("vectores", d.campo("vectores")),
            ("huerfanos", d.campo("huerfanos")),
        ] {
            if let Some(v) = valido {
                if !matches!(v, Json::Objeto(_)) {
                    return Err(ErrorArnes::Formato(format!(
                        "«{campo}» del estado no es un objeto"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Dos estados iguales en TODO lo que escribe el almacén (tablas, contadores y vectores).
    /// Los huérfanos se derivan de los vectores y las memorias, así que no cuentan aparte.
    pub(crate) fn mismos_datos(&self, otro: &Estado) -> bool {
        self.tablas == otro.tablas
            && self.secuencias == otro.secuencias
            && self.vectores == otro.vectores
    }
}

/// Todas las diferencias entre lo que guardó Node y lo que tiene Rust, en un orden estable
/// (tablas, contadores, vectores trigger y vectores lesson; por nombre o por id).
pub(crate) fn diferencias(node: &Estado, rust: &Estado) -> Vec<Diferencia> {
    let mut d = Vec::new();
    let tablas: BTreeSet<&String> = node.tablas.keys().chain(rust.tablas.keys()).collect();
    for t in tablas {
        let (n, r) = (node.tablas.get(t), rust.tablas.get(t));
        if n != r {
            d.push(Diferencia::Tabla {
                tabla: t.clone(),
                node: n.cloned(),
                rust: r.cloned(),
            });
        }
    }
    let secs: BTreeSet<&String> = node
        .secuencias
        .keys()
        .chain(rust.secuencias.keys())
        .collect();
    for t in secs {
        let (n, r) = (node.secuencias.get(t), rust.secuencias.get(t));
        if n != r {
            d.push(Diferencia::Secuencia {
                tabla: t.clone(),
                node: n.copied(),
                rust: r.copied(),
            });
        }
    }
    for esp in Espacio::TODOS {
        let (n, r) = (&node.vectores[indice(esp)], &rust.vectores[indice(esp)]);
        let ids: BTreeSet<&i64> = n.keys().chain(r.keys()).collect();
        for id in ids {
            let (vn, vr) = (n.get(id), r.get(id));
            if vn != vr {
                d.push(Diferencia::Vector {
                    espacio: esp,
                    id: *id,
                    node: vn.cloned(),
                    rust: vr.cloned(),
                });
            }
        }
    }
    d
}
