//! `engram desinstalar`: deshace lo que `engram instalar` cableó, sin borrar jamás los datos.
//!
//! Problema que resuelve: quien borra la carpeta a mano deja a los clientes (Claude Code y demás)
//! apuntando a un ejecutable que ya no existe y fallando en cada evento. Aquí se quita primero lo
//! cableado y después la carpeta del motor.
//!
//! Es un orquestador fino, como [`super::flujo`]: el plan lo calcula [`super::plan_retirada`]
//! recorriendo la operación inversa que cada módulo del instalador tiene junto a la directa, y se
//! aplica con el mismo [`super::aplicar`] que al instalar. Aquí solo hay opciones, textos y
//! códigos de salida; ninguna regla de «qué es nuestro» (cada módulo reconoce lo suyo con las
//! marcas con que lo puso; lo que no puede atribuir se enseña como «revisar a mano»).
//!
//! Sin `--apply` SIMULA: enseña, paso a paso, qué quitaría y de qué fichero, y no escribe nada. Con
//! `--apply` lo hace. Es idempotente: una segunda pasada no encuentra nada y lo dice.
//!
//! Los datos (`data/`: corpus, identidad de la Colmena, anclajes) y el `.env` NO se borran jamás
//! por defecto; solo con `--borrar-datos`, que el plan rotula aparte. Esa orden enseña qué se pierde y pide
//! confirmación ANTES de la primera acción (ver `confirmar_borrado`). La carpeta del motor se borra
//! en lo posible: en Windows un ejecutable en marcha no puede borrarse a sí mismo y no se inventa
//! ningún truco (ni guiones temporales ni procesos diferidos): lo que quede se dice al final.
//!
//! Códigos de salida (coherentes con `instalar`: 0 normal, 1 fallo de acción): 0 hecho, simulación
//! o nada que deshacer; 1 alguna acción falló (lo demás sí se hizo y repetir la orden lo completa);
//! 2 uso erróneo (opción desconocida, o `--borrar-datos` sin terminal ni `--confirmo-borrar-datos`: no se toca nada); 3 el demonio no se deja parar en plazo (no
//! se toca nada más) o reaparece antes de retirar el arranque (no se borra el motor). También sale 1
//! cuando una retirada de cliente falló y por eso NO se borró el motor ni los datos.
//!
//! Puerta pública: [`ejecutar_proceso`], [`ejecutar`], [`GRAMATICA`], [`Opciones`],
//! [`Mundo`].

use super::accion::{Efecto, Plan, Tipo};
use super::aplicar::aplicar_plan_con;
use super::arranque;
use super::consola::{Consola, Nivel};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::orden_en_path::orden;
use super::plan_retirada::planificar;
use super::presentacion::imprimir_plan;
use super::{datos_producto, ejecutable, version_claude};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::rutas::Rutas;
use crate::servicio::consola::Montaje;
use crate::servicio::informe;
use crate::servicio::Espera;
use std::io::{BufRead, IsTerminal};
use std::path::Path;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Sin `--apply` solo
/// simula; `--apply` con `--dry-run` es una contradicción y se rechaza.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "desinstalar",
    "deshace lo que instaló `engram instalar`, tocando solo lo nuestro",
)
.con_detalle(
    "Deshace lo que instaló `engram instalar` (hooks y línea de estado de Claude Code, registro MCP,
bloques de reglas, enlaces de skills, espejo de preferencias, arranque automático y carpeta del
motor), tocando SOLO lo nuestro. Tus datos (corpus, identidad de la Colmena, anclajes) y el .env
no se borran nunca salvo con --borrar-datos, que antes de borrar enseña qué se pierde (ruta, memorias activas, .env)
y pide escribir «borrar»; sin terminal interactiva exige --confirmo-borrar-datos. Sin --apply solo SIMULA.",
)
.con_opciones(&[
    Opcion::APPLY,
    Opcion::DRY_RUN,
    Opcion::bandera(
        "borrar-datos",
        "Borra también data/ y el .env. NO SE PUEDE DESHACER.",
    ),
    Opcion::bandera(
        "confirmo-borrar-datos",
        "Confirma --borrar-datos sin preguntar (obligatoria si no hay terminal interactiva).",
    ),
    Opcion::bandera(
        "sin-arranque",
        "No mira ni toca el arranque automático del demonio.",
    ),
])
.con_excluyentes(&[&["apply", "dry-run"]])
.con_pie(
    "Códigos de salida: 0 hecho, simulación o nada que deshacer; 1 alguna acción falló; 2 uso
erróneo; 3 el demonio no se deja parar (no se toca nada más).",
);

/// Opciones de la línea de órdenes ya leídas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Opciones {
    /// `--apply`.
    pub apply: bool,
    /// `--borrar-datos`.
    pub borrar_datos: bool,
    /// `--sin-arranque`: no mirar ni tocar el arranque automático.
    pub sin_arranque: bool,
    /// `--confirmo-borrar-datos`: la confirmación expresa del borrado de datos, sin preguntar.
    pub confirmo_borrar_datos: bool,
}

impl Opciones {
    /// Lee las opciones de lo ya analizado. `--dry-run` no se guarda: la gramática lo excluye con
    /// `--apply`, así que sin `--apply` ya es una simulación.
    pub fn de(l: &Leidos) -> Opciones {
        Opciones {
            apply: l.hay("apply"),
            borrar_datos: l.hay("borrar-datos"),
            sin_arranque: l.hay("sin-arranque"),
            confirmo_borrar_datos: l.hay("confirmo-borrar-datos"),
        }
    }

    /// ¿Se escribe de verdad? Solo con `--apply`.
    pub fn aplica(&self) -> bool {
        self.apply
    }
}

/// Lo que la desinstalación toma del mundo exterior, inyectable para probarla sin tocar el servicio
/// real del sistema.
pub struct Mundo<'a> {
    /// Monta el servicio de arranque y el demonio de la instalación (`None` si el sistema no lo
    /// admite).
    pub arranque: &'a dyn Fn(&Path) -> Option<Montaje>,
    /// Plazos de la parada del demonio.
    pub espera: Espera,
    /// ¿La entrada es una terminal interactiva? Solo entonces se puede pedir escribir la palabra
    /// que confirma `--borrar-datos`; sin terminal se exige `--confirmo-borrar-datos`.
    pub terminal: bool,
}

/// ¿El plan tiene algo que ejecutar (y no solo avisos y líneas de «se conserva»)?
fn hay_trabajo(plan: &Plan) -> bool {
    plan.acciones
        .iter()
        .any(|a| matches!(a.tipo, Tipo::Retirar | Tipo::Borrar | Tipo::Parar))
}

