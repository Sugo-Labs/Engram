//! El plan: lista de operaciones que lleva el conjunto de una revisión a la siguiente, todo o
//! nada (spec §7.3).
//!
//! Aquí vive la validación de FORMA, la que no necesita el conjunto: cuántas operaciones, que
//! `restaurar` vaya sola, que `fundir` traiga dos ids distintos y `partir` dos destinos, que
//! `retocar` y `retocar_capa` pidan algo y que cada id vaya en UNA sola operación de contenido. Lo
//! que depende del conjunto (que el id exista, que la capa exista en ese punto, duplicados,
//! tope...) es de [`super::simulacion`]. Los textos llegan ya validados por su tipo.
//!
//! El JSON de ida y vuelta (`Plan::desde_json`, `Plan::a_json`) está en `plan_json`.
//!
//! Puerta pública: [`Plan`], [`Operacion`], [`NuevaEntrada`] y [`OPERACIONES_MAX`].

use std::collections::HashMap;

use super::textos::{Leccion, Motivo, Trigger};
use super::{error, Revision};
use crate::almacen::capas::{CuandoDeCapa, NombreDeCapa, PatronesDeCapa};
use crate::almacen::id::IdMemoria;
use crate::error::{ErrorAlmacen, MotivoCapas, MotivoPreferencias};

/// Operaciones por plan como mucho: un repaso completo de un conjunto real cabe de sobra, y acota
/// el trabajo de validar una entrada no fiable.
pub const OPERACIONES_MAX: usize = 200;

/// Una entrada que el plan crea como destino de `fundir` o `partir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NuevaEntrada {
    /// Capa; `None` = base.
    pub capa: Option<NombreDeCapa>,
    /// Cuándo aplica.
    pub trigger: Trigger,
    /// La regla.
    pub lesson: Leccion,
}

/// Una operación del plan. Conjunto cerrado: son exactamente las de la spec §7.3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operacion {
    /// Crea una entrada.
    Crear {
        /// Capa; `None` = base.
        capa: Option<NombreDeCapa>,
        /// Cuándo aplica.
        trigger: Trigger,
        /// La regla.
        lesson: Leccion,
        /// Orden dentro de la capa; `None` = al final.
        orden: Option<i64>,
    },
    /// Cambia el texto de una entrada en su sitio (mismo id).
    Retocar {
        /// Entrada.
        id: IdMemoria,
        /// Nuevo `trigger`.
        trigger: Option<Trigger>,
        /// Nueva `lesson`.
        lesson: Option<Leccion>,
        /// Por qué.
        motivo: Motivo,
    },
    /// Cambia una entrada de capa; queda al final de la de destino.
    Mover {
        /// Entrada.
        id: IdMemoria,
        /// Capa de destino; `None` = base.
        capa: Option<NombreDeCapa>,
    },
    /// Funde varias entradas en una nueva.
    Fundir {
        /// Entradas que desaparecen (al menos dos, distintas).
        ids: Vec<IdMemoria>,
        /// La entrada que las sustituye.
        en: NuevaEntrada,
        /// Por qué.
        motivo: Motivo,
    },
    /// Parte una entrada en varias nuevas.
    Partir {
        /// Entrada que desaparece.
        id: IdMemoria,
        /// Las que la sustituyen (al menos dos).
        en: Vec<NuevaEntrada>,
        /// Por qué.
        motivo: Motivo,
    },
    /// Retira una entrada.
    Retirar {
        /// Entrada.
        id: IdMemoria,
        /// Por qué.
        motivo: Motivo,
    },
    /// Fija el orden de una capa. Se aplica al FINAL del plan, sea cual sea su posición.
    Ordenar {
        /// Capa; `None` = base.
        capa: Option<NombreDeCapa>,
        /// Permutación exacta de las entradas ya existentes que quedan en la capa.
        ids: Vec<IdMemoria>,
    },
    /// Crea una capa.
    CrearCapa {
        /// Nombre.
        nombre: NombreDeCapa,
        /// Cuándo cargarla.
        cuando: CuandoDeCapa,
        /// Patrones de fichero.
        ficheros: PatronesDeCapa,
    },
    /// Retoca el «cuándo» y/o los patrones de una capa.
    RetocarCapa {
        /// Nombre.
        nombre: NombreDeCapa,
        /// Nuevo «cuándo».
        cuando: Option<CuandoDeCapa>,
        /// Nuevos patrones (sustituyen a los anteriores).
        ficheros: Option<PatronesDeCapa>,
    },
    /// Retira una capa vacía.
    RetirarCapa {
        /// Nombre.
        nombre: NombreDeCapa,
    },
    /// Devuelve el conjunto entero al estado de una revisión. Va sola en el plan.
    Restaurar {
        /// Revisión.
        revision: Revision,
    },
}

