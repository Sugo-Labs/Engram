//! Los puertos de PRODUCCIÓN del flujo: canal y llavero del proceso, procesos hijos con tope
//! ([`crate::proceso::lanzar`]) y el demonio de la instalación. Cada método traduce al contrato
//! de [`Puertos`]; el orden no se decide aquí.
//!
//! El demonio, por su camino de siempre:
//! - con el servicio registrado en el supervisor, se para y arranca por él (pararlo por la
//!   tubería haría que el supervisor lo resucitara);
//! - sin servicio, se para por la tubería (`admin.shutdown`) y se arranca como lo arranca un
//!   hook: el cliente de la tubería lo lanza desligado. QUÉ se lanza no se decide aquí: lo fija el
//!   dueño de la regla (`rutas::demonio::Demonio`, vía `Rutas::demonio`) y lo ejecuta el lanzador
//!   único del cliente, así que una raíz 5.0 sin Node arranca su `bin/engram demonio` y jamás
//!   compone un `node ...` por su cuenta.
//!
//! Parar es esperar a que TERMINE: que la tubería deje de contestar no basta (el proceso aún
//! cierra la base); se espera además a que su PID desaparezca, con tope. Nunca se mata nada.
//!
//! Solo para las pruebas de proceso, con la característica `canal-de-pruebas` (que el producto no
//! activa), `ENGRAM_DEMONIO_PRUEBAS` elige el demonio sin tocar el supervisor real del usuario:
//! `rust` (sin servicio; se arranca por la tubería lo que diga el dueño de la regla, que en una
//! raíz 5.0 es `bin/engram demonio`) o `ninguno` (no arranca: para probar la vuelta).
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
use crate::json::Valor;
use crate::proceso::{lanzar, sigue_vivo};
use crate::red::http::Opciones;
use crate::servicio::{Servicio, Sistema, SistemaReal};
use crate::tuberia::{Cliente, TipoCliente};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Tope de la migración de la base por el nuevo (una base grande migra vectores).
const TOPE_MIGRAR: Duration = Duration::from_secs(600);
/// Tope de `instalar --apply`.
const TOPE_INSTALAR: Duration = Duration::from_secs(600);
/// Cuánto se espera a que el demonio termine tras pedirle parar.
const TOPE_PARADA: Duration = Duration::from_secs(30);
/// Presupuesto del arranque del demonio en la prueba del nuevo (el de un hook es de 3 s; aquí
/// arranca en frío tras una migración y no hay prisa).
const PRESUPUESTO_ARRANQUE: Duration = Duration::from_secs(60);
/// Intervalo de sondeo al esperar al demonio.
const SONDEO: Duration = Duration::from_millis(200);

/// Por dónde se arranca y para el demonio.
enum Camino {
    /// El servicio registrado en el supervisor del sistema.
    Servicio(Box<dyn Servicio>),
    /// La tubería: el cliente lanza desligado, al conectar, el demonio que ordena
    /// `Rutas::demonio` de la raíz.
    Tuberia,
    /// Sin demonio que arrancar (solo pruebas).
    #[cfg_attr(
        not(feature = "canal-de-pruebas"),
        expect(dead_code, reason = "solo lo construye la puerta de pruebas")
    )]
    Ninguno,
}