/// Lo que el plan pide revisar a mano, una línea por cosa con su título (cliente y fichero) y qué
/// hacer. El cierre lo repite entero y no solo la cifra: un cliente que el desinstalador no edita y
/// sigue apuntando a esta instalación (1) se perdía entre las líneas del plan, y el usuario se
/// quedaba con ese cliente arrancando un programa que ya no existe.
fn avisar_lo_de_a_mano(plan: &Plan, consola: &mut Consola) {
    let manuales: Vec<_> = plan
        .acciones
        .iter()
        .filter(|a| a.tipo == Tipo::Manual)
        .collect();
    if manuales.is_empty() {
        return;
    }
    consola.log(
        Nivel::Aviso,
        &format!("{} cosa(s) para revisar a mano:", manuales.len()),
    );
    for a in manuales {
        consola.log(Nivel::Aviso, &format!("· {}: {}", a.titulo, a.descripcion));
    }
}

/// El aviso de las sesiones de clientes que se quedan sin demonio, o `None` si no hay ninguna. Las
/// cuenta quien ya sabe leerlas del `admin.status` ([`informe::sesiones_conectadas`], la misma
/// lectura que `engram servicio status`) y solo si el demonio responde: preguntar no lo arranca.
fn aviso_de_sesiones(montaje: Option<&Montaje>) -> Option<String> {
    let (_, sistema) = montaje?;
    let n = informe::sesiones_conectadas(&sistema.consultar_demonio()?);
    match n {
        0 => None,
        1 => Some("Hay 1 sesión de cliente abierta: se quedará sin memoria hasta que reinstales o la cierres.".to_string()),
        n => Some(format!("Hay {n} sesiones de clientes abiertas: se quedarán sin memoria hasta que reinstales o las cierres.")),
    }
}

/// La palabra que el usuario escribe para confirmar `--borrar-datos` en una terminal.
const PALABRA_DE_CONFIRMACION: &str = "borrar";

/// Tope, en bytes, de lo que se lee como respuesta a la confirmación: muy por encima de la palabra
/// y de cualquier espacio razonable alrededor, y muy por debajo de lo que agotaría la memoria.
const TOPE_RESPUESTA: u64 = 256;

/// El error de que el sistema no trae servicio de arranque (parar el demonio o retirar su arranque).
fn sin_servicio() -> ErrorInstalador {
    ErrorInstalador::Entorno("este sistema no tiene servicio de arranque".to_string())
}

/// La confirmación expresa de `--borrar-datos`, ANTES de la primera acción del plan: enseña qué se
/// pierde y la pide. `None` si se puede seguir; `Some(código)` si hay que terminar sin tocar nada.
///
/// Causa raíz: la orden borraba `data/` (corpus, identidad de la Colmena, anclajes) y el `.env` en
/// el acto, sin copia y solo con un aviso, y el propio relevo sugiere esa orden para copiar y
/// pegar. Con terminal se pide escribir una palabra (cualquier otra cosa o el fin de la entrada
/// cancela, código 0 como la cancelación del instalador); sin terminal no hay a quién preguntar y
/// se exige `--confirmo-borrar-datos` (uso erróneo, 2).
fn confirmar_borrado(
    opciones: &Opciones,
    entorno: &Entorno,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
    entrada: &mut dyn BufRead,
) -> Option<i32> {
    let recuento = match datos_producto::memorias_activas(Path::new(&entorno.raiz)) {
        Some(1) => "1 memoria activa".to_string(),
        Some(n) => format!("{n} memorias activas"),
        None => "no he podido contarlas".to_string(),
    };
    let rutas = Rutas::desde_raiz(&entorno.raiz);
    consola.log(
        Nivel::Aviso,
        &format!(
            "Se perderá la carpeta de datos {} (el corpus de memorias: {recuento}) y el .env con tus claves de API ({}). Y no hay vuelta atrás.",
            rutas.datos().display(),
            rutas.archivo_env().display()
        ),
    );
    if opciones.confirmo_borrar_datos {
        return None;
    }
    if !mundo.terminal {
        consola.log(
            Nivel::Error,
            "--borrar-datos pide confirmación y aquí no hay una terminal para preguntarla: si de verdad quieres borrarlo todo, añade --confirmo-borrar-datos. No se ha tocado nada.",
        );
        return Some(2);
    }
    consola.pregunta(&format!(
        "Para confirmar, escribe «{PALABRA_DE_CONFIRMACION}» y pulsa Enter: "
    ));
    // Lectura con tope: la respuesta es una palabra, y `read_line` sin cota crecería hasta agotar
    // la memoria con una entrada sin salto de línea. Una línea que llena el tope sin cerrarse
    // cancela (recortada, «palabra + relleno» confirmaría sin querer).
    let mut linea = String::new();
    let leido = std::io::Read::take(&mut *entrada, TOPE_RESPUESTA).read_line(&mut linea);
    let completa = linea.ends_with('\n') || (linea.len() as u64) < TOPE_RESPUESTA;
    let confirmado =
        matches!(leido, Ok(n) if n > 0) && completa && linea.trim() == PALABRA_DE_CONFIRMACION;
    if confirmado {
        return None;
    }
    consola.log(
        Nivel::Aviso,
        "Desinstalación cancelada: no se ha tocado nada.",
    );
    Some(0)
}

