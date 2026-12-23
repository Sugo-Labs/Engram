//! Los puertos de PRODUCCIÓN del flujo: canal y llavero del proceso, procesos hijos con tope
//! ([`crate::proceso::lanzar`]) y el demonio de la instalación. Cada método traduce al contrato
//! de [`Puertos`]; el orden no se decide aquí.
//!
//! El demonio se para y se arranca por el dueño de esa mecánica, [`crate::servicio::mando`].
//!
//! Puerta pública: [`PuertosDelProceso`].

use super::instalacion::Instalacion;
use super::puertos::{Corte, Hito, Puertos};
use crate::actualizador::canal::Canal;
use crate::actualizador::comprobar::consultar_anotando;
use crate::actualizador::intercambio;
use crate::actualizador::llavero::Llavero;
use crate::actualizador::manifiesto::ManifiestoVerificado;
use crate::actualizador::objetivo::Objetivo;
use crate::actualizador::version::Version;
use crate::config::Config;
use crate::proceso::lanzar;
use crate::red::http::Opciones;
use crate::servicio::Mando;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tope de la migración de la base por el nuevo (una base grande migra vectores).
const TOPE_MIGRAR: Duration = Duration::from_secs(600);
/// Tope de `instalar --apply`.
const TOPE_INSTALAR: Duration = Duration::from_secs(600);

/// Los puertos del proceso real. `aviso` recibe cada hito (la consola lo pinta) y `preguntar` la
/// confirmación (la consola decide si pregunta).
pub struct PuertosDelProceso<'a> {
    canal: Result<Canal, String>,
    llavero: Result<Llavero, String>,
    opciones: Opciones,
    cache: PathBuf,
    actual: Version,
    raiz: PathBuf,
    mando: Mando,
    aviso: &'a mut dyn FnMut(Hito),
    preguntar: &'a mut dyn FnMut(&str) -> bool,
}

impl<'a> PuertosDelProceso<'a> {
    /// Los puertos de `inst` con el entorno `config`.
    pub fn nuevos(
        inst: &Instalacion,
        config: &Config,
        aviso: &'a mut dyn FnMut(Hito),
        preguntar: &'a mut dyn FnMut(&str) -> bool,
    ) -> PuertosDelProceso<'a> {
        PuertosDelProceso {
            canal: Canal::del_proceso(config).map_err(|e| e.to_string()),
            llavero: Llavero::del_proceso(config).map_err(|e| e.to_string()),
            opciones: Opciones::default(),
            cache: inst.cache.clone(),
            actual: inst.actual,
            raiz: inst.raiz.clone(),
            mando: Mando::nuevo(&inst.raiz, &inst.base, config),
            aviso,
            preguntar,
        }
    }
}

impl Puertos for PuertosDelProceso<'_> {
    fn consultar(&mut self, version: Option<Version>) -> Result<ManifiestoVerificado, String> {
        let canal = self.canal.as_ref().map_err(Clone::clone)?;
        let llavero = self.llavero.as_ref().map_err(Clone::clone)?;
        match version {
            None => consultar_anotando(
                canal,
                llavero,
                &self.opciones,
                &self.cache,
                self.actual,
                self.ahora_ms(),
            ),
            Some(v) => canal
                .consultar_version(v, llavero, &self.opciones)
                .map_err(|e| e.to_string()),
        }
    }

    fn bajar(
        &mut self,
        manifiesto: &ManifiestoVerificado,
        objetivo: Objetivo,
        destino: &Path,
    ) -> Result<(), String> {
        let canal = self.canal.as_ref().map_err(Clone::clone)?;
        canal
            .bajar_activo(manifiesto, objetivo, destino, &mut |_| {}, &self.opciones)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn version_de(&self, ejecutable: &Path) -> Option<Version> {
        intercambio::arranca(ejecutable)
    }

    fn migrar(&mut self, ejecutable: &Path, base: &Path) -> Result<(), String> {
        let base = base.to_string_lossy();
        let r = lanzar(
            &ejecutable.to_string_lossy(),
            ["almacen", "migrar", "--db", base.as_ref(), "--json"],
            Some(&self.raiz),
            TOPE_MIGRAR,
        );
        if r.exito() {
            Ok(())
        } else {
            Err(resumen(&r))
        }
    }

    fn parar_demonio(&mut self) -> Result<(), String> {
        self.mando.parar("actualizar").map_err(|e| e.to_string())
    }

    fn arrancar_demonio(&mut self) -> Result<Version, String> {
        let version = self.mando.arrancar().map_err(|e| e.to_string())?;
        Version::leer(&version).map_err(|e| e.to_string())
    }

    fn instalar(&mut self, ejecutable: &Path) -> Result<(), String> {
        let r = lanzar(
            &ejecutable.to_string_lossy(),
            ["instalar", "--apply"],
            Some(&self.raiz),
            TOPE_INSTALAR,
        );
        // Mejor esfuerzo y SIEMPRE tras lanzar el instalador: la actualización ya está probada y
        // confirmada, y una entrada de arranque rota (de una versión anterior) no debe afectarle.
        // No va por el mando: eso elige cómo mover el demonio, no cómo curar la entrada.
        let mut emitir = |m: crate::servicio::Mensaje| eprintln!("{}", m.texto);
        if let Err(e) = crate::servicio::entorno::sanear_entrada_huerfana(&self.raiz, &mut emitir) {
            eprintln!("No se pudo revisar la entrada de arranque del servicio: {e}");
        }
        if r.exito() {
            Ok(())
        } else {
            Err(resumen(&r))
        }
    }

    fn ahora_ms(&self) -> i64 {
        crate::compat_js::ahora_ms()
    }

    fn confirmar(&mut self, pregunta: &str) -> bool {
        (self.preguntar)(pregunta)
    }

    fn hito(&mut self, hito: Hito) -> Result<(), Corte> {
        (self.aviso)(hito);
        Ok(())
    }
}

/// La última línea con texto de un proceso que falló (la de errores primero), o su desenlace.
fn resumen(r: &crate::proceso::Resultado) -> String {
    let ultima = |t: &str| {
        t.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.trim().to_string())
    };
    ultima(&r.stderr)
        .or_else(|| ultima(&r.stdout))
        .unwrap_or_else(|| format!("{:?}", r.desenlace))
}
