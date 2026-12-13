//! Reconstrucción de una base de SQLite desde el VOLCADO de una base de Node (`tests/datos/*_node.json`):
//! lo comparten las pruebas del almacén (`src/`) y las pruebas diferenciales de `motor/tests`, que ya no
//! lanzan Node para crear sus bases y las reconstruyen aquí desde el oráculo congelado.
//!
//! Solo se compila con `cargo test` o con la característica `volcados-de-pruebas` (que activa la
//! dev-dependencia de este crate sobre sí mismo para las pruebas de integración): el producto no
//! lleva nada de esto. Un pánico es el fallo de la prueba que lo pide.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

use std::path::Path;

use crate::almacen::esquema::fijar_version;
use crate::almacen::sqlite::{Conexion, Ligable, ModoApertura, Sincronizacion, Valor};
use crate::json::Valor as Json;

/// Abre una conexión de lectura y escritura con la durabilidad completa (la de producción).
pub fn abrir(ruta: &Path) -> Conexion {
    Conexion::abrir(
        ruta,
        ModoApertura::LecturaEscritura,
        Sincronizacion::Completa,
    )
    .unwrap()
}

/// Vector de prueba como función de una semilla: xorshift32 sin normalizar, componente
/// `(estado >> 8) / 2^23 - 1` (exacta en `f32`). Es la MISMA que `vectorDeSemilla` de
/// `gen_vec0.mjs`: los fixtures guardan semillas y no los 4 KiB de cada vector. Semilla negativa
/// = vector nulo.
pub fn vector_de_semilla(semilla: i64, dimension: usize) -> Vec<f32> {
    if semilla < 0 {
        return vec![0.0; dimension];
    }
    // Como `(semilla >>> 0) || 1` de JS: el cero es el único estado fijo de xorshift.
    let mut s = semilla as u32;
    if s == 0 {
        s = 1;
    }
    (0..dimension)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s >> 8) as f32 / 8_388_608.0 - 1.0
        })
        .collect()
}

