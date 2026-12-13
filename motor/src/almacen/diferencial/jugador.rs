//! El JUGADOR: monta la base de un caso con el código de Rust, reproduce su guion operación a
//! operación y se lo da al comparador.
//!
//! Montaje: la base de Node (el volcado, con sus `vec0` y su `user_version` 1) se reconstruye con
//! `pruebas_comunes::construir` y se ABRE con [`Almacen::abrir`], que es el código del paso 4
//! (migración 2, vectores propios, absorción) más la carga del índice del paso 5. Lo que queda
//! en disco es lo que Rust haría con ese fichero de verdad, no una copia hecha a mano.
//!
//! Reloj: `Opciones::reloj` es un puntero a función (no puede capturar), así que el del arnés
//! vive en una variable LOCAL AL HILO: cada prueba corre en su hilo y el almacén opera en el de
//! quien lo llama, de modo que dos pruebas en paralelo no se pisan el reloj.

use std::cell::Cell;
use std::collections::BTreeSet;

use super::catalogo::Divergencia;
use super::catalogo::OP_REFLEXION;
use super::comparador::{comparar_esquema, Comparador, Contexto, InformePaso};
use super::da1::{aristas_de_json, EvidenciaDa1, OP_ARISTAS, TABLA_ARISTAS};
use super::da2::Libro;
use super::emulacion::{igualar_tipo_del_alta, ultimo_id};
use super::estado::{hay_activas_sin_vector, Estado};
use super::guion::{RELOJ_INICIAL, SALTO_DE_RELOJ};
use super::operaciones::{ErrorOperacion, Registro};
use super::referencia::Caso;
use super::{entero, lista, requerido, ErrorArnes};
use crate::almacen::esquema::huella::esquema_normalizado;
use crate::almacen::pruebas_comunes::{construir, Carpeta};
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::json::{objeto, Valor as Json};

thread_local! {
    static RELOJ: Cell<i64> = const { Cell::new(RELOJ_INICIAL) };
}

/// Reloj del almacén durante el arnés.
pub(crate) fn reloj_del_arnes() -> i64 {
    RELOJ.with(Cell::get)
}

/// Fija el reloj del arnés (milisegundos).
pub(crate) fn fijar_reloj(ms: i64) {
    RELOJ.with(|r| r.set(ms));
}

/// Una base montada: el almacén y la carpeta que lo contiene. El almacén va PRIMERO para que se
/// cierre antes de borrar la carpeta (en Windows un fichero abierto no se borra).
pub(super) struct Montaje {
    pub almacen: Almacen,
    _carpeta: Carpeta,
}

