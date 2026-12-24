//! Salida de texto del instalador: el plan, la verificación y el cableado manual.
//!
//! Los textos son los de `bin/init-engram.js` (`printPlan`, `verifyInstall`, `printManualWiring`):
//! quien automatiza la instalación lee esta salida. La verificación posterior corre el mismo
//! autodiagnóstico de salud que `engram verificar` (dueño: [`crate::salud`]).
//!
//! Puerta pública: [`imprimir_plan`], [`verificar`], [`Veredicto`], [`cableado_manual`],
//! [`cierre_de_validacion`].

use super::accion::{Plan, Tipo};
use super::consola::{Consola, Nivel};
use super::deteccion::{Cliente, Deteccion};
use super::entorno::Entorno;
use super::entradas::Entradas;
use super::ficheros_md::{escribe_semilla_global, procede_bloque_agents_md};
use super::hooks_claude::hooks_vscode;
use super::orden_en_path::orden;
use super::politica_node::Pendiente;
use super::respaldo::escribir_sangrado;
use crate::almacen::ModoAlmacen;
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::json::{Objeto, Valor};
use crate::rutas::Rutas;
use crate::salud::{diagnosticar, Estado, HechosCorpus, Informe, Mundo};
use std::path::{Path, PathBuf};

/// Imprime el plan: por acción su etiqueta y título, la ruta, la descripción y, si se fusiona un
/// fichero que existe, el aviso de la copia de seguridad.
pub fn imprimir_plan(consola: &mut Consola, plan: &Plan) {
    for a in &plan.acciones {
        consola.log(
            Nivel::Paso,
            &format!("[{}] {}", a.tipo.etiqueta(), a.titulo),
        );
        consola.log(Nivel::Plan, &a.ruta);
        consola.log(Nivel::Plan, &a.descripcion);
        if a.tipo == Tipo::Fusionar && Path::new(&a.ruta).exists() {
            consola.log(
                Nivel::Plan,
                "si el contenido cambia, se respaldará a .bak-<fecha> antes de tocarlo",
            );
        }
    }
}

/// Mundo de la verificación: el del proceso sobre la base de `ruta_bd`, con el directorio personal y
/// de trabajo del ENTORNO del instalador (no los del sistema), para que el diagnóstico mire lo que
/// el plan acaba de cablear.
fn mundo_de_verificacion(entorno: &Entorno, config: Config, ruta_bd: &Path) -> Mundo {
    let mut mundo = Mundo::del_proceso(config, PathBuf::from(&entorno.raiz), ruta_bd);
    mundo.hogar = Some(PathBuf::from(&entorno.home));
    mundo.cwd = PathBuf::from(&entorno.cwd);
    // En el relevo `cwd` es la raíz nueva: la carpeta del usuario es la de lanzamiento.
    mundo.proyectos_extra = vec![PathBuf::from(&entorno.cwd_origen)];
    mundo
}

/// Cómo quedó la instalación según la verificación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Veredicto {
    /// Todo en verde.
    Verde,
    /// Alguna comprobación en rojo (o la validación no pudo hacerse): se dice, no cambia el código.
    EnRojo,
    /// Queda algún sitio que arranca la 4.x trasladada y que el instalador no ha podido cambiar:
    /// guardaría en la base vieja, así que la instalación no puede darse por buena (código 1).
    QuedaNode,
    /// Sin ninguna validación rota, pero queda algo por hacer a mano (clientes que siguen en la
    /// 4.x que el instalador no migra solo): Engram está instalado y funciona. No cambia el código
    /// de salida.
    PorHacer,
}

/// Lo que dejó la validación, por clase de rojo (ver [`crate::salud::Comprobacion::por_hacer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Validacion {
    /// Alguna validación falló (o no pudo hacerse): lo de siempre.
    fallos: bool,
    /// Queda algo por hacer a mano.
    por_hacer: bool,
}

/// Una validación que no pudo ni hacerse: cuenta como fallo.
const NO_HECHA: Validacion = Validacion {
    fallos: true,
    por_hacer: false,
};

/// El veredicto de la instalación. Un sitio que arranca la 4.x trasladada y no se pudo cambiar
/// manda sobre todo (código 1); después, una validación rota; después, lo que queda por hacer.
fn veredicto_de(v: Validacion, quedan: &[Pendiente]) -> Veredicto {
    if quedan.iter().any(|p| p.bloquea) {
        Veredicto::QuedaNode
    } else if v.fallos {
        Veredicto::EnRojo
    } else if v.por_hacer {
        Veredicto::PorHacer
    } else {
        Veredicto::Verde
    }
}

