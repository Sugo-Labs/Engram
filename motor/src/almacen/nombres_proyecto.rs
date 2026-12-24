//! Nombres de proyecto unidos: «el nombre viejo pasa a ser este otro». Al unir, las filas cambian
//! de `project_scope` y el viejo se recuerda, así que lo que después se apunte o se busque con él
//! va al nuevo. Se puede deshacer.
//!
//! Dueño único del registro (en `corpus_meta`, sin esquema propio) y de la regla de qué filas se
//! mueven: las puertas del almacén traducen aquí, y quien compara nombres fuera (carpetas, sesión)
//! pide el registro y traduce con él.
//!
//! Invariantes del registro: no hay cadenas (un nombre viejo lleva a uno actual en un solo paso) y
//! cada fila movida figura en la lista de una sola unión, la que la sacó de su nombre original. Si
//! después se le cambió el proyecto a mano, cuenta el que se le puso.
//!
//! Los traspasos (`handoff`) no se mueven ni se traducen: hay un hueco por nombre y unir dos
//! borraría uno; además su `content_hash` lleva el nombre.
//!
//! Puerta pública: [`NombresDeProyecto`], [`Union`], [`leer_nombres`], [`nombre_vigente`],
//! [`unir`], [`separar`], [`prever_union`], [`prever_separacion`], [`recoger_rezagadas`],
//! [`nombres_en_uso`] y sus resúmenes.

use std::collections::{BTreeMap, BTreeSet};

use super::esquema::tiene_vida_de_pendientes;
use super::id::IdMemoria;
use super::meta;
use super::modelo::{tipo_pendiente, tipo_relevo, CampoFila};
use super::transaccion::{Lectura, Transaccion};
use super::Almacen;
use crate::compat_js::recortar_js;
use crate::error::ErrorAlmacen;
use crate::json::{self, objeto, Objeto, Valor};
use crate::vocabulario::clave_de_ambito;

/// Clave de `corpus_meta` del registro; la lista de filas de cada unión va aparte, detrás de `:`,
/// porque solo hace falta para deshacer y el registro se lee en cada alta.
const REGISTRO: &str = "nombres_de_proyecto";

/// Filas de `memories` de un nombre (por clave de casado); la segunda columna dice si es pendiente.
const MEMORIAS_DE: &str = concat!(
    "SELECT id, COALESCE(type, 'memory') = '",
    tipo_pendiente!(),
    "' FROM memories WHERE engram_match_key(project_scope) = ?1 AND COALESCE(type, 'memory') <> '",
    tipo_relevo!(),
    "' ORDER BY id"
);
const CERRADOS_DE: &str =
    "SELECT id FROM pendientes_cerradas WHERE engram_match_key(project_scope) = ?1 ORDER BY id";
const RENOMBRAR_MEMORIA: &str = "UPDATE memories SET project_scope = ?1 WHERE id = ?2";
const RENOMBRAR_CERRADO: &str = "UPDATE pendientes_cerradas SET project_scope = ?1 WHERE id = ?2";
const NOMBRES_DE_MEMORIAS: &str = concat!(
    "SELECT DISTINCT project_scope FROM memories WHERE project_scope IS NOT NULL AND COALESCE(type, 'memory') <> '",
    tipo_relevo!(),
    "'"
);
const NOMBRES_DE_CERRADOS: &str =
    "SELECT DISTINCT project_scope FROM pendientes_cerradas WHERE project_scope IS NOT NULL";
const HAY_MEMORIA: &str =
    "SELECT 1 FROM memories WHERE engram_match_key(project_scope) = ?1 LIMIT 1";
const HAY_CERRADO: &str =
    "SELECT 1 FROM pendientes_cerradas WHERE engram_match_key(project_scope) = ?1 LIMIT 1";
const EN_USO: &str = concat!(
    "SELECT project_scope, COALESCE(type, 'memory') = '",
    tipo_pendiente!(),
    "' FROM memories WHERE superseded_by IS NULL AND project_scope IS NOT NULL AND COALESCE(type, 'memory') <> '",
    tipo_relevo!(),
    "' ORDER BY id"
);

/// Una unión declarada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Union {
    /// El nombre antiguo, como se escribió al unirlo.
    pub viejo: String,
    /// El nombre actual.
    pub nuevo: String,
    /// Cuándo se unió (ms epoch).
    pub en: i64,
}

