//! Llavero del actualizador: único dueño de QUÉ claves públicas se aceptan para firmar el
//! manifiesto de una release. Es una lista CERRADA incrustada en el ejecutable, con dos huecos
//! pensados para la rotación: la clave VIGENTE y la SIGUIENTE (la de relevo). Nada de la red ni
//! del disco añade, quita ni elige claves: lo único que trae la firma es el identificador de la
//! clave con que se hizo, y solo sirve para buscarla aquí.
//!
//! Lista vacía = CERRADO: si un llavero no lleva ninguna clave, toda verificación falla con
//! [`ErrorLlavero::Vacio`] (que lo dice). El de producción lleva la vigente y la de relevo; no hay
//! clave de pruebas compilada en el producto (las pruebas construyen su propio llavero con un
//! constructor que solo existe en ellas).
//!
//! Cada clave se comprueba al construir el llavero con la política ESTRICTA de Ed25519
//! ([`ClavePublicaEd25519::comprobar_estricta`]): canónica, ni de orden pequeño ni fuera del
//! subgrupo primo. Una clave pegada mal (bytes de otra cosa, un punto de torsión) deja el llavero
//! inutilizable con un error, nunca uno que acepte firmas que no debe.
//!
//! El identificador de una clave ([`IdClave`]) no lo escribe nadie: son los 8 primeros bytes del
//! SHA-256 de la clave pública. Así no puede haber un identificador que apunte a otra clave.
//!
//! # Procedimiento para la clave de producción (lo hace el dueño, fuera de línea)
//!
//! La clave privada (la SEMILLA de 32 bytes) jamás entra en el repositorio, en la CI ni en un
//! registro: vive en un soporte fuera de línea del dueño.
//!
//! 1. Generar el par, en una máquina de confianza y en una carpeta fuera del repositorio:
//!    `cargo run -p engram-motor --example firmar_release -- generar > <soporte>/semilla.txt`.
//!    La salida estándar lleva SOLO la semilla en hexadecimal (64 caracteres); la de errores, el
//!    identificador y la línea que hay que pegar aquí.
//! 2. Pegar la pública en este fichero: sustituir `const VIGENTE: Option<[u8; 32]> = None;` por la
//!    línea que imprimió el paso 1 (`Some([0x.., ...])`), con el identificador en el comentario.
//!    La prueba `el_llavero_de_produccion_es_aceptable` comprueba en la CI que lo pegado es una
//!    clave válida.
//! 3. Para volver a ver la línea a partir de la semilla guardada:
//!    `cargo run -p engram-motor --example firmar_release -- publica < <soporte>/semilla.txt`.
//! 4. Rotación: se genera el par nuevo y su pública va a `SIGUIENTE` en una release firmada aún con
//!    la vigente. Cuando esa release esté extendida, la siguiente se firma con la clave nueva, que
//!    pasa a `VIGENTE`, y `SIGUIENTE` vuelve a `None`. Si la clave vigente se pierde o se filtra,
//!    la release de recuperación se firma con la SIGUIENTE (por eso conviene tenerla puesta siempre).
//!
//! Puerta pública: [`Llavero`], [`IdClave`], [`Hueco`], [`ErrorLlavero`], [`LARGO_ID`].

use crate::cifra::{hex_codificar, sha256, ClavePublicaEd25519};
use crate::error::ErrorFirma;
use std::fmt;

/// Clave pública VIGENTE de producción (identificador 3fb0af5faeb23993).
const VIGENTE: Option<[u8; 32]> = Some([
    0x6d, 0x8d, 0x28, 0xe5, 0x5d, 0x59, 0x89, 0xdc, 0x81, 0xbb, 0x44, 0x15, 0xa9, 0xb7, 0x49, 0x8f,
    0xe0, 0x58, 0xc7, 0x73, 0xf0, 0xe6, 0x05, 0x6b, 0x5a, 0xfa, 0xf0, 0x9e, 0x1e, 0xd6, 0x98, 0x26,
]);

