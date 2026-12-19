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
//! por defecto; solo con `--borrar-datos`, que el plan rotula aparte. La carpeta del motor se borra
//! en lo posible: en Windows un ejecutable en marcha no puede borrarse a sí mismo y no se inventa
//! ningún truco (ni guiones temporales ni procesos diferidos): lo que quede se dice al final.
//!
//! Códigos de salida (coherentes con `instalar`: 0 normal, 1 fallo de acción): 0 hecho, simulación
//! o nada que deshacer; 1 alguna acción falló (lo demás sí se hizo y repetir la orden lo completa);
//! 2 uso erróneo (opción desconocida: no se toca nada); 3 el demonio no se deja parar en plazo (no
//! se toca nada más) o reaparece antes de retirar el arranque (no se borra el motor). También sale 1
//! cuando una retirada de cliente falló y por eso NO se borró el motor ni los datos.
//!
//! Puerta pública: [`ejecutar_proceso`], [`ejecutar`], [`GRAMATICA`], [`Opciones`],
//! [`Mundo`].

use super::accion::{Efecto, Plan, Tipo};
use super::aplicar::aplicar_plan_con;
use super::arranque::{self, Tiempos};
use super::consola::{Consola, Nivel};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::plan_retirada::planificar;
use super::presentacion::imprimir_plan;
use super::{ejecutable, version_claude};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::rutas::Rutas;
use crate::servicio::consola::Montaje;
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
no se borran nunca salvo con --borrar-datos. Sin --apply solo SIMULA.",
)
.con_opciones(&[
    Opcion::APPLY,
    Opcion::DRY_RUN,
    Opcion::bandera(
        "borrar-datos",
        "Borra también data/ y el .env. NO SE PUEDE DESHACER.",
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
}

impl Opciones {
    /// Lee las opciones de lo ya analizado. `--dry-run` no se guarda: la gramática lo excluye con
    /// `--apply`, así que sin `--apply` ya es una simulación.
    pub fn de(l: &Leidos) -> Opciones {
        Opciones {
            apply: l.hay("apply"),
            borrar_datos: l.hay("borrar-datos"),
            sin_arranque: l.hay("sin-arranque"),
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
    pub tiempos: Tiempos,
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

/// Ejecuta la desinstalación y devuelve el código de salida (ver la cabecera del módulo).
pub fn ejecutar(
    opciones: &Opciones,
    entorno: &Entorno,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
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

    consola.seccion("Aplicando");
    let resumen = {
        let mut cx = Contexto { entorno, consola };
        let mut propias = |cx: &mut Contexto, efecto: &Efecto| match (efecto, montaje.as_ref()) {
            (Efecto::PararDemonio, Some(m)) => Some(arranque::aplicar_parada(m, mundo.tiempos, cx)),
            (Efecto::RetirarArranque, Some(m)) => Some(arranque::aplicar_retirada(m, cx)),
            (Efecto::PararDemonio | Efecto::RetirarArranque, None) => Some(Err(
                ErrorInstalador::Entorno("este sistema no tiene servicio de arranque".to_string()),
            )),
            _ => None,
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
                "{} retirada(s) en tus clientes no se pudieron hacer (ver arriba). Para que ningún cliente quede apuntando a un programa que ya no existe, NO se ha borrado la carpeta del motor ni tus datos. Corrige lo indicado y repite engram desinstalar --apply.",
                resumen.fallidas.len()
            ),
        );
        return 1;
    }
    if resumen.errores > 0 {
        consola.seccion("Desinstalación terminada con errores");
        consola.log(
            Nivel::Error,
            &format!(
                "{} acción(es) no se pudieron aplicar; el resto del plan sí. Los ficheros afectados no se han modificado: corrige lo indicado arriba y vuelve a ejecutar `engram desinstalar --apply` (es idempotente).",
                resumen.errores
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
    let mundo = Mundo {
        arranque: &crate::servicio::entorno::montaje_para,
        tiempos: Tiempos::REALES,
    };
    let codigo = ejecutar(&opciones, &entorno, &mundo, &mut consola);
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
    const TIEMPOS: Tiempos = Tiempos {
        parada: Duration::from_millis(40),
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

    /// Como [`correr`]; con `relanzado`, un cliente relanza el demonio tras el apagado limpio.
    fn correr_con(
        entorno: &Entorno,
        args: &[&str],
        entrada: Option<String>,
        demonio: Option<bool>,
        relanzado: bool,
    ) -> (i32, String, Notas) {
        let notas = Notas::default();
        let n = notas.clone();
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
            let mut sistema = SistemaFalso::nuevo(entrada.clone(), n.clone());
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
            tiempos: TIEMPOS,
        };
        let codigo = ejecutar(&opciones, entorno, &mundo, &mut consola);
        (codigo, memoria.texto(), notas)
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
            &["--apply", "--sin-arranque", "--borrar-datos"],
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
