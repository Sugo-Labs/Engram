//! Lectura del fichero de referencia que genera `tests/datos/gen_almacen_dif.mjs`
//! (`almacen_dif_node.json`): una cabecera, las BASES de partida (cada una una sola vez, porque
//! varios guiones parten de la misma) y los CASOS (una base y un guion con el resultado de Node
//! en cada paso). La forma de cada parte está descrita en la cabecera de ese generador y en
//! `comun_guion.mjs`.

use super::estado::Estado;
use super::guion::Guion;
use super::{lista, requerido, texto, ErrorArnes};
use crate::almacen::pruebas_comunes::leer_referencia;
use crate::json::Valor as Json;

/// Nombre del fichero de referencia dentro de `tests/datos/`.
pub(super) const FICHERO: &str = "almacen_dif_node.json";

/// Lo que dejó Node en un paso.
#[derive(Debug, Clone)]
pub(super) struct PasoReferencia {
    /// Lo que devolvió la operación (o `{"error": {"mensaje": ...}}` si lanzó).
    pub resultado: Json,
    /// Estado de la base tras el paso, como diferencia respecto al anterior.
    pub delta: Json,
    /// Filas completas que Node guardó de algunas tablas en este paso (`{"tabla": [[rowid, ...]]}`),
    /// solo para las operaciones que lo piden (ver `comun_guion.mjs`); DA-1 las necesita para
    /// comprobar fila a fila lo que la huella no distingue.
    pub filas: Option<Json>,
}

/// Un caso listo para reproducir.
#[derive(Debug, Clone)]
pub(super) struct Caso {
    /// Nombre del caso.
    pub nombre: String,
    /// La base de partida: `volcado` (fixture) e `inicial` (esquema y estado según Node).
    pub base: Json,
    /// El guion.
    pub guion: Guion,
    /// Lo que guardó Node por paso (misma longitud que el guion).
    pub pasos: Vec<PasoReferencia>,
}

impl Caso {
    /// Estado inicial de la base según Node.
    pub(super) fn estado_inicial(&self) -> Result<Estado, ErrorArnes> {
        Estado::de_json(requerido(requerido(&self.base, "inicial")?, "estado")?)
    }
}

/// El fichero entero.
#[derive(Debug)]
pub(super) struct Referencia(Json);

impl Referencia {
    /// Lee el fichero de referencia del repositorio. Si falta, el pánico de `leer_referencia`
    /// dice cómo regenerarlo.
    pub(super) fn cargar() -> Referencia {
        Referencia(leer_referencia(FICHERO))
    }

    /// Nombres del vocabulario de operaciones que conoce el lado de Node.
    pub(super) fn operaciones(&self) -> Result<Vec<String>, ErrorArnes> {
        match requerido(requerido(&self.0, "cabecera")?, "operaciones")? {
            Json::Objeto(o) => Ok(o.iter().map(|(k, _)| k.to_owned()).collect()),
            _ => Err(ErrorArnes::Formato("«operaciones» no es un objeto".into())),
        }
    }

    /// Todos los casos, en el orden del fichero.
    pub(super) fn casos(&self) -> Result<Vec<Caso>, ErrorArnes> {
        lista(&self.0, "casos")?
            .iter()
            .map(|c| self.caso_de(c))
            .collect()
    }

    /// El caso de ese nombre.
    pub(super) fn caso(&self, nombre: &str) -> Result<Caso, ErrorArnes> {
        for c in lista(&self.0, "casos")? {
            if texto(c, "nombre")? == nombre {
                return self.caso_de(c);
            }
        }
        Err(ErrorArnes::Formato(format!("no hay el caso «{nombre}»")))
    }

    fn caso_de(&self, c: &Json) -> Result<Caso, ErrorArnes> {
        let base = requerido(requerido(&self.0, "bases")?, texto(c, "base")?)?.clone();
        let guion = Guion::de_json(requerido(c, "guion")?)?;
        let pasos: Vec<PasoReferencia> = lista(c, "pasos")?
            .iter()
            .map(|p| {
                Ok(PasoReferencia {
                    resultado: requerido(p, "resultado")?.clone(),
                    delta: requerido(p, "estado")?.clone(),
                    filas: p.campo("filas").cloned(),
                })
            })
            .collect::<Result<_, ErrorArnes>>()?;
        if pasos.len() != guion.pasos.len() {
            return Err(ErrorArnes::Formato(format!(
                "el caso «{}» tiene {} pasos en el guion y {} resultados de Node",
                guion.nombre,
                guion.pasos.len(),
                pasos.len()
            )));
        }
        Ok(Caso {
            nombre: guion.nombre.clone(),
            base,
            guion,
            pasos,
        })
    }
}
