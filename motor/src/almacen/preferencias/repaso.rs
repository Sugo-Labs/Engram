//! Estado del repaso de una sesión MCP: qué capas ha leído en modo repaso y en qué revisión.
//!
//! Es el ÚNICO dueño de la regla «para proponer un plan hay que haber repasado TODAS las capas en
//! la revisión vigente» (spec §7.1 y §7.2). El estado es puro (sin base ni reloj): lo guarda quien
//! tiene la sesión (`demonio::sesiones`, en memoria y por sesión MCP) y `set_preference` solo le
//! pregunta si falta algo. Va en memoria y no en `marcas_de_hook` porque el manejador de una
//! herramienta MCP solo conoce el identificador de su proceso MCP, no el `session_id` de los hooks
//! (spec §8): el repaso se anota y se consulta SIEMPRE en el mismo lado, el de las herramientas.
//!
//! Una lectura en repaso solo vale para la revisión en que se hizo: si otra sesión guarda un
//! cambio, las anotaciones anteriores dejan de contar y hay que repasar de nuevo, porque el plan
//! se pensó sobre un conjunto que ya no es el vigente.
//!
//! Puerta pública: [`Repaso`].

use std::collections::BTreeMap;

use super::{error, nombre_visible, Conjunto, Revision};
use crate::almacen::capas::CAPA_BASE;
use crate::error::{ErrorAlmacen, MotivoPreferencias};

/// Capas leídas en modo repaso por una sesión, cada una con la revisión en que se leyó.
// `BTreeMap` y no `HashMap` para que `nuevo` sea `const` (las pruebas lo guardan en un `static`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repaso {
    leidas: BTreeMap<String, Revision>,
}

impl Repaso {
    /// Estado vacío: nada repasado.
    pub const fn nuevo() -> Repaso {
        Repaso {
            leidas: BTreeMap::new(),
        }
    }

    /// Anota que `capa` (nombre visible: `base` incluida) se leyó en modo repaso en `revision`.
    /// Releerla en otra revisión sustituye la anotación anterior.
    pub fn anotar(&mut self, capa: &str, revision: Revision) {
        self.leidas.insert(capa.to_owned(), revision);
    }

    /// Capas del conjunto (la base primero y luego las del registro, por nombre) que NO se han
    /// leído en modo repaso en la revisión vigente de `conjunto`.
    pub fn faltan(&self, conjunto: &Conjunto) -> Vec<String> {
        let vigente = conjunto.revision;
        std::iter::once(CAPA_BASE.to_owned())
            .chain(
                conjunto
                    .capas
                    .iter()
                    .map(|c| nombre_visible(Some(&c.nombre)).to_owned()),
            )
            .filter(|capa| self.leidas.get(capa) != Some(&vigente))
            .collect()
    }

    /// La comprobación que pide `set_preference` antes de aceptar un plan.
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::CapasSinRepasar`] con las capas que faltan, si falta alguna.
    pub fn exigir(&self, conjunto: &Conjunto) -> Result<(), ErrorAlmacen> {
        let faltan = self.faltan(conjunto);
        if faltan.is_empty() {
            return Ok(());
        }
        Err(error(MotivoPreferencias::CapasSinRepasar {
            revision: conjunto.revision.valor(),
            faltan,
        }))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::capas::{Capa, CuandoDeCapa, NombreDeCapa, PatronesDeCapa};

    fn capa(nombre: &str) -> Capa {
        Capa {
            nombre: NombreDeCapa::nuevo(nombre).unwrap(),
            cuando: CuandoDeCapa::nuevo("cuando toca").unwrap(),
            ficheros: PatronesDeCapa::nuevos::<&str>(&[]).unwrap(),
            creada_en: 0,
            actualizada_en: 0,
        }
    }

    fn conjunto(revision: i64, capas: &[&str]) -> Conjunto {
        Conjunto {
            revision: Revision::nueva(revision).unwrap(),
            capas: capas.iter().map(|c| capa(c)).collect(),
            entradas: Vec::new(),
        }
    }

    #[test]
    fn sin_anotar_faltan_la_base_y_todas_las_capas() {
        let c = conjunto(0, &["php-js", "rust"]);
        assert_eq!(Repaso::nuevo().faltan(&c), ["base", "php-js", "rust"]);
    }

    #[test]
    fn con_solo_la_base_registrada_basta_repasar_la_base() {
        let mut r = Repaso::nuevo();
        let c = conjunto(0, &[]);
        assert!(r.exigir(&c).is_err());
        r.anotar("base", Revision::CERO);
        assert!(r.exigir(&c).is_ok());
    }

    #[test]
    fn solo_cuentan_las_lecturas_de_la_revision_vigente() {
        let mut r = Repaso::nuevo();
        let vieja = conjunto(3, &["rust"]);
        r.anotar("base", vieja.revision);
        r.anotar("rust", vieja.revision);
        assert!(r.exigir(&vieja).is_ok());
        // Otra sesión guardó: la revisión sube y todo hay que repasarlo otra vez.
        let nueva = conjunto(4, &["rust"]);
        assert_eq!(r.faltan(&nueva), ["base", "rust"]);
        r.anotar("rust", nueva.revision);
        assert_eq!(r.faltan(&nueva), ["base"]);
    }

    #[test]
    fn el_error_nombra_las_capas_que_faltan() {
        let mut r = Repaso::nuevo();
        let c = conjunto(2, &["php-js", "rust"]);
        r.anotar("base", c.revision);
        r.anotar("rust", c.revision);
        let e = r.exigir(&c).unwrap_err().to_string();
        assert!(e.contains("«php-js»"), "{e}");
        assert!(!e.contains("«rust»") && !e.contains("«base»"), "{e}");
        assert!(e.contains("revisión vigente (2)"), "{e}");
    }
}