/// Bytes `f32` little-endian de un vector.
pub fn bytes_de(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Bytes del vector de una semilla (el formato de las tablas de vectores).
pub fn bytes_de_semilla(semilla: i64, dimension: usize) -> Vec<u8> {
    bytes_de(&vector_de_semilla(semilla, dimension))
}

/// mulberry32 de los generadores de Node (`mulberry32` de `gen_*.mjs`): el siguiente real en `[0, 1)` y
/// el nuevo estado. Es aritmética entera de 32 bits con envoltura, idéntica a la de JavaScript
/// (`Math.imul` y `>>> 0`), así que reproduce los vectores al bit.
fn mulberry32(estado: &mut u32) -> f64 {
    *estado = estado.wrapping_add(0x6D2B_79F5);
    let mut t = *estado;
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
    f64::from(t ^ (t >> 14)) / 4_294_967_296.0
}

/// Vector `a * q + (1 - a) * ruido` de la función `mezcla` de los generadores de Node, con el ruido
/// `rng() * 2 - 1` tomado de mulberry32 desde `estado` (una componente por muestra). La cuenta se hace en
/// `f64` y se redondea a `f32` al guardar, como el `Float32Array` de JavaScript.
fn vector_mezcla(dim: usize, estado: u32, a: f64, q: &[f32]) -> Vec<f32> {
    let mut e = estado;
    (0..dim)
        .map(|i| {
            let ruido = mulberry32(&mut e) * 2.0 - 1.0;
            let base = if q.is_empty() { 0.0 } else { f64::from(q[i]) };
            (a * base + (1.0 - a) * ruido) as f32
        })
        .collect()
}

/// Bytes de un vector referido por el volcado, en una de estas formas:
/// - una semilla `[semilla, dim]`;
/// - disperso `{"vd": [dim, [[componente, bits_f32], ...]]}` (los del embebedor sintético: unas pocas
///   componentes no nulas, con los bits EXACTOS de cada una, el resto a cero);
/// - denso crudo `{"vh": "hex"}` (los bytes `f32` tal cual; solo para pocos vectores);
/// - mezcla de mulberry32 `{"vm": [dim, estado, a, estado_q]}`: `a * q + (1 - a) * ruido`, con `q` la
///   mezcla pura (`a = 0`) generada desde `estado_q`. Los corpus grandes (miles de vectores densos)
///   viajan así: un vector pesa decenas de bytes en vez de 4 KiB.
fn bytes_de_referencia(j: &Json) -> (Vec<u8>, usize) {
    if let Some(vh) = j.campo("vh") {
        let bytes = crate::cifra::hex_decodificar(vh.como_texto().unwrap()).unwrap();
        let dim = bytes.len() / 4;
        return (bytes, dim);
    }
    if let Some(vm) = j.campo("vm") {
        let l = vm.como_lista().unwrap();
        let dim = l[0].como_numero().unwrap() as usize;
        let q = vector_mezcla(dim, l[3].como_numero().unwrap() as u32, 0.0, &[]);
        let v = vector_mezcla(
            dim,
            l[1].como_numero().unwrap() as u32,
            l[2].como_numero().unwrap(),
            &q,
        );
        return (bytes_de(&v), dim);
    }
    if let Some(vd) = j.campo("vd") {
        let l = vd.como_lista().unwrap();
        let dim = l[0].como_numero().unwrap() as usize;
        let mut bytes = vec![0u8; dim * 4];
        for par in l[1].como_lista().unwrap() {
            let p = par.como_lista().unwrap();
            let i = p[0].como_numero().unwrap() as usize;
            let bits = p[1].como_numero().unwrap() as u32;
            bytes[i * 4..(i + 1) * 4].copy_from_slice(&bits.to_le_bytes());
        }
        return (bytes, dim);
    }
    let l = j.como_lista().unwrap();
    let dim = l[1].como_numero().unwrap() as usize;
    (
        bytes_de_semilla(l[0].como_numero().unwrap() as i64, dim),
        dim,
    )
}

/// Celda del volcado JSON a valor de SQLite: `null`, entero (número), real (`{"r": "texto"}`),
/// blob corto (`{"b": "hex"}`), vector de una semilla (`{"vs": [semilla, dim]}`) o el blob de
/// vectores de un trozo de `vec0` (`{"vz": [dim, huecos, [[hueco, [semilla, dim]]]]}`: ceros
/// con los vectores de los huecos válidos en su sitio) o vector disperso, crudo o de mezcla (`{"vd"|"vh"|"vm": ...}`, también
/// como referencia de un hueco de `vz`; ver [`bytes_de_referencia`]).
pub fn celda(j: &Json) -> Valor {
    match j {
        Json::Nulo => Valor::Nulo,
        Json::Numero(n) => Valor::Entero(*n as i64),
        Json::Texto(t) => Valor::Texto(t.clone()),
        Json::Objeto(_) => {
            if let Some(r) = j.campo("r") {
                Valor::Real(r.como_texto().unwrap().parse().unwrap())
            } else if let Some(b) = j.campo("b") {
                Valor::Bytes(crate::cifra::hex_decodificar(b.como_texto().unwrap()).unwrap())
            } else if let Some(vs) = j.campo("vs") {
                Valor::Bytes(bytes_de_referencia(vs).0)
            } else if j.campo("vd").is_some() || j.campo("vh").is_some() || j.campo("vm").is_some()
            {
                Valor::Bytes(bytes_de_referencia(j).0)
            } else if let Some(vz) = j.campo("vz") {
                let l = vz.como_lista().unwrap();
                let dim = l[0].como_numero().unwrap() as usize;
                let tam = l[1].como_numero().unwrap() as usize;
                let mut bloque = vec![0u8; tam * dim * 4];
                for hueco in l[2].como_lista().unwrap() {
                    let h = hueco.como_lista().unwrap();
                    let i = h[0].como_numero().unwrap() as usize;
                    let (bytes, dim_v) = bytes_de_referencia(&h[1]);
                    assert_eq!(dim_v, dim);
                    bloque[i * dim * 4..(i + 1) * dim * 4].copy_from_slice(&bytes);
                }
                Valor::Bytes(bloque)
            } else {
                panic!("celda no soportada: {j:?}")
            }
        }
        otro => panic!("celda no soportada: {otro:?}"),
    }
}

/// Reconstruye una base desde su volcado: DDL en el orden original y filas por tabla (en orden
/// de `rowid`). No fija `user_version` ni declara las `vec0` (lo hace quien llama).
///
/// Las filas entran en UNA transacción con las claves ajenas DIFERIDAS: `memories.superseded_by`
/// apunta a otra fila de la misma tabla (sin cascada), y una memoria supersedida por otra de id
/// MAYOR (la 2 por la 3: es lo normal en el corpus real) no podría insertarse en orden de `rowid`
/// con la comprobación inmediata, aunque la base de Node que se vuelca sea perfectamente
/// coherente. Diferirlas no relaja nada: SQLite las comprueba todas al confirmar, y una base
/// incoherente en el volcado sigue fallando aquí.
pub fn construir_desde_volcado(c: &Conexion, volcado: &Json) {
    for sql in volcado.campo("ddl").unwrap().como_lista().unwrap() {
        c.preparar_sin_cache(sql.como_texto().unwrap())
            .unwrap()
            .ejecutar(&[])
            .unwrap();
    }
    c.iniciar(crate::almacen::sqlite::TipoTransaccion::Inmediata)
        .unwrap();
    c.preparar_sin_cache("PRAGMA defer_foreign_keys = ON")
        .unwrap()
        .ejecutar(&[])
        .unwrap();
    for (tabla, datos) in volcado
        .campo("tablas")
        .unwrap()
        .como_objeto()
        .unwrap()
        .iter()
    {
        let columnas: Vec<&str> = datos
            .campo("columnas")
            .unwrap()
            .como_lista()
            .unwrap()
            .iter()
            .map(|c| c.como_texto().unwrap())
            .collect();
        // Con `rowids` (tablas sin `INTEGER PRIMARY KEY` cuyos `rowid` tienen huecos) el `rowid`
        // entra como primera columna: sin él, la base reconstruida los numeraría 1..N.
        let rowids = datos.campo("rowids").and_then(Json::como_lista);
        let mut nombres = columnas
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        let mut marcas = (1..=columnas.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        if rowids.is_some() {
            nombres = format!("rowid,{nombres}");
            marcas = format!("?{},{marcas}", columnas.len() + 1);
        }
        let sql = format!("INSERT INTO \"{tabla}\" ({nombres}) VALUES ({marcas})");
        for (i, fila) in datos
            .campo("filas")
            .unwrap()
            .como_lista()
            .unwrap()
            .iter()
            .enumerate()
        {
            let mut valores: Vec<Valor> = fila.como_lista().unwrap().iter().map(celda).collect();
            if let Some(r) = rowids {
                valores.push(Valor::Entero(r[i].como_numero().unwrap() as i64));
            }
            let ligables: Vec<&dyn Ligable> = valores.iter().map(|v| v as &dyn Ligable).collect();
            c.preparar_sin_cache(&sql)
                .unwrap()
                .ejecutar(&ligables)
                .unwrap();
        }
    }
    c.confirmar().unwrap();
}

/// Declara una tabla virtual `vec0` en `sqlite_schema` como la deja la extensión (`rootpage = 0`).
pub const DECLARAR: &str =
    "INSERT INTO sqlite_schema(type, name, tbl_name, rootpage, sql) VALUES ('table', ?1, ?1, 0, ?2)";

/// Escribe en `ruta` la base de un volcado, con sus `vec0` declaradas y su `user_version`, y la
/// deja cerrada y sin WAL (quien la abre después la migra como en producción).
pub fn construir_en(ruta: &Path, volcado: &Json) {
    {
        let c = abrir(ruta);
        construir_desde_volcado(&c, volcado);
        c.modo_defensivo(false).unwrap();
        c.esquema_escribible(true).unwrap();
        for v in volcado.campo("vec0").unwrap().como_lista().unwrap() {
            let nombre = v.campo("nombre").unwrap().como_texto().unwrap();
            let sql = v.campo("sql").unwrap().como_texto().unwrap();
            c.preparar(DECLARAR)
                .unwrap()
                .ejecutar(&[&nombre, &sql])
                .unwrap();
        }
        c.esquema_escribible(false).unwrap();
        c.modo_defensivo(true).unwrap();
        let version = volcado
            .campo("user_version")
            .unwrap()
            .como_numero()
            .unwrap();
        fijar_version(&c, version as u32).unwrap();
        c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
            .unwrap();
    }
}
