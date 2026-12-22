//! Hooks de Engram: piezas comunes y despachador por nombre (porte de `bin/hook-*.js`).
//!
//! Un hook es una función pura de (entorno, texto de entrada) a [`Resultado`]; el
//! proceso (`engram hook <nombre>`) y, más adelante, el demonio comparten esa misma
//! lógica. Toda la lógica vive aquí: la cáscara de `engram/` solo analiza argumentos.
//!
//! CÓMO AÑADIR UN HOOK: (1) escribir su función `fn(&mut Contexto, &str) -> Resultado`
//! en un módulo propio, apoyándose en [`esqueleto::adaptador`] si sigue el patrón
//! «vacío o no JSON dan `{}`, un error interno da aviso y `{}`»; (2) añadir una fila a
//! [`HOOKS`]; (3) añadir sus casos a `engram/tests/vectores/<nombre>.json` y, mientras
//! exista el guion de Node, a la batería de paridad. Nada más se toca.
//!
//! Garantía de diseño: un hook JAMÁS rompe al cliente. Ante cualquier fallo interno
//! calla (o avisa por stderr) y sale con 0; el único código distinto de 0 es el de un
//! nombre de hook desconocido, que es un error de quien invoca, no del cliente.
//!
//! Decisiones del traspaso: D-2, sin demonio el hook calla y sale
//! con 0 (no existe modo directo); D-3, `ENGRAM_DAEMON=0` significa «no contactar con
//! el demonio»; D-5, no se reproducen los mensajes de error de V8; D-6, los cortes de
//! texto cuentan en UTF-16 pero nunca parten una pareja de sustitutos. D-2 y D-3 los
//! aplica la pieza común [`demonio`], que usan todos los hooks que hablan con el demonio:
//! `oido`, `stopfailure` y los relés (`user-prompt`, `subagent-start`, `postmodelswitch`,
//! `session-start`, `vscode`, `antigravity-session`, `antigravity-pre`; `antigravity-stop` solo
//! reutiliza su temporizador de seguridad).
//!
//! Los taps de herramienta (`pretooluse`, `posttooluse`) y `subagent-stop` consultan además al
//! demonio por las guardas de las capas de preferencias ([`guardas`]), sin arrancarlo si no está; y
//! `posttooluse`, `antigravity-tool` y `stop`, por los pendientes ([`pendientes`]), igual.
//!
//! Puerta pública: [`Contexto`], [`Resultado`], [`Hook`], [`HOOKS`], [`buscar`],
//! [`ejecutar_proceso`], [`ejecutar_con`], [`herramientas_del_hook`].

pub mod adaptador_taps;
pub mod antigravity;
pub mod antigravity_rele;
pub mod antigravity_stop;
pub mod canario;
pub mod cerrojo;
pub mod coste;
pub mod coste_arranque;
pub mod coste_consola;
pub mod coste_informe;
pub mod demanda;
pub mod demonio;
pub mod entrada;
pub mod esqueleto;
pub mod genoma;
pub mod guardas;
pub mod linea_estado;
pub mod obra;
pub mod oido;
pub mod orden_git;
pub(crate) mod palabras_usuario;
pub mod pendientes;
pub mod perfiles;
pub mod precompact;
#[cfg(test)]
mod pruebas_coste_consola;
pub mod rele;
pub mod salida;
pub mod session_end;
pub mod sonda;
pub mod stop;
pub mod stopfailure;
pub mod subagent_stop;
pub mod taps;
pub mod textos_cierre;
pub mod transcript;
pub mod turno;

pub use salida::{emitir, Resultado};

use crate::compat_js::recortar_js;
use crate::config::Config;
use crate::error::ErrorHook;
use crate::rutas::Rutas;
use crate::tuberia::extremo::carpeta_de_los_hooks;
use crate::tuberia::ContextoRutas;
use std::path::{Path, PathBuf};

