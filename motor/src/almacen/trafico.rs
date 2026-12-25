//! El tráfico de la Colmena en el almacén (`colmena_trafico`): qué se suma cada día y cómo se lee
//! por periodos. Único dueño de su SQL y de qué es «los últimos 7 días».
//!
//! Solo sumas por día, suceso y compañero. El compañero es una huella ([`HuellaDePar`]): ni el dueño
//! ni el texto de las preguntas llegan a la tabla. Las memorias ENTREGADAS no se suman aquí: ya están
//! en `hive_serves`, y de ahí se leen.
//!
//! Los periodos se cuentan en la hora local del usuario y las entregas se acotan por su medianoche de
//! verdad, así que un cambio de hora no corre el corte.
//!
//! Puerta pública: [`CuentaDeTrafico`], [`HuellaDePar`], [`Apunte`], [`apuntar`], [`Periodo`],
//! [`resumen`] y [`ResumenDeTrafico`].

use std::collections::{BTreeMap, BTreeSet};

use super::esquema::tiene_trafico_de_colmena;
use super::transaccion::{Lectura, Transaccion};
use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::{
    dia_de_fecha, dia_local, fecha_de_dia, inicio_de_mes, medianoche_de_dia, ZonaHoraria,
};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor};

const APUNTAR: &str = "INSERT INTO colmena_trafico (dia, cuenta, par, n) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (dia, cuenta, par) DO UPDATE SET n = n + excluded.n";
const PRIMER_DIA: &str = "SELECT MIN(dia) FROM colmena_trafico";
const FILAS: &str = "SELECT dia, cuenta, par, n FROM colmena_trafico WHERE dia >= ?1 AND dia <= ?2";
const ENTREGAS: &str = "SELECT COUNT(*), COUNT(DISTINCT COALESCE(to_owner, to_peer)) FROM hive_serves WHERE served_at >= ?1";

/// Días que caben en la serie diaria de «todo»; si hay más, la serie va por meses.
const DIAS_EN_DETALLE: i64 = 31;
/// Meses que enseña la serie mensual (los totales siguen siendo de todo).
const MESES_EN_LA_SERIE: usize = 12;

/// Qué se cuenta del tráfico. El texto de cada variante es lo que se guarda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CuentaDeTrafico {
    /// Pregunta propia que salió hacia el bróker.
    Enviadas,
    /// Pregunta propia pedida sin conexión.
    SinConexion,
    /// Pregunta propia terminada con alguna memoria.
    ConRespuesta,
    /// Memorias recibidas de un compañero.
    MemoriasRecibidas,
    /// Pregunta ajena válida que llegó.
    Recibidas,
    /// Pregunta ajena para la que había memorias.
    Contestables,
    /// Pregunta ajena que no se pudo atender.
    SinAtender,
    /// Entrega que empezó y no acabó.
    Cortadas,
}

impl CuentaDeTrafico {
    const TODAS: [CuentaDeTrafico; 8] = [
        CuentaDeTrafico::Enviadas,
        CuentaDeTrafico::SinConexion,
        CuentaDeTrafico::ConRespuesta,
        CuentaDeTrafico::MemoriasRecibidas,
        CuentaDeTrafico::Recibidas,
        CuentaDeTrafico::Contestables,
        CuentaDeTrafico::SinAtender,
        CuentaDeTrafico::Cortadas,
    ];

    /// El nombre con el que se guarda.
    #[must_use]
    pub fn como_texto(self) -> &'static str {
        match self {
            CuentaDeTrafico::Enviadas => "enviadas",
            CuentaDeTrafico::SinConexion => "sin_conexion",
            CuentaDeTrafico::ConRespuesta => "con_respuesta",
            CuentaDeTrafico::MemoriasRecibidas => "memorias_recibidas",
            CuentaDeTrafico::Recibidas => "recibidas",
            CuentaDeTrafico::Contestables => "contestables",
            CuentaDeTrafico::SinAtender => "sin_atender",
            CuentaDeTrafico::Cortadas => "cortadas",
        }
    }

    fn desde_texto(texto: &str) -> Option<CuentaDeTrafico> {
        CuentaDeTrafico::TODAS
            .into_iter()
            .find(|c| c.como_texto() == texto)
    }
}

/// Huella de un compañero: permite contar de cuántos son las cifras sin guardar quiénes son.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct HuellaDePar(String);

impl HuellaDePar {
    /// La huella del dueño de un carnet: los primeros 8 bytes, en hexadecimal, del SHA-256 del dueño
    /// con su prefijo propio.
    #[must_use]
    pub fn de_dueno(dueno: &str) -> HuellaDePar {
        let resumen = sha256(format!("engram-colmena-par:{dueno}").as_bytes());
        HuellaDePar(hex_codificar(&resumen[..8]))
    }

    /// El texto con el que se guarda.
    #[must_use]
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// Lo que hay que sumar a una cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Apunte {
    /// Qué se cuenta.
    pub cuenta: CuentaDeTrafico,
    /// El compañero, si la cuenta es de uno.
    pub par: Option<HuellaDePar>,
    /// Cuánto.
    pub n: u64,
}

