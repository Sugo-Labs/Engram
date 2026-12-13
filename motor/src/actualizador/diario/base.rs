//! Lo que el diario anota de la BASE de datos (pieza P6): la copia previa de un ejecutable
//! conservado, lo anotado de la base mientras se prepara la operación, y el estado de una
//! restauración en curso. Solo datos y su forma en el fichero; las TRANSICIONES que los cambian
//! son del diario ([`super::Diario`]), único dueño de las fases.
//!
//! Formato (dentro de `data/actualizador.json`):
//!
//! ```json
//! "restauracion": { "origen": "colocada", "paso": "apartar", "apartado": 0 },
//! "base": { "esquema_max": 2, "copia": { "base": "<ruta>", "ruta": "<ruta>", "sha256": "<64 hex>" } },
//! "conservados": [ { "version": "5.0.0", "sha256": "<64 hex>", "esquema_max": 2, "copia": null } ]
//! ```
//!
//! Las rutas se guardan ABSOLUTAS y la de la base también: la recuperación tras un corte trabaja
//! sobre los ficheros que se anotaron, aunque la configuración (la ruta de la base) haya
//! cambiado entre dos pasadas. Se acotan a [`MAX_RUTA`] bytes y deben ser UTF-8 (el JSON no
//! representa otra cosa sin pérdida).

use super::{huella, ErrorDiario, Operacion};
use crate::actualizador::campos;
use crate::cifra::Huella;
use crate::json::{self, Valor};
use std::path::{Path, PathBuf};

/// Longitud máxima, en bytes, de una ruta anotada.
pub const MAX_RUTA: usize = 4096;

/// Máximo número de apartado que el diario admite (el que elige el almacén está muy por debajo).
const MAX_APARTADO: u64 = u32::MAX as u64;

const CAMPOS_COPIA: [&str; 3] = ["base", "ruta", "sha256"];
const CAMPOS_BASE: [&str; 2] = ["esquema_max", "copia"];
const CAMPOS_RESTAURACION: [&str; 3] = ["origen", "paso", "apartado"];

/// Una copia previa de la base que se puede restaurar: de qué base es, dónde está y su huella.
/// Invariante (la fija [`CopiaBase::nueva`] y el lector): rutas absolutas, UTF-8, acotadas y
/// distintas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiaBase {
    base: PathBuf,
    copia: PathBuf,
    huella: Huella,
}

impl CopiaBase {
    /// Construye la anotación de una copia hecha de `base` en `copia`, con su `huella`.
    ///
    /// # Errors
    /// [`ErrorDiario::RutaInvalida`] si una ruta no es absoluta, no es UTF-8, supera
    /// [`MAX_RUTA`] o las dos coinciden.
    pub fn nueva(base: PathBuf, copia: PathBuf, huella: Huella) -> Result<CopiaBase, ErrorDiario> {
        validar_ruta(&base, "copia.base")?;
        validar_ruta(&copia, "copia.ruta")?;
        if base == copia {
            return Err(ErrorDiario::RutaInvalida {
                campo: "copia.ruta".to_string(),
            });
        }
        Ok(CopiaBase {
            base,
            copia,
            huella,
        })
    }

    /// La base de la que se hizo (y sobre la que se restaura).
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// El fichero de la copia.
    pub fn copia(&self) -> &Path {
        &self.copia
    }

    /// Huella de la copia al hacerla.
    pub fn huella(&self) -> Huella {
        self.huella
    }
}

fn validar_ruta(ruta: &Path, campo: &str) -> Result<(), ErrorDiario> {
    let valida = ruta.is_absolute() && ruta.to_str().is_some_and(|t| t.len() <= MAX_RUTA);
    if valida {
        Ok(())
    } else {
        Err(ErrorDiario::RutaInvalida {
            campo: campo.to_string(),
        })
    }
}

/// Lo que se anota de la base mientras se prepara una operación (especificación 3.4, paso 5): el
/// esquema máximo que abre el ejecutable que se deja y, si el nuevo sube el esquema, su copia
/// previa. Al conservar el anterior pasa a su [`super::Conservado`]. Datos planos: la regla «si
/// sube, copia obligatoria» la aplica [`super::Diario::anotar_base`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseDelAnterior {
    /// Esquema máximo de base que abre el ejecutable que se deja.
    pub esquema_max: u32,
    /// La copia previa, si se hizo.
    pub copia: Option<CopiaBase>,
}

/// De dónde se empezó a restaurar: a dónde vuelve el diario si la restauración se deshace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origen {
    /// Desde `colocado` (la prueba del nuevo falló): deshacer vuelve a `colocado`.
    Colocada,
    /// Desde `reposo` (vuelta pedida a mano): deshacer vuelve a `reposo`.
    Manual,
}

impl Origen {
    fn nombre(self) -> &'static str {
        match self {
            Self::Colocada => "colocada",
            Self::Manual => "manual",
        }
    }
}

/// Paso de la restauración que se va a dar (se anota ANTES de darlo) o `Hecha`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasoRestauracion {
    /// Copiar la copia previa a un temporal junto a la base y verificarlo. Nada movido aún.
    Copiar,
    /// Apartar la base y sus `-wal`/`-shm` con nombre propio. El temporal está verificado.
    Apartar,
    /// Renombrar el temporal a la base. Lo apartado está completo.
    Colocar,
    /// La copia es la base; falta volver al ejecutable anterior (eso es del intercambio).
    Hecha,
}

impl PasoRestauracion {
    /// El paso que sigue (`None` tras `Hecha`).
    pub fn siguiente(self) -> Option<PasoRestauracion> {
        match self {
            Self::Copiar => Some(Self::Apartar),
            Self::Apartar => Some(Self::Colocar),
            Self::Colocar => Some(Self::Hecha),
            Self::Hecha => None,
        }
    }