/// El registro leído: de cada nombre antiguo, el actual.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NombresDeProyecto {
    /// Por clave de casado del nombre antiguo.
    por_clave: BTreeMap<String, Union>,
}

impl NombresDeProyecto {
    /// El nombre actual si `ambito` es uno antiguo (por clave de casado); si no, el mismo texto.
    pub fn vigente(&self, ambito: Option<&str>) -> Option<String> {
        let union = clave_de_ambito(ambito).and_then(|k| self.por_clave.get(&k));
        match union {
            Some(u) => Some(u.nuevo.clone()),
            None => ambito.map(str::to_owned),
        }
    }

    /// Clave de casado del nombre vigente: la que se compara al casar proyectos.
    pub fn clave_vigente(&self, ambito: Option<&str>) -> Option<String> {
        clave_de_ambito(self.vigente(ambito).as_deref())
    }

    /// Las uniones hechas, por nombre antiguo.
    pub fn uniones(&self) -> impl Iterator<Item = &Union> {
        self.por_clave.values()
    }
}

/// Lo que hace (o haría) [`unir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenDeUnion {
    /// Nombre antiguo, recortado.
    pub viejo: String,
    /// Nombre al que pasan las filas.
    pub nuevo: String,
    /// Filas de memoria (preferencias incluidas) que cambian de nombre.
    pub memorias: usize,
    /// Pendientes vivos que cambian de nombre.
    pub pendientes: usize,
    /// Pendientes cerrados que cambian de nombre.
    pub cerrados: usize,
    /// El nombre nuevo no lo lleva todavía nada: puede ser una errata.
    pub nuevo_sin_usar: bool,
}

/// Lo que hace (o haría) [`separar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenDeSeparacion {
    /// Nombre al que vuelven las filas.
    pub viejo: String,
    /// Nombre del que se separan.
    pub nuevo: String,
    /// Filas de memoria que vuelven.
    pub memorias: usize,
    /// Pendientes vivos que vuelven.
    pub pendientes: usize,
    /// Pendientes cerrados que vuelven.
    pub cerrados: usize,
}

/// Filas de un nombre, repartidas como se cuentan.
#[derive(Debug, Default)]
struct Barrido {
    memorias: Vec<IdMemoria>,
    pendientes: Vec<IdMemoria>,
    cerrados: Vec<IdMemoria>,
}

impl Barrido {
    /// Deja solo las filas cuyo id cumple `vale`.
    fn retener(&mut self, vale: impl Fn(i64) -> bool) {
        for filas in [&mut self.memorias, &mut self.pendientes, &mut self.cerrados] {
            filas.retain(|id| vale(id.valor()));
        }
    }

    fn renombrar(&self, t: &mut Transaccion<'_>, nombre: &str) -> Result<(), ErrorAlmacen> {
        let c = t.conexion();
        for id in self.memorias.iter().chain(&self.pendientes) {
            c.preparar(RENOMBRAR_MEMORIA)?.ejecutar(&[&nombre, id])?;
        }
        for id in &self.cerrados {
            c.preparar(RENOMBRAR_CERRADO)?.ejecutar(&[&nombre, id])?;
        }
        Ok(())
    }
}

/// Lo que movió una unión. Un id sirve para las dos tablas: un pendiente conserva el suyo al
/// cerrarse y al reabrirse.
#[derive(Debug, Default)]
struct Movidas {
    memorias: BTreeSet<i64>,
    cerrados: BTreeSet<i64>,
}

impl Movidas {
    fn contiene(&self, id: i64) -> bool {
        self.memorias.contains(&id) || self.cerrados.contains(&id)
    }

    /// Olvida las filas que están en `otras`; dice si había alguna.
    fn quitar(&mut self, otras: &Movidas) -> bool {
        let antes = self.memorias.len() + self.cerrados.len();
        self.memorias.retain(|id| !otras.contiene(*id));
        self.cerrados.retain(|id| !otras.contiene(*id));
        antes != self.memorias.len() + self.cerrados.len()
    }
}

fn danado(detalle: &str) -> ErrorAlmacen {
    ErrorAlmacen::regla(format!(
        "el registro de nombres de proyecto unidos está dañado ({detalle}): no se ha cambiado nada. Para arreglarlo, con Engram parado, vuelve a poner una copia anterior de la base"
    ))
}