/// Los puertos del proceso real. `aviso` recibe cada hito (la consola lo pinta) y `preguntar` la
/// confirmación (la consola decide si pregunta).
pub struct PuertosDelProceso<'a> {
    canal: Result<Canal, String>,
    llavero: Result<Llavero, String>,
    opciones: Opciones,
    cache: PathBuf,
    actual: Version,
    raiz: PathBuf,
    base: PathBuf,
    config: Config,
    sistema: SistemaReal,
    /// Se elige la primera vez que hace falta: consultar el supervisor del sistema solo tiene
    /// sentido si el flujo llega a tocar el demonio.
    camino: Option<Camino>,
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
        let sistema = SistemaReal::nuevo(inst.raiz.clone(), inst.base.clone(), config.clone());
        PuertosDelProceso {
            canal: Canal::del_proceso(config).map_err(|e| e.to_string()),
            llavero: Llavero::del_proceso(config).map_err(|e| e.to_string()),
            opciones: Opciones::default(),
            cache: inst.cache.clone(),
            actual: inst.actual,
            raiz: inst.raiz.clone(),
            base: inst.base.clone(),
            camino: None,
            config: config.clone(),
            sistema,
            aviso,
            preguntar,
        }
    }

    /// Conecta con el demonio y devuelve la versión con la que saluda. Con `arrancar`, el cliente
    /// lo lanza si nadie escucha (con la orden del dueño de la regla, sin forzarle programa ni
    /// script); sin él, se reintenta hasta el presupuesto (el supervisor lo está arrancando).
    fn conectar(&self, arrancar: bool) -> Result<Version, String> {
        let mut o = crate::tuberia::Opciones::nuevas(self.base.clone(), TipoCliente::Cli);
        o.raiz = Some(self.raiz.clone());
        o.config = self.config.clone();
        o.presupuesto_arranque = PRESUPUESTO_ARRANQUE;
        o.arrancar_demonio = arrancar;
        // El actualizador arranca el demonio bajo su propio cerrojo: sin esta vía se vería a sí
        // mismo como «actualización en curso» y nunca podría rearrancarlo.
        o.bajo_cerrojo_del_actualizador = true;
        let limite = Instant::now() + PRESUPUESTO_ARRANQUE;
        let cliente = loop {
            match Cliente::conectar(o.clone()) {
                Ok(c) => break c,
                Err(e) if arrancar || Instant::now() >= limite => return Err(e.to_string()),
                Err(_) => std::thread::sleep(SONDEO),
            }
        };
        let version = cliente.version();
        cliente.cerrar();
        let texto = version.ok_or("el demonio no dijo su versión")?;
        Version::leer(&texto).map_err(|e| e.to_string())
    }
}

/// Elige el camino del demonio. Un fallo al construir el servicio (plataforma sin servicio...) o
/// un servicio no registrado es «sin servicio».
fn elegir_camino(config: &Config, sistema: &SistemaReal) -> Camino {
    #[cfg(feature = "canal-de-pruebas")]
    match config.definida("ENGRAM_DEMONIO_PRUEBAS") {
        Some("rust") => return Camino::Tuberia,
        Some(_) => return Camino::Ninguno,
        None => {}
    }
    #[cfg(not(feature = "canal-de-pruebas"))]
    let _ = config;
    match crate::servicio::entorno::construir() {
        Ok((servicio, _)) => camino_de(servicio, sistema),
        Err(_) => Camino::Tuberia,
    }
}