/// Suma los apuntes al día `dia` (`YYYY-MM-DD`). Todo o nada: quien vuelca reintenta el lote entero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite; no queda nada a medias.
pub fn apuntar(t: &mut Transaccion<'_>, dia: &str, apuntes: &[Apunte]) -> Result<(), ErrorAlmacen> {
    t.anidada(|t| {
        let c = t.conexion();
        for a in apuntes {
            let par = a.par.as_ref().map_or("", HuellaDePar::como_texto);
            let n = i64::try_from(a.n).unwrap_or(i64::MAX);
            c.preparar(APUNTAR)?
                .ejecutar(&[&dia, &a.cuenta.como_texto(), &par, &n])?;
        }
        Ok(())
    })
}

/// El periodo que se mira.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Periodo {
    /// Hoy y los 6 días anteriores.
    SieteDias,
    /// Hoy y los 29 días anteriores.
    TreintaDias,
    /// Desde que hay datos.
    Todo,
}

impl Periodo {
    /// El nombre que usan la ruta REST y el panel.
    #[must_use]
    pub fn como_texto(self) -> &'static str {
        match self {
            Periodo::SieteDias => "7",
            Periodo::TreintaDias => "30",
            Periodo::Todo => "todo",
        }
    }

    /// El periodo de ese nombre.
    #[must_use]
    pub fn desde_texto(texto: &str) -> Option<Periodo> {
        [Periodo::SieteDias, Periodo::TreintaDias, Periodo::Todo]
            .into_iter()
            .find(|p| p.como_texto() == texto)
    }
}

/// Cómo va troceada la serie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tramo {
    Dia,
    Mes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Punto {
    desde: String,
    enviadas: u64,
    recibidas: u64,
}

/// Las cifras de un periodo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenDeTrafico {
    periodo: Periodo,
    hoy: String,
    primer_dia: Option<String>,
    sumas: BTreeMap<CuentaDeTrafico, u64>,
    /// Compañeros que han entregado memorias.
    companeros_que_dan: u64,
    memorias_entregadas: u64,
    companeros_que_reciben: u64,
    tramo: Tramo,
    serie: Vec<Punto>,
}

impl ResumenDeTrafico {
    fn suma(&self, cuenta: CuentaDeTrafico) -> u64 {
        self.sumas.get(&cuenta).copied().unwrap_or(0)
    }

    /// El JSON de `GET /api/hive/trafico` (el contrato con el panel).
    #[must_use]
    pub fn a_json(&self) -> Valor {
        use CuentaDeTrafico as C;
        let n = |x: u64| Valor::Numero(x as f64);
        let texto = |t: &str| Valor::Texto(t.to_owned());
        let serie = self
            .serie
            .iter()
            .map(|p| {
                objeto([
                    ("desde", texto(&p.desde)),
                    ("enviadas", n(p.enviadas)),
                    ("recibidas", n(p.recibidas)),
                ])
            })
            .collect();
        objeto([
            ("periodo", texto(self.periodo.como_texto())),
            ("hoy", texto(&self.hoy)),
            (
                "primer_dia",
                self.primer_dia.as_deref().map_or(Valor::Nulo, texto),
            ),
            (
                "pides",
                objeto([
                    ("enviadas", n(self.suma(C::Enviadas))),
                    ("con_respuesta", n(self.suma(C::ConRespuesta))),
                    ("memorias", n(self.suma(C::MemoriasRecibidas))),
                    ("companeros", n(self.companeros_que_dan)),
                ]),
            ),
            (
                "das",
                objeto([
                    ("recibidas", n(self.suma(C::Recibidas))),
                    ("contestables", n(self.suma(C::Contestables))),
                    ("memorias", n(self.memorias_entregadas)),
                    ("companeros", n(self.companeros_que_reciben)),
                ]),
            ),
            (
                "perdidas",
                objeto([
                    ("sin_conexion", n(self.suma(C::SinConexion))),
                    ("cortadas", n(self.suma(C::Cortadas))),
                    ("sin_atender", n(self.suma(C::SinAtender))),
                ]),
            ),
            (
                "tramo",
                texto(match self.tramo {
                    Tramo::Dia => "dia",
                    Tramo::Mes => "mes",
                }),
            ),
            ("serie", Valor::Lista(serie)),
        ])
    }
}

