//! Qué es una versión de Engram y cómo se comparan: dueño único de ambas cosas para el
//! actualizador (el aviso de versión nueva, el rechazo de retroceso, la comprobación de que un
//! ejecutable es el que dice el manifiesto).
//!
//! Forma aceptada: `X.Y.Z` con un prefijo `v` opcional (los tags de release son `vX.Y.Z`), tres
//! componentes decimales sin signo, sin ceros a la izquierda, cada uno cabe en `u32`; sin
//! pre-releases ni metadatos de construcción, sin espacios (`parseSemver` de
//! `src/update-check.js` aceptaba además ceros a la izquierda y recortaba espacios; ver D-483).
//!
//! Por qué estricto y por qué ceros fuera: `1.02.3` y `1.2.3` compararían iguales y serían textos
//! distintos, y un manifiesto firmado con la forma ambigua burlaría una comparación por texto.
//! Una sola forma de escribir cada versión.
//!
//! Puerta pública: [`Version`], [`ErrorVersion`].

// El recorte del texto rechazado es la misma regla que la de los campos del manifiesto y del
// diario (texto ajeno en un error, acotado): un solo dueño, `campos`.
use super::campos::recortar;
use std::fmt;

/// Por qué un texto no es una versión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorVersion {
    /// No tiene la forma `[v]X.Y.Z` con tres números decimales (cubre vacío, pre-releases,
    /// espacios y componentes que faltan o sobran).
    Forma {
        /// El texto recibido, recortado.
        texto: String,
    },
    /// Un componente empieza por cero y no es el cero solo.
    CeroInicial {
        /// El texto recibido, recortado.
        texto: String,
    },
    /// Un componente no cabe en `u32`.
    Desborde {
        /// El texto recibido, recortado.
        texto: String,
    },
}

impl fmt::Display for ErrorVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Forma { texto } => write!(f, "«{texto}» no es una versión X.Y.Z"),
            Self::CeroInicial { texto } => {
                write!(f, "«{texto}» lleva ceros a la izquierda en un componente")
            }
            Self::Desborde { texto } => {
                write!(f, "«{texto}» tiene un componente demasiado grande")
            }
        }
    }
}

impl std::error::Error for ErrorVersion {}

/// La versión del paquete en un `static`: su dirección es la que [`Version::texto_del_ejecutable`]
/// opaca con `black_box`, lo que obliga a guardar los bytes enteros en el binario.
static TEXTO_DEL_EJECUTABLE: &str = env!("CARGO_PKG_VERSION");

/// Una versión `mayor.menor.parche`. El orden derivado compara campo a campo en ese orden, que es
/// el orden de versiones (por eso `1.10.0 > 1.9.0`: se comparan números, no texto).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    mayor: u32,
    menor: u32,
    parche: u32,
}

impl Version {
    /// Construye una versión desde sus tres componentes.
    pub const fn nueva(mayor: u32, menor: u32, parche: u32) -> Version {
        Version {
            mayor,
            menor,
            parche,
        }
    }

    /// Lee `[v]X.Y.Z`.
    ///
    /// # Errors
    /// [`ErrorVersion`] si no tiene esa forma, un componente lleva ceros a la izquierda o no cabe
    /// en `u32`.
    pub fn leer(texto: &str) -> Result<Version, ErrorVersion> {
        let cuerpo = texto.strip_prefix('v').unwrap_or(texto);
        let forma = || ErrorVersion::Forma {
            texto: recortar(texto),
        };
        let mut partes = cuerpo.split('.');
        let (Some(a), Some(b), Some(c), None) =
            (partes.next(), partes.next(), partes.next(), partes.next())
        else {
            return Err(forma());
        };
        // Solo dígitos ASCII: `u32::from_str` admitiría un `+` inicial.
        if [a, b, c]
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|d| d.is_ascii_digit()))
        {
            return Err(forma());
        }
        if [a, b, c].iter().any(|p| p.len() > 1 && p.starts_with('0')) {
            return Err(ErrorVersion::CeroInicial {
                texto: recortar(texto),
            });
        }
        let numero = |p: &str| {
            p.parse::<u32>().map_err(|_| ErrorVersion::Desborde {
                texto: recortar(texto),
            })
        };
        Ok(Version {
            mayor: numero(a)?,
            menor: numero(b)?,
            parche: numero(c)?,
        })
    }

    /// La versión de ESTE ejecutable: la del paquete con el que se compiló (la hereda del
    /// `Cargo.toml` raíz). En 5.0 deja de salir de `package.json` (spec del actualizador, 3.9).
    ///
    /// # Errors
    /// [`ErrorVersion`] si el `Cargo.toml` declara una versión que no es `X.Y.Z` (una prueba lo
    /// impide en el repositorio).
    pub fn del_ejecutable() -> Result<Version, ErrorVersion> {
        Version::leer(Version::texto_del_ejecutable())
    }

    /// El texto de la versión de ESTE ejecutable (`X.Y.Z`), tal cual lo declara el `Cargo.toml`
    /// raíz. Dueño único: todo el producto (`--version`, el saludo del demonio, el doctor, el
    /// instalador, el `User-Agent`) la pide aquí y nadie lee `CARGO_PKG_VERSION` por su cuenta.
    ///
    /// Invariante: el texto vive CONTIGUO en los datos de solo lectura del binario y se lee de
    /// ahí en cada llamada. Sin `black_box`, con `opt-level = 3` el compilador pliega
    /// `env!(..).to_string()` a escrituras inmediatas troceadas (`"4.22"` + `".1"`), la versión
    /// deja de aparecer entera en el binario y el parcheo de las pruebas del actualizador (que
    /// fabrica «otra versión» sustituyendo ese texto) deja el ejecutable diciendo la vieja.
    pub fn texto_del_ejecutable() -> &'static str {
        std::hint::black_box(TEXTO_DEL_EJECUTABLE)
    }

    /// Componente mayor.
    pub const fn mayor(&self) -> u32 {
        self.mayor
    }

    /// Componente menor.
    pub const fn menor(&self) -> u32 {
        self.menor
    }

    /// Componente de parche.
    pub const fn parche(&self) -> u32 {
        self.parche
    }
}

