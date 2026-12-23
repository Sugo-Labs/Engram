//! Cómo se para y se arranca el demonio de UNA instalación, por el camino que le toca:
//! - con el servicio registrado en el supervisor, por él (pararlo por la tubería haría que el
//!   supervisor lo resucitara);
//! - sin servicio, por la tubería: `admin.shutdown` y, para arrancar, como lo arranca un hook. QUÉ se
//!   lanza no se decide aquí: es de `rutas::demonio::Demonio`.
//!
//! Dueño único de esa elección para quien sustituye el ejecutable (el actualizador y el instalador).
//! Parar es esperar a que TERMINE y arrancar, a que RESPONDA ([`super::ciclo`]); al que acepta el
//! cierre y tarda en salir no se le mata.
//!
//! Quien reinicia tiene ANTES el cerrojo de la instalación: sin él, un cliente relanzaría el demonio
//! entre la parada y el arranque y la espera de la parada vería vivo al nuevo.
//!
//! Solo para las pruebas de proceso, con la característica `canal-de-pruebas` (que el producto no
//! activa), `ENGRAM_DEMONIO_PRUEBAS` elige el camino sin tocar el supervisor real del usuario: `rust`
//! (la tubería) o `ninguno` (como si no hubiera demonio, y arrancarlo falla).
//!
//! Puerta pública: [`Mando`].

use super::ciclo::{arrancar_comprobado, parar_por_tuberia};
use super::contrato::Servicio;
use super::entorno::construir_para;
use super::mensaje::Mensaje;
use super::sistema::{pid_declarado, Espera, Sistema};
use super::sistema_real::SistemaReal;
use crate::config::Config;
use crate::error::ErrorServicio;
use crate::json::Valor;
use crate::proceso::ProcesoConOrden;
use crate::rutas::demonio::{Demonio, SUBORDEN_DEMONIO};
use crate::rutas::identidad::misma_ruta;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// Por dónde se arranca y para el demonio.
enum Camino {
    /// El servicio registrado en el supervisor del sistema.
    Servicio(Box<dyn Servicio>),
    /// La tubería.
    Tuberia,
    /// Sin demonio (solo pruebas).
    #[cfg_attr(
        not(feature = "canal-de-pruebas"),
        expect(dead_code, reason = "solo lo construye la puerta de pruebas")
    )]
    Ninguno,
}

/// El mando del demonio de una instalación.
pub struct Mando {
    raiz: PathBuf,
    config: Config,
    sistema: Box<dyn Sistema>,
    /// Se elige la primera vez que hace falta: consultar el supervisor del sistema solo tiene
    /// sentido si se llega a mover el demonio.
    camino: OnceCell<Camino>,
}

impl Mando {
    /// El de la instalación `raiz` cuya base es `base`, con el entorno `config`.
    pub fn nuevo(raiz: &Path, base: &Path, config: &Config) -> Mando {
        let camino = OnceCell::new();
        if let Some(fijado) = camino_de_pruebas(config) {
            let _ = camino.set(fijado);
        }
        Mando {
            raiz: raiz.to_path_buf(),
            config: config.clone(),
            sistema: Box::new(SistemaReal::nuevo(
                raiz.to_path_buf(),
                base.to_path_buf(),
                config.clone(),
            )),
            camino,
        }
    }

    /// El de un servicio y un sistema ya montados.
    #[cfg(test)]
    pub(crate) fn de_montaje((servicio, sistema): super::consola::Montaje) -> Mando {
        let camino = OnceCell::from(camino_de(servicio, sistema.as_ref()));
        Mando {
            raiz: PathBuf::new(),
            config: Config::desde_pares(Vec::<(String, String)>::new()),
            sistema,
            camino,
        }
    }

    /// `admin.status` del demonio en marcha, sin arrancarlo; `None` si no responde ninguno.
    pub fn consultar(&self) -> Option<Valor> {
        if matches!(self.camino.get(), Some(Camino::Ninguno)) {
            return None;
        }
        self.sistema.consultar_demonio()
    }