/// Monta la base de partida de un caso (`base` = `bases.<nombre>` del fichero de referencia).
pub(super) fn montar(base: &Json) -> Result<Montaje, ErrorArnes> {
    let carpeta = Carpeta::nueva();
    // `construir` devuelve una conexión abierta de nuevo (así lee las `vec0` declaradas del
    // disco); aquí se suelta para que sea `Almacen::abrir` quien migre, como en producción.
    drop(construir(&carpeta, base));
    fijar_reloj(RELOJ_INICIAL);
    let (almacen, _) = Almacen::abrir(Opciones {
        ruta: carpeta.fichero("t.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: reloj_del_arnes,
    })?;
    Ok(Montaje {
        almacen,
        _carpeta: carpeta,
    })
}

/// Línea comparable de una entrada de esquema (`tipo|nombre|tabla|sql`), igual en los dos lados.
fn linea_de_esquema(tipo: &str, nombre: &str, tabla: &str, sql: Option<&str>) -> String {
    format!("{tipo}|{nombre}|{tabla}|{}", sql.unwrap_or("<NULL>"))
}

/// Compara la base recién migrada por Rust con la de Node (paso 0): `user_version`, esquema y
/// estado (tablas, contadores y vectores). `base` es `bases.<nombre>` del fichero de referencia.
pub(super) fn comparar_base_migrada(
    base: &Json,
    almacen: &Almacen,
    comparador: &mut Comparador,
) -> Result<InformePaso, ErrorArnes> {
    let inicial = requerido(base, "inicial")?;
    let node = Estado::de_json(requerido(inicial, "estado")?)?;
    let rust = Estado::capturar(&almacen.conexion)?;
    let mut inf = comparador.inicial(&node, &rust);

    let node_esquema = lista(inicial, "esquema")?
        .iter()
        .map(|e| match e.como_lista() {
            Some([t, n, tb, s]) => Ok(linea_de_esquema(
                t.como_texto().unwrap_or(""),
                n.como_texto().unwrap_or(""),
                tb.como_texto().unwrap_or(""),
                s.como_texto(),
            )),
            _ => Err(ErrorArnes::Formato(
                "entrada de esquema sin forma [tipo, nombre, tabla, sql]".into(),
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let rust_esquema: Vec<String> = esquema_normalizado(&almacen.conexion)?
        .iter()
        .map(|e| linea_de_esquema(&e.tipo, &e.nombre, &e.tabla, e.sql.as_deref()))
        .collect();
    let version_rust = crate::almacen::esquema::leer_version(&almacen.conexion)?;
    comparar_esquema(
        entero(requerido(inicial, "user_version")?, "user_version")?,
        &node_esquema,
        version_rust,
        &rust_esquema,
        &mut inf,
    );
    Ok(inf)
}

/// Veredicto de reproducir un caso entero.
#[derive(Debug)]
pub(super) struct Informe {
    /// Caso reproducido.
    pub caso: String,
    /// Comparación de la base recién migrada.
    pub inicial: InformePaso,
    /// Un informe por paso del guion.
    pub pasos: Vec<InformePaso>,
}

impl Informe {
    fn todos(&self) -> impl Iterator<Item = &InformePaso> {
        std::iter::once(&self.inicial).chain(&self.pasos)
    }

    /// ¿Sin ningún fallo?
    pub(super) fn cuadra(&self) -> bool {
        self.todos().all(InformePaso::cuadra)
    }

    /// Cada fallo, con su caso, su paso y su operación.
    pub(super) fn fallos(&self) -> Vec<String> {
        self.todos()
            .flat_map(|p| {
                p.fallos.iter().map(move |f| {
                    format!(
                        "{}: paso {} ({}) {}: {}",
                        self.caso, p.numero, p.op, f.donde, f.detalle
                    )
                })
            })
            .collect()
    }

    /// Divergencias del catálogo que amparan alguna diferencia de este caso.
    pub(super) fn divergencias(&self) -> BTreeSet<Divergencia> {
        self.todos()
            .flat_map(|p| p.amparos.iter().map(|a| a.divergencia))
            .collect()
    }
}

/// El error de una operación como lo escribe Node: `{"error": {"mensaje": ...}}`; el `tipo` solo
/// va cuando la operación lo pone (DA-5).
fn json_de_error(e: &ErrorOperacion) -> Json {
    let mut cuerpo = vec![("mensaje", Json::Texto(e.mensaje.clone()))];
    if let Some(t) = e.tipo {
        cuerpo.push(("tipo", Json::Texto(t.to_owned())));
    }
    let mut o = crate::json::Objeto::new();
    for (k, v) in cuerpo {
        o.insertar(k, v);
    }
    objeto([("error", Json::Objeto(o))])
}

/// Reproduce un caso en Rust y lo compara con lo que guardó Node.
///
/// Si el guion usa una operación que no está en el registro, devuelve
/// [`ErrorArnes::SinImplementar`] SIN ejecutar nada: es la garantía de que un guion no pasa en
/// verde por no haber comparado.
pub(super) fn reproducir(caso: &Caso, registro: &Registro) -> Result<Informe, ErrorArnes> {
    let faltan: Vec<String> = caso
        .guion
        .operaciones()
        .into_iter()
        .filter(|op| registro.obtener(op).is_none())
        .map(str::to_owned)
        .collect();
    if let Some(primera) = caso.guion.pasos.iter().position(|p| faltan.contains(&p.op)) {
        return Err(ErrorArnes::SinImplementar {
            caso: caso.nombre.clone(),
            paso: primera + 1,
            op: caso.guion.pasos[primera].op.clone(),
            todas: faltan,
        });
    }

    let mut montaje = montar(&caso.base)?;
    let mut comparador = Comparador::nuevo();
    // Similitudes de hermanas donde Node difiere de Rust por el redondeo de `vec_to_json` (DA-2).
    let mut libro_da2 = Libro::default();
    // Las altas del guion quedan por encima de este id (D-728).
    let id_inicial = ultimo_id(&montaje.almacen)?;
    let inicial = comparar_base_migrada(&caso.base, &montaje.almacen, &mut comparador)?;
    let mut node = caso.estado_inicial()?;
    let mut reloj = RELOJ_INICIAL - SALTO_DE_RELOJ;
    let mut pasos = Vec::with_capacity(caso.guion.pasos.len());

    for (i, (paso, referencia)) in caso.guion.pasos.iter().zip(&caso.pasos).enumerate() {
        // Comprobado arriba: toda operación del guion está registrada.
        let Some(op) = registro.obtener(&paso.op) else {
            return Err(ErrorArnes::Formato(format!(
                "operación «{}» desapareció del registro",
                paso.op
            )));
        };
        reloj = paso.reloj.unwrap_or(reloj + SALTO_DE_RELOJ);
        fijar_reloj(reloj);
        let resultado = match op(&mut montaje.almacen, &paso.args, reloj) {
            Ok(j) => j,
            Err(e) => json_de_error(&e),
        };
        let mut rust = Estado::capturar(&montaje.almacen.conexion)?;
        node.aplicar_delta(&referencia.delta)?;
        igualar_tipo_del_alta(&node, &mut rust, &montaje.almacen, id_inicial)?;
        let da2 = libro_da2.tras_el_paso(&mut montaje.almacen, &paso.op, &paso.args, &resultado)?;
        // DA-1 aguas abajo: solo si Node guardó las filas del paso (ver `comun_guion.mjs`).
        let da1 = match referencia
            .filas
            .as_ref()
            .and_then(|f| f.campo(TABLA_ARISTAS))
        {
            Some(filas) if paso.op == OP_ARISTAS => Some(EvidenciaDa1::reunir(
                &mut montaje.almacen,
                &paso.args,
                aristas_de_json(filas)?,
            )?),
            _ => None,
        };
        let ctx = Contexto {
            numero: i + 1,
            op: &paso.op,
            args: &paso.args,
            // Solo la reflexión lo necesita; en las demás operaciones se ahorra la consulta.
            activas_sin_vector: paso.op == OP_REFLEXION
                && hay_activas_sin_vector(&montaje.almacen.conexion)?,
            da2: Some(&da2),
            da1: da1.as_ref(),
        };
        pasos.push(comparador.paso(&ctx, &referencia.resultado, &resultado, &node, &rust));
    }
    Ok(Informe {
        caso: caso.nombre.clone(),
        inicial,
        pasos,
    })
}