/// Entorno de ejecución de un hook: variables ya resueltas y raíz de instalación.
#[derive(Debug, Clone)]
pub struct Contexto {
    /// Entorno del proceso más el `.env` si el hook lo ha cargado.
    pub config: Config,
    /// Raíz de instalación y rutas que cuelgan de ella.
    pub rutas: Rutas,
    /// La base del corpus si quien arma el contexto ya la sabe (el demonio); si no, sale de la
    /// configuración.
    base: Option<PathBuf>,
}

impl Contexto {
    /// Contexto del proceso en marcha: su entorno y la raíz deducida del ejecutable
    /// ([`Rutas::detectar`]: marcador de la instalación 5.0 o, con repositorio, su `package.json`).
    ///
    /// # Errors
    ///
    /// [`ErrorHook::Rutas`] si no se encuentra la raíz de instalación.
    pub fn del_proceso() -> Result<Self, ErrorHook> {
        Ok(Self {
            config: Config::desde_proceso(),
            rutas: Rutas::detectar().map_err(ErrorHook::Rutas)?,
            base: None,
        })
    }

    /// Contexto explícito (pruebas, demonio).
    pub fn nuevo(config: Config, rutas: Rutas) -> Self {
        Self {
            config,
            rutas,
            base: None,
        }
    }

    /// Fija la base del corpus: la del demonio puede no estar en la configuración.
    #[must_use]
    pub fn con_base(mut self, ruta_bd: &Path) -> Self {
        self.base = Some(ruta_bd.to_path_buf());
        self
    }

    /// Vuelca el `.env` de la raíz sin pisar lo ya definido (`loadEnv` de Node).
    ///
    /// Un `.env` ilegible se ignora, como en Node: el hook arranca con el entorno del
    /// proceso y cada interruptor ausente toma su valor por defecto.
    pub fn cargar_env(&mut self) {
        let _ = self.config.cargar_env(&self.rutas.archivo_env());
    }

    /// Carpeta de cerrojos y buzones ([`carpeta_de_los_hooks`]): la misma para el hook y para el
    /// demonio, que se turnan para no avisar dos veces. Por eso mira el `.env` aunque el hook aún
    /// no lo haya cargado.
    pub fn carpeta_de_cerrojos(&self) -> PathBuf {
        let base = self
            .base
            .clone()
            .unwrap_or_else(|| self.rutas.base_con_env(&self.config));
        carpeta_de_los_hooks(&ContextoRutas::del_proceso(), &base.to_string_lossy())
    }

    /// Ruta del registro del canary (`hookLogPath`), o `None` si está apagado.
    pub fn registro_canary(&self) -> Option<PathBuf> {
        self.rutas.log_hook(self.config.texto("ENGRAM_HOOK_LOG"))
    }
}

/// Función de un hook: recibe el contexto (mutable para poder cargar el `.env` tarde) y
/// el texto de entrada ya sin la marca de orden de bytes.
pub type Manejador = fn(&mut Contexto, &str) -> Resultado;

/// Un hook registrado.
#[derive(Clone, Copy)]
pub struct Hook {
    /// Nombre con el que se invoca (`engram hook <nombre>`).
    pub nombre: &'static str,
    /// Si el despachador vuelca el `.env` ANTES de leer la entrada, como hacían los
    /// guiones de Node. `false` para los hooks que solo lo necesitan fuera de su camino
    /// rápido (Antigravity): cargarlo siempre sería trabajo inútil en cada herramienta.
    pub cargar_env: bool,
    /// Lógica del hook.
    pub ejecutar: Manejador,
}

