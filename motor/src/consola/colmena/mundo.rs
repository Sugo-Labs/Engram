//! Lo que las órdenes de `engram colmena` tocan del mundo, inyectable: la configuración, el fichero
//! de identidad, el reloj, el nombre del equipo y la puerta al demonio. Un solo sitio, para que
//! cada orden se pruebe sin red, sin demonio y sin tocar la identidad real.
//!
//! La puerta al demonio ([`PuertaDelDemonio`]) existe porque el nodo conectado tiene UN dueño, el
//! enlace del demonio: las órdenes que preguntan, avalan o piden recarga hablan con él por la
//! tubería y jamás abren un segundo nodo con la misma identidad (el bróker vería dos sesiones del
//! mismo nodo y expulsaría a una).
//!
//! Puerta pública: [`Mundo`], [`PuertaDelDemonio`], [`FalloDelDemonio`] y [`ClienteDelDemonio`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::almacen::estadisticas::Compartidas;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::error::ErrorTuberia;
use crate::json::Valor;
use crate::tuberia::sesion::TipoCliente;
use crate::tuberia::{Cliente, Opciones};

/// Por qué no se pudo hablar con el demonio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FalloDelDemonio {
    /// Nadie escucha (y, si no se pidió arrancarlo, no se le lanzó).
    SinDemonio,
    /// Cualquier otro fallo, ya en texto.
    Otro(String),
}

/// La tubería al demonio vista por las órdenes de colmena.
pub trait PuertaDelDemonio {
    /// Llama a `metodo`. `arrancar`: si puede lanzar el demonio cuando nadie escucha. Las
    /// consultas y recargas lo prohíben (una orden de consulta no resucita un demonio parado y,
    /// recién lanzado, aún no tendría el enlace conectado); compartir lo permite, porque el
    /// demonio es el único escritor del almacén.
    ///
    /// # Errors
    /// [`FalloDelDemonio`].
    fn llamar(
        &self,
        metodo: &str,
        params: Valor,
        plazo: Duration,
        arrancar: bool,
    ) -> Result<Valor, FalloDelDemonio>;
}

/// El mundo de una orden de colmena.
pub struct Mundo<'a> {
    /// Entorno ya resuelto (proceso + `.env` de la instalación).
    pub config: &'a Config,
    /// Fichero de identidad del nodo (`<raíz>/data/hive-identity.json`).
    pub ruta_identidad: PathBuf,
    /// Reloj en ms epoch.
    pub ahora_ms: fn() -> i64,
    /// Zona con la que se pintan las fechas.
    pub zona: ZonaHoraria,
    /// Nombre del equipo, para que el panel identifique el nodo en el alta.
    pub dispositivo: Option<String>,
    /// El demonio.
    pub demonio: &'a dyn PuertaDelDemonio,
    /// Recuento de los Sparks que se sirven a la Colmena; `Err` es el motivo, ya en texto.
    pub compartidas: &'a dyn Fn() -> Result<Compartidas, String>,
    /// Cómo se teclea `engram <resto>` en este equipo (`instalador::orden_en_path`).
    pub orden: &'a dyn Fn(&str) -> String,
}

/// La puerta real: un cliente de la tubería por llamada. Por qué uno por llamada: son órdenes de
/// vida corta, y así un demonio que muere entre dos órdenes no deja un cliente colgado.
pub struct ClienteDelDemonio<'a> {
    /// Base cuyo extremo identifica al demonio.
    pub ruta_bd: &'a Path,
    /// Entorno con el que se conecta.
    pub config: &'a Config,
}

impl PuertaDelDemonio for ClienteDelDemonio<'_> {
    fn llamar(
        &self,
        metodo: &str,
        params: Valor,
        plazo: Duration,
        arrancar: bool,
    ) -> Result<Valor, FalloDelDemonio> {
        let mut o = Opciones::nuevas(self.ruta_bd, TipoCliente::Cli);
        o.arrancar_demonio = arrancar;
        o.config = self.config.clone();
        let cliente = match Cliente::conectar(o) {
            Ok(c) => c,
            Err(ErrorTuberia::SinDaemon(_)) => return Err(FalloDelDemonio::SinDemonio),
            Err(e) => return Err(FalloDelDemonio::Otro(e.to_string())),
        };
        let r = cliente.llamar(metodo, params, plazo);
        cliente.cerrar();
        r.map_err(|e| FalloDelDemonio::Otro(e.to_string()))
    }
}

/// Plazo de la recarga: el demonio espera a que pare el enlace anterior (8 s) antes de arrancar el
/// nuevo, y la orden no debe rendirse antes que él.
const PLAZO_DE_RECARGA: Duration = Duration::from_secs(20);

impl Mundo<'_> {
    /// Dice al demonio, si hay uno vivo, que relea la identidad tras un alta o una baja. NUNCA lo
    /// arranca: sin demonio no hay nada que recargar, y el que se lance después leerá ya la
    /// identidad nueva. Es el único sitio que decide cómo se cuenta eso, para que `unir` y `salir`
    /// no lo digan cada uno a su manera. Un fallo aquí no deshace el alta o la baja (ya están en
    /// disco): se avisa por `err` y la orden sigue en éxito.
    pub fn avisar_al_demonio(&self, out: &mut dyn std::io::Write, err: &mut dyn std::io::Write) {
        let r = self.demonio.llamar(
            "admin.colmena.reconectar",
            Valor::Objeto(Default::default()),
            PLAZO_DE_RECARGA,
            false,
        );
        match r {
            Err(FalloDelDemonio::SinDemonio) => {
                let _ = writeln!(
                    out,
                    "[hive] no hay demonio en marcha: la colmena se conectará cuando arranque ({}).",
                    (self.orden)("demonio")
                );
            }
            Err(FalloDelDemonio::Otro(m)) => {
                let _ = writeln!(
                    err,
                    "[hive] aviso: no se pudo avisar al demonio ({m}); reinícialo para que lea la identidad."
                );
            }
            Ok(v) => match v.campo("enlace").and_then(Valor::como_texto) {
                Some("en_marcha") => {
                    let _ = writeln!(
                        out,
                        "[hive] el demonio ha conectado la colmena con la identidad nueva."
                    );
                }
                Some("apagada") => {
                    let _ = writeln!(
                        out,
                        "[hive] el demonio tiene la colmena desactivada: actívala con ENGRAM_HIVE=1 y reinícialo."
                    );
                }
                _ => {
                    let motivo = v
                        .campo("error")
                        .and_then(Valor::como_texto)
                        .unwrap_or("sin detalle");
                    let _ = writeln!(out, "[hive] el demonio sigue sin enlace: {motivo}");
                }
            },
        }
    }
}