/// Clave pública SIGUIENTE (de relevo) de producción (identificador e95c8df0761f2cf5).
const SIGUIENTE: Option<[u8; 32]> = Some([
    0x79, 0xe6, 0xcc, 0xca, 0x11, 0x0f, 0x08, 0x15, 0x0f, 0xa3, 0x50, 0x60, 0x9b, 0x72, 0x77, 0xe5,
    0x6e, 0xb1, 0x6b, 0xf4, 0x17, 0xba, 0x97, 0x1b, 0x13, 0x48, 0x78, 0x19, 0x38, 0x27, 0xd3, 0x3f,
]);

/// Bytes de un [`IdClave`].
pub const LARGO_ID: usize = 8;

/// Identificador de una clave pública: los [`LARGO_ID`] primeros bytes de su SHA-256. Se escribe
/// en hexadecimal en minúscula. No es secreto ni sirve para nada más que elegir la clave del
/// llavero: la seguridad la da la firma, no el identificador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdClave([u8; LARGO_ID]);

impl IdClave {
    /// El identificador de `publica`.
    pub fn de(publica: &ClavePublicaEd25519) -> IdClave {
        let mut id = [0u8; LARGO_ID];
        id.copy_from_slice(&sha256(publica.bytes())[..LARGO_ID]);
        IdClave(id)
    }

    /// Identificador a partir de sus bytes (lo usa el lector del fichero de firma).
    pub(crate) fn desde_bytes(bytes: [u8; LARGO_ID]) -> IdClave {
        IdClave(bytes)
    }
}

impl fmt::Display for IdClave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex_codificar(&self.0))
    }
}

/// Cuál de los dos huecos del llavero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hueco {
    /// La clave con la que se firman hoy las releases.
    Vigente,
    /// La clave de relevo.
    Siguiente,
}

impl fmt::Display for Hueco {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Hueco::Vigente => "vigente",
            Hueco::Siguiente => "siguiente",
        })
    }
}

/// Por qué el llavero no da una clave, o no se puede construir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorLlavero {
    /// Este ejecutable no lleva ninguna clave de confianza: no puede aceptar ninguna release.
    Vacio,
    /// La firma dice haberse hecho con una clave que este ejecutable no tiene.
    ClaveNoListada {
        /// Identificador que traía la firma.
        id: IdClave,
    },
    /// Una clave del llavero no pasa la comprobación estricta.
    ClaveInaceptable {
        /// Hueco de la clave.
        hueco: Hueco,
        /// Causa.
        causa: ErrorFirma,
    },
    /// Hay clave siguiente sin vigente: la rotación siempre deja una vigente.
    SiguienteSinVigente,
    /// La vigente y la siguiente son la misma clave.
    ClaveRepetida,
}

impl fmt::Display for ErrorLlavero {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Vacio => write!(
                f,
                "este ejecutable no lleva ninguna clave de confianza para releases: no puede \
                 aceptar ninguna actualización (instala la versión nueva a mano)"
            ),
            Self::ClaveNoListada { id } => write!(
                f,
                "la release está firmada con una clave ({id}) que este ejecutable no reconoce"
            ),
            Self::ClaveInaceptable { hueco, causa } => {
                write!(f, "la clave {hueco} del llavero no es aceptable: {causa}")
            }
            Self::SiguienteSinVigente => {
                write!(f, "el llavero tiene clave siguiente pero no vigente")
            }
            Self::ClaveRepetida => {
                write!(
                    f,
                    "la clave vigente y la siguiente del llavero son la misma"
                )
            }
        }
    }
}

impl std::error::Error for ErrorLlavero {}

/// Una clave del llavero con su identificador ya calculado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entrada {
    id: IdClave,
    publica: ClavePublicaEd25519,
}

/// Las claves públicas de confianza. Invariante (la fija `Llavero::con`, único constructor):
/// cada clave pasa la comprobación estricta, no hay siguiente sin vigente y las dos son distintas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Llavero {
    vigente: Option<Entrada>,
    siguiente: Option<Entrada>,
}