/// Hooks portados. El orden es el de la tabla de inventario de la especificación.
pub const HOOKS: &[Hook] = &[
    Hook {
        nombre: "pretooluse",
        cargar_env: true,
        ejecutar: adaptador_taps::pretooluse,
    },
    Hook {
        nombre: "posttooluse",
        cargar_env: true,
        ejecutar: adaptador_taps::posttooluse,
    },
    Hook {
        nombre: "posttoolusefailure",
        cargar_env: true,
        ejecutar: adaptador_taps::posttoolusefailure,
    },
    Hook {
        nombre: "stop",
        cargar_env: true,
        ejecutar: stop::ejecutar,
    },
    Hook {
        nombre: "subagent-stop",
        cargar_env: true,
        ejecutar: subagent_stop::ejecutar,
    },
    Hook {
        nombre: "precompact",
        cargar_env: true,
        ejecutar: precompact::ejecutar,
    },
    Hook {
        nombre: "session-end",
        cargar_env: true,
        ejecutar: session_end::ejecutar,
    },
    Hook {
        nombre: "antigravity-tool",
        cargar_env: false,
        ejecutar: antigravity::ejecutar,
    },
    Hook {
        nombre: "antigravity-session",
        cargar_env: true,
        ejecutar: antigravity_rele::sesion,
    },
    Hook {
        nombre: "antigravity-pre",
        // El `.env` se carga DESPUÉS de vaciar el buzón de las invocaciones posteriores, como Node.
        cargar_env: false,
        ejecutar: antigravity_rele::pre,
    },
    Hook {
        nombre: "antigravity-stop",
        cargar_env: true,
        ejecutar: antigravity_stop::ejecutar,
    },
    Hook {
        nombre: "oido",
        cargar_env: true,
        ejecutar: oido::ejecutar,
    },
    Hook {
        nombre: "stopfailure",
        cargar_env: true,
        ejecutar: stopfailure::ejecutar,
    },
    Hook {
        nombre: "user-prompt",
        cargar_env: true,
        ejecutar: rele::user_prompt,
    },
    Hook {
        nombre: "session-start",
        cargar_env: true,
        ejecutar: rele::session_start,
    },
    Hook {
        nombre: "vscode",
        cargar_env: true,
        ejecutar: rele::vscode,
    },
    Hook {
        nombre: "subagent-start",
        cargar_env: true,
        ejecutar: rele::subagent_start,
    },
    Hook {
        nombre: "postmodelswitch",
        cargar_env: true,
        ejecutar: rele::post_model_switch,
    },
];

/// Herramientas para las que el cliente tiene que lanzar el hook de `fase`, además de las que pidan los
/// reflejos del genoma: las que vigilan las guardas y, después, las consolas (la nota tras un commit).
/// De aquí salen el filtro que cablea el instalador y el que `salud` exige.
pub fn herramientas_del_hook(fase: guardas::herramientas::Fase) -> Vec<&'static str> {
    use guardas::herramientas::{vigiladas, Fase};
    let mut lista = vigiladas(fase);
    if fase == Fase::Despues {
        lista.extend(orden_git::CONSOLAS);
    }
    lista
}

/// Busca un hook por nombre.
pub fn buscar(nombre: &str) -> Option<&'static Hook> {
    HOOKS.iter().find(|h| h.nombre == nombre)
}

/// Ejecuta un hook sobre un texto de entrada ya leído (sin proceso real de por medio).
///
/// Es el punto de entrada común del proceso, del demonio y de las pruebas: sin leer
/// la entrada estándar ni escribir en los flujos.
pub fn ejecutar_con(hook: &Hook, ctx: &mut Contexto, entrada: &str) -> Resultado {
    if hook.cargar_env {
        ctx.cargar_env();
    }
    (hook.ejecutar)(ctx, entrada)
}

/// Declaración de la orden `hook`: de aquí salen la lectura de argumentos y la ayuda. Un nombre
/// desconocido lo rechaza [`ejecutar_proceso`] listando los disponibles.
pub static GRAMATICA: crate::argumentos::Gramatica = crate::argumentos::Gramatica::nueva(
    "hook",
    "ejecuta un hook de cliente (lee la entrada estándar)",
)
.con_detalle(
    "Lo lanzan los clientes con el comando que escribió el instalador. Con un nombre desconocido sale
con 1 y lista los hooks disponibles.",
)
.con_posicionales("nombre", 1, Some(1), "Nombre del hook (session-start, stop, ...).");

