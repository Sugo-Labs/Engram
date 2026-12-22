//! Genoma (ADN) de Engram: cargador de `recursos/adn.json` (porte de `src/adn.js`).
//!
//! Por qué se LEE del disco en cada uso y no se incrusta: el genoma es una única fuente de
//! datos común a Node y a Rust y la regla del proyecto es que editar `recursos/adn.json` lo
//! reemplaza por completo sin recompilar (el hook lo lee fresco cada sesión). Un literal en el
//! ejecutable driftearía en la primera edición y obligaría a recompilar para cambiar un texto.
//!
//! Lo que expone es exactamente lo que exporta `src/adn.js`: la versión (`ADN_VERSION`), la
//! referencia (`ENGRAM_REFERENCE`), los reflejos (`ENGRAM_REFLEXES`) y el conjunto
//! (`SUGO_ENGRAM_ADN`: referencia seguida de los reflejos re-marcados como tales). La clase de
//! un Spark es su PERTENENCIA a una lista, no un campo escrito a mano (así no se puede
//! olvidar): aquí se modela con [`Clase`] y se deduce de la lista de origen.
//!
//! Divergencia aceptada con Node: un Spark sin `id`, `trigger` o `lesson` de tipo texto se
//! rechaza al cargar (Node lo pintaría como `undefined` en el bloque). Es un dato propio del
//! proyecto y fallar alto y temprano es mejor que inyectar basura al modelo.
//!
//! Puerta pública: [`Adn`], [`Spark`], [`Clase`], [`ErrorAdn`], [`VersionAdn`], [`ruta_adn`]; la composición
//! del bloque de arranque vive en [`compositor`].

pub mod compositor;
pub mod consola;

#[cfg(test)]
mod pruebas_consola;

use crate::json::{leer, Valor};
use crate::lectura_acotada::{leer_acotado, TOPE_CONFIGURACION};
use std::fmt;
use std::path::{Path, PathBuf};

/// Clase de un Spark del genoma, deducida de la lista en la que vive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Conocimiento que se consulta (bajo demanda).
    Referencia,
    /// Hábito que el agente dispara solo (se inyecta cada sesión).
    Reflejo,
}

/// Un Spark del genoma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spark {
    /// Identificador (`adn-NNN`).
    pub id: String,
    /// Situación-llave.
    pub trigger: String,
    /// Regla asociada: lo que se inyecta al modelo junto al trigger.
    pub lesson: String,
    /// Clase (por pertenencia a lista).
    pub clase: Clase,
    /// Evento de hook que re-dispara el reflejo (solo los reflejos con tap).
    pub event: Option<String>,
    /// Patrón de herramienta del tap.
    pub matcher: Option<String>,
    /// Texto breve del tap.
    pub tap: Option<String>,
}

/// El genoma completo, tal como lo exporta `src/adn.js`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adn {
    /// `ADN_VERSION`.
    pub version: String,
    /// `ENGRAM_REFERENCE`, en el orden del fichero.
    pub referencia: Vec<Spark>,
    /// `ENGRAM_REFLEXES`, en el orden del fichero.
    pub reflejos: Vec<Spark>,
}

/// Versión del genoma comparable por componentes numéricos (`1.9` < `1.28`; `1.28` = `1.28.0`).
/// Dueño único de la comparación entre genomas.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct VersionAdn(Vec<u64>);

impl VersionAdn {
    /// `None` si alguna componente no es un número: una versión así no se compara con ninguna.
    pub fn leer(texto: &str) -> Option<Self> {
        let mut partes = texto
            .split('.')
            .map(|p| {
                p.bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| p.parse().ok())
                    .flatten()
            })
            .collect::<Option<Vec<u64>>>()?;
        while partes.last() == Some(&0) {
            partes.pop();
        }
        Some(Self(partes))
    }
}

/// Fallo al cargar el genoma: fichero ausente, JSON inválido o forma inesperada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorAdn {
    /// Ruta del fichero de datos.
    pub ruta: PathBuf,
    /// Causa concreta, en texto.
    pub detalle: String,
}

impl fmt::Display for ErrorAdn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "no se pudo cargar el genoma ADN desde {}: {}",
            self.ruta.display(),
            self.detalle
        )
    }
}

impl std::error::Error for ErrorAdn {}

