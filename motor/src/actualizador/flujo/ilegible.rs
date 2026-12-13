//! Qué hace la recuperación ante un diario que no se entiende.
//!
//! Causa raíz que corrige: con el diario ilegible el demonio se niega a abrir la base (correcto:
//! «no sé» no autoriza a escribir) y `--recuperar` respondía con la orden `--recuperar`, es decir,
//! se mandaba al usuario a la misma orden que acababa de fallar, sin salida posible salvo borrar
//! el fichero a mano.
//!
//! Regla (la de oro de la limpieza, extendida a esto: no se retira nada si `bin/engram` no
//! arranca, porque sin un ejecutable sano no hay con qué comprobar el resultado):
//! - `--recuperar` con `bin/engram` sano: el diario ilegible se APARTA con nombre fechado (no se
//!   borra) y la instalación queda en reposo, diciéndolo ([`Desenlace::RecuperadaSinDiario`]).
//! - `bin/engram` no arranca: no se aparta nada. El paso manual es reponerlo desde el conservado
//!   más alto que arranque (hallado por NOMBRE: el diario, que los lista, es justo lo ilegible) y,
//!   sin conservado, reinstalar. Después, `--recuperar` ya puede apartar el diario.
//! - Otros modos (`actualizar`, `--volver`) con `bin/engram` sano: no tocan el diario; mandan a
//!   `--recuperar`, que ahora sí actúa y por tanto ya no es un consejo circular.

use super::maquina::{Estado, Pasada, Salida};
use super::{Desenlace, Modo};
use crate::actualizador::diario::apartar_ilegible;
use std::path::Path;

/// Lo que se decide ante un diario ilegible.
pub(super) enum Tratado {
    /// Apartado: se sigue recuperando como si el diario no existiera (reposo).
    Apartado,
    /// La pasada termina aquí.
    Salir(Estado),
}

/// Orden de consola que copia (o mueve) `origen` a `destino` con la sintaxis del sistema.
/// Único dueño de ese texto: el paso manual y el de apartar a mano no la reescriben.
fn orden_de_mover(copiar: bool, origen: &Path, destino: &Path) -> String {
    let (verbo, opcion) = match (cfg!(windows), copiar) {
        (true, true) => ("copy", " /Y"),
        (true, false) => ("move", " /Y"),
        (false, true) => ("cp", ""),
        (false, false) => ("mv", ""),
    };
    format!(
        "{verbo}{opcion} \"{}\" \"{}\"",
        origen.display(),
        destino.display()
    )
}

impl Pasada<'_> {
    /// Decide qué hacer con el diario ilegible (`error` es el motivo de la lectura).
    pub(super) fn tratar_diario_ilegible(&mut self, modo: Modo, error: &str) -> Tratado {
        let ejecutable = self.inst.bin.ejecutable().to_path_buf();
        let arranca = self.version_de(&ejecutable).is_some();
        let manual = |motivo: String, orden: String| {
            Tratado::Salir(Estado::Salir(Salida::Fin(Desenlace::Manual {
                motivo,
                orden,
            })))
        };
        if !arranca {
            // Sin ejecutable sano no se retira nada. Se busca de dónde reponerlo entre los
            // conservados que arrancan, del más alto al más bajo.
            let (conservado, listado) = match self.inst.bin.conservados_en_disco() {
                Ok(v) => (
                    v.into_iter()
                        .find(|(_, ruta)| self.version_de(ruta).is_some()),
                    String::new(),
                ),
                // Sin listado no se sabe si hay conservados: se dice, para no mandar al usuario a
                // reinstalar por una carpeta que simplemente no se pudo leer.
                Err(e) => (
                    None,
                    format!(" (y no se pudo listar bin/ en busca de conservados: {e})"),
                ),
            };
            return match conservado {
                Some((version, ruta)) => manual(
                    format!(
                        "el diario del actualizador no se entiende ({error}) y bin/engram no \
                         arranca: repón el ejecutable desde el conservado v{version} y después \
                         ejecuta `\"{}\" actualizar --recuperar`, que aparta el diario ilegible",
                        ejecutable.display()
                    ),
                    orden_de_mover(true, &ruta, &ejecutable),
                ),
                None => manual(
                    format!(
                        "el diario del actualizador no se entiende ({error}) y no hay ningún \
                         ejecutable que arranque (ni bin/engram ni un conservado){listado}: \
                         reinstala Engram con un ejecutable nuevo; después `actualizar \
                         --recuperar` aparta el diario ilegible"
                    ),
                    format!(
                        "<ejecutable nuevo> instalar --en \"{}\" --apply",
                        self.inst.raiz.display()
                    ),
                ),
            };
        }
        match modo {
            Modo::Recuperar => {
                match apartar_ilegible(&self.ruta_diario, self.puertos.ahora_ms()) {
                    Ok(destino) => {
                        self.apartado = Some(destino);
                        Tratado::Apartado
                    }
                    Err(e) => {
                        // Si el renombrado falla, el paso a mano es el mismo renombrado.
                        let destino = self.ruta_diario.with_extension("json.ilegible");
                        manual(
                            format!(
                                "el diario del actualizador no se entiende ({error}) y no se \
                                 pudo apartar ({e}): apártalo a mano y repite \
                                 `actualizar --recuperar`"
                            ),
                            orden_de_mover(false, &self.ruta_diario, &destino),
                        )
                    }
                }
            }
            Modo::Actualizar(_) | Modo::Volver { .. } => manual(
                format!(
                    "el diario del actualizador no se entiende ({error}); `actualizar \
                     --recuperar` lo aparta sin borrarlo y deja la instalación en reposo"
                ),
                format!("\"{}\" actualizar --recuperar", ejecutable.display()),
            ),
        }
    }
}
