//! El demonio de UNA instalación, parado y arrancado por su tubería ([`super::ciclo`]), y la
//! retirada de la entrada de arranque que dejaron versiones anteriores. QUÉ se lanza no se decide
//! aquí: es de `rutas::demonio::Demonio`.
//!
//! Lo piden quienes sustituyen el ejecutable (el actualizador y el instalador). Parar es esperar a
//! que TERMINE y arrancar, a que RESPONDA; al que acepta el cierre y tarda en salir no se le mata.
//!
//! Quien reinicia tiene ANTES el cerrojo de la instalación: sin él, un cliente relanzaría el demonio
//! entre la parada y el arranque y la espera de la parada vería vivo al nuevo.
//!
//! Solo para las pruebas de proceso, con la característica `canal-de-pruebas` (que el producto no
//! activa), `ENGRAM_DEMONIO_PRUEBAS` impide tocar la entrada de arranque real del usuario: `rust`
//! (se usa la tubería) o `ninguno` (como si no hubiera demonio, y arrancarlo falla).
//!
//! Puerta pública: [`Mando`], [`version_declarada`].

use super::ciclo::{self, AlNoCerrar};
use super::contrato::EntradaDeArranque;
use super::entorno::construir_para;
use super::mensaje::Emisor;
use super::sistema::{pid_declarado, Cerrojo, Espera, Sistema};
use super::sistema_real::SistemaReal;
use crate::config::Config;
use crate::error::ErrorServicio;
use crate::json::Valor;
use crate::proceso::ProcesoConOrden;
use crate::rutas::demonio::{Demonio, SUBORDEN_DEMONIO};
use crate::rutas::identidad::misma_ruta;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

/// El mando del demonio de una instalación.
pub struct Mando {
    raiz: PathBuf,
    config: Config,
    sistema: Box<dyn Sistema>,
    /// Sin demonio (solo pruebas).
    sin_demonio: bool,
    /// La entrada de arranque de la instalación, que se mira la primera vez que hace falta. `None`
    /// donde no la hay o no se puede saber.
    entrada: OnceCell<Option<Box<dyn EntradaDeArranque>>>,
}

impl Mando {
    /// El de la instalación `raiz` cuya base es `base`, con el entorno `config`.
    pub fn nuevo(raiz: &Path, base: &Path, config: &Config) -> Mando {
        let entrada = OnceCell::new();
        let puerta = puerta_de_pruebas(config);
        if puerta.is_some() {
            let _ = entrada.set(None);
        }
        Mando {
            raiz: raiz.to_path_buf(),
            config: config.clone(),
            sin_demonio: puerta == Some("ninguno"),
            sistema: Box::new(SistemaReal::nuevo(
                raiz.to_path_buf(),
                base.to_path_buf(),
                config.clone(),
            )),
            entrada,
        }
    }

    /// El de una entrada y un sistema ya montados.
    #[cfg(test)]
    pub(crate) fn de_montaje((entrada, sistema): super::consola::Montaje) -> Mando {
        Mando {
            raiz: PathBuf::new(),
            config: Config::desde_pares(Vec::<(String, String)>::new()),
            sistema,
            sin_demonio: false,
            entrada: OnceCell::from(Some(entrada)),
        }
    }

    /// `admin.status` del demonio en marcha, sin arrancarlo; `None` si no responde ninguno.
    pub fn consultar(&self) -> Option<Valor> {
        if self.sin_demonio {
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

    /// La entrada de arranque de esta instalación que aún queda registrada, si queda alguna.
    pub fn arranque_heredado(&self) -> Option<&dyn EntradaDeArranque> {
        self.entrada()
            .filter(|e| e.consultar(self.sistema.as_ref()).es_propio())
    }

    /// Quita la entrada de arranque propia, si la hay, y lo dice; `true` si la quitó.
    ///
    /// # Errors
    ///
    /// Los de [`EntradaDeArranque::quitar`].
    pub fn retirar_arranque(&self, emitir: Emisor<'_>) -> Result<bool, ErrorServicio> {
        match self.entrada() {
            Some(e) => e.retirar_obsoleta(self.sistema.as_ref(), emitir),
            None => Ok(false),
        }
    }

    /// Para el demonio, si responde alguno, y espera a que haya terminado. `motivo` va a su registro.
    /// Donde el sistema lo supervisa quita antes la entrada de arranque propia ([`ciclo::parar`]), y es
    /// lo único que emite.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer el plazo.
    pub fn parar(&self, motivo: &str, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        if self.consultar().is_none() {
            return Ok(());
        }
        ciclo::parar(
            self.sistema.as_ref(),
            self.entrada(),
            AlNoCerrar::Esperar,
            Espera::PARADA,
            motivo,
            emitir,
        )
        .map(|_| ())
    }

    /// Arranca el demonio, espera a que responda y devuelve la versión que declara. Es de quien
    /// tiene el cerrojo de la instalación.
    ///
    /// # Errors
    ///
    /// Los de [`ciclo::arrancar`].
    pub fn arrancar(&self) -> Result<String, ErrorServicio> {
        if self.sin_demonio {
            return Err(ErrorServicio::SinArrancar {
                detalle: "no hay demonio que arrancar en estas pruebas".to_string(),
            });
        }
        let sistema = self.sistema.as_ref();
        ciclo::arrancar(sistema, Cerrojo::Tomado, &mut |_| {})?;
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

    fn entrada(&self) -> Option<&dyn EntradaDeArranque> {
        self.entrada
            .get_or_init(|| {
                construir_para(&self.raiz, self.config.clone())
                    .ok()
                    .map(|(entrada, _)| entrada)
            })
            .as_deref()
    }
}

/// El valor de la puerta de pruebas del demonio; el producto no la tiene.
pub(crate) fn puerta_de_pruebas(config: &Config) -> Option<&str> {
    #[cfg(any(test, feature = "canal-de-pruebas"))]
    return config.definida("ENGRAM_DEMONIO_PRUEBAS");
    #[cfg(not(any(test, feature = "canal-de-pruebas")))]
    {
        let _ = config;
        None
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

#[cfg(test)]
mod pruebas {
    use super::*;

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