/// Ubicación del fichero de datos bajo la raíz de instalación.
pub fn ruta_adn(raiz: &Path) -> PathBuf {
    raiz.join("recursos").join("adn.json")
}

impl Adn {
    /// Lee y valida el fichero de datos de `ruta`.
    ///
    /// Valida lo mismo que el cargador de Node (`version` texto, `referencia` y `reflejos`
    /// listas): un genoma ausente o corrupto dejaría al agente sin reflejos en silencio, así que
    /// se falla alto y temprano.
    ///
    /// # Errors
    ///
    /// [`ErrorAdn`] si el fichero falta o no se puede leer, no es JSON válido, o no trae `version`
    /// como texto y `referencia` y `reflejos` como listas.
    pub fn cargar(ruta: &Path) -> Result<Self, ErrorAdn> {
        Self::desde_datos(&leer_datos(ruta)?, ruta)
    }

    /// Como [`Adn::cargar`] pero sobre bytes ya en memoria (`ruta` solo rotula el error). Existe
    /// para que el instalador planifique con el genoma incrustado cuando aún no está en disco, sin
    /// escribirlo antes de la confirmación del usuario.
    ///
    /// # Errors
    /// [`ErrorAdn`] si no es JSON o no tiene la forma esperada.
    pub fn desde_bytes(bytes: &[u8], ruta: &Path) -> Result<Self, ErrorAdn> {
        Self::desde_datos(&datos_de_bytes(bytes, ruta)?, ruta)
    }

    /// Valida y convierte los datos ya leídos de `ruta` (que solo se usa para el mensaje).
    fn desde_datos(datos: &Valor, ruta: &Path) -> Result<Self, ErrorAdn> {
        let fallo = |detalle: String| ErrorAdn {
            ruta: ruta.to_path_buf(),
            detalle,
        };
        let version = datos.campo("version").and_then(Valor::como_texto);
        let referencia = datos.campo("referencia").and_then(Valor::como_lista);
        let reflejos = datos.campo("reflejos").and_then(Valor::como_lista);
        let (Some(version), Some(referencia), Some(reflejos)) = (version, referencia, reflejos)
        else {
            return Err(fallo(
                "se esperan las claves version (texto), referencia y reflejos (listas)".to_string(),
            ));
        };
        Ok(Self {
            version: version.to_string(),
            referencia: sparks_de(referencia, Clase::Referencia).map_err(fallo)?,
            reflejos: sparks_de(reflejos, Clase::Reflejo).map_err(fallo)?,
        })
    }

    /// El conjunto (`SUGO_ENGRAM_ADN`) como JSON CRUDO, con todos los campos del fichero en su
    /// orden, y el genoma ya validado. Los reflejos llevan `kind: "reflex"` (ensamblaje de
    /// `src/adn.js`: `{ ...spark, kind: 'reflex' }`, que respeta la posición de un `kind` previo).
    ///
    /// Por qué existe además de [`Adn::conjunto`]: [`Spark`] solo conserva lo que consume el
    /// compositor, y `get-adn --json` vuelca el objeto entero (`adn_version`, `topic`, `evidence`...).
    ///
    /// # Errors
    /// [`ErrorAdn`] si el fichero falta, no es JSON o no tiene la forma esperada.
    pub fn conjunto_json(ruta: &Path) -> Result<Valor, ErrorAdn> {
        let datos = leer_datos(ruta)?;
        Self::desde_datos(&datos, ruta)?;
        let lista = |c: &str| datos.campo(c).and_then(Valor::como_lista).unwrap_or(&[]);
        let mut conjunto: Vec<Valor> = lista("referencia").to_vec();
        for spark in lista("reflejos") {
            let mut s = spark.clone();
            if let Valor::Objeto(o) = &mut s {
                o.insertar("kind", Valor::Texto("reflex".to_string()));
            }
            conjunto.push(s);
        }
        Ok(Valor::Lista(conjunto))
    }

    /// Carga el genoma de la raíz de instalación (lectura fresca en cada llamada).
    ///
    /// # Errors
    ///
    /// Los de [`Adn::cargar`].
    pub fn de_raiz(raiz: &Path) -> Result<Self, ErrorAdn> {
        Self::cargar(&ruta_adn(raiz))
    }