impl Operacion {
    /// Nombre de la operación en el JSON (`op`). Único dueño de esos textos.
    pub fn nombre(&self) -> &'static str {
        match self {
            Operacion::Crear { .. } => "crear",
            Operacion::Retocar { .. } => "retocar",
            Operacion::Mover { .. } => "mover",
            Operacion::Fundir { .. } => "fundir",
            Operacion::Partir { .. } => "partir",
            Operacion::Retirar { .. } => "retirar",
            Operacion::Ordenar { .. } => "ordenar",
            Operacion::CrearCapa { .. } => "crear_capa",
            Operacion::RetocarCapa { .. } => "retocar_capa",
            Operacion::RetirarCapa { .. } => "retirar_capa",
            Operacion::Restaurar { .. } => "restaurar",
        }
    }

    /// Ids que la operación consume como operación de CONTENIDO (`retocar`, `mover`, `fundir`,
    /// `partir`, `retirar`). `ordenar` no cuenta: solo fija posiciones.
    fn ids_de_contenido(&self) -> &[IdMemoria] {
        match self {
            Operacion::Retocar { id, .. }
            | Operacion::Mover { id, .. }
            | Operacion::Partir { id, .. }
            | Operacion::Retirar { id, .. } => std::slice::from_ref(id),
            Operacion::Fundir { ids, .. } => ids,
            Operacion::Crear { .. }
            | Operacion::Ordenar { .. }
            | Operacion::CrearCapa { .. }
            | Operacion::RetocarCapa { .. }
            | Operacion::RetirarCapa { .. }
            | Operacion::Restaurar { .. } => &[],
        }
    }

    /// Validación de forma de una operación suelta (`operacion` = posición desde 1).
    fn validar_forma(&self, operacion: usize) -> Result<(), ErrorAlmacen> {
        match self {
            Operacion::Fundir { ids, .. } if ids.len() < 2 => {
                Err(error(MotivoPreferencias::FundirExigeDos { operacion }))
            }
            Operacion::Partir { en, .. } if en.len() < 2 => {
                Err(error(MotivoPreferencias::PartirExigeDos { operacion }))
            }
            Operacion::Retocar {
                trigger: None,
                lesson: None,
                ..
            } => Err(error(MotivoPreferencias::SinCambios { operacion })),
            Operacion::RetocarCapa {
                cuando: None,
                ficheros: None,
                ..
            } => Err(error(MotivoPreferencias::Capa {
                operacion,
                motivo: MotivoCapas::SinCambios,
            })),
            _ => Ok(()),
        }
    }
}

/// Plan validado en su forma. El campo es privado: un `Plan` en la mano garantiza que pasó por
/// [`Plan::nuevo`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan(Vec<Operacion>);

impl Plan {
    /// Valida la forma de `operaciones` (ver la cabecera del módulo).
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::PlanVacio`], [`MotivoPreferencias::DemasiadasOperaciones`],
    /// [`MotivoPreferencias::RestaurarNoVaSola`], [`MotivoPreferencias::FundirExigeDos`],
    /// [`MotivoPreferencias::PartirExigeDos`], [`MotivoPreferencias::SinCambios`] (retocar sin
    /// campos), [`MotivoPreferencias::Capa`] (retocar una capa sin cambios) o
    /// [`MotivoPreferencias::IdRepetido`], con la posición de la operación que falla.
    pub fn nuevo(operaciones: Vec<Operacion>) -> Result<Plan, ErrorAlmacen> {
        if operaciones.is_empty() {
            return Err(error(MotivoPreferencias::PlanVacio));
        }
        if operaciones.len() > OPERACIONES_MAX {
            return Err(error(MotivoPreferencias::DemasiadasOperaciones {
                maximo: OPERACIONES_MAX,
                recibidas: operaciones.len(),
            }));
        }
        if operaciones.len() > 1 {
            if let Some(i) = operaciones
                .iter()
                .position(|o| matches!(o, Operacion::Restaurar { .. }))
            {
                return Err(error(MotivoPreferencias::RestaurarNoVaSola {
                    operacion: i + 1,
                }));
            }
        }
        let mut vistos: HashMap<IdMemoria, usize> = HashMap::new();
        for (i, op) in operaciones.iter().enumerate() {
            let operacion = i + 1;
            op.validar_forma(operacion)?;
            for id in op.ids_de_contenido() {
                if let Some(primera) = vistos.insert(*id, operacion) {
                    return Err(error(MotivoPreferencias::IdRepetido {
                        operacion,
                        id: id.valor(),
                        primera,
                    }));
                }
            }
        }
        Ok(Plan(operaciones))
    }

    /// Las operaciones, en orden.
    pub fn operaciones(&self) -> &[Operacion] {
        &self.0
    }

    /// Descripción corta y estable del plan para el resumen de una revisión cuando quien lo
    /// propone no aporta la suya: las operaciones agrupadas por nombre, en orden de primera
    /// aparición («2 crear, 1 fundir»). Vive aquí, junto a [`Operacion::nombre`], para que el texto
    /// de cada operación tenga un solo dueño. Cabe de sobra en el tope del resumen: hay once
    /// nombres de operación posibles.
    pub fn descripcion(&self) -> String {
        let mut cuentas: Vec<(&'static str, usize)> = Vec::new();
        for op in &self.0 {
            match cuentas.iter_mut().find(|(n, _)| *n == op.nombre()) {
                Some((_, n)) => *n = n.saturating_add(1),
                None => cuentas.push((op.nombre(), 1)),
            }
        }
        cuentas
            .iter()
            .map(|(nombre, n)| format!("{n} {nombre}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}
