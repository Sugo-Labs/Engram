//! Estado del repaso de una sesión MCP: qué capas ha leído en modo repaso y en qué revisión.
//!
//! Es el ÚNICO dueño de la regla «para proponer un plan hay que haber repasado TODAS las capas en
//! la revisión vigente» (spec §7.1 y §7.2). El estado es puro (sin base ni reloj): lo guarda quien
//! tiene la sesión (`demonio::sesiones`, en memoria y por sesión MCP) y `set_preference` solo le
//! pregunta si falta algo. Va en memoria y no en `marcas_de_hook` porque el manejador de una
//! herramienta MCP solo conoce el identificador de su proceso MCP, no el `session_id` de los hooks
//! (spec §8): el repaso se anota y se consulta SIEMPRE en el mismo lado, el de las herramientas.
//!
//! Una capa que no cabe en una respuesta se lee en varias partes y cuenta como leída cuando se han
//! visto todas: nadie cambia el conjunto sin haberlo visto entero.
//!
//! Una lectura en repaso solo vale para la revisión en que se hizo: si otra sesión guarda un
//! cambio, las anotaciones anteriores dejan de contar y hay que repasar de nuevo, porque el plan
//! se pensó sobre un conjunto que ya no es el vigente.
//!
//! Puerta pública: [`Repaso`] y [`Parte`].

use std::collections::{BTreeMap, BTreeSet};

use super::{error, nombre_visible, Conjunto, Revision};
use crate::almacen::capas::CAPA_BASE;
use crate::error::{CapaSinRepasar, ErrorAlmacen, MotivoPreferencias};

/// Una de las partes en que se entrega una lectura: siempre `1 <= numero <= total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parte {
    numero: usize,
    total: usize,
}

impl Parte {
    /// La parte `numero` de `total`, o `None` si no existe.
    pub fn nueva(numero: usize, total: usize) -> Option<Parte> {
        (1..=total)
            .contains(&numero)
            .then_some(Parte { numero, total })
    }
}

/// Lo leído de una capa en una revisión.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Leida {
    revision: Revision,
    total: usize,
    partes: BTreeSet<usize>,
}

/// Capas leídas en modo repaso por una sesión, cada una con la revisión en que se leyó.
// `BTreeMap` y no `HashMap` para que `nuevo` sea `const` (las pruebas lo guardan en un `static`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Repaso {
    leidas: BTreeMap<String, Leida>,
}

impl Repaso {
    /// Estado vacío: nada repasado.
    pub const fn nuevo() -> Repaso {
        Repaso {
            leidas: BTreeMap::new(),
        }
    }

    /// Anota que la `parte` de `capa` (nombre visible: `base` incluida) se leyó en modo repaso en
    /// `revision`. Leerla en otra revisión, o repartida de otra forma, descarta lo anterior.
    pub fn anotar(&mut self, capa: &str, revision: Revision, parte: Parte) {
        let nueva = Leida {
            revision,
            total: parte.total,
            partes: BTreeSet::new(),
        };
        let leida = self
            .leidas
            .entry(capa.to_owned())
            .or_insert_with(|| nueva.clone());
        if (leida.revision, leida.total) != (revision, parte.total) {
            *leida = nueva;
        }
        leida.partes.insert(parte.numero);
    }

    /// Capas del conjunto (la base primero y luego las del registro, por nombre) que NO se han
    /// leído enteras en modo repaso en la revisión vigente de `conjunto`.
    pub fn faltan(&self, conjunto: &Conjunto) -> Vec<CapaSinRepasar> {
        let vigente = conjunto.revision;
        std::iter::once(CAPA_BASE.to_owned())
            .chain(
                conjunto
                    .capas
                    .iter()
                    .map(|c| nombre_visible(Some(&c.nombre)).to_owned()),
            )
            .filter_map(|capa| {
                let partes = match self.leidas.get(&capa) {
                    Some(l) if l.revision == vigente => {
                        let faltan: Vec<usize> =
                            (1..=l.total).filter(|n| !l.partes.contains(n)).collect();
                        if faltan.is_empty() {
                            return None;
                        }
                        faltan
                    }
                    _ => Vec::new(),
                };
                Some(CapaSinRepasar { capa, partes })
            })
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

    const UNICA: Parte = Parte {
        numero: 1,
        total: 1,
    };

    fn nombres(r: &Repaso, c: &Conjunto) -> Vec<String> {
        r.faltan(c).into_iter().map(|f| f.capa).collect()
    }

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
        assert_eq!(nombres(&Repaso::nuevo(), &c), ["base", "php-js", "rust"]);
    }