/// Frase del instalador para una validación rota.
const ROJO_AL_INSTALAR: &str =
    "Algo quedó en rojo. Reinicia el cliente MCP y re-ejecuta este instalador (es idempotente).";

/// Lo que el cierre de la validación dice de cada clase de rojo (las dos, si hay las dos). La clase
/// la declara la comprobación, no se deduce de su texto. Dueño ÚNICO de esa decisión: lo piden el
/// instalador y `engram preparar`, y cada uno aporta solo su frase de «repite» (`si_rota`), porque
/// la orden a repetir es distinta.
pub fn cierre_de_validacion<'a>(informe: &Informe, si_rota: &'a str) -> Vec<(Nivel, &'a str)> {
    let mut lineas = Vec::new();
    // Causa raíz: todo rojo se leía como «repite el instalador», y un cliente que sigue en la 4.x
    // no se arregla repitiéndolo (a mano, o solo los sitios que el propio detalle dice que sí).
    if !informe.fallos_de_validacion().is_empty() {
        lineas.push((Nivel::Info, si_rota));
    }
    if !informe.por_hacer().is_empty() {
        lineas.push((
            Nivel::Aviso,
            "Engram está instalado y funcionando. QUEDA ESTO POR HACER: arregla lo marcado arriba en rojo (cada línea dice qué sitio es y cómo hacerlo).",
        ));
    }
    lineas
}

/// Verificación posterior (`verifyInstall`): comprueba que el ejecutable instalado existe y corre
/// el MISMO autodiagnóstico que `engram verificar` y la herramienta `health` ([`diagnosticar`]).
/// Un informe en rojo se dice, no se castiga ([`Veredicto::EnRojo`]); el cierre del instalador no
/// afirma «configurado» sobre una validación en rojo (o que no pudo hacerse). `quedan` son los
/// sitios que siguen usando la 4.x tras aplicar ([`super::politica_node::pendientes`]): si alguno arranca
/// la trasladada, el veredicto es [`Veredicto::QuedaNode`] aunque todo lo demás esté en verde.
///
/// Se lee el `.env` recién escrito para que el diagnóstico resuelva igual que el servidor (sin él,
/// `ENGRAM_HOOK_LOG` y demás ajustes no estarían en la configuración y el canario saldría como un
/// falso «sin registro»). La base se abre como en Node (crea y migra): en una máquina limpia el
/// primer diagnóstico ya la encuentra.
pub fn verificar(consola: &mut Consola, entorno: &Entorno, quedan: &[Pendiente]) -> Veredicto {
    let validacion = validar(consola, entorno);
    veredicto_de(validacion, quedan)
}

/// La validación de [`verificar`]: qué clases de rojo dejó el informe.
fn validar(consola: &mut Consola, entorno: &Entorno) -> Validacion {
    let exe = entorno.ejecutable_instalado();
    if !Path::new(&exe).exists() {
        consola.log(
            Nivel::Error,
            &format!("No encuentro el servidor (ejecutable): {exe}"),
        );
        return NO_HECHA;
    }
    consola.log(Nivel::Exito, &format!("Servidor: {exe} mcp"));
    let rutas = Rutas::desde_raiz(&entorno.raiz);
    let mut config = Config::desde_pares(entorno.variables.clone());
    // Un `.env` ilegible no impide diagnosticar: se sigue con lo que hay (como `loadEnv` de Node).
    let _ = config.cargar_env(&rutas.archivo_env());
    let ruta_bd = rutas.base_de(&config);
    if let Some(dir) = ruta_bd.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let hechos = match HechosCorpus::abrir(&ruta_bd, ModoAlmacen::Mantenimiento, ahora_ms, &config)
    {
        Ok(h) => h,
        Err(e) => {
            consola.log(
                Nivel::Aviso,
                &format!("No se pudo validar la instalación: {e}"),
            );
            return NO_HECHA;
        }
    };
    let mundo = mundo_de_verificacion(entorno, config, &ruta_bd);
    let informe = diagnosticar(&hechos, &mundo, ahora_ms());
    consola.log(
        Nivel::Paso,
        "Validación de la instalación (de principio a fin):",
    );
    for c in &informe.comprobaciones {
        let nivel = match c.estado {
            Estado::Ok => Nivel::Exito,
            Estado::Aviso => Nivel::Aviso,
            Estado::Fallo => Nivel::Error,
        };
        consola.log(nivel, &format!("{} — {}", c.etiqueta, c.detalle));
    }
    imprimir_resumen(consola, &informe);
    for (nivel, texto) in cierre_de_validacion(&informe, ROJO_AL_INSTALAR) {
        consola.log(nivel, texto);
    }
    // Tras instalar, el grafo suele estar sin tejer hasta el primer mantenimiento: no es un fallo,
    // pero el recall asociativo no aporta hasta tejerlo, así que se sugiere en vez de dejar un
    // aviso mudo.
    if informe.avisa("grafo") {
        consola.log(
            Nivel::Info,
            &format!(
                "Sugerencia: el grafo aún no tiene aristas tejidas. Ejecuta `{}` para construirlas (mejora el recall asociativo: aristas PMI + semánticas).",
                orden(entorno, "almacen reparar")
            ),
        );
    }
    Validacion {
        fallos: !informe.fallos_de_validacion().is_empty(),
        por_hacer: !informe.por_hacer().is_empty(),
    }
}

