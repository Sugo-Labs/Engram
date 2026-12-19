//! Cuentas de una revisión: por cada entrada que deja de existir, su texto completo, su destino y
//! su motivo. Es lo que hace imposible el olvido en silencio (spec §7.3): la simulación las
//! produce por construcción y [`comprobar_cuentas`] verifica, sobre lo simulado y otra vez sobre
//! lo escrito, que ninguna entrada previa falte sin su cuenta.
//!
//! `I` es el tipo de id de los DESTINOS: [`IdEntrada`](super::IdEntrada) en una simulación (un
//! destino puede ser una entrada nueva aún sin fila) e [`IdMemoria`] en lo aplicado y guardado.
//!
//! JSON guardado en `preferencias_revisiones.cuentas` (lista):
//! `{"id":12,"capa":"base","trigger":"…","lesson":"…","destino":{"tipo":"fundida","en":40},"motivo":"…"}`;
//! `destino.tipo` es `fundida` (`en`: id), `partida` (`en`: lista de ids), `retirada` o
//! `restauracion` (`revision`: número). Al leerlo es entrada no fiable.
//!
//! Puerta pública: [`Cuenta`], [`Destino`] y [`comprobar_cuentas`].

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use super::instantanea::{campos, capa_de, id_de, lista_desde_texto, revision_de, texto_de};
use super::{nombre_visible, Entrada, Revision};
use crate::almacen::capas::NombreDeCapa;
use crate::almacen::id::IdMemoria;
use crate::json::{objeto, Valor};

/// Adónde fue una entrada que desapareció.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destino<I = IdMemoria> {
    /// Fundida con otras en la entrada `en`.
    Fundida {
        /// Entrada resultante.
        en: I,
    },
    /// Partida en las entradas `en`.
    Partida {
        /// Entradas resultantes.
        en: Vec<I>,
    },
    /// Retirada.
    Retirada,
    /// Retirada al restaurar el conjunto a una revisión en la que no existía.
    RetiradaPorRestauracion {
        /// Revisión restaurada.
        revision: Revision,
    },
}

impl<I> Destino<I> {
    /// Las entradas que la sustituyen (vacío si se retiró).
    pub fn destinos(&self) -> &[I] {
        match self {
            Destino::Fundida { en } => std::slice::from_ref(en),
            Destino::Partida { en } => en,
            Destino::Retirada | Destino::RetiradaPorRestauracion { .. } => &[],
        }
    }

    /// El mismo destino con los ids traducidos por `f` (para resolver los provisionales).
    ///
    /// # Errors
    ///
    /// El primero que dé `f`.
    pub fn traducir<J, E>(&self, mut f: impl FnMut(&I) -> Result<J, E>) -> Result<Destino<J>, E> {
        Ok(match self {
            Destino::Fundida { en } => Destino::Fundida { en: f(en)? },
            Destino::Partida { en } => Destino::Partida {
                en: en.iter().map(f).collect::<Result<_, _>>()?,
            },
            Destino::Retirada => Destino::Retirada,
            Destino::RetiradaPorRestauracion { revision } => Destino::RetiradaPorRestauracion {
                revision: *revision,
            },
        })
    }
}

/// Constancia de una entrada que desapareció.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cuenta<I = IdMemoria> {
    /// Id que tenía.
    pub id: IdMemoria,
    /// Capa en que estaba; `None` = base.
    pub capa: Option<NombreDeCapa>,
    /// Su `trigger` completo.
    pub trigger: String,
    /// Su `lesson` completa.
    pub lesson: String,
    /// Adónde fue.
    pub destino: Destino<I>,
    /// Por qué.
    pub motivo: String,
}

impl<I> Cuenta<I> {
    /// La cuenta de la entrada `e`, que desaparece con `destino` y `motivo`.
    pub(super) fn de<J>(
        e: &Entrada<J>,
        id: IdMemoria,
        destino: Destino<I>,
        motivo: &str,
    ) -> Cuenta<I> {
        Cuenta {
            id,
            capa: e.capa.clone(),
            trigger: e.trigger.clone(),
            lesson: e.lesson.clone(),
            destino,
            motivo: motivo.to_owned(),
        }
    }
}