/// Los días (contados desde el 1-1-1970) en los que empieza cada punto de la serie.
fn puntos(periodo: Periodo, hoy: i64, primero: Option<i64>) -> (Tramo, Vec<i64>) {
    let dias = |desde: i64| (desde..=hoy).collect::<Vec<_>>();
    let primero = match periodo {
        Periodo::SieteDias => return (Tramo::Dia, dias(hoy - 6)),
        Periodo::TreintaDias => return (Tramo::Dia, dias(hoy - 29)),
        // Sin datos (o con el reloj atrasado respecto a ellos), la serie es solo hoy.
        Periodo::Todo => primero.map_or(hoy, |p| p.min(hoy)),
    };
    if hoy - primero < DIAS_EN_DETALLE {
        return (Tramo::Dia, dias(primero));
    }
    let mut meses = Vec::new();
    let mut mes = inicio_de_mes(hoy);
    while mes >= inicio_de_mes(primero) && meses.len() < MESES_EN_LA_SERIE {
        meses.push(mes);
        mes = inicio_de_mes(mes - 1);
    }
    meses.reverse();
    (Tramo::Mes, meses)
}

/// Las cifras de `periodo` vistas en `ahora_ms` por la zona `zona`. Sobre una base sin migrar (solo
/// lectura) las sumas son cero y las entregas se leen igual.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite; [`ErrorAlmacen::Migracion`] si `ahora_ms` cae
/// fuera del rango de fechas.
pub fn resumen(
    l: &Lectura<'_>,
    periodo: Periodo,
    ahora_ms: i64,
    zona: ZonaHoraria,
) -> Result<ResumenDeTrafico, ErrorAlmacen> {
    let hoy = dia_local(ahora_ms, zona).ok_or_else(|| ErrorAlmacen::Migracion {
        paso: "tráfico de la Colmena".to_owned(),
        detalle: "el instante actual no es una fecha".to_owned(),
    })?;
    let c = l.conexion();
    let migrada = tiene_trafico_de_colmena(c)?;
    let primer_dia = if migrada {
        c.preparar(PRIMER_DIA)?
            .una(&[], |f| f.opcional(0, |f, i| f.texto(i).map(str::to_owned)))?
            .flatten()
    } else {
        None
    };
    let (tramo, inicios) = puntos(periodo, hoy, primer_dia.as_deref().and_then(dia_de_fecha));
    // El día más antiguo que cuenta en los totales; «todo» no tiene ninguno.
    let desde = match periodo {
        Periodo::SieteDias | Periodo::TreintaDias => inicios.first().copied(),
        Periodo::Todo => None,
    };
    let mut serie: Vec<Punto> = inicios
        .iter()
        .map(|d| Punto {
            desde: fecha_de_dia(*d),
            enviadas: 0,
            recibidas: 0,
        })
        .collect();

    let mut sumas = BTreeMap::new();
    let mut companeros = BTreeSet::new();
    if migrada {
        let primero_que_cuenta = desde.map_or_else(String::new, fecha_de_dia);
        let filas = c
            .preparar(FILAS)?
            .filas(&[&primero_que_cuenta, &fecha_de_dia(hoy)], |f| {
                Ok((
                    f.texto(0)?.to_owned(),
                    f.texto(1)?.to_owned(),
                    f.texto(2)?.to_owned(),
                    f.entero(3)?,
                ))
            })?;
        for (dia, cuenta, par, n) in filas {
            let Some(cuenta) = CuentaDeTrafico::desde_texto(&cuenta) else {
                continue;
            };
            let n = u64::try_from(n).unwrap_or(0);
            let suma: &mut u64 = sumas.entry(cuenta).or_default();
            *suma = suma.saturating_add(n);
            if cuenta == CuentaDeTrafico::MemoriasRecibidas && n > 0 && !par.is_empty() {
                companeros.insert(par);
            }
            // El punto es el último que empieza en ese día o antes (las fechas ordenan como texto);
            // lo anterior a los 12 meses solo cuenta en los totales.
            let puesto = serie.partition_point(|p| p.desde <= dia);
            if let Some(p) = puesto.checked_sub(1).and_then(|i| serie.get_mut(i)) {
                match cuenta {
                    CuentaDeTrafico::Enviadas => p.enviadas = p.enviadas.saturating_add(n),
                    CuentaDeTrafico::Recibidas => p.recibidas = p.recibidas.saturating_add(n),
                    CuentaDeTrafico::SinConexion
                    | CuentaDeTrafico::ConRespuesta
                    | CuentaDeTrafico::MemoriasRecibidas
                    | CuentaDeTrafico::Contestables
                    | CuentaDeTrafico::SinAtender
                    | CuentaDeTrafico::Cortadas => {}
                }
            }
        }
    }

    let corte = desde.map_or(i64::MIN, |d| medianoche_de_dia(d, zona));
    let (entregadas, receptores) = c
        .preparar(ENTREGAS)?
        .una(&[&corte], |f| Ok((f.entero(0)?, f.entero(1)?)))?
        .unwrap_or((0, 0));

    Ok(ResumenDeTrafico {
        periodo,
        hoy: fecha_de_dia(hoy),
        primer_dia,
        sumas,
        companeros_que_dan: companeros.len() as u64,
        memorias_entregadas: u64::try_from(entregadas).unwrap_or(0),
        companeros_que_reciben: u64::try_from(receptores).unwrap_or(0),
        tramo,
        serie,
    })
}

#[cfg(test)]
mod pruebas;