/// Imprime el resumen de la validación con el icono de su nivel. Se usa el texto SIN icono porque
/// `Consola::log` ya antepone el suyo: con `resumen()` salía «✅ ✅ TODO EN VERDE».
fn imprimir_resumen(consola: &mut Consola, informe: &Informe) {
    let nivel = if informe.ok() {
        Nivel::Exito
    } else {
        Nivel::Error
    };
    consola.log(nivel, &informe.resumen_sin_icono());
}

/// Instrucciones de cableado manual para los clientes que el instalador no cablea solo.
pub fn cableado_manual(
    consola: &mut Consola,
    entorno: &Entorno,
    deteccion: &Deteccion,
    entradas: &Entradas,
) {
    if deteccion.cliente == Cliente::ClaudeCode {
        return;
    }
    consola.seccion("Cableado manual de tu cliente");
    if deteccion.cliente == Cliente::VsCode {
        consola.log(
            Nivel::Info,
            &format!(
                "Servidor MCP: ejecuta `{}` (configura .vscode/settings.json).",
                orden(entorno, "preparar-vscode")
            ),
        );
        consola.log(
            Nivel::Info,
            "Hooks (Preview): añade este bloque a tu hooks.json de VS Code Agent:",
        );
        let mut eventos = Objeto::new();
        for (evento, defs) in hooks_vscode(entorno) {
            let lista = defs.iter().map(|d| d.valor_de_hook()).collect();
            eventos.insertar(evento, Valor::Lista(lista));
        }
        let mut raiz = Objeto::new();
        raiz.insertar("hooks", Valor::Objeto(eventos));
        if let Ok(texto) = escribir_sangrado(&Valor::Objeto(raiz)) {
            consola.linea(&texto);
        }
        return;
    }
    // Misma decisión que el plan: prometer un AGENTS.md que no se ha generado mandaría al usuario
    // a buscar un fichero que no existe.
    let con_agents_md = procede_bloque_agents_md(
        escribe_semilla_global(entorno, deteccion),
        deteccion,
        entradas.agents_md,
    );
    let info = |c: &mut Consola, t: &str| c.log(Nivel::Info, t);
    if con_agents_md {
        info(
            consola,
            "Tu cliente usa estrategia PULL: el AGENTS.md generado (raíz del workspace) le dice",
        );
        info(consola, "cuándo invocar recall(). Lo leen Cursor, Windsurf, Gemini-nativo y Cline de forma nativa.");
        info(consola, "Asegúrate de que tu cliente tiene conectado el servidor MCP (`engram mcp`) y carga el AGENTS.md.");
    } else {
        info(consola, "No se ha generado AGENTS.md en el workspace: Antigravity ya recibe las mismas reglas por");
        info(consola, "~/.gemini/GEMINI.md y duplicarlas haría que su agente las viera dos veces. Si usas otro cliente");
        info(consola, "que lea AGENTS.md (Codex, Windsurf, Cline…), re-ejecuta con --agents-md o ENGRAM_AGENTS_MD=1.");
    }
    // Antigravity ya NO es un cliente PULL: tiene hooks nativos y este instalador se los cablea.
    if deteccion.antigravity_instalado {
        info(consola, "Antigravity: su carril PUSH queda cableado en ~/.gemini/config/hooks.json (SessionStart +");
        info(consola, "PreInvocation + PostToolUse + Stop), común a sus tres superficies (CLI, app de escritorio e");
        info(consola, "IDE/extensión). No hay que copiar nada a mano.");
        info(consola, "Respaldo PULL: ~/.gemini/GEMINI.md (user rules GLOBALES) para el Gemini nativo y superficies sin hooks.");
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn pendiente(bloquea: bool) -> Pendiente {
        Pendiente {
            ruta: "x".into(),
            que: "x".into(),
            reparable: false,
            bloquea,
        }
    }

    fn informe(por_hacer: bool, validacion_rota: bool) -> Informe {
        let mut i = Informe::default();
        i.anadir("bd", "Base", Estado::Ok, "ok".into(), None);
        if por_hacer {
            i.anadir_por_hacer("clientes_en_node", "Clientes en Node", "x".into(), None);
        }
        if validacion_rota {
            i.anadir("hook_stop", "Hook Stop", Estado::Fallo, "x".into(), None);
        }
        i
    }

    /// El resumen sale con UN icono: `Consola::log` ya antepone el del nivel, y el resumen con
    /// icono propio lo duplicaba («✅ ✅ TODO EN VERDE», «❌ ❌ FALTA: …»).
    #[test]
    fn el_resumen_de_la_validacion_lleva_un_solo_icono() {
        let salida = |i: &Informe| {
            let (mut c, memoria) = Consola::en_memoria();
            imprimir_resumen(&mut c, i);
            memoria.texto()
        };
        let verde = salida(&informe(false, false));
        assert_eq!(verde, "\u{2705} TODO EN VERDE\n");
        let rojo = salida(&informe(false, true));
        assert!(rojo.starts_with("\u{274C} FALTA: "), "{rojo}");
        let mut con_aviso = informe(false, false);
        con_aviso.anadir("grafo", "Grafo", Estado::Aviso, "x".into(), None);
        let aviso = salida(&con_aviso);
        assert!(aviso.starts_with("\u{2705} OK con 1 aviso(s)"), "{aviso}");
        for t in [&verde, &rojo, &aviso] {
            assert!(
                !t.contains("\u{2705} \u{2705}") && !t.contains("\u{274C} \u{274C}"),
                "{t}"
            );
        }
    }

    /// El código de salida no cambia: manda lo que bloquea (4.x trasladada), luego una validación
    /// rota, y solo después «queda algo por hacer», que es un cierre distinto pero no un error.
    #[test]
    fn el_veredicto_distingue_las_clases_de_rojo() {
        let v = |fallos, por_hacer| Validacion { fallos, por_hacer };
        assert_eq!(veredicto_de(v(false, false), &[]), Veredicto::Verde);
        assert_eq!(veredicto_de(v(false, true), &[]), Veredicto::PorHacer);
        assert_eq!(veredicto_de(v(true, false), &[]), Veredicto::EnRojo);
        assert_eq!(veredicto_de(v(true, true), &[]), Veredicto::EnRojo);
        assert_eq!(
            veredicto_de(v(false, true), &[pendiente(false), pendiente(true)]),
            Veredicto::QuedaNode
        );
    }

    /// Lo que queda por hacer lo dice en llano y NO manda repetir el instalador; una validación
    /// rota conserva su frase de siempre; si hay las dos clases, salen las dos; en verde, nada.
    #[test]
    fn el_cierre_dice_cada_clase_de_rojo_con_su_frase() {
        let texto = |i: &Informe| {
            cierre_de_validacion(i, ROJO_AL_INSTALAR)
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(texto(&informe(false, false)), "");
        let por_hacer = texto(&informe(true, false));
        assert!(
            por_hacer.contains("instalado y funcionando")
                && por_hacer.contains("QUEDA ESTO POR HACER"),
            "{por_hacer}"
        );
        assert!(
            !por_hacer.contains("re-ejecuta este instalador"),
            "{por_hacer}"
        );
        let rota = texto(&informe(false, true));
        assert!(rota.contains("re-ejecuta este instalador"), "{rota}");
        assert!(!rota.contains("QUEDA ESTO POR HACER"), "{rota}");
        let ambas = texto(&informe(true, true));
        assert!(
            ambas.contains("re-ejecuta este instalador") && ambas.contains("QUEDA ESTO POR HACER"),
            "{ambas}"
        );
    }
}