    fn nombre(self) -> &'static str {
        match self {
            Self::Copiar => "copiar",
            Self::Apartar => "apartar",
            Self::Colocar => "colocar",
            Self::Hecha => "hecha",
        }
    }
}

/// Una restauración de la base en curso (fase `restaurando`). Datos planos: qué transiciones son
/// legales lo decide el diario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restauracion {
    /// La operación cuya vuelta exige restaurar (su `anterior` es el conservado cuya copia se
    /// restaura).
    pub op: Operacion,
    /// Desde qué fase se empezó.
    pub origen: Origen,
    /// Paso que se va a dar.
    pub paso: PasoRestauracion,
    /// Número del apartado de la base (lo elige el almacén al empezar y no cambia).
    pub apartado: u32,
}

impl Restauracion {
    /// La misma restauración en su paso siguiente (`None` tras `Hecha`).
    pub fn siguiente(self) -> Option<Restauracion> {
        self.paso
            .siguiente()
            .map(|paso| Restauracion { paso, ..self })
    }
}

fn ruta_a_json(ruta: &Path) -> Valor {
    // El invariante de `CopiaBase` garantiza UTF-8; `to_string_lossy` no pierde nada aquí.
    Valor::Texto(ruta.to_string_lossy().into_owned())
}

pub(super) fn copia_a_json(c: Option<&CopiaBase>) -> Valor {
    c.map_or(Valor::Nulo, |c| {
        json::objeto([
            ("base", ruta_a_json(&c.base)),
            ("ruta", ruta_a_json(&c.copia)),
            ("sha256", Valor::Texto(c.huella.to_string())),
        ])
    })
}

pub(super) fn base_a_json(b: Option<&BaseDelAnterior>) -> Valor {
    b.map_or(Valor::Nulo, |b| {
        json::objeto([
            ("esquema_max", Valor::Numero(f64::from(b.esquema_max))),
            ("copia", copia_a_json(b.copia.as_ref())),
        ])
    })
}

pub(super) fn restauracion_a_json(r: Option<&Restauracion>) -> Valor {
    r.map_or(Valor::Nulo, |r| {
        json::objeto([
            ("origen", Valor::Texto(r.origen.nombre().to_string())),
            ("paso", Valor::Texto(r.paso.nombre().to_string())),
            ("apartado", Valor::Numero(f64::from(r.apartado))),
        ])
    })
}

/// Lee una copia anulable del campo de ruta `donde`.
pub(super) fn leer_copia(valor: &Valor, donde: &str) -> Result<Option<CopiaBase>, ErrorDiario> {
    if *valor == Valor::Nulo {
        return Ok(None);
    }
    let prefijo = format!("{donde}.");
    let o = campos::objeto_exacto(valor, donde, &prefijo, &CAMPOS_COPIA)?;
    let ruta = |c: &str| format!("{prefijo}{c}");
    let leer_ruta = |c: &str| -> Result<PathBuf, ErrorDiario> {
        let p = PathBuf::from(campos::texto(o, c, &ruta(c))?);
        validar_ruta(&p, &ruta(c))?;
        Ok(p)
    };
    let base = leer_ruta("base")?;
    let copia = leer_ruta("ruta")?;
    if base == copia {
        return Err(ErrorDiario::RutaInvalida {
            campo: ruta("ruta"),
        });
    }
    Ok(Some(CopiaBase {
        base,
        copia,
        huella: huella(o, "sha256", &ruta("sha256"))?,
    }))
}

/// Lee el esquema máximo anulable del campo de ruta `ruta`.
pub(super) fn leer_esquema(valor: &Valor, ruta: &str) -> Result<Option<u32>, ErrorDiario> {
    match valor {
        Valor::Nulo => Ok(None),
        v => Ok(Some(campos::entero_de(v, ruta, u64::from(u32::MAX))? as u32)),
    }
}

/// Lee el campo `base` (no nulo).
pub(super) fn leer_base(valor: &Valor) -> Result<BaseDelAnterior, ErrorDiario> {
    let o = campos::objeto_exacto(valor, "base", "base.", &CAMPOS_BASE)?;
    let esquema_max = campos::entero(o, "esquema_max", "base.esquema_max", u64::from(u32::MAX))?;
    Ok(BaseDelAnterior {
        esquema_max: esquema_max as u32,
        copia: leer_copia(campos::campo(o, "copia", "base.copia")?, "base.copia")?,
    })
}

/// Lee el campo `restauracion` (no nulo) de la operación `op`.
pub(super) fn leer_restauracion(valor: &Valor, op: Operacion) -> Result<Restauracion, ErrorDiario> {
    let o = campos::objeto_exacto(valor, "restauracion", "restauracion.", &CAMPOS_RESTAURACION)?;
    let desconocido = |texto: &str| ErrorDiario::FaseDesconocida {
        texto: campos::recortar(texto),
    };
    let origen = match campos::texto(o, "origen", "restauracion.origen")? {
        "colocada" => Origen::Colocada,
        "manual" => Origen::Manual,
        otro => return Err(desconocido(otro)),
    };
    let paso = match campos::texto(o, "paso", "restauracion.paso")? {
        "copiar" => PasoRestauracion::Copiar,
        "apartar" => PasoRestauracion::Apartar,
        "colocar" => PasoRestauracion::Colocar,
        "hecha" => PasoRestauracion::Hecha,
        otro => return Err(desconocido(otro)),
    };
    let apartado = campos::entero(o, "apartado", "restauracion.apartado", MAX_APARTADO)? as u32;
    Ok(Restauracion {
        op,
        origen,
        paso,
        apartado,
    })
}