    #[test]
    fn con_solo_la_base_registrada_basta_repasar_la_base() {
        let mut r = Repaso::nuevo();
        let c = conjunto(0, &[]);
        assert!(r.exigir(&c).is_err());
        r.anotar("base", Revision::CERO, UNICA);
        assert!(r.exigir(&c).is_ok());
    }

    #[test]
    fn solo_cuentan_las_lecturas_de_la_revision_vigente() {
        let mut r = Repaso::nuevo();
        let vieja = conjunto(3, &["rust"]);
        r.anotar("base", vieja.revision, UNICA);
        r.anotar("rust", vieja.revision, UNICA);
        assert!(r.exigir(&vieja).is_ok());
        // Otra sesión guardó: la revisión sube y todo hay que repasarlo otra vez.
        let nueva = conjunto(4, &["rust"]);
        assert_eq!(nombres(&r, &nueva), ["base", "rust"]);
        r.anotar("rust", nueva.revision, UNICA);
        assert_eq!(nombres(&r, &nueva), ["base"]);
    }

    #[test]
    fn el_error_nombra_las_capas_que_faltan() {
        let mut r = Repaso::nuevo();
        let c = conjunto(2, &["php-js", "rust"]);
        r.anotar("base", c.revision, UNICA);
        r.anotar("rust", c.revision, UNICA);
        let e = r.exigir(&c).unwrap_err().to_string();
        assert!(e.contains("«php-js»"), "{e}");
        assert!(!e.contains("«rust»") && !e.contains("«base»"), "{e}");
        assert!(e.contains("revisión vigente (2)"), "{e}");
    }

    #[test]
    fn una_parte_existe_solo_entre_la_primera_y_la_ultima() {
        assert!(Parte::nueva(1, 1).is_some() && Parte::nueva(3, 3).is_some());
        assert!(Parte::nueva(0, 3).is_none() && Parte::nueva(4, 3).is_none());
    }

    #[test]
    fn una_capa_en_partes_cuenta_cuando_se_han_leido_todas_en_cualquier_orden() {
        let c = conjunto(5, &[]);
        let mut r = Repaso::nuevo();
        r.anotar("base", c.revision, Parte::nueva(3, 3).unwrap());
        r.anotar("base", c.revision, Parte::nueva(3, 3).unwrap());
        let e = r.exigir(&c).unwrap_err().to_string();
        assert!(e.contains("«base» (partes 1, 2)"), "{e}");
        r.anotar("base", c.revision, Parte::nueva(1, 3).unwrap());
        let e = r.exigir(&c).unwrap_err().to_string();
        assert!(e.contains("«base» (parte 2)"), "{e}");
        assert!(e.contains("parte: <número>"), "{e}");
        r.anotar("base", c.revision, Parte::nueva(2, 3).unwrap());
        assert!(r.exigir(&c).is_ok());
    }

    #[test]
    fn no_se_mezclan_partes_de_dos_revisiones_ni_de_dos_repartos() {
        let vieja = conjunto(1, &[]);
        let nueva = conjunto(2, &[]);
        let mut r = Repaso::nuevo();
        r.anotar("base", vieja.revision, Parte::nueva(1, 2).unwrap());
        r.anotar("base", nueva.revision, Parte::nueva(2, 2).unwrap());
        assert_eq!(r.faltan(&nueva)[0].partes, [1]);
        r.anotar("base", nueva.revision, Parte::nueva(1, 3).unwrap());
        assert_eq!(r.faltan(&nueva)[0].partes, [2, 3]);
    }
}