/// Comprueba el invariante «sin olvidos»: toda entrada de `antes` está en `despues` o tiene UNA
/// cuenta; toda cuenta es de una entrada de `antes` que ya no está; y todo destino de una cuenta
/// existe en `despues`. Devuelve qué no cuadra; quien llama lo convierte en
/// [`crate::error::MotivoPreferencias::Incoherencia`] (es un fallo del motor, nunca del plan).
///
/// # Errors
///
/// El texto de la primera discrepancia.
pub fn comprobar_cuentas<I>(
    antes: &[Entrada],
    despues: &[Entrada<I>],
    cuentas: &[Cuenta<I>],
) -> Result<(), String>
where
    I: Eq + Hash + Clone + From<IdMemoria> + std::fmt::Debug,
{
    let quedan: HashSet<&I> = despues.iter().map(|e| &e.id).collect();
    let mut por_id: HashMap<IdMemoria, &Cuenta<I>> = HashMap::new();
    for c in cuentas {
        if por_id.insert(c.id, c).is_some() {
            return Err(format!("#{} tiene dos cuentas", c.id));
        }
    }
    let previas: HashSet<IdMemoria> = antes.iter().map(|e| e.id).collect();
    for c in cuentas {
        if !previas.contains(&c.id) {
            return Err(format!("hay una cuenta de #{}, que no existía", c.id));
        }
        if quedan.contains(&I::from(c.id)) {
            return Err(format!("#{} tiene cuenta y sigue en el conjunto", c.id));
        }
        if let Some(falta) = c.destino.destinos().iter().find(|d| !quedan.contains(d)) {
            return Err(format!(
                "el destino {falta:?} de la cuenta de #{} no está en el conjunto",
                c.id
            ));
        }
    }
    match antes
        .iter()
        .find(|e| !quedan.contains(&I::from(e.id)) && !por_id.contains_key(&e.id))
    {
        Some(e) => Err(format!("#{} desaparecería sin cuenta", e.id)),
        None => Ok(()),
    }
}

fn texto(t: &str) -> Valor {
    Valor::Texto(t.to_owned())
}

impl Cuenta {
    /// La cuenta como JSON (ver la cabecera del módulo).
    pub fn a_json(&self) -> Valor {
        let destino = match &self.destino {
            Destino::Fundida { en } => objeto([("tipo", texto("fundida")), ("en", en.a_json())]),
            Destino::Partida { en } => objeto([
                ("tipo", texto("partida")),
                (
                    "en",
                    Valor::Lista(en.iter().map(|id| id.a_json()).collect()),
                ),
            ]),
            Destino::Retirada => objeto([("tipo", texto("retirada"))]),
            Destino::RetiradaPorRestauracion { revision } => objeto([
                ("tipo", texto("restauracion")),
                ("revision", Valor::Numero(revision.valor() as f64)),
            ]),
        };
        objeto([
            ("id", self.id.a_json()),
            ("capa", texto(nombre_visible(self.capa.as_ref()))),
            ("trigger", texto(&self.trigger)),
            ("lesson", texto(&self.lesson)),
            ("destino", destino),
            ("motivo", texto(&self.motivo)),
        ])
    }

    /// Inversa de [`Cuenta::a_json`] sobre JSON NO fiable; el error es el detalle.
    ///
    /// # Errors
    ///
    /// El detalle del primer campo que falte, sobre o no tenga su tipo.
    pub fn desde_json(v: &Valor) -> Result<Cuenta, String> {
        const QUE: &str = "una cuenta";
        let o = campos(
            v,
            QUE,
            &["id", "capa", "trigger", "lesson", "destino", "motivo"],
        )?;
        let d = campos(
            o.obtener("destino").unwrap_or(&Valor::Nulo),
            "el destino de una cuenta",
            &["tipo", "en", "revision"],
        )?;
        let destino = match d.obtener("tipo").and_then(Valor::como_texto) {
            Some("fundida") => Destino::Fundida {
                en: id_de(d.obtener("en"))?,
            },
            Some("partida") => Destino::Partida {
                en: d
                    .obtener("en")
                    .and_then(Valor::como_lista)
                    .ok_or("«partida» sin lista de destinos")?
                    .iter()
                    .map(|v| id_de(Some(v)))
                    .collect::<Result<_, _>>()?,
            },
            Some("retirada") => Destino::Retirada,
            Some("restauracion") => Destino::RetiradaPorRestauracion {
                revision: revision_de(d.obtener("revision"))?,
            },
            _ => return Err("destino de cuenta desconocido".to_owned()),
        };
        Ok(Cuenta {
            id: id_de(o.obtener("id"))?,
            capa: capa_de(texto_de(o, "capa", QUE)?)?,
            trigger: texto_de(o, "trigger", QUE)?.to_owned(),
            lesson: texto_de(o, "lesson", QUE)?.to_owned(),
            destino,
            motivo: texto_de(o, "motivo", QUE)?.to_owned(),
        })
    }

    /// La lista de cuentas guardada en una revisión, desde su texto no fiable.
    ///
    /// # Errors
    ///
    /// El detalle de lo primero que no se pueda interpretar.
    pub fn lista_desde_texto(texto: &str) -> Result<Vec<Cuenta>, String> {
        lista_desde_texto(texto, "las cuentas")?
            .iter()
            .map(Cuenta::desde_json)
            .collect()
    }
}