/// Ejecuta la desinstalación y devuelve el código de salida (ver la cabecera del módulo).
pub fn ejecutar(
    opciones: &Opciones,
    entorno: &Entorno,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
    entrada: &mut dyn BufRead,
) -> i32 {
    let aplica = opciones.aplica();
    consola.linea(&format!(
        "\n  SUGO Engram — desinstalador{}",
        if aplica {
            ""
        } else {
            "  [simulación: no se escribe nada sin --apply]"
        }
    ));
    let montaje = (mundo.arranque)(Path::new(&entorno.raiz));
    let plan = planificar(
        entorno,
        montaje.as_ref(),
        opciones.borrar_datos,
        opciones.sin_arranque,
    );
    consola.seccion("Plan");
    imprimir_plan(consola, &plan);
    if let Some(aviso) = aviso_de_sesiones(montaje.as_ref()) {
        consola.log(Nivel::Aviso, &aviso);
    }
    if opciones.borrar_datos
        && plan
            .acciones
            .iter()
            .any(|a| matches!(a.efecto, Efecto::BorrarDatos { .. }))
    {
        consola.log(
            Nivel::Aviso,
            if aplica {
                "--borrar-datos: SE BORRARÁN los datos (corpus, identidad de la Colmena, anclajes) y el .env. No se puede deshacer."
            } else {
                "--borrar-datos: con --apply SE BORRARÍAN los datos (corpus, identidad de la Colmena, anclajes) y el .env. No se puede deshacer."
            },
        );
    }
    if !hay_trabajo(&plan) {
        consola.log(
            Nivel::Exito,
            "No queda nada de Engram que deshacer en los clientes de esta máquina.",
        );
        avisar_lo_de_a_mano(&plan, consola);
        return 0;
    }
    if !aplica {
        consola.log(Nivel::Info, "Añade --apply para hacerlo.");
        return 0;
    }
    if plan
        .acciones
        .iter()
        .any(|a| matches!(a.efecto, Efecto::BorrarDatos { .. }))
    {
        if let Some(codigo) = confirmar_borrado(opciones, entorno, mundo, consola, entrada) {
            return codigo;
        }
    }

    // El cerrojo de la instalación (el MISMO del actualizador y el relevo, que los clientes respetan
    // antes de lanzar el demonio) se toma ANTES de pedir la parada y se suelta al acabar por
    // cualquier camino (`Drop`): sin él, un cliente abierto relanzaba el demonio a media
    // desinstalación. Sin carpeta de datos no hay 5.0 que relanzar y tomarlo la crearía.
    let datos = Rutas::desde_raiz(&entorno.raiz).datos();
    let mut testigo = if datos.is_dir() {
        match ejecutable::tomar_cerrojo_para_desinstalar(&datos) {
            Ok(t) => Some(t),
            Err(e) => {
                consola.log(Nivel::Error, &format!("{e} No se ha tocado nada."));
                return 1;
            }
        }
    } else {
        None
    };

    consola.seccion("Aplicando");
    let resumen = {
        let mut cx = Contexto { entorno, consola };
        // Sin comodín a propósito: un `Efecto` nuevo obliga a decidir aquí si lo atiende la
        // desinstalación (con el servicio o el cerrojo, que solo ella tiene) o el aplicador común.
        let mut propias = |cx: &mut Contexto, efecto: &Efecto| match efecto {
            Efecto::PararDemonio => Some(match montaje.as_ref() {
                Some(m) => arranque::aplicar_parada(m, mundo.espera, cx),
                None => Err(sin_servicio()),
            }),
            Efecto::RetirarArranque => Some(match montaje.as_ref() {
                Some(m) => arranque::aplicar_retirada(m, cx),
                None => Err(sin_servicio()),
            }),
            // La retirada del motor reutiliza el cerrojo ya tomado (tomarlo otra vez chocaría).
            Efecto::RetirarMotor if testigo.is_some() => {
                ejecutable::aplicar_retirada_bajo_cerrojo(cx);
                Some(Ok(()))
            }
            // El cerrojo vive en `data/`: se suelta antes de borrarla (en Windows un fichero abierto
            // no se borra y la carpeta quedaría). Para entonces el motor ya no está: nada que relanzar.
            Efecto::BorrarDatos { .. } => {
                drop(testigo.take());
                None
            }
            // Sin cerrojo propio que reutilizar: la retirada del motor es la común.
            Efecto::RetirarMotor
            | Efecto::Ninguno
            | Efecto::Ejecutable { .. }
            | Efecto::Espejo
            | Efecto::Env { .. }
            | Efecto::ClaudeMd { .. }
            | Efecto::BloqueReglas { .. }
            | Efecto::RetirarBloque { .. }
            | Efecto::BloqueClaudeGlobal { .. }
            | Efecto::Borrar { .. }
            | Efecto::RestaurarClaudeMd { .. }
            | Efecto::HooksAntigravity { .. }
            | Efecto::McpAntigravity { .. }
            | Efecto::LimpiarVscode { .. }
            | Efecto::Extension
            | Efecto::RetirarExtension
            | Efecto::SkillsIncrustadas { .. }
            | Efecto::HooksClaude { .. }
            | Efecto::Mcp { .. }
            | Efecto::Permisos { .. }
            | Efecto::Podar { .. }
            | Efecto::RetirarHooksClaude { .. }
            | Efecto::RetirarMcp { .. }
            | Efecto::RetirarMcpUsuario
            | Efecto::RetirarHooksAntigravity { .. }
            | Efecto::RetirarMcpAntigravity { .. }
            | Efecto::RetirarSkills { .. }
            | Efecto::RetirarVscode { .. }
            | Efecto::McpCliente { .. }
            | Efecto::HooksNodeProyecto { .. }
            | Efecto::AvisoNode
            | Efecto::RetirarMcpCliente { .. }
            | Efecto::Retener { .. }
            | Efecto::OlvidarCarpetas { .. }
            | Efecto::OrdenEnPath
            | Efecto::RetirarOrdenEnPath => None,
        };
        aplicar_plan_con(&mut cx, &plan, &mut propias)
    };

    if resumen.detenido {
        consola.seccion("Desinstalación detenida");
        consola.log(
            Nivel::Error,
            "El demonio sigue vivo (no se dejó parar o un cliente lo relanzó): el plan se detiene antes de borrar el motor y los datos. Repite la orden cuando termine.",
        );
        return 3;
    }
    // Una retirada anterior al punto de no retorno falló: el motor y los datos siguen en su sitio
    // para que ningún cliente quede apuntando a un programa que ya no existe.
    if resumen.retenido {
        consola.seccion("Desinstalación detenida antes de borrar el motor");
        consola.log(
            Nivel::Error,
            &format!(
                "{} retirada(s) en tus clientes no se pudieron hacer (ver arriba). Para que ningún cliente quede apuntando a un programa que ya no existe, NO se ha borrado la carpeta del motor ni tus datos. Corrige lo indicado y repite {}.",
                resumen.fallidas.len(),
                orden(entorno, "desinstalar --apply")
            ),
        );
        return 1;
    }
    if resumen.errores > 0 {
        consola.seccion("Desinstalación terminada con errores");
        consola.log(
            Nivel::Error,
            &format!(
                "{} acción(es) no se pudieron aplicar; el resto del plan sí. Los ficheros afectados no se han modificado: corrige lo indicado arriba y vuelve a ejecutar `{}` (es idempotente).",
                resumen.errores,
                orden(entorno, "desinstalar --apply")
            ),
        );
        return 1;
    }
    consola.seccion("Desinstalación completada");
    consola.log(
        Nivel::Exito,
        "Engram ya no está cableado en tus clientes. Reinicia Claude Code y tus demás clientes para que dejen de cargar los hooks y el servidor.",
    );
    cierre(opciones, entorno, &plan, consola);
    0
}