/// Ejecuta `engram hook <nombre>` como proceso: contexto real, entrada estándar con
/// tope de 200 ms, salida a los flujos reales. Devuelve el código de salida.
///
/// Nombre desconocido: aviso por stderr y código 1. Cualquier fallo interno al armar
/// el contexto (sin raíz de instalación): aviso por stderr y código 0, porque un hook
/// no debe romper al cliente que lo lanza.
pub fn ejecutar_proceso(nombre: &str) -> i32 {
    let Some(hook) = buscar(nombre) else {
        let disponibles: Vec<&str> = HOOKS.iter().map(|h| h.nombre).collect();
        eprintln!(
            "{}; hooks disponibles: {}",
            ErrorHook::Desconocido(nombre.to_string()),
            disponibles.join(", ")
        );
        return 1;
    };
    let mut ctx = match Contexto::del_proceso() {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("[hook-{nombre}] {e}");
            return 0;
        }
    };
    // La entrada se lee ANTES de volcar el `.env` (Node lo hacía al revés): da igual, porque
    // lo no leído espera en la tubería, y así `ejecutar_con` es el único sitio que sabe en
    // qué momento cada hook necesita el `.env`.
    let crudo = entrada::leer_stdin();
    let resultado = ejecutar_protegido(hook, &mut ctx, &crudo);
    registrar_avisos_de_configuracion(&ctx);
    emitir(&resultado)
}

/// Tipo de la línea del registro del hook con un aviso de configuración.
const TIPO_AVISO_DE_CONFIGURACION: &str = "config_warning";

/// Los avisos de valores del `.env` que el catálogo no admite (D-731) van al registro del hook,
/// NUNCA a su stdout ni a su stderr: la salida del hook es contrato con el cliente que lo lanza.
/// Con el registro apagado se descartan igual, para que la orden no los imprima al acabar.
fn registrar_avisos_de_configuracion(ctx: &Contexto) {
    let avisos = crate::config::drenar_avisos();
    if let Some(ruta) = ctx.registro_canary() {
        for aviso in avisos {
            canario::registrar(
                &ruta,
                TIPO_AVISO_DE_CONFIGURACION,
                vec![("message", crate::json::Valor::Texto(aviso))],
            );
        }
    }
}

/// [`ejecutar_con`] con el pánico atrapado: un fallo inesperado del hook sale como salida muda
/// (código 0) con un aviso corto por stderr.
///
/// Causa raíz: la promesa «un hook jamás rompe al cliente» no la cumplía nadie en el hilo
/// principal; sin esta cima un pánico abortaba el proceso con código 101 y el cliente lo trata
/// como fallo bloqueante. Va solo en el camino del proceso: el demonio ya tiene su propia cima
/// por conexión y las pruebas quieren ver el pánico.
pub(crate) fn ejecutar_protegido(hook: &Hook, ctx: &mut Contexto, entrada: &str) -> Resultado {
    crate::panico::capturar(|| ejecutar_con(hook, ctx, entrada)).unwrap_or_else(|causa| {
        Resultado::muda().con_aviso(&format!("[hook-{}] fallo interno: {causa}", hook.nombre))
    })
}

/// `true` si la entrada, recortada con las reglas de JS, está vacía.
pub(crate) fn entrada_vacia(crudo: &str) -> bool {
    recortar_js(crudo).is_empty()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    fn hook_que_entra_en_panico(_: &mut Contexto, _: &str) -> Resultado {
        std::panic::panic_any("fallo inducido")
    }

    #[test]
    fn un_panico_del_hook_sale_como_salida_muda_con_aviso() {
        let tmp = Carpeta::nueva();
        let mut ctx = Contexto::nuevo(
            Config::desde_pares(Vec::<(String, String)>::new()),
            Rutas::desde_raiz(tmp.ruta()),
        );
        let hook = Hook {
            nombre: "roto",
            cargar_env: false,
            ejecutar: hook_que_entra_en_panico,
        };
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = ejecutar_protegido(&hook, &mut ctx, "");
        std::panic::set_hook(previo);
        assert_eq!(r.codigo, 0);
        assert!(r.stdout.is_empty());
        assert!(r
            .stderr
            .contains("[hook-roto] fallo interno: fallo inducido"));
    }
}