/// Forma canónica `X.Y.Z`, sin `v`: la que viaja en el manifiesto y en los nombres de artefacto.
impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.mayor, self.menor, self.parche)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::campos::MAX_TEXTO_EN_ERROR;

    fn v(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    #[test]
    fn con_y_sin_v_son_iguales_y_se_muestran_sin_v() {
        assert_eq!(v("1.2.3"), v("v1.2.3"));
        assert_eq!(v("v4.22.1").to_string(), "4.22.1");
        assert_eq!(v("0.0.0"), Version::nueva(0, 0, 0));
    }

    #[test]
    fn orden_numerico_no_lexicografico() {
        assert!(v("1.10.0") > v("1.9.0"));
        assert!(v("1.2.10") > v("1.2.9"));
        assert!(v("2.0.0") > v("1.99.99"));
        assert!(v("1.2.3") < v("1.3.0"));
        let mut lista = [v("1.10.0"), v("1.2.0"), v("1.9.0"), v("0.99.0")];
        lista.sort();
        let texto: Vec<String> = lista.iter().map(Version::to_string).collect();
        assert_eq!(texto, ["0.99.0", "1.2.0", "1.9.0", "1.10.0"]);
    }

    #[test]
    fn rechaza_lo_que_no_es_x_y_z() {
        for mala in [
            "",
            "v",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.3-rc1",
            "1.2.3+b",
            "1..3",
            ".1.2",
            "1.2.",
            "V1.2.3",
            "vv1.2.3",
            " 1.2.3",
            "1.2.3 ",
            "1.2.3\n",
            "-1.2.3",
            "+1.2.3",
            "1.+2.3",
            "1.2.x",
            "１.２.３",
            "1,2,3",
        ] {
            assert!(
                matches!(Version::leer(mala), Err(ErrorVersion::Forma { .. })),
                "{mala:?}"
            );
        }
    }

    #[test]
    fn rechaza_ceros_a_la_izquierda_pero_admite_el_cero() {
        assert!(matches!(
            Version::leer("1.02.3"),
            Err(ErrorVersion::CeroInicial { .. })
        ));
        assert!(matches!(
            Version::leer("01.2.3"),
            Err(ErrorVersion::CeroInicial { .. })
        ));
        assert!(matches!(
            Version::leer("1.2.00"),
            Err(ErrorVersion::CeroInicial { .. })
        ));
        assert_eq!(v("1.0.0").to_string(), "1.0.0");
    }

    #[test]
    fn desbordes() {
        assert_eq!(v("4294967295.0.0").mayor(), u32::MAX);
        for malo in [
            "4294967296.0.0",
            "1.4294967296.0",
            "1.0.99999999999",
            "1.0.99999999999999999999999999",
        ] {
            assert!(
                matches!(Version::leer(malo), Err(ErrorVersion::Desborde { .. })),
                "{malo}"
            );
        }
    }

    #[test]
    fn el_texto_del_error_va_acotado() {
        let largo = "9".repeat(10_000);
        let Err(ErrorVersion::Forma { texto }) = Version::leer(&largo) else {
            panic!("debía ser de forma");
        };
        assert_eq!(texto.chars().count(), MAX_TEXTO_EN_ERROR);
    }

    #[test]
    fn la_version_del_ejecutable_es_la_del_cargo() {
        let en_marcha = Version::del_ejecutable().unwrap();
        assert_eq!(en_marcha.to_string(), env!("CARGO_PKG_VERSION"));
        assert_eq!(Version::texto_del_ejecutable(), env!("CARGO_PKG_VERSION"));
    }
}