    /// El programa con el que corre el demonio de `estado` (un `admin.status`) si es de OTRA
    /// instalación: la tubería sale de la base, así que dos instalaciones con la misma base comparten
    /// demonio. `None` si es de esta o si no se puede saber (ante la duda no se acusa a otra).
    pub fn programa_ajeno(&self, estado: &Valor) -> Option<String> {
        let pid = pid_declarado(estado)?;
        let procesos = crate::proceso::listar().ok()?;
        let proceso = procesos.iter().find(|p| p.proceso.pid == pid)?;
        programa_ajeno(proceso, &Demonio::de_la_raiz(&self.raiz).ejecutable)
    }

    /// Para el demonio, si responde alguno, y espera a que haya terminado. `motivo` va a su registro.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer el plazo; los del supervisor si lo
    /// para él.
    pub fn parar(&self, motivo: &str) -> Result<(), ErrorServicio> {
        if self.consultar().is_none() {
            return Ok(());
        }
        let sistema = self.sistema.as_ref();
        match self.camino() {
            Camino::Servicio(s) => s.parar(sistema, &mut |_| {}),
            Camino::Tuberia | Camino::Ninguno => parar_por_tuberia(sistema, Espera::PARADA, motivo),
        }
    }

    /// Arranca el demonio, espera a que responda y devuelve la versión que declara.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::DemonioNoResponde`] si no contesta a tiempo; los de lanzarlo por su camino.
    pub fn arrancar(&self) -> Result<String, ErrorServicio> {
        let sistema = self.sistema.as_ref();
        match self.camino() {
            Camino::Ninguno => {
                return Err(ErrorServicio::SinArrancar {
                    detalle: "no hay demonio que arrancar en estas pruebas".to_string(),
                })
            }
            Camino::Servicio(s) => s.arrancar(sistema, &mut |_| {})?,
            Camino::Tuberia => {
                arrancar_comprobado(sistema, Espera::ARRANQUE, &mut || {
                    sistema.lanzar_demonio()?;
                    Ok(Mensaje::detalle("lanzado por la tubería"))
                })?;
            }
        }
        let Espera { tope, sondeo } = Espera::ARRANQUE;
        let mut version = None;
        // Ya respondió una vez: un solo fallo suelto al preguntarle la versión no es que no arranque.
        let _ = crate::plazos::esperar_hasta(tope, sondeo, || {
            version = sistema
                .consultar_demonio()
                .as_ref()
                .and_then(version_declarada);
            version.is_some()
        });
        version.ok_or(ErrorServicio::DemonioNoResponde {
            segundos: tope.as_secs(),
        })
    }

    fn camino(&self) -> &Camino {
        self.camino.get_or_init(|| {
            // Un fallo al construir el servicio (plataforma sin él...) es «sin servicio».
            match construir_para(&self.raiz, self.config.clone()) {
                Ok((servicio, _)) => camino_de(servicio, self.sistema.as_ref()),
                Err(_) => Camino::Tuberia,
            }
        })
    }
}

/// El programa de `proceso` si no es `ejecutable` con la orden del demonio. Uno sin ruta (`engram
/// demonio` a mano, por el PATH) no dice de quién es y no cuenta como ajeno.
fn programa_ajeno(proceso: &ProcesoConOrden, ejecutable: &Path) -> Option<String> {
    let (programa, es_demonio) = match &proceso.linea {
        // La línea entera de macOS no separa argumentos y la ruta puede llevar espacios.
        Some(linea) => {
            let sin_orden = linea.trim_end().strip_suffix(SUBORDEN_DEMONIO);
            (sin_orden.unwrap_or(linea).trim(), sin_orden.is_some())
        }
        None => (
            proceso.argumentos.first()?.as_str(),
            proceso.argumentos.get(1).map(String::as_str) == Some(SUBORDEN_DEMONIO),
        ),
    };
    let ruta = Path::new(programa);
    let propio = es_demonio && (!ruta.is_absolute() || misma_ruta(ruta, ejecutable));
    (!propio).then(|| programa.to_string())
}

/// La versión que declara un `admin.status`.
pub fn version_declarada(estado: &Valor) -> Option<String> {
    estado
        .campo("version")
        .and_then(Valor::como_texto)
        .map(str::to_string)
}