fn objeto_guardado(texto: &str) -> Result<Objeto, ErrorAlmacen> {
    match json::leer(texto) {
        Ok(Valor::Objeto(o)) => Ok(o),
        _ => Err(danado("no se puede leer")),
    }
}

fn entero_de(v: &Valor) -> Option<i64> {
    let n = v.como_numero()?;
    // Los ms epoch y los ids caben de sobra en el rango entero exacto de un `f64`.
    (n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as i64)
}

/// Lee el registro de uniones.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o el registro guardado no se entiende.
pub fn leer_nombres(l: &Lectura<'_>) -> Result<NombresDeProyecto, ErrorAlmacen> {
    let Some(texto) = meta::leer(l, REGISTRO)? else {
        return Ok(NombresDeProyecto::default());
    };
    let mut por_clave = BTreeMap::new();
    for (clave, v) in objeto_guardado(&texto)?.iter() {
        let nombre = |campo: &str| {
            v.campo(campo)
                .and_then(Valor::como_texto)
                .filter(|t| !recortar_js(t).is_empty())
                .map(str::to_owned)
        };
        let union = (|| {
            Some(Union {
                viejo: nombre("viejo")?,
                nuevo: nombre("nuevo")?,
                en: v.campo("en").and_then(entero_de)?,
            })
        })()
        .filter(|u| clave_de_ambito(Some(&u.viejo)).as_deref() == Some(clave))
        .ok_or_else(|| danado("una unión está incompleta"))?;
        por_clave.insert(clave.to_owned(), union);
    }
    Ok(NombresDeProyecto { por_clave })
}

/// El nombre vigente de `ambito` (ver [`NombresDeProyecto::vigente`]). Sin nombre no lee nada.
///
/// # Errors
///
/// Los de [`leer_nombres`].
pub fn nombre_vigente(
    l: &Lectura<'_>,
    ambito: Option<&str>,
) -> Result<Option<String>, ErrorAlmacen> {
    if clave_de_ambito(ambito).is_none() {
        return Ok(ambito.map(str::to_owned));
    }
    Ok(leer_nombres(l)?.vigente(ambito))
}

/// Pone a una fila recién devuelta a la vida el nombre vigente del que traía guardado.
pub(crate) fn poner_nombre_vigente(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    guardado: Option<&str>,
) -> Result<(), ErrorAlmacen> {
    let vigente = nombre_vigente(&t.lectura(), guardado)?;
    if vigente.as_deref() != guardado {
        t.conexion()
            .preparar(RENOMBRAR_MEMORIA)?
            .ejecutar(&[&vigente, &id])?;
    }
    Ok(())
}

/// El proyecto escrito en cada fila viva (sin traspasos), y si es un pendiente.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn nombres_en_uso(l: &Lectura<'_>) -> Result<Vec<(String, bool)>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(EN_USO)?
        .filas(&[], |f| Ok((String::leer(f, 0)?, f.entero(1)? != 0)))?)
}

fn clave_de_lista(clave: &str) -> String {
    format!("{REGISTRO}:{clave}")
}

fn leer_movidas(l: &Lectura<'_>, clave: &str) -> Result<Movidas, ErrorAlmacen> {
    let Some(texto) = meta::leer(l, &clave_de_lista(clave))? else {
        return Ok(Movidas::default());
    };
    let guardado = objeto_guardado(&texto)?;
    let ids = |campo: &str| {
        guardado
            .obtener(campo)
            .and_then(Valor::como_lista)
            .and_then(|v| v.iter().map(entero_de).collect::<Option<BTreeSet<i64>>>())
            .ok_or_else(|| danado("una lista de filas está incompleta"))
    };
    Ok(Movidas {
        memorias: ids("memorias")?,
        cerrados: ids("cerrados")?,
    })
}

fn escribir(valor: &Valor) -> Result<String, ErrorAlmacen> {
    json::escribir(valor).map_err(|e| ErrorAlmacen::regla(e.to_string()))
}

fn guardar_registro(
    t: &mut Transaccion<'_>,
    nombres: &NombresDeProyecto,
) -> Result<(), ErrorAlmacen> {
    if nombres.por_clave.is_empty() {
        return meta::borrar(t, REGISTRO);
    }
    let mut o = Objeto::new();
    for (clave, u) in &nombres.por_clave {
        o.insertar(
            clave.as_str(),
            objeto([
                ("viejo", Valor::Texto(u.viejo.clone())),
                ("nuevo", Valor::Texto(u.nuevo.clone())),
                ("en", Valor::Numero(u.en as f64)),
            ]),
        );
    }
    meta::fijar(t, REGISTRO, &escribir(&Valor::Objeto(o))?)
}