impl Llavero {
    /// El llavero de producción, el incrustado en este ejecutable.
    ///
    /// # Errors
    /// [`ErrorLlavero`] si lo incrustado no cumple el invariante (una clave mal pegada): el
    /// actualizador no puede seguir y lo dice.
    pub fn produccion() -> Result<Llavero, ErrorLlavero> {
        Llavero::con(
            VIGENTE.map(ClavePublicaEd25519::desde_bytes),
            SIGUIENTE.map(ClavePublicaEd25519::desde_bytes),
        )
    }

    /// El llavero del proceso en marcha. En un ejecutable de producto es SIEMPRE
    /// [`Llavero::produccion`]; solo con la característica `canal-de-pruebas` (la misma que mueve el
    /// canal, y que el producto no activa) la variable `ENGRAM_LLAVERO_PRUEBAS` puede traer la
    /// clave pública VIGENTE de unas pruebas, en 64 dígitos hexadecimales, para que el flujo de
    /// actualizar se pruebe como proceso real con una release firmada de verdad, o el texto
    /// `vacio` para un llavero sin claves (el de producción ya lleva las suyas y el camino «cerrado»
    /// seguiría necesitando prueba como proceso).
    ///
    /// # Errors
    /// Los de [`Llavero::produccion`]; con la variable de pruebas, [`ErrorLlavero::ClaveInaceptable`]
    /// si no es una clave válida.
    #[cfg_attr(
        not(feature = "canal-de-pruebas"),
        expect(
            unused_variables,
            reason = "la config solo se lee con la puerta de pruebas"
        )
    )]
    pub fn del_proceso(config: &crate::config::Config) -> Result<Llavero, ErrorLlavero> {
        #[cfg(feature = "canal-de-pruebas")]
        if let Some(hex) = config.definida("ENGRAM_LLAVERO_PRUEBAS") {
            // Un texto que no es una clave se rechaza como clave inaceptable: nunca se cae al
            // llavero de producción con una variable de pruebas mal puesta.
            if hex == "vacio" {
                return Llavero::con(None, None);
            }
            let mala = || ErrorLlavero::ClaveInaceptable {
                hueco: Hueco::Vigente,
                causa: ErrorFirma::ClavePublicaInvalida,
            };
            let bytes = crate::cifra::hex_decodificar(hex).map_err(|_| mala())?;
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| mala())?;
            return Llavero::con(Some(ClavePublicaEd25519::desde_bytes(bytes)), None);
        }
        Llavero::produccion()
    }

    /// Llavero de pruebas: el producto solo construye el de [`Llavero::produccion`].
    #[cfg(test)]
    pub(crate) fn de_prueba(
        vigente: Option<ClavePublicaEd25519>,
        siguiente: Option<ClavePublicaEd25519>,
    ) -> Result<Llavero, ErrorLlavero> {
        Llavero::con(vigente, siguiente)
    }

    fn con(
        vigente: Option<ClavePublicaEd25519>,
        siguiente: Option<ClavePublicaEd25519>,
    ) -> Result<Llavero, ErrorLlavero> {
        let entrada = |clave: Option<ClavePublicaEd25519>, hueco| {
            clave
                .map(|publica| {
                    publica
                        .comprobar_estricta()
                        .map(|()| Entrada {
                            id: IdClave::de(&publica),
                            publica,
                        })
                        .map_err(|causa| ErrorLlavero::ClaveInaceptable { hueco, causa })
                })
                .transpose()
        };
        let vigente = entrada(vigente, Hueco::Vigente)?;
        let siguiente = entrada(siguiente, Hueco::Siguiente)?;
        match (&vigente, &siguiente) {
            (None, Some(_)) => return Err(ErrorLlavero::SiguienteSinVigente),
            (Some(v), Some(s)) if v.publica == s.publica => {
                return Err(ErrorLlavero::ClaveRepetida)
            }
            _ => {}
        }
        Ok(Llavero { vigente, siguiente })
    }

    /// ¿No lleva ninguna clave?
    pub fn esta_vacio(&self) -> bool {
        self.vigente.is_none()
    }

    /// La clave del identificador `id` y su hueco.
    ///
    /// # Errors
    /// [`ErrorLlavero::Vacio`] si el llavero no tiene claves (antes que cualquier otra cosa: es lo
    /// que hay que arreglar) y [`ErrorLlavero::ClaveNoListada`] si no está.
    pub fn clave(&self, id: &IdClave) -> Result<(&ClavePublicaEd25519, Hueco), ErrorLlavero> {
        if self.esta_vacio() {
            return Err(ErrorLlavero::Vacio);
        }
        [
            (self.vigente.as_ref(), Hueco::Vigente),
            (self.siguiente.as_ref(), Hueco::Siguiente),
        ]
        .into_iter()
        .find_map(|(e, hueco)| e.filter(|e| e.id == *id).map(|e| (&e.publica, hueco)))
        .ok_or(ErrorLlavero::ClaveNoListada { id: *id })
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::ClavePrivadaEd25519;

    fn publica(n: u8) -> ClavePublicaEd25519 {
        *ClavePrivadaEd25519::desde_semilla([n; 32]).publica()
    }

    #[test]
    fn el_llavero_de_produccion_es_aceptable() {
        // Dice en la CI si lo pegado en las dos constantes es válido (estricta, distintas, con
        // siguiente solo si hay vigente) y que cada una se encuentra por su identificador.
        let l = Llavero::produccion().unwrap();
        assert_eq!(l.esta_vacio(), VIGENTE.is_none());
        for (bytes, hueco) in [(VIGENTE, Hueco::Vigente), (SIGUIENTE, Hueco::Siguiente)] {
            let Some(bytes) = bytes else { continue };
            let publica = ClavePublicaEd25519::desde_bytes(bytes);
            let (hallada, h) = l.clave(&IdClave::de(&publica)).unwrap();
            assert_eq!((*hallada, h), (publica, hueco));
        }
    }

    #[test]
    fn vacio_es_cerrado() {
        let l = Llavero::de_prueba(None, None).unwrap();
        assert!(l.esta_vacio());
        assert_eq!(l.clave(&IdClave::de(&publica(1))), Err(ErrorLlavero::Vacio));
    }

    #[test]
    fn busca_por_identificador_en_los_dos_huecos() {
        let (a, b, c) = (publica(1), publica(2), publica(3));
        let l = Llavero::de_prueba(Some(a), Some(b)).unwrap();
        assert_eq!(l.clave(&IdClave::de(&a)), Ok((&a, Hueco::Vigente)));
        assert_eq!(l.clave(&IdClave::de(&b)), Ok((&b, Hueco::Siguiente)));
        assert_eq!(
            l.clave(&IdClave::de(&c)),
            Err(ErrorLlavero::ClaveNoListada {
                id: IdClave::de(&c)
            })
        );
        assert_eq!(IdClave::de(&a).to_string().len(), 2 * LARGO_ID);
    }

    #[test]
    fn invariantes_de_construccion() {
        let a = publica(1);
        assert_eq!(
            Llavero::de_prueba(None, Some(a)),
            Err(ErrorLlavero::SiguienteSinVigente)
        );
        assert_eq!(
            Llavero::de_prueba(Some(a), Some(a)),
            Err(ErrorLlavero::ClaveRepetida)
        );
        // El neutro (punto de torsión) y un no-punto no entran.
        let mut neutro = [0u8; 32];
        neutro[0] = 1;
        assert_eq!(
            Llavero::de_prueba(Some(ClavePublicaEd25519::desde_bytes(neutro)), None),
            Err(ErrorLlavero::ClaveInaceptable {
                hueco: Hueco::Vigente,
                causa: ErrorFirma::ClavePublicaDebil
            })
        );
        let mut no_punto = [0u8; 32];
        no_punto[0] = 2;
        assert_eq!(
            Llavero::de_prueba(Some(a), Some(ClavePublicaEd25519::desde_bytes(no_punto))),
            Err(ErrorLlavero::ClaveInaceptable {
                hueco: Hueco::Siguiente,
                causa: ErrorFirma::ClavePublicaInvalida
            })
        );
    }
}