    /// `SUGO_ENGRAM_ADN`: la referencia seguida de los reflejos, en ese orden.
    pub fn conjunto(&self) -> impl Iterator<Item = &Spark> {
        self.referencia.iter().chain(self.reflejos.iter())
    }
}

/// Lee y parsea el fichero de datos (la E/S común a [`Adn::cargar`] y [`Adn::conjunto_json`]).
fn leer_datos(ruta: &Path) -> Result<Valor, ErrorAdn> {
    let bytes = leer_acotado(ruta, TOPE_CONFIGURACION).map_err(|e| ErrorAdn {
        ruta: ruta.to_path_buf(),
        detalle: e.to_string(),
    })?;
    datos_de_bytes(&bytes, ruta)
}

/// Parsea los bytes del genoma (la parte sin E/S de [`leer_datos`]).
fn datos_de_bytes(bytes: &[u8], ruta: &Path) -> Result<Valor, ErrorAdn> {
    leer(&String::from_utf8_lossy(bytes)).map_err(|e| ErrorAdn {
        ruta: ruta.to_path_buf(),
        detalle: e.to_string(),
    })
}

/// Convierte una lista JSON de Sparks. `id`, `trigger` y `lesson` son obligatorios (texto).
fn sparks_de(lista: &[Valor], clase: Clase) -> Result<Vec<Spark>, String> {
    lista
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let texto = |c: &str| v.campo(c).and_then(Valor::como_texto);
            let (Some(id), Some(trigger), Some(lesson)) =
                (texto("id"), texto("trigger"), texto("lesson"))
            else {
                return Err(format!(
                    "el Spark {i} no tiene id, trigger y lesson de tipo texto"
                ));
            };
            // Un campo del tap vacío equivale a ausente (en Node es `falsy`).
            let opcional = |c: &str| texto(c).filter(|t| !t.is_empty()).map(str::to_string);
            Ok(Spark {
                id: id.to_string(),
                trigger: trigger.to_string(),
                lesson: lesson.to_string(),
                clase,
                event: opcional("event"),
                matcher: opcional("matcher"),
                tap: opcional("tap"),
            })
        })
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    /// Un `adn.json` con `contenido` en una carpeta propia que se recoge al soltarla (también si
    /// la prueba falla); el llamador la mantiene viva mientras use la ruta.
    fn escribir_temporal(contenido: &str) -> (Carpeta, PathBuf) {
        let d = Carpeta::nueva();
        let f = d.fichero("adn.json");
        let _ = std::fs::write(&f, contenido);
        (d, f)
    }

    #[test]
    fn rechaza_formas_invalidas() {
        for malo in [
            "",
            "{",
            "[]",
            r#"{"version":1,"referencia":[],"reflejos":[]}"#,
            r#"{"version":"1","referencia":[{"id":"a"}],"reflejos":[]}"#,
        ] {
            let (_carpeta, f) = escribir_temporal(malo);
            assert!(Adn::cargar(&f).is_err(), "{malo}");
        }
    }

    #[test]
    fn las_versiones_se_comparan_por_componentes() {
        let v = |t: &str| VersionAdn::leer(t).unwrap_or_else(|| panic!("{t}"));
        assert!(v("1.9") < v("1.28"));
        assert!(v("1.28") < v("1.29"));
        assert!(v("1.29") < v("2.0"));
        assert_eq!(v("1.28"), v("1.28.0"));
        for malo in ["", "t-1", "1.", "1.x", "+1.2", " 1.2", "1.2-rc1"] {
            assert_eq!(VersionAdn::leer(malo), None, "{malo:?}");
        }
    }

    #[test]
    fn la_clase_sale_de_la_lista() {
        let (_carpeta, f) = escribir_temporal(
            r#"{"version":"9","referencia":[{"id":"r","trigger":"t","lesson":"l"}],
               "reflejos":[{"id":"x","trigger":"t","lesson":"l","event":"E","tap":"p"}]}"#,
        );
        let a = Adn::cargar(&f).unwrap_or_else(|e| panic!("{e}"));
        let ids: Vec<(&str, Clase)> = a.conjunto().map(|s| (s.id.as_str(), s.clase)).collect();
        assert_eq!(ids, [("r", Clase::Referencia), ("x", Clase::Reflejo)]);
        assert_eq!(a.reflejos[0].matcher, None);
    }
}