fn guardar_movidas(
    t: &mut Transaccion<'_>,
    clave: &str,
    movidas: &Movidas,
) -> Result<(), ErrorAlmacen> {
    let lista =
        |ids: &BTreeSet<i64>| Valor::Lista(ids.iter().map(|&i| Valor::Numero(i as f64)).collect());
    let v = objeto([
        ("memorias", lista(&movidas.memorias)),
        ("cerrados", lista(&movidas.cerrados)),
    ]);
    meta::fijar(t, &clave_de_lista(clave), &escribir(&v)?)
}

fn filas_de(l: &Lectura<'_>, clave: &str) -> Result<Barrido, ErrorAlmacen> {
    let mut b = Barrido::default();
    let filas = l.conexion().preparar(MEMORIAS_DE)?.filas(&[&clave], |f| {
        Ok((IdMemoria::leer(f, 0)?, f.entero(1)? != 0))
    })?;
    for (id, pendiente) in filas {
        if pendiente {
            b.pendientes.push(id);
        } else {
            b.memorias.push(id);
        }
    }
    if tiene_vida_de_pendientes(l.conexion())? {
        b.cerrados = l
            .conexion()
            .preparar(CERRADOS_DE)?
            .filas(&[&clave], |f| IdMemoria::leer(f, 0))?;
    }
    Ok(b)
}

fn sin_usar(
    l: &Lectura<'_>,
    nombres: &NombresDeProyecto,
    clave: &str,
) -> Result<bool, ErrorAlmacen> {
    fn hay(l: &Lectura<'_>, sql: &'static str, clave: &str) -> Result<bool, ErrorAlmacen> {
        Ok(l.conexion()
            .preparar(sql)?
            .una(&[&clave], |f| f.entero(0))?
            .is_some())
    }
    let destino = nombres
        .uniones()
        .any(|u| clave_de_ambito(Some(&u.nuevo)).as_deref() == Some(clave));
    let cerrado = tiene_vida_de_pendientes(l.conexion())? && hay(l, HAY_CERRADO, clave)?;
    Ok(!destino && !cerrado && !hay(l, HAY_MEMORIA, clave)?)
}

/// Un nombre recortado y su clave de casado.
fn nombre_dado(nombre: &str) -> Result<(&str, String), ErrorAlmacen> {
    let recortado = recortar_js(nombre);
    let clave = clave_de_ambito(Some(recortado))
        .ok_or_else(|| ErrorAlmacen::regla("el nombre de un proyecto no puede estar vacío"))?;
    Ok((recortado, clave))
}

/// Todo lo que [`unir`] va a escribir, calculado sin escribir.
struct PlanDeUnion {
    nombres: NombresDeProyecto,
    clave: String,
    barrido: Barrido,
    movidas: Movidas,
    /// Listas de otras uniones que pierden filas, por su clave.
    cedidas: Vec<(String, Movidas)>,
    /// Unión inversa que se deshace al dar la vuelta.
    retirada: Option<String>,
    resumen: ResumenDeUnion,
}