#[cfg(feature = "canal-de-pruebas")]
fn camino_de_pruebas(config: &Config) -> Option<Camino> {
    match config.definida("ENGRAM_DEMONIO_PRUEBAS")? {
        "rust" => Some(Camino::Tuberia),
        _ => Some(Camino::Ninguno),
    }
}

#[cfg(not(feature = "canal-de-pruebas"))]
fn camino_de_pruebas(_: &Config) -> Option<Camino> {
    None
}

/// `Servicio` solo si la entrada del supervisor es de ESTA instalación.
///
/// La entrada de arranque es global por usuario y no lleva la raíz en su nombre: elegir por «hay
/// entrada» pararía y arrancaría el demonio de OTRA instalación a través de ella.
/// `Registro::es_propio` es el dueño de esa distinción; sin servicio propio se usa la tubería, que sí
/// actúa sobre el demonio de esta raíz.
fn camino_de(servicio: Box<dyn Servicio>, sistema: &dyn Sistema) -> Camino {
    if servicio.esta_registrado(sistema).es_propio() {
        Camino::Servicio(servicio)
    } else {
        Camino::Tuberia
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::doble::SistemaFalso;
    use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
    use std::rc::Rc;

    fn camino_con_entrada(raiz: Option<&str>) -> Camino {
        let servicio = crear(
            PlataformaServicio::Windows,
            Definicion {
                raiz: r"C:\Esta".to_string(),
                orden: OrdenLanzada::demonio_de_rust(r"C:\Esta\bin\engram.exe"),
                home: None,
                xdg_config: None,
                log_demonio: r"C:\Esta\data\daemon.log".to_string(),
            },
        )
        .unwrap();
        let entrada = raiz.map(|r| format!(r"{r}\data\daemon-launcher.vbs"));
        camino_de(servicio, &SistemaFalso::nuevo(entrada, Rc::default()))
    }

    /// Sin entrada o con la de otra instalación no hay servicio propio: tubería. Con la propia,
    /// servicio.
    #[test]
    fn solo_la_entrada_propia_elige_el_camino_por_servicio() {
        assert!(matches!(camino_con_entrada(None), Camino::Tuberia));
        assert!(matches!(
            camino_con_entrada(Some(r"D:\Otra")),
            Camino::Tuberia
        ));
        assert!(matches!(
            camino_con_entrada(Some(r"C:\Esta")),
            Camino::Servicio(_)
        ));
    }

    /// Solo es de esta instalación el demonio lanzado con su ejecutable, también si la ruta lleva
    /// espacios y el sistema da la línea sin separar; el de Node o el de otra carpeta, no.
    #[test]
    fn el_demonio_de_otra_instalacion_se_reconoce_por_su_programa() {
        let raiz = std::env::temp_dir().join("Mi Engram");
        let nuestro = Demonio::de_la_raiz(&raiz).ejecutable;
        let otro = Demonio::de_la_raiz(&raiz.join("otra")).ejecutable;
        let (nuestro_t, otro_t) = (nuestro.to_string_lossy(), otro.to_string_lossy());
        let con = |argumentos: &[&str], linea: Option<String>| {
            let p = ProcesoConOrden {
                proceso: crate::proceso::Proceso {
                    pid: 1,
                    arranque: None,
                },
                argumentos: argumentos.iter().map(ToString::to_string).collect(),
                linea,
                padre: None,
            };
            programa_ajeno(&p, &nuestro)
        };
        assert_eq!(con(&[&nuestro_t, "demonio"], None), None);
        assert_eq!(con(&["engram", "demonio"], None), None);
        assert_eq!(con(&[], None), None, "sin dato no se acusa a nadie");
        assert_eq!(con(&["x"], Some(format!("{nuestro_t} demonio"))), None);
        assert_eq!(con(&[&otro_t, "demonio"], None), Some(otro_t.to_string()));
        assert_eq!(
            con(&["x"], Some(format!("{otro_t} demonio"))),
            Some(otro_t.to_string())
        );
        assert_eq!(
            con(&["node", "/x/src/daemon.js"], None),
            Some("node".to_string())
        );
    }
}
