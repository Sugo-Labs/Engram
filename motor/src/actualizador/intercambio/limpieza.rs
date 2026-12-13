//! Limpieza de `bin/`: el ÚNICO sitio que borra ejecutables, y por tanto el dueño de la REGLA DE
//! ORO: no se borra nada (ni basura ni conservado) mientras `bin/engram` no exista o no pase la
//! comprobación de que arranca.
//!
//! Causa raíz que corrige: el instalador borraba todo `engram-viejo-*` al EMPEZAR cada pasada.
//! Tras un corte entre apartar y colocar (Windows), lo apartado era el único ejecutable que
//! quedaba, y la pasada siguiente lo borraba.
//!
//! Qué borra, y cuándo:
//! - Basura (`engram-viejo-*`, `engram-fallida-*`): siempre que se cumpla la regla de oro y no
//!   haya una operación a medias (`colocando`, `restaurando`, `volviendo`: primero se recupera).
//! - Un nuevo sin colocar (`.engram-nuevo-*`, también su descarga a medias): igual, salvo en
//!   `preparando`, cuando es el trabajo en curso del flujo.
//! - Conservados: solo con el diario válido y en `reposo`, y solo los que la [`Politica`] no
//!   guarda; los que no figuran en el diario no se tocan (sin diario no se sabe qué son).
//!
//! Borrar es «intentar»: lo que falla (en Windows, un ejecutable apartado que algún proceso sigue
//! usando) queda para otra pasada y se cuenta en [`Limpieza::pendientes`]; nunca es un error.
//!
//! Puerta pública: [`limpiar`], [`Politica`], [`Limpieza`], [`Bloqueo`].

use super::nombres::{Bin, Clase};
use super::Comprobacion;
use crate::actualizador::cerrojo::Testigo;
use crate::actualizador::diario::{Diario, ErrorDiario, Fase, Lectura};
use crate::compat_js::nombres_de_carpeta;
use std::path::Path;

/// Qué conservados se guardan al limpiar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Politica {
    /// No tocar los conservados (el instalador: la retención es cosa del actualizador).
    SoloBasura,
    /// Guardar los `n` de versión más alta y borrar el resto.
    ConservarUltimos(usize),
}

/// Por qué no se borró nada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bloqueo {
    /// `bin/engram` no existe o no arranca (regla de oro).
    SinEjecutableSano,
    /// El diario no se entiende: «no sé».
    DiarioIlegible,
    /// Hay una sustitución, una restauración de la base o una vuelta a medias: primero se
    /// recupera.
    OperacionAMedias,
}

/// Resultado de una limpieza.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limpieza {
    /// Ficheros borrados.
    pub borrados: usize,
    /// Ficheros que tocaba borrar y no se pudo (quedan para otra pasada).
    pub pendientes: usize,
    /// Si no se borró nada por una regla, cuál.
    pub bloqueo: Option<Bloqueo>,
    /// Si la lista de conservados del diario no se pudo guardar tras borrar (se corrige sola en
    /// la pasada siguiente: un conservado anotado sin fichero se retira de la lista).
    pub fallo_diario: Option<ErrorDiario>,
    /// Si no se pudo listar `bin/`: sin listado no se borró nada y el motivo no puede perderse
    /// (una carpeta ilegible parecería «limpia»).
    pub fallo_listado: Option<String>,
}

impl Limpieza {
    /// El aviso para el usuario cuando la limpieza no terminó, o `None` si fue completa. El
    /// bloqueo no cuenta: es una regla que se cumple (no limpiar sin ejecutable sano), no un fallo.
    pub fn aviso(&self) -> Option<String> {
        let mut partes = Vec::new();
        if let Some(e) = &self.fallo_listado {
            partes.push(format!("no se pudo listar bin/ ({e})"));
        }
        if self.pendientes > 0 {
            partes.push(format!(
                "{} fichero(s) viejos de bin/ no se pudieron borrar",
                self.pendientes
            ));
        }
        if let Some(e) = &self.fallo_diario {
            partes.push(format!("no se pudo guardar la lista de conservados ({e})"));
        }
        (!partes.is_empty()).then(|| {
            format!(
                "limpieza incompleta: {}; se reintenta en la próxima pasada",
                partes.join("; ")
            )
        })
    }
}