fn planificar_union(
    l: &Lectura<'_>,
    viejo: &str,
    nuevo: &str,
) -> Result<PlanDeUnion, ErrorAlmacen> {
    let (viejo, kv) = nombre_dado(viejo)?;
    let (mut nuevo, kn) = nombre_dado(nuevo)?;
    if kv == kn {
        return Err(ErrorAlmacen::regla(format!(
            "«{viejo}» y «{nuevo}» ya son el mismo nombre de proyecto"
        )));
    }
    let mut nombres = leer_nombres(l)?;
    let nuevo_sin_usar = sin_usar(l, &nombres, &kn)?;
    let ya = nombres.por_clave.get(&kv).cloned();
    let mut retirada = None;
    if let Some(u) = &ya {
        if clave_de_ambito(Some(&u.nuevo)).as_deref() != Some(kn.as_str()) {
            return Err(ErrorAlmacen::regla(format!(
                "«{viejo}» ya está unido a «{}»: sepáralo antes de unirlo a otro",
                u.nuevo
            )));
        }
        // Repetir una unión respeta la grafía con la que se hizo.
        nuevo = &u.nuevo;
    } else if let Some(u) = nombres.por_clave.get(&kn) {
        if clave_de_ambito(Some(&u.nuevo)).as_deref() != Some(kv.as_str()) {
            return Err(ErrorAlmacen::regla(format!(
                "«{nuevo}» es un nombre antiguo de «{}»: usa ese",
                u.nuevo
            )));
        }
        retirada = Some(kn);
    }

    // Lo que trajo a `viejo` otra unión (la que se retira incluida) sigue siendo de ella. Lo apuntado
    // en las demás que ahora esté aquí llegó a mano: pasa a ser de este nombre y ellas lo ceden.
    let (mut ajenas, mut cedidas) = (Vec::new(), Vec::new());
    for (clave, u) in nombres.por_clave.iter().filter(|(k, _)| **k != kv) {
        let lista = leer_movidas(l, clave)?;
        if clave_de_ambito(Some(&u.nuevo)).as_deref() == Some(kv.as_str()) {
            ajenas.push(lista);
        } else {
            cedidas.push((clave.clone(), lista));
        }
    }
    let mut movidas = leer_movidas(l, &kv)?;
    let barrido = filas_de(l, &kv)?;
    let propia = |id: &IdMemoria| !ajenas.iter().any(|m| m.contiene(id.valor()));
    movidas.memorias.extend(
        barrido
            .memorias
            .iter()
            .chain(&barrido.pendientes)
            .filter(|id| propia(id))
            .map(|id| id.valor()),
    );
    movidas.cerrados.extend(
        barrido
            .cerrados
            .iter()
            .filter(|id| propia(id))
            .map(|id| id.valor()),
    );
    cedidas.retain_mut(|(_, lista)| lista.quitar(&movidas));

    let resumen = ResumenDeUnion {
        viejo: viejo.to_owned(),
        nuevo: nuevo.to_owned(),
        memorias: barrido.memorias.len(),
        pendientes: barrido.pendientes.len(),
        cerrados: barrido.cerrados.len(),
        nuevo_sin_usar,
    };
    if let Some(k) = &retirada {
        nombres.por_clave.remove(k);
    }
    for u in nombres.por_clave.values_mut() {
        if clave_de_ambito(Some(&u.nuevo)).as_deref() == Some(kv.as_str()) {
            u.nuevo.clone_from(&resumen.nuevo);
        }
    }
    if ya.is_none() {
        nombres.por_clave.insert(
            kv.clone(),
            Union {
                viejo: resumen.viejo.clone(),
                nuevo: resumen.nuevo.clone(),
                en: l.ahora(),
            },
        );
    }
    Ok(PlanDeUnion {
        nombres,
        clave: kv,
        barrido,
        movidas,
        cedidas,
        retirada,
        resumen,
    })
}

/// Lo que haría [`unir`], con sus mismas comprobaciones y sin escribir.
///
/// # Errors
///
/// Los de [`unir`].
pub fn prever_union(
    l: &Lectura<'_>,
    viejo: &str,
    nuevo: &str,
) -> Result<ResumenDeUnion, ErrorAlmacen> {
    Ok(planificar_union(l, viejo, nuevo)?.resumen)
}

/// Une el nombre `viejo` a `nuevo`: sus memorias, pendientes y cerrados pasan a `nuevo` (sin tocar
/// fechas, huellas ni vectores) y lo que llegue después con `viejo` se traduce. Repetirla recoge lo
/// que hubiera quedado con el viejo; unir al revés da la vuelta a la unión.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si un nombre está vacío, los dos son el mismo, `viejo` ya está unido a
/// otro, `nuevo` es un nombre antiguo de un tercero o el registro está dañado; también si falla
/// SQLite. Nada queda a medias.
pub fn unir(
    t: &mut Transaccion<'_>,
    viejo: &str,
    nuevo: &str,
) -> Result<ResumenDeUnion, ErrorAlmacen> {
    t.anidada(|t| {
        let plan = planificar_union(&t.lectura(), viejo, nuevo)?;
        plan.barrido.renombrar(t, &plan.resumen.nuevo)?;
        if let Some(k) = &plan.retirada {
            meta::borrar(t, &clave_de_lista(k))?;
        }
        for (clave, lista) in &plan.cedidas {
            guardar_movidas(t, clave, lista)?;
        }
        guardar_movidas(t, &plan.clave, &plan.movidas)?;
        guardar_registro(t, &plan.nombres)?;
        Ok(plan.resumen)
    })
}

