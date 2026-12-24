//! Tipos del plan: una lista de acciones que se CALCULA sin escribir nada y se APLICA aparte.
//!
//! Por qué separado (Node mezclaba ambas cosas en cierres `apply()`): la simulación (`--dry-run`)
//! es solo calcular el plan, y las pruebas comparan planes (título, ruta, tipo y descripción) sin
//! tocar el disco. Cada acción lleva en [`Efecto`] los DATOS que necesita para aplicarse; el
//! código que la aplica vive en el módulo de su familia (`env_fichero`, `hooks_claude`...), no
//! aquí.
//!
//! Puerta pública: [`Accion`], [`Cierre`], [`Efecto`], [`Plan`], [`Tipo`].

use super::entorno::Entorno;
use super::hooks_claude::{DecisionToque, DefinicionHook};
use super::orden_en_path::orden;
use super::respaldo::Calculo;

/// Qué hace una acción sobre su ruta (el `kind` de Node).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    /// El fichero no existe y se crea.
    Crear,
    /// El fichero existe y se fusiona (con copia de seguridad previa).
    Fusionar,
    /// Nada que cambiar.
    Omitir,
    /// Se borra.
    Borrar,
    /// Enlaces a carpetas (junction o enlace simbólico).
    Enlazar,
    /// Poda de copias de seguridad.
    Podar,
    /// Instalación de este ejecutable en `bin/`.
    Ejecutable,
    /// Desinstalación: se quita de un fichero compartido SOLO lo nuestro (el resto queda tal cual).
    Retirar,
    /// Desinstalación: algo lleva nuestro nombre pero no se puede atribuir con certeza a esta
    /// instalación; no se toca y se enseña para que lo revise el usuario.
    Manual,
    /// Instalación de la extensión de un editor: sus fallos son avisos salvo una obsoleta que sobrevive.
    Extension,
    /// Desinstalación: parar el demonio propio. Es precondición del resto del plan (no se borra un
    /// ejecutable ni se retira un arranque con el demonio vivo), así que su fallo detiene el plan.
    Parar,
}

impl Tipo {
    /// Etiqueta con la que `printPlan` rotula la acción. Los tipos sin etiqueta propia en Node
    /// (`borrar`, `enlazar`, `podar`) se imprimen tal cual, en minúsculas.
    pub fn etiqueta(self) -> &'static str {
        match self {
            Tipo::Crear => "CREAR",
            Tipo::Fusionar => "FUSIONAR",
            Tipo::Omitir => "SIN CAMBIOS",
            Tipo::Ejecutable => "EJECUTABLE",
            Tipo::Retirar => "RETIRAR",
            Tipo::Manual => "REVISAR A MANO",
            Tipo::Parar => "PARAR",
            Tipo::Extension => "EXTENSIÓN",
            Tipo::Borrar => "borrar",
            Tipo::Enlazar => "enlazar",
            Tipo::Podar => "podar",
        }
    }
}

/// Cómo termina una acción que se aplicó sin error.
///
/// Por qué existe: una acción puede acabar bien pero dejando algo a medias que el usuario debe
/// rematar (el MCP sin `claude` localizable queda solo en el `.mcp.json`). Cerrar ese paso con el
/// ✅ de lo hecho contradecía el aviso que acaba de salir; quien aplica la acción lo dice aquí y el
/// cierre del plan elige el nivel, en vez de deducirlo de un contador general de avisos (que
/// cambiaría pasos con un aviso legítimo y aun así completos).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cierre {
    /// Hecho por completo.
    Completo,
    /// Hecho en lo posible, con una parte que queda en manos del usuario (ya avisada).
    ConAviso,
}