/// `Servicio` solo si la entrada del supervisor es de ESTA instalación.
///
/// Causa raíz: la entrada de arranque es global por usuario y no lleva la raíz en su nombre; con
/// la de OTRA instalación en la máquina, «hay entrada» elegía el camino por servicio y el
/// actualizador paraba y arrancaba el demonio ajeno a través de ella (la entrada no lanza nuestro
/// ejecutable). `Registro::es_propio` es el dueño de esa distinción; sin servicio propio se usa la
/// tubería, que sí actúa sobre el demonio de esta raíz.
fn camino_de(servicio: Box<dyn Servicio>, sistema: &dyn Sistema) -> Camino {
    if servicio.esta_registrado(sistema).es_propio() {
        Camino::Servicio(servicio)
    } else {
        Camino::Tuberia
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
        let Some(estado) = self.sistema.consultar_demonio() else {
            return Ok(());
        };
        let pid = estado
            .campo("pid")
            .and_then(Valor::como_numero)
            .filter(|n| n.fract() == 0.0 && *n > 0.0 && *n <= f64::from(u32::MAX))
            .map(|n| n as u32);
        let camino = self
            .camino
            .get_or_insert_with(|| elegir_camino(&self.config, &self.sistema));
        match camino {
            Camino::Servicio(s) => s
                .parar(&self.sistema, &mut |_| {})
                .map_err(|e| e.to_string())?,
            // Si ya no contesta al pedírselo, la espera de abajo lo confirma.
            Camino::Tuberia | Camino::Ninguno => {
                let _ = self.sistema.apagar_demonio("actualizar");
            }
        }
        let limite = Instant::now() + TOPE_PARADA;
        loop {
            // Un PID que no se puede consultar cuenta como terminado: la tubería ya no contesta.
            let terminado = self.sistema.consultar_demonio().is_none()
                && pid.is_none_or(|p| sigue_vivo(p) != Some(true));
            if terminado {
                return Ok(());
            }
            if Instant::now() >= limite {
                return Err(format!(
                    "no terminó en {} s; no se toca nada con él en marcha",
                    TOPE_PARADA.as_secs()
                ));
            }
            std::thread::sleep(SONDEO);
        }
    }

    fn arrancar_demonio(&mut self) -> Result<Version, String> {
        let camino = self
            .camino
            .get_or_insert_with(|| elegir_camino(&self.config, &self.sistema));
        match camino {
            Camino::Ninguno => Err("no hay demonio que arrancar en estas pruebas".to_string()),
            Camino::Servicio(s) => {
                s.arrancar(&self.sistema, &mut |_| {})
                    .map_err(|e| e.to_string())?;
                self.conectar(false)
            }
            Camino::Tuberia => self.conectar(true),
        }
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
        // No va por `Camino`: eso elige cómo mover el demonio, no cómo curar la entrada.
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

#[cfg(test)]
mod pruebas_camino {
    use super::*;
    use crate::error::ErrorServicio;
    use crate::servicio::{crear, Definicion, Ejecucion, OrdenLanzada, PlataformaServicio};

    /// Sistema que solo contesta a `reg query` con la salida dada; nada más se toca.
    struct SoloReg(String);

    impl Sistema for SoloReg {
        fn ejecutar(&self, _: &str, _: &[String]) -> Ejecucion {
            Ejecucion {
                status: Some(if self.0.is_empty() { 1 } else { 0 }),
                stdout: self.0.clone(),
                ..Default::default()
            }
        }
        fn escribir_fichero(&self, _: &Path, _: &str) -> Result<(), ErrorServicio> {
            Ok(())
        }
        fn crear_carpetas(&self, _: &Path) -> Result<(), ErrorServicio> {
            Ok(())
        }
        fn borrar_fichero(&self, _: &Path) -> Result<(), ErrorServicio> {
            Ok(())
        }
        fn existe(&self, _: &Path) -> bool {
            false
        }
        fn uid(&self) -> Result<u32, ErrorServicio> {
            Ok(0)
        }
        fn consultar_demonio(&self) -> Option<Valor> {
            None
        }
        fn apagar_demonio(&self, _: &str) -> bool {
            false
        }
        fn terminar_proceso(&self, _: u32) -> bool {
            false
        }
    }

    fn servicio() -> Box<dyn Servicio> {
        crear(
            PlataformaServicio::Windows,
            Definicion {
                raiz: r"C:\Esta".to_string(),
                orden: OrdenLanzada::demonio_de_rust(r"C:\Esta\bin\engram.exe"),
                home: None,
                xdg_config: None,
                log_demonio: r"C:\Esta\data\daemon.log".to_string(),
            },
        )
        .unwrap()
    }

    fn salida_de(raiz: &str) -> String {
        format!(
            "    SUGO Engram Daemon    REG_SZ    wscript.exe \"{raiz}\\data\\daemon-launcher.vbs\"\r\n"
        )
    }

    /// Sin entrada o con la de otra instalación no hay servicio propio: tubería. Con la propia,
    /// servicio.
    #[test]
    fn solo_la_entrada_propia_elige_el_camino_por_servicio() {
        let sin = camino_de(servicio(), &SoloReg(String::new()));
        assert!(matches!(sin, Camino::Tuberia));
        let ajena = camino_de(servicio(), &SoloReg(salida_de(r"D:\Otra")));
        assert!(matches!(ajena, Camino::Tuberia));
        let propia = camino_de(servicio(), &SoloReg(salida_de(r"C:\Esta")));
        assert!(matches!(propia, Camino::Servicio(_)));
    }
}