/// Lleva a su nombre actual las filas que sigan con uno antiguo y dice cuántas eran. Las deja ahí un
/// programa anterior a las uniones que use la misma base; sin recogerlas no saldrían con ninguno de
/// los dos nombres. Si no hay ninguna, no escribe.
///
/// # Errors
///
/// Los de [`unir`].
pub fn recoger_rezagadas(almacen: &mut Almacen) -> Result<usize, ErrorAlmacen> {
    let pendientes = almacen.leer(|l| {
        let nombres = leer_nombres(l)?;
        if nombres.por_clave.is_empty() {
            return Ok(Vec::new());
        }
        let mut consultas = vec![NOMBRES_DE_MEMORIAS];
        if tiene_vida_de_pendientes(l.conexion())? {
            consultas.push(NOMBRES_DE_CERRADOS);
        }
        let mut rezagados = BTreeSet::new();
        for sql in consultas {
            let escritos = l
                .conexion()
                .preparar(sql)?
                .filas(&[], |f| String::leer(f, 0))?;
            rezagados.extend(
                escritos
                    .iter()
                    .filter_map(|n| clave_de_ambito(Some(n)))
                    .filter(|k| nombres.por_clave.contains_key(k)),
            );
        }
        Ok(nombres
            .por_clave
            .into_iter()
            .filter(|(k, _)| rezagados.contains(k))
            .map(|(_, u)| u)
            .collect())
    })?;
    if pendientes.is_empty() {
        return Ok(0);
    }
    almacen.escribir(|t| {
        pendientes.iter().try_fold(0, |total, u| {
            let r = unir(t, &u.viejo, &u.nuevo)?;
            Ok(total + r.memorias + r.pendientes + r.cerrados)
        })
    })
}

struct PlanDeSeparacion {
    nombres: NombresDeProyecto,
    clave: String,
    barrido: Barrido,
    resumen: ResumenDeSeparacion,
}

fn planificar_separacion(l: &Lectura<'_>, viejo: &str) -> Result<PlanDeSeparacion, ErrorAlmacen> {
    let (viejo, clave) = nombre_dado(viejo)?;
    let mut nombres = leer_nombres(l)?;
    let Some(union) = nombres.por_clave.remove(&clave) else {
        return Err(ErrorAlmacen::regla(format!(
            "«{viejo}» no está unido a ningún nombre"
        )));
    };
    let movidas = leer_movidas(l, &clave)?;
    let mut barrido = match clave_de_ambito(Some(&union.nuevo)) {
        Some(k) => filas_de(l, &k)?,
        None => Barrido::default(),
    };
    barrido.retener(|id| movidas.contiene(id));
    let resumen = ResumenDeSeparacion {
        viejo: union.viejo,
        nuevo: union.nuevo,
        memorias: barrido.memorias.len(),
        pendientes: barrido.pendientes.len(),
        cerrados: barrido.cerrados.len(),
    };
    Ok(PlanDeSeparacion {
        nombres,
        clave,
        barrido,
        resumen,
    })
}

/// Lo que haría [`separar`], sin escribir.
///
/// # Errors
///
/// Los de [`separar`].
pub fn prever_separacion(
    l: &Lectura<'_>,
    viejo: &str,
) -> Result<ResumenDeSeparacion, ErrorAlmacen> {
    Ok(planificar_separacion(l, viejo)?.resumen)
}

/// Deshace la unión de `viejo`: vuelven a él las filas que movió y que sigan en el nombre actual. Una
/// cuyo proyecto se haya cambiado después a mano se queda como está.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si `viejo` no está unido o el registro está dañado; también si falla
/// SQLite. Nada queda a medias.
pub fn separar(t: &mut Transaccion<'_>, viejo: &str) -> Result<ResumenDeSeparacion, ErrorAlmacen> {
    t.anidada(|t| {
        let plan = planificar_separacion(&t.lectura(), viejo)?;
        plan.barrido.renombrar(t, &plan.resumen.viejo)?;
        meta::borrar(t, &clave_de_lista(&plan.clave))?;
        guardar_registro(t, &plan.nombres)?;
        Ok(plan.resumen)
    })
}

#[cfg(test)]
mod pruebas;