/// Lo que el usuario debe saber al terminar: dónde quedan sus datos, qué carpeta borrar a mano y
/// qué revisar.
fn cierre(opciones: &Opciones, entorno: &Entorno, plan: &Plan, consola: &mut Consola) {
    let rutas = Rutas::desde_raiz(&entorno.raiz);
    if !opciones.borrar_datos && rutas.datos().is_dir() {
        consola.log(
            Nivel::Info,
            &format!(
                "Tus datos se han CONSERVADO: {} (corpus, identidad de la Colmena, anclajes) y {} (claves y ajustes). Bórralos a mano si ya no los quieres.",
                rutas.datos().display(),
                rutas.archivo_env().display()
            ),
        );
    }
    let restos = ejecutable::restos_del_motor(entorno);
    if !restos.is_empty() {
        let lista: Vec<String> = restos.iter().map(|r| r.display().to_string()).collect();
        consola.log(
            Nivel::Aviso,
            &format!(
                "Queda por borrar a mano: {}. (En Windows un ejecutable en marcha no puede borrarse a sí mismo.)",
                lista.join(", ")
            ),
        );
    }
    avisar_lo_de_a_mano(plan, consola);
}

/// Ejecuta la orden sobre el proceso en marcha: la raíz sale del ejecutable, el servicio es el real
/// y la salida va a la estándar. `args` son los que siguen a `desinstalar`.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let mut consola = Consola::estandar();
    let opciones = match GRAMATICA.leer_en_proceso(args) {
        Ok(l) => Opciones::de(&l),
        Err(codigo) => return codigo,
    };
    let preparado = Rutas::detectar().map_err(|e| e.to_string()).and_then(|r| {
        Entorno::del_proceso(
            r.raiz().to_string_lossy().into_owned(),
            version_claude::ejecutor_claude_real(),
        )
        .map_err(|e| e.to_string())
    });
    let entorno = match preparado {
        Ok(e) => e,
        Err(motivo) => {
            eprintln!("\n\u{274C} Error durante la desinstalación:\n{motivo}");
            return 1;
        }
    };
    let stdin = std::io::stdin();
    let mundo = Mundo {
        arranque: &crate::servicio::entorno::montaje_para,
        espera: Espera::PARADA,
        terminal: stdin.is_terminal(),
    };
    let codigo = ejecutar(&opciones, &entorno, &mundo, &mut consola, &mut stdin.lock());
    let _ = std::io::Write::flush(&mut std::io::stdout());
    codigo
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;

    /// Lectura de argumentos como en producción; `Err` es el motivo de uso.
    fn analizar(args: &[String]) -> Result<Opciones, String> {
        match GRAMATICA.analizar(args) {
            Lectura::Leidos(l) => Ok(Opciones::de(&l)),
            Lectura::Uso { motivo, .. } => Err(motivo),
            Lectura::Ayuda(_) => Err("ayuda".to_owned()),
        }
    }
    use crate::instalador::entorno::Reloj;
    use crate::servicio::doble::SistemaFalso;
    use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
    use crate::tuberia::Plataforma;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    /// Plazos de prueba: la espera real no aporta nada.
    const ESPERA: Espera = Espera {
        tope: Duration::from_millis(40),
        sondeo: Duration::from_millis(2),
    };

    /// Una máquina en una carpeta temporal: raíz con ejecutable y genoma de serie (sin repositorio),
    /// un `settings.json` global con un hook nuestro y uno del usuario, y datos.
    fn maquina(nombre: &str) -> (Entorno, std::path::PathBuf) {
        let base = std::env::temp_dir().join(format!("engram-des-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (raiz, home, ws) = (base.join("raiz"), base.join("home"), base.join("ws"));
        for d in [
            raiz.join("bin"),
            raiz.join("recursos"),
            raiz.join("data"),
            home.join(".claude"),
            ws.clone(),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let exe = raiz.join("bin").join(if cfg!(windows) {
            "engram.exe"
        } else {
            "engram"
        });
        std::fs::write(&exe, b"exe").unwrap();
        std::fs::write(raiz.join("recursos").join("adn.json"), b"{}").unwrap();
        std::fs::write(raiz.join("data").join("memories.db"), b"corpus").unwrap();
        let orden = format!("\"{}\" hook stop", s(&exe))
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        std::fs::write(
            home.join(".claude").join("settings.json"),
            format!(
                "{{\n  \"model\": \"opus\",\n  \"hooks\": {{\n    \"Stop\": [\n      {{\n        \"hooks\": [\n          {{\n            \"type\": \"command\",\n            \"command\": \"{orden}\",\n            \"timeout\": 10\n          }}\n        ]\n      }}\n    ]\n  }}\n}}\n"
            ),
        )
        .unwrap();
        let entorno = Entorno {
            plataforma: Plataforma::actual(),
            home: s(&home),
            cwd: s(&ws),
            cwd_origen: s(&ws),
            raiz: s(&raiz),
            variables: Default::default(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: s(&exe),
            version: "9.9.9".into(),
        };
        (entorno, base)
    }

    type Notas = Rc<RefCell<Vec<String>>>;

    /// Corre la desinstalación con un servicio falso: `entrada` es el lanzador que dice el
    /// «registro» y `demonio` es `None` (sin demonio) o `Some(obedece)`.
    fn correr(
        entorno: &Entorno,
        args: &[&str],
        entrada: Option<String>,
        demonio: Option<bool>,
    ) -> (i32, String, Notas) {
        correr_con(entorno, args, entrada, demonio, false)
    }

    /// Lo que la escena de una prueba pone en el mundo: el arranque registrado, el demonio, quién
    /// escribe, y si hay terminal.
    #[derive(Default)]
    struct Escena {
        /// Lanzador que dice el «registro» de arranque.
        entrada: Option<String>,
        /// `None` sin demonio; `Some(obedece)` con él.
        demonio: Option<bool>,
        /// Un cliente relanza el demonio tras el apagado limpio.
        relanzado: bool,
        /// Sesiones que dice tener el demonio vivo.
        sesiones: u64,
        /// ¿La entrada es una terminal interactiva?
        terminal: bool,
        /// Lo que «teclea» el usuario.
        teclado: &'static str,
    }

    /// Como [`correr`]; con `relanzado`, un cliente relanza el demonio tras el apagado limpio.
    fn correr_con(
        entorno: &Entorno,
        args: &[&str],
        entrada: Option<String>,
        demonio: Option<bool>,
        relanzado: bool,
    ) -> (i32, String, Notas) {
        correr_escena(
            entorno,
            args,
            Escena {
                entrada,
                demonio,
                relanzado,
                ..Escena::default()
            },
        )
    }

    /// Corre la desinstalación en la [`Escena`] dada. El doble anota, al apagar el demonio, si el
    /// cerrojo de la instalación estaba tomado (`cerrojo true|false`).
    fn correr_escena(entorno: &Entorno, args: &[&str], escena: Escena) -> (i32, String, Notas) {
        let notas = Notas::default();
        let n = notas.clone();
        let datos = Path::new(&entorno.raiz).join("data");
        let Escena {
            entrada,
            demonio,
            relanzado,
            sesiones,
            terminal,
            teclado,
        } = escena;
        let arranque = move |raiz: &Path| -> Option<Montaje> {
            let def = Definicion {
                raiz: raiz.to_string_lossy().into_owned(),
                orden: OrdenLanzada::demonio_de_rust(
                    &raiz.join("bin").join("engram").to_string_lossy(),
                ),
                home: None,
                xdg_config: None,
                log_demonio: String::new(),
            };
            let mut sistema = SistemaFalso::nuevo(entrada.clone(), n.clone())
                .con_sesiones(sesiones)
                .vigilando_cerrojo(datos.clone());
            if let Some(obedece) = demonio {
                sistema = sistema.con_demonio(obedece);
            }
            if relanzado {
                sistema = sistema.con_relanzado_tras_apagar();
            }
            Some((
                crear(PlataformaServicio::Windows, def).unwrap(),
                Box::new(sistema),
            ))
        };
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        let opciones = analizar(&args).unwrap();
        let (mut consola, memoria) = Consola::en_memoria();
        let mundo = Mundo {
            arranque: &arranque,
            espera: ESPERA,
            terminal,
        };
        let codigo = ejecutar(
            &opciones,
            entorno,
            &mundo,
            &mut consola,
            &mut teclado.as_bytes(),
        );
        (codigo, memoria.texto(), notas)
    }

    /// Sustituye el corpus de relleno de la máquina por una base de verdad con `n` memorias activas
    /// (y una sustituida, que no cuenta).
    fn corpus_con(entorno: &Entorno, n: i64) {
        use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
        use crate::almacen::{Almacen, ModoAlmacen, Opciones, PERFIL_POR_DEFECTO};
        let ruta = Path::new(&entorno.raiz).join("data").join("memories.db");
        std::fs::remove_file(&ruta).unwrap();
        let (almacen, _) = Almacen::abrir(Opciones {
            ruta: ruta.clone(),
            perfil: PERFIL_POR_DEFECTO,
            estricto: false,
            sincronizacion: Sincronizacion::Normal,
            modo: ModoAlmacen::Demonio,
            reloj: || 1_780_000_000_000,
        })
        .unwrap();
        drop(almacen);
        let c = Conexion::abrir(
            &ruta,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        let mut alta = c
            .preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 't', 'l', ?2, 0, 0, NULL)")
            .unwrap();
        for id in 1..=n + 1_i64 {
            alta.ejecutar(&[&id, &format!("h{id}")]).unwrap();
        }
        let sustituida = n + 1_i64;
        c.preparar("UPDATE memories SET superseded_by = 1 WHERE id = ?1")
            .unwrap()
            .ejecutar(&[&sustituida])
            .unwrap();
    }

    const BORRAR: [&str; 3] = ["--apply", "--sin-arranque", "--borrar-datos"];

    fn datos(entorno: &Entorno) -> std::path::PathBuf {
        Path::new(&entorno.raiz).join("data")
    }

    /// Nada se tocó: ajustes, motor y datos siguen y el demonio ni se pidió parar.
    fn sin_tocar(entorno: &Entorno, antes: &str, notas: &Notas, texto: &str) {
        assert_eq!(ajustes(entorno), antes, "{texto}");
        assert!(
            Path::new(&entorno.raiz).join("recursos").is_dir(),
            "{texto}"
        );
        assert!(datos(entorno).join("memories.db").is_file(), "{texto}");
        assert!(
            !notas
                .borrow()
                .iter()
                .any(|n| n.starts_with("apagar_demonio")),
            "{:?}",
            notas.borrow()
        );
    }

    /// Interactivo con la palabra correcta: se enseña qué se pierde (ruta, memorias activas, `.env`,
    /// sin vuelta atrás) y se borra.
    #[test]
    fn con_la_palabra_correcta_en_una_terminal_se_enseña_lo_que_se_pierde_y_se_borra() {
        let (e, base) = maquina("conf-ok");
        corpus_con(&e, 3);
        let escena = Escena {
            terminal: true,
            teclado: "borrar\n",
            ..Escena::default()
        };
        let (codigo, texto, _) = correr_escena(&e, &BORRAR, escena);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("3 memorias activas"), "{texto}");
        assert!(
            texto.contains(&datos(&e).to_string_lossy().to_string()),
            "{texto}"
        );
        assert!(texto.contains(".env"), "{texto}");
        assert!(texto.contains("no hay vuelta atrás"), "{texto}");
        assert!(!datos(&e).exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Las copias del `.env` llevan las mismas claves de API: sin ellas, «borrar mis datos» no lo
    /// sería. También cuando el `.env` ya no está; y nada de esto se toca sin `--borrar-datos`.
    #[test]
    fn borrar_datos_no_deja_ningun_env() {
        for con_env in [true, false] {
            let (e, base) = maquina("env-copias");
            let raiz = Path::new(&e.raiz);
            let mut suyos = vec![
                ".env.bak-2026-01-01T00-00-00-000Z",
                ".env.bak-1700000000000",
                "..env.77.0.tmp",
            ];
            if con_env {
                suyos.push(".env");
            }
            for f in &suyos {
                std::fs::write(raiz.join(f), "GEMINI_API_KEY=x\n").unwrap();
            }
            std::fs::write(raiz.join(".environment"), "ajeno").unwrap();
            let quedan = || {
                std::fs::read_dir(raiz)
                    .unwrap()
                    .flatten()
                    .filter(|f| suyos.contains(&f.file_name().to_string_lossy().as_ref()))
                    .count()
            };
            let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
            assert_eq!(codigo, 0, "{texto}");
            assert_eq!(quedan(), suyos.len(), "{texto}");
            let escena = Escena {
                terminal: true,
                teclado: "borrar\n",
                ..Escena::default()
            };
            let (codigo, texto, _) = correr_escena(&e, &BORRAR, escena);
            assert_eq!(codigo, 0, "{texto}");
            assert_eq!(quedan(), 0, "{texto}");
            assert!(raiz.join(".environment").exists(), "lo ajeno no se toca");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Cualquier otra cosa, o el fin de la entrada, cancela ANTES de la primera acción: ni se
    /// descablea ni se para el demonio.
    #[test]
    fn otra_respuesta_o_el_fin_de_la_entrada_cancelan_sin_tocar_nada() {
        for teclado in ["no\n", "borra\n", "\n", ""] {
            let (e, base) = maquina("conf-cancela");
            let antes = ajustes(&e);
            let escena = Escena {
                demonio: Some(true),
                terminal: true,
                teclado,
                ..Escena::default()
            };
            let (codigo, texto, notas) = correr_escena(&e, &BORRAR, escena);
            assert_eq!(codigo, 0, "{teclado:?}: {texto}");
            assert!(texto.contains("cancelad"), "{teclado:?}: {texto}");
            sin_tocar(&e, &antes, &notas, &texto);
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// Causa raíz: la respuesta se leía sin tope (`read_line` crece hasta agotar la memoria si la
    /// entrada no trae un salto de línea) y una línea de la palabra seguida de relleno se recortaba
    /// y confirmaba. Lo que exceda el tope cancela, aunque recortado coincida con la palabra.
    #[test]
    fn una_respuesta_mas_larga_que_el_tope_cancela_aunque_empiece_por_la_palabra() {
        let (e, base) = maquina("conf-larga");
        let antes = ajustes(&e);
        let larga: &'static str =
            Box::leak(format!("{PALABRA_DE_CONFIRMACION}{}\n", " ".repeat(5000)).into_boxed_str());
        let escena = Escena {
            demonio: Some(true),
            terminal: true,
            teclado: larga,
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &BORRAR, escena);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("cancelad"), "{texto}");
        sin_tocar(&e, &antes, &notas, &texto);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Sin terminal no se puede preguntar: sin la bandera no se hace nada y se dice cuál es (uso
    /// erróneo, 2); lo que llegue por la entrada no vale como confirmación.
    #[test]
    fn sin_terminal_exige_la_bandera_y_sin_ella_no_hace_nada() {
        let (e, base) = maquina("conf-sin-terminal");
        let antes = ajustes(&e);
        let escena = Escena {
            demonio: Some(true),
            terminal: false,
            teclado: "borrar\n",
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &BORRAR, escena);
        assert_eq!(codigo, 2, "{texto}");
        assert!(texto.contains("--confirmo-borrar-datos"), "{texto}");
        sin_tocar(&e, &antes, &notas, &texto);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn con_la_bandera_borra_sin_preguntar() {
        let (e, base) = maquina("conf-bandera");
        let args = [BORRAR[0], BORRAR[1], BORRAR[2], "--confirmo-borrar-datos"];
        let (codigo, texto, _) = correr_escena(&e, &args, Escena::default());
        assert_eq!(codigo, 0, "{texto}");
        assert!(!datos(&e).exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Sin `--borrar-datos` no hay pregunta (aunque haya terminal), y la simulación ni pregunta ni
    /// exige la bandera.
    #[test]
    fn sin_borrar_datos_o_sin_apply_no_se_pregunta() {
        let (e, base) = maquina("conf-no-pregunta");
        let escena = Escena {
            terminal: true,
            teclado: "",
            ..Escena::default()
        };
        let (codigo, texto, _) = correr_escena(&e, &["--apply", "--sin-arranque"], escena);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!texto.contains("escribe"), "{texto}");
        assert!(datos(&e).join("memories.db").is_file());
        let (codigo, texto, _) =
            correr_escena(&e, &["--sin-arranque", "--borrar-datos"], Escena::default());
        assert_eq!(codigo, 0, "{texto}");
        assert!(datos(&e).join("memories.db").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// En un clon de desarrollo la bandera ya se ignora y no hay nada que confirmar.
    #[test]
    fn en_un_clon_no_se_pide_confirmacion() {
        let (e, base) = maquina("conf-clon");
        std::fs::write(
            Path::new(&e.raiz).join("package.json"),
            r#"{"name":"sugo-labs-engram"}"#,
        )
        .unwrap();
        let (codigo, texto, _) = correr_escena(&e, &BORRAR, Escena::default());
        assert_eq!(codigo, 0, "{texto}");
        assert!(datos(&e).join("memories.db").is_file(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Si la base no se puede abrir, se dice y se sigue pidiendo confirmación.
    #[test]
    fn si_no_se_pueden_contar_las_memorias_se_dice_y_se_sigue_pidiendo() {
        let (e, base) = maquina("conf-sin-recuento");
        let escena = Escena {
            terminal: true,
            teclado: "borrar\n",
            ..Escena::default()
        };
        let (codigo, texto, _) = correr_escena(&e, &BORRAR, escena);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("no he podido contarlas"), "{texto}");
        assert!(!datos(&e).exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Lo que anotó el doble al apagar el demonio sobre el cerrojo de la instalación.
    fn cerrojo_visto(notas: &Notas) -> Vec<String> {
        notas
            .borrow()
            .iter()
            .filter(|n| n.starts_with("cerrojo "))
            .cloned()
            .collect()
    }

    /// Causa raíz: un cliente abierto relanzaba el demonio a media desinstalación. Se toma el MISMO
    /// cerrojo que el actualizador y el relevo (el que los clientes respetan) ANTES de pedir la
    /// parada, y se suelta al acabar por cualquier camino.
    #[test]
    fn el_cerrojo_se_toma_antes_de_parar_y_se_suelta_al_acabar() {
        use crate::actualizador::cerrojo;
        let (e, base) = maquina("cerrojo-ok");
        let escena = Escena {
            demonio: Some(true),
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &["--apply", "--sin-arranque"], escena);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(cerrojo_visto(&notas), ["cerrojo true"], "{texto}");
        assert!(
            cerrojo::tomar(&datos(&e)).is_ok(),
            "el cerrojo debe soltarse"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn el_cerrojo_se_suelta_tambien_al_abortar_y_con_borrar_datos_no_recrea_la_carpeta() {
        use crate::actualizador::cerrojo;
        // Abortada: el demonio no se deja parar (código 3).
        let (e, base) = maquina("cerrojo-aborta");
        let escena = Escena {
            demonio: Some(false),
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &["--apply", "--sin-arranque"], escena);
        assert_eq!(codigo, 3, "{texto}");
        assert_eq!(cerrojo_visto(&notas), ["cerrojo true"], "{texto}");
        assert!(cerrojo::tomar(&datos(&e)).is_ok());
        let _ = std::fs::remove_dir_all(&base);

        // Con `--borrar-datos` el cerrojo vive en la carpeta que se borra: se suelta antes y la
        // carpeta no reaparece.
        let (e, base) = maquina("cerrojo-borrar");
        let args = [BORRAR[0], BORRAR[1], BORRAR[2], "--confirmo-borrar-datos"];
        let escena = Escena {
            demonio: Some(true),
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &args, escena);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(cerrojo_visto(&notas), ["cerrojo true"], "{texto}");
        assert!(!datos(&e).exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Si otra pasada (una actualización) tiene el cerrojo, no se toca nada y se dice.
    #[test]
    fn con_el_cerrojo_ocupado_no_se_toca_nada() {
        use crate::actualizador::cerrojo;
        let (e, base) = maquina("cerrojo-ocupado");
        let antes = ajustes(&e);
        let _otro = cerrojo::tomar(&datos(&e)).unwrap();
        let escena = Escena {
            demonio: Some(true),
            ..Escena::default()
        };
        let (codigo, texto, notas) = correr_escena(&e, &["--apply", "--sin-arranque"], escena);
        assert_eq!(codigo, 1, "{texto}");
        assert!(texto.contains("cerrojo"), "{texto}");
        sin_tocar(&e, &antes, &notas, &texto);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Antes de parar se avisa, en llano, de las sesiones de clientes que se quedarán sin memoria;
    /// sin sesiones o sin demonio no se dice nada.
    #[test]
    fn avisa_de_las_sesiones_abiertas_solo_si_las_hay() {
        let (e, base) = maquina("avisos-ses");
        let escena = |demonio, sesiones| Escena {
            demonio,
            sesiones,
            ..Escena::default()
        };
        let (_, texto, _) = correr_escena(&e, &["--sin-arranque"], escena(Some(true), 2));
        assert!(
            texto.contains("Hay 2 sesiones de clientes abiertas: se quedarán sin memoria hasta que reinstales o las cierres"),
            "{texto}"
        );
        let (_, texto, _) = correr_escena(&e, &["--sin-arranque"], escena(Some(true), 1));
        assert!(texto.contains("Hay 1 sesión de cliente abierta"), "{texto}");
        let (_, texto, _) = correr_escena(&e, &["--sin-arranque"], escena(Some(true), 0));
        assert!(!texto.contains("sesion"), "{texto}");
        let (_, texto, _) = correr_escena(&e, &["--sin-arranque"], escena(None, 5));
        assert!(!texto.contains("sesion"), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn ajustes(entorno: &Entorno) -> String {
        std::fs::read_to_string(
            Path::new(&entorno.home)
                .join(".claude")
                .join("settings.json"),
        )
        .unwrap()
    }

    #[test]
    fn las_opciones_se_analizan_y_una_desconocida_es_un_error() {
        let a = |v: &[&str]| -> Vec<String> { v.iter().map(|s| (*s).to_string()).collect() };
        let o = analizar(&a(&["-a", "--borrar-datos", "--sin-arranque"])).unwrap();
        assert!(o.apply && o.borrar_datos && o.sin_arranque && o.aplica());
        // Sin --apply simula; --apply con --dry-run se contradicen y se rechaza.
        assert!(!analizar(&a(&[])).unwrap().aplica());
        assert!(!analizar(&a(&["-n"])).unwrap().aplica());
        assert!(analizar(&a(&["--apply", "-n"]))
            .unwrap_err()
            .contains("no se combinan"));
        assert!(analizar(&a(&["--apply", "--nada"]))
            .unwrap_err()
            .contains("--nada"));
        assert!(GRAMATICA.ayuda().contains("--borrar-datos"));
    }

    #[test]
    fn el_demonio_se_para_por_su_cauce_limpio_y_despues_se_quita_lo_demas() {
        let (e, base) = maquina("parada");
        let (codigo, texto, notas) = correr(&e, &["--apply", "--sin-arranque"], None, Some(true));
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("cierre limpio"), "{texto}");
        assert!(notas
            .borrow()
            .iter()
            .any(|n| n.starts_with("apagar_demonio desinstalar")));
        // Sin matar nada por PID: el doble no ve ninguna terminación de proceso.
        assert!(
            !notas
                .borrow()
                .iter()
                .any(|n| n.starts_with("terminar_proceso")),
            "{:?}",
            notas.borrow()
        );
        // Quitado lo nuestro, queda lo del usuario y el motor se borró; los datos, no.
        assert!(!ajustes(&e).contains("hook stop"));
        assert!(ajustes(&e).contains("\"model\": \"opus\""));
        assert!(!Path::new(&e.raiz).join("recursos").exists());
        assert!(Path::new(&e.raiz)
            .join("data")
            .join("memories.db")
            .is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn si_el_demonio_no_se_deja_parar_sale_con_3_sin_tocar_nada() {
        let (e, base) = maquina("no-para");
        let antes = ajustes(&e);
        let (codigo, texto, notas) = correr(&e, &["--apply", "--sin-arranque"], None, Some(false));
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("no lo mato"), "{texto}");
        assert!(texto.contains("No se ha tocado nada más"), "{texto}");
        assert_eq!(
            ajustes(&e),
            antes,
            "con el demonio vivo no se toca ningún fichero"
        );
        assert!(Path::new(&e.raiz).join("recursos").is_dir());
        assert!(!notas.borrow().iter().any(|n| n.starts_with("reg delete")));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn un_demonio_relanzado_antes_de_quitar_el_arranque_no_se_mata_y_sale_con_3() {
        let (e, base) = maquina("relanzado");
        let propia = format!("{}\\data\\daemon-launcher.vbs", e.raiz);
        let (codigo, texto, notas) = correr_con(&e, &["--apply"], Some(propia), Some(true), true);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("sigue vivo"), "{texto}");
        assert!(
            !notas
                .borrow()
                .iter()
                .any(|n| n.starts_with("terminar_proceso")),
            "el desinstalador nunca mata por PID: {:?}",
            notas.borrow()
        );
        assert!(
            Path::new(&e.raiz).join("recursos").is_dir(),
            "no se borra el motor"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn la_simulacion_enseña_la_parada_y_no_pide_ni_toca_nada() {
        let (e, base) = maquina("simula");
        let antes = ajustes(&e);
        let (codigo, texto, notas) = correr(&e, &[], None, Some(true));
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("[PARAR]"), "{texto}");
        assert!(texto.contains("--apply"), "{texto}");
        assert_eq!(ajustes(&e), antes);
        assert!(!notas
            .borrow()
            .iter()
            .any(|n| n.starts_with("apagar_demonio")));
        assert!(Path::new(&e.raiz).join("recursos").is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn la_entrada_de_arranque_propia_se_quita_y_una_ajena_no_se_toca() {
        let (e, base) = maquina("arranque");
        let propia = format!("{}\\data\\daemon-launcher.vbs", e.raiz);
        let (codigo, texto, notas) = correr(&e, &["--apply"], Some(propia), None);
        assert_eq!(codigo, 0, "{texto}");
        assert!(
            notas.borrow().iter().any(|n| n.starts_with("reg delete")),
            "{:?}",
            notas.borrow()
        );
        let _ = std::fs::remove_dir_all(&base);

        // La entrada de OTRA instalación (la de Node, por ejemplo): ni se mira para borrar.
        let (e, base) = maquina("arranque-ajeno");
        let ajena = "C:\\otra\\instalacion\\data\\daemon-launcher.vbs".to_string();
        let (codigo, texto, notas) = correr(&e, &["--apply"], Some(ajena), None);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("OTRA instalación"), "{texto}");
        assert!(
            !notas.borrow().iter().any(|n| n.starts_with("reg delete")),
            "{:?}",
            notas.borrow()
        );
        // Con --sin-arranque tampoco se consulta el registro.
        let (e2, base2) = maquina("arranque-sin");
        let (_, _, notas) = correr(&e2, &["--apply", "--sin-arranque"], None, None);
        assert!(notas.borrow().is_empty(), "{:?}", notas.borrow());
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&base2);
    }

    /// Una retirada de cliente que no se puede hacer (el fichero no se lee y menciona esta
    /// instalación) detiene la desinstalación ANTES de borrar el motor y los datos (también con
    /// `--borrar-datos`) y sale con 1; al corregir el fichero, repetir la orden la completa.
    #[test]
    fn una_retirada_fallida_retiene_el_motor_y_repetir_la_completa() {
        let (e, base) = maquina("retenido");
        let buenos = ajustes(&e);
        let ruta = Path::new(&e.home).join(".claude").join("settings.json");
        // El mismo fichero, cortado: ilegible y con nuestro hook dentro.
        std::fs::write(&ruta, &buenos[..buenos.len() - 4]).unwrap();
        let (codigo, texto, _) = correr(
            &e,
            &[
                "--apply",
                "--sin-arranque",
                "--borrar-datos",
                "--confirmo-borrar-datos",
            ],
            None,
            None,
        );
        assert_eq!(codigo, 1, "{texto}");
        assert!(
            texto.contains("Desinstalación detenida antes de borrar el motor"),
            "{texto}"
        );
        assert!(
            texto.contains("NO se ha borrado la carpeta del motor"),
            "{texto}"
        );
        assert!(Path::new(&e.raiz).join("recursos").is_dir(), "{texto}");
        assert!(Path::new(&e.raiz).join("bin").is_dir(), "{texto}");
        assert!(
            Path::new(&e.raiz)
                .join("data")
                .join("memories.db")
                .is_file(),
            "{texto}"
        );
        std::fs::write(&ruta, buenos).unwrap();
        let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!Path::new(&e.raiz).join("recursos").exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Los cierres que mandan repetir la desinstalación piden la orden a su dueño: sin `engram` en el
    /// PATH de esta terminal dan la ruta completa y con él, el nombre a secas.
    #[test]
    fn el_cierre_de_una_retirada_fallida_da_la_orden_que_funciona_en_esta_terminal() {
        let (mut e, base) = maquina("orden-cierre");
        let buenos = ajustes(&e);
        let ruta = Path::new(&e.home).join(".claude").join("settings.json");
        std::fs::write(&ruta, &buenos[..buenos.len() - 4]).unwrap();
        let exe = e.exe_actual.clone();
        let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 1, "{texto}");
        assert!(
            texto.contains(&format!("repite {exe} desinstalar --apply")),
            "{texto}"
        );
        let bin = e.bin();
        e.variables.insert("PATH".to_string(), bin);
        let (_, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert!(
            texto.contains("repite engram desinstalar --apply"),
            "{texto}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 3 y 4, una sola regla: un fichero ilegible que menciona esta instalación (aquí
    /// `~/.claude.json`) retiene el motor y los datos y sale con 1 diciendo fichero y qué quitar;
    /// uno ilegible SIN nada nuestro (un `mcp.json` de Cursor con comentarios, `~/.claude.json`
    /// roto sin mencionarnos) no es nuestro: ni acción ni bloqueo.
    #[test]
    fn un_ilegible_solo_retiene_si_menciona_esta_instalacion() {
        let (e, base) = maquina("ilegibles");
        let home = Path::new(&e.home);
        let claude_json = home.join(".claude.json");
        let exe = e.exe_actual.replace('\\', "\\\\");
        std::fs::write(
            &claude_json,
            format!("{{ \"mcpServers\": {{ \"engram\": {{ \"command\": \"{exe}\" }} "),
        )
        .unwrap();
        let cursor = home.join(".cursor").join("mcp.json");
        std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        std::fs::write(&cursor, "{ // mío\n \"mcpServers\": {} }").unwrap();
        let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 1, "{texto}");
        assert!(
            texto.contains("no se puede leer (no es un JSON legible) y menciona esta instalación"),
            "{texto}"
        );
        assert!(texto.contains(&e.bin()), "{texto}");
        assert!(
            texto.contains("Desinstalación detenida antes de borrar el motor"),
            "{texto}"
        );
        assert!(Path::new(&e.raiz).join("recursos").is_dir(), "{texto}");
        assert!(!texto.contains(".cursor"), "{texto}");
        // Sin mencionarnos, `~/.claude.json` roto tampoco bloquea: se completa y se borra el motor.
        std::fs::write(&claude_json, "{ roto").unwrap();
        let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!Path::new(&e.raiz).join("recursos").exists(), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 1: un cliente que el desinstalador no edita y apunta aquí (Windsurf) no bloquea (sale con 0)
    /// y el cierre lo repite con cliente, fichero y entrada, no solo con la cifra.
    #[test]
    fn el_cierre_repite_los_clientes_sin_editar_que_apuntan_aqui() {
        let (e, base) = maquina("cierre-a-mano");
        let windsurf = Path::new(&e.home)
            .join(".codeium")
            .join("windsurf")
            .join("mcp_config.json");
        std::fs::create_dir_all(windsurf.parent().unwrap()).unwrap();
        let exe = e.exe_actual.replace('\\', "\\\\");
        let texto =
            format!(r#"{{"mcpServers":{{"engram":{{"command":"{exe}","args":["mcp"]}}}}}}"#);
        std::fs::write(&windsurf, &texto).unwrap();
        let (codigo, salida, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 0, "{salida}");
        let cierre = salida
            .split("Desinstalación completada")
            .nth(1)
            .unwrap_or_default();
        assert!(
            cierre.contains("1 cosa(s) para revisar a mano:"),
            "{salida}"
        );
        assert!(
            cierre.contains("Windsurf arranca esta instalación")
                && cierre.contains("«engram» de «mcpServers»")
                && cierre.contains(&windsurf.to_string_lossy().into_owned()),
            "{salida}"
        );
        assert_eq!(std::fs::read_to_string(&windsurf).unwrap(), texto);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn una_maquina_ya_desinstalada_no_tiene_nada_que_deshacer() {
        let (e, base) = maquina("idempotente");
        assert_eq!(correr(&e, &["--apply", "--sin-arranque"], None, None).0, 0);
        // Segunda pasada: nada nuestro en ningún cliente; el motor ya se borró.
        let (codigo, texto, _) = correr(&e, &["--apply", "--sin-arranque"], None, None);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("No queda nada"), "{texto}");
        assert!(!texto.contains("Aplicando"), "{texto}");
        let _ = std::fs::remove_dir_all(&base);
    }
}