/// REGLA DE ORO, única y con este único dueño: solo se borra si `bin/engram` existe y arranca.
fn regla_de_oro(bin: &Bin, comprobar: Comprobacion<'_>) -> bool {
    bin.ejecutable().is_file() && comprobar(bin.ejecutable()).is_some()
}

/// Limpia `bin/` según la cabecera. `lectura` es el diario leído; si se retiran conservados se
/// guarda en `ruta_diario`. Exige el testigo del cerrojo (borra en `bin/`).
pub fn limpiar(
    _cerrojo: &Testigo,
    bin: &Bin,
    lectura: &mut Lectura,
    ruta_diario: &Path,
    politica: Politica,
    comprobar: Comprobacion<'_>,
) -> Limpieza {
    let bloqueada = |b| Limpieza {
        bloqueo: Some(b),
        ..Limpieza::default()
    };
    if !regla_de_oro(bin, comprobar) {
        return bloqueada(Bloqueo::SinEjecutableSano);
    }
    let preparando = match lectura {
        Lectura::Ilegible(_) => return bloqueada(Bloqueo::DiarioIlegible),
        Lectura::Ausente => false,
        Lectura::Valido(d) => match d.fase() {
            Fase::Colocando(_) | Fase::Restaurando(_) | Fase::Volviendo(_) => {
                return bloqueada(Bloqueo::OperacionAMedias)
            }
            Fase::Preparando(_) => true,
            Fase::Reposo | Fase::Colocado(_) => false,
        },
    };
    let mut hecho = Limpieza::default();
    // Un listado fallido NO es «carpeta vacía»: se anota para que el aviso lo diga en vez de dar
    // la limpieza por hecha.
    let nombres = nombres_de_carpeta(bin.carpeta()).unwrap_or_else(|e| {
        hecho.fallo_listado = Some(e.to_string());
        Vec::new()
    });
    for nombre in &nombres {
        let borrar = match bin.clasificar(nombre) {
            Some(Clase::Basura) => true,
            Some(Clase::Nuevo) => !preparando,
            Some(Clase::Conservado(_)) | None => false,
        };
        if borrar {
            intentar_borrar(&bin.carpeta().join(nombre), &mut hecho);
        }
    }
    if let (Politica::ConservarUltimos(n), Lectura::Valido(d)) = (politica, lectura) {
        if *d.fase() == Fase::Reposo {
            podar_conservados(bin, d, ruta_diario, n, &mut hecho);
        }
    }
    hecho
}

fn intentar_borrar(ruta: &Path, hecho: &mut Limpieza) {
    match std::fs::remove_file(ruta) {
        Ok(()) => hecho.borrados += 1,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => hecho.pendientes += 1,
    }
}

/// Retira de la lista los conservados cuyo fichero ya no existe y borra los que sobran según la
/// política, de mayor a menor versión. Un anotado sin fichero NO cuenta para la política: si
/// ocupara un sitio, haría borrar un conservado real.
fn podar_conservados(
    bin: &Bin,
    d: &mut Diario,
    ruta_diario: &Path,
    guardar: usize,
    hecho: &mut Limpieza,
) {
    let mut versiones: Vec<_> = d.conservados().iter().map(|c| c.version).collect();
    versiones.sort_unstable_by(|a, b| b.cmp(a));
    let mut retirar = Vec::new();
    let mut guardados = 0usize;
    for v in versiones {
        let ruta = bin.conservado(v);
        if !ruta.is_file() {
            retirar.push(v);
        } else if guardados < guardar {
            guardados += 1;
        } else {
            let antes = hecho.borrados;
            intentar_borrar(&ruta, hecho);
            if hecho.borrados > antes {
                retirar.push(v);
            }
        }
    }
    if retirar.is_empty() {
        return;
    }
    for v in retirar {
        if let Err(e) = d.retirar_conservado(v) {
            hecho.fallo_diario = Some(e);
            return;
        }
    }
    if let Err(e) = d.guardar(ruta_diario) {
        hecho.fallo_diario = Some(e);
    }
}