/// Datos que una acción necesita para aplicarse.
#[derive(Debug, Clone)]
pub enum Efecto {
    /// Nada que ejecutar (acción de solo información).
    Ninguno,
    /// Instalar este ejecutable en `bin/` (copia atómica) y limpiar apartados.
    Ejecutable {
        /// Ejecutable que se copia (este mismo); `None` si ya está instalado.
        origen: Option<String>,
        /// `<raíz>/bin/engram[.exe]`.
        destino: String,
    },
    /// Volcar las preferencias del corpus al espejo que importa el `CLAUDE.md` global.
    Espejo,
    /// Sembrar o fusionar el `.env` del servidor.
    Env {
        /// Ruta del `.env`.
        ruta: String,
        /// Clave de API aportada por el usuario.
        api_key: Option<String>,
        /// ¿Se activa la GPU? Lo decide el plan (con el sondeo) y la aplicación no vuelve a
        /// sondear: la máquina es la misma.
        gpu: bool,
    },
    /// Reescribir el `CLAUDE.md` del workspace con su plantilla.
    ClaudeMd {
        /// Ruta del fichero.
        ruta: String,
        /// ¿Plantilla PUSH (cliente detectado con inyección)?
        puede_empujar: bool,
        /// Topics del usuario.
        topics: String,
    },
    /// Insertar o actualizar el bloque SLE de reglas (`AGENTS.md` o `GEMINI.md`).
    BloqueReglas {
        /// Ruta del fichero.
        ruta: String,
        /// Topics del usuario.
        topics: String,
    },
    /// Retirar el bloque SLE de un `AGENTS.md` (y borrar el fichero si no queda nada más).
    RetirarBloque {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Insertar o actualizar el bloque SLE del `CLAUDE.md` global (el `@import` del espejo).
    BloqueClaudeGlobal {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Borrar un fichero residual.
    Borrar {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Desinstalación: devolver el `CLAUDE.md` original del usuario desde su copia `.bak-<fecha>`.
    RestaurarClaudeMd {
        /// Ruta del `CLAUDE.md` generado que se sustituye.
        ruta: String,
        /// Copia con el original del usuario (se retira al consumirla).
        respaldo: String,
    },
    /// Retirar de la entrada de Engram de los ajustes de VS Code de la raíz lo que ya no se usa.
    LimpiarVscode {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Fusionar el bloque `engram-bootloader` en el `hooks.json` de Antigravity.
    HooksAntigravity {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Poner al día la entrada de Engram del `mcp_config.json` de Antigravity (solo si ya existe).
    McpAntigravity {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Poner la extensión de VS Code de Engram en los editores que la necesiten.
    Extension,
    /// Desinstalación: quitar la extensión de VS Code de Engram de los editores que la tengan.
    RetirarExtension,
    /// Materializar las skills incrustadas en el ejecutable y enlazarlas en `~/.claude/skills`.
    SkillsIncrustadas {
        /// Carpeta donde se materializan (`<raíz>/skills`).
        origen: String,
        /// Carpeta de destino (`~/.claude/skills`).
        destino: String,
        /// Nombres de las skills de este paso.
        nombres: Vec<String>,
    },
    /// Fusionar los hooks de Engram en el `settings.json` de Claude Code.
    HooksClaude {
        /// Ruta del `settings.json`.
        ruta: String,
        /// Definiciones deseadas por evento, en orden.
        hooks: Vec<(String, Vec<DefinicionHook>)>,
        /// Decisión del toque en el hombro (solo para informarla al aplicar).
        toque: DecisionToque,
    },
    /// Registrar el servidor MCP en el `.mcp.json` del workspace.
    Mcp {
        /// Ruta del `.mcp.json`.
        ruta: String,
    },
    /// Migrar el espacio de nombres de las herramientas en las listas de permisos.
    Permisos {
        /// Ficheros candidatos, en orden (se procesan los que existan).
        objetivos: Vec<String>,
    },
    /// Podar copias de seguridad acumuladas.
    Podar {
        /// Ficheros gestionados cuyas copias se podan.
        rutas: Vec<String>,
    },
    /// Desinstalación: quitar los hooks y la línea de estado nuestros de un `settings.json`.
    RetirarHooksClaude {
        /// Ruta del `settings.json`.
        ruta: String,
    },
    /// Desinstalación: quitar nuestro servidor del `.mcp.json` del workspace.
    RetirarMcp {
        /// Ruta del `.mcp.json`.
        ruta: String,
    },
    /// Desinstalación: retirar el registro MCP de nivel usuario con la orden oficial de Claude Code.
    RetirarMcpUsuario,
    /// Desinstalación: quitar el bloque `engram-bootloader` del `hooks.json` de Antigravity.
    RetirarHooksAntigravity {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Desinstalación: quitar nuestra entrada del `mcp_config.json` de Antigravity.
    RetirarMcpAntigravity {
        /// Ruta del fichero.
        ruta: String,
    },
    /// Desinstalación: retirar los enlaces de `destino` que apuntan a las skills de `origen`.
    RetirarSkills {
        /// Carpeta de las skills (`<raíz>/skills`, o `<workspace>/.claude/skills` en los enlaces
        /// que dejaron versiones anteriores).
        origen: String,
        /// Carpeta de los enlaces (`~/.claude/skills`).
        destino: String,
    },
    /// Desinstalación: quitar nuestro servidor de los ajustes de VS Code de la raíz.
    RetirarVscode {
        /// Ruta del `settings.json`.
        ruta: String,
    },
    /// Pasar a la 5.0 la entrada «engram» que aún arranca la 4.x trasladada en un fichero de
    /// servidores MCP (el `.mcp.json` de un proyecto u otro cliente), en sitio y sin crear nada.
    McpCliente {
        /// El fichero.
        ruta: String,
        /// Clave del mapa de servidores (`mcpServers`…).
        clave: &'static str,
        /// Raíz de la 4.x trasladada: solo se cambia una entrada que la arranca a ella.
        origen: String,
    },
    /// Quitar de los ajustes de Claude Code de un proyecto los hooks de la 4.x trasladada.
    HooksNodeProyecto {
        /// El `settings.json` del proyecto.
        ruta: String,
        /// Raíz de la 4.x trasladada: se quitan las órdenes que la arrancan a ella.
        origen: String,
    },
    /// Aviso de un sitio que sigue usando la 4.x y no se cambia solo: nada que ejecutar.
    AvisoNode,
    /// Desinstalación: quitar nuestra entrada del fichero de servidores de otro cliente (Cursor…).
    RetirarMcpCliente {
        /// El fichero.
        ruta: String,
        /// Clave del mapa de servidores.
        clave: &'static str,
    },
    /// Desinstalación: un fichero que no se puede leer y menciona esta instalación. No se toca y
    /// aplicarla falla con `motivo`, para retener el motor y los datos (ver [`Accion::retenida`]).
    Retener {
        /// Qué pasa y qué hacer a mano.
        motivo: String,
    },
    /// Desinstalación: borrar el registro de carpetas cableadas de la instalación `raiz` (lo que
    /// apuntó cada `instalar`), una vez retirado lo de cada carpeta.
    OlvidarCarpetas {
        /// Raíz de la instalación dueña del registro.
        raiz: String,
    },
    /// Desinstalación: parar el demonio propio por su cauce limpio.
    PararDemonio,
    /// Desinstalación: quitar la entrada de arranque automático (solo si es de esta instalación).
    RetirarArranque,
    /// Dejar `engram` llamable por su nombre: su carpeta en el PATH del usuario (Windows) o un enlace
    /// en `~/.local/bin` (Linux y macOS). Sin datos: el dueño ([`super::orden_en_path`]) mira el
    /// equipo al aplicar.
    OrdenEnPath,
    /// Desinstalación: retirar solo lo que dejó [`Efecto::OrdenEnPath`] de ESTA instalación.
    RetirarOrdenEnPath,
    /// Desinstalación: borrar la carpeta del motor (ejecutable, datos de producto, modelos).
    RetirarMotor,
    /// Desinstalación (`--borrar-datos`): borrar la carpeta de datos.
    BorrarDatos {
        /// La carpeta `data/`.
        ruta: String,
    },
}

/// Una acción del plan.
#[derive(Debug, Clone)]
pub struct Accion {
    /// Título corto (el que se imprime al aplicar).
    pub titulo: String,
    /// Ruta afectada (varias unidas por ` · ` en el allowlist y la poda).
    pub ruta: String,
    /// Qué hace.
    pub tipo: Tipo,
    /// Explicación para el usuario.
    pub descripcion: String,
    /// Datos para aplicarla.
    pub efecto: Efecto,
}

impl Accion {
    /// Acción de DESINSTALACIÓN sobre un JSON del usuario a partir de lo que calculó
    /// [`respaldo::calcular_retirada`](super::respaldo::calcular_retirada): sin nada nuestro no hay
    /// acción; si el fichero no se puede leer y menciona esta instalación, la acción es
    /// [`Accion::retenida`].
    pub fn de_retirada(
        entorno: &Entorno,
        titulo: &str,
        ruta: &str,
        descripcion: &str,
        calculo: Calculo,
        efecto: Efecto,
    ) -> Option<Accion> {
        match calculo {
            Calculo::Nada => None,
            Calculo::Hay => Some(Accion {
                titulo: titulo.to_string(),
                ruta: ruta.to_string(),
                tipo: Tipo::Retirar,
                descripcion: descripcion.to_string(),
                efecto,
            }),
            Calculo::Ilegible { causa, bin } => {
                Some(Accion::retenida(entorno, titulo, ruta, &causa, &bin))
            }
        }
    }

    /// Acción de DESINSTALACIÓN para un fichero que no se puede leer y menciona esta instalación
    /// (`bin`): no se toca, se dice qué quitar a mano y, al aplicarla, FALLA, de modo que el plan se
    /// detiene antes de borrar el motor y los datos (`Plan::irreversible_desde`) y la orden sale con 1.
    ///
    /// Una sola regla y un solo texto para todos los ficheros ilegibles de la desinstalación (causa
    /// raíz de 3 y 4): `~/.claude.json` ilegible salía como un «revisar a mano» que contaba como
    /// bien (se borraba el motor con el registro vivo), y cualquier otro ilegible bloqueaba aunque
    /// no tuviera nada nuestro.
    pub fn retenida(entorno: &Entorno, titulo: &str, ruta: &str, causa: &str, bin: &str) -> Accion {
        let motivo = format!(
            "{ruta} no se puede leer ({causa}) y menciona esta instalación ({bin}): no se toca. Quita a mano de ese fichero lo que apunta a {bin} (o arréglalo) y repite {}; hasta entonces no se borran el motor ni tus datos.",
            orden(entorno, "desinstalar --apply")
        );
        Accion {
            titulo: titulo.to_string(),
            ruta: ruta.to_string(),
            tipo: Tipo::Manual,
            descripcion: motivo.clone(),
            efecto: Efecto::Retener { motivo },
        }
    }

    /// Acción informativa «revisar a mano»: nada que ejecutar.
    pub fn manual(titulo: &str, ruta: &str, descripcion: &str) -> Accion {
        Accion {
            titulo: titulo.to_string(),
            ruta: ruta.to_string(),
            tipo: Tipo::Manual,
            descripcion: descripcion.to_string(),
            efecto: Efecto::Ninguno,
        }
    }
}

/// El plan completo.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Acciones en el orden en que se aplican.
    pub acciones: Vec<Accion>,
    /// Avisos que salen AL PLANIFICAR (antes de imprimir el plan).
    pub avisos: Vec<String>,
    /// Índice de la primera acción que no se puede deshacer (al desinstalar, la retirada del
    /// motor): si alguna anterior ha fallado, `aplicar` no llega a ella. Por qué: borrar el motor
    /// con un cliente que sigue apuntando a él lo deja arrancando un programa que ya no existe;
    /// retenerlo permite corregir y repetir la orden entera. `None` en un plan sin punto de no
    /// retorno (instalar).
    pub irreversible_desde: Option<usize>,
}
