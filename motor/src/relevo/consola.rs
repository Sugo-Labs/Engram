//! `engram relevo`: la línea de órdenes del relevo desde Node. Solo analiza argumentos y cablea el
//! mundo real; la secuencia es de [`super::flujo`].
//!
//! Uso: `engram relevo [--desde <carpeta de Node>] [--en <carpeta nueva>] [--apply]
//! [--sin-modelo] [--sin-arranque] [--cerrar-clientes] [--dejar-atras]`. Sin `--apply` es una simulación que enseña el
//! plan.
//! `engram relevo --hallar [--desde <carpeta>]` solo busca e imprime un JSON (ver [`json_del_hallazgo`]):
//! es lo que consulta la extensión de VS Code antes de instalar, y no modifica nada.
//!
//! Puerta pública: [`ejecutar_proceso`], [`ejecutar_real`], [`hallar_del_proceso`], [`GRAMATICA`],
//! [`opciones_de`].

use super::flujo::{self, Mundo, Opciones};
use super::hallazgo::{Hallazgo, Pistas};
use super::origen::buscar_el_origen;
use super::parada::{Demonio, Tiempos};
use super::procesos::Procesos;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::error::ErrorRutas;
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::entorno::Entorno;
use crate::instalador::rastro_node::{pistas_de_clientes, PistasDeClientes};
use crate::json::{escribir, objeto, Valor};
use crate::proceso::{Proceso, ProcesoConOrden};
use crate::rutas::{instalacion, Rutas, VARIABLE_BD};
use crate::servicio::{demonio_sigue_vivo, Sistema, SistemaReal};
use std::cell::Cell;
use std::path::{Path, PathBuf};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Sin `--apply` solo
/// enseña el plan.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "relevo",
    "pasa una instalación de Node 4.x a la de Rust conservando intactos los datos de la de Node",
)
.con_detalle(concat!(
    la_4x_queda!(),
    " El corpus y los modelos se copian y se verifican. Con --apply,
no empieza mientras haya clientes abiertos que usen la 4.x (sale con 3); después cierra los procesos
de escucha de la 4.x (uno por sesión abierta de un cliente; no guardan datos) y, si el demonio de
Node está en marcha, le pide un cierre limpio antes de copiar (nunca se mata). Si la 4.x vuelve a
moverse durante el traslado, sale con 3 sin darlo por terminado. Sale con 4 si todo quedó hecho pero
falta bajar el modelo (engram preparar) y con 5 si la instalación nueva ya tiene memorias y a la
4.x le quedan otras que no están en ella (dos corpus no se fusionan; --dejar-atras completa el relevo
sin traerlas, que siguen en la 4.x).",
))
.con_opciones(&[
    Opcion::valor(
        "desde",
        "carpeta de Node",
        "Carpeta de la instalación de Node (si no, se busca).",
    ),
    Opcion::valor(
        "en",
        "carpeta nueva",
        "Carpeta de la instalación nueva (por defecto, la de la instalación desde la que corre este ejecutable o, si no está instalado, la estándar del sistema).",
    ),
    Opcion::APPLY,
    Opcion::bandera("sin-modelo", "No preparar el modelo al terminar."),
    Opcion::bandera(
        "sin-arranque",
        "No mirar ni tocar el arranque automático.",
    ),
    Opcion::bandera(
        "cerrar-clientes",
        "Cierra los procesos de clientes de la 4.x en vez de detenerse (si ya has cerrado tus clientes y siguen ahí).",
    ),
    Opcion::bandera(
        "dejar-atras",
        "Si la instalación nueva ya tiene memorias y a la 4.x le quedan otras, completa el relevo sin traerlas (no se borran: siguen en la 4.x).",
    ),
    Opcion::bandera(
        "hallar",
        "Solo busca instalaciones de Node e imprime un JSON {encontradas, descartadas}; no modifica nada.",
    ),
])
.con_excluyentes(&[&["hallar", "apply"]])
.con_requiere(&[("cerrar-clientes", &["apply"]), ("dejar-atras", &["apply"])]);

/// Lo que se pidió, ya leído.
pub fn opciones_de(l: &Leidos) -> Opciones {
    let carpeta = |o: &str| l.valor(o).map(std::path::PathBuf::from);
    Opciones {
        desde: carpeta("desde"),
        en: carpeta("en"),
        aplicar: l.hay("apply"),
        sin_modelo: l.hay("sin-modelo"),
        sin_arranque: l.hay("sin-arranque"),
        cerrar_clientes: l.hay("cerrar-clientes"),
        dejar_atras: l.hay("dejar-atras"),
    }
}

/// La raíz de la 5.0 ya instalada que dicen `rutas` (las del ejecutable en marcha), o `None` si ese
/// ejecutable no vive en una instalación. Un clon de desarrollo no cuenta aunque lleve el marcador
/// (el instalador se lo deja también): su destino lo rechazaría la propia instalación.
fn raiz_instalada(rutas: Result<Rutas, ErrorRutas>) -> Option<PathBuf> {
    rutas
        .ok()
        .filter(|r| !r.es_repositorio())
        .map(|r| r.raiz().to_path_buf())
}

/// Dónde está (o estará) la instalación nueva cuando no se da `--en`: la 5.0 ya instalada desde la que
/// corre este ejecutable y, si no corre desde una (el binario recién descargado), la carpeta por
/// defecto del sistema. Dueño único de esa respuesta para el relevo y su búsqueda.
///
/// Causa raíz que fija: usar siempre la carpeta por defecto hacía que `engram relevo --desde <carpeta>`
/// no viera la 5.0 instalada en otro sitio (ni su sello ni su corpus) y tratase de instalar una segunda.
fn carpeta_de_la_5() -> Option<PathBuf> {
    raiz_instalada(Rutas::detectar()).or_else(instalacion::carpeta_por_defecto)
}

/// `MCP_MEMORY_DB` del entorno del proceso, si está definida (la 4.x la antepone a su `.env`).
fn base_del_entorno() -> Option<String> {
    std::env::var_os(VARIABLE_BD).map(|v| v.to_string_lossy().into_owned())
}

/// Un demonio real (el de Node o el de la 5.0 del destino): habla con él por su tubería con el
/// mismo cliente de consola de `engram servicio` (sin arrancarlo: preguntar o pararlo no debe
/// resucitarlo). Una instancia por demonio, porque recuerda su PID.
struct DemonioReal {
    /// PID que declaró en su último `admin.status`: tras dejar de contestar, el proceso aún cierra
    /// la base, y copiarla (o apartarla) antes de que termine sería tocarla en caliente.
    pid: Cell<Option<u32>>,
}

impl DemonioReal {
    fn nuevo() -> Self {
        Self {
            pid: Cell::new(None),
        }
    }

    fn sistema(raiz: &Path, base: &Path) -> SistemaReal {
        SistemaReal::nuevo(
            raiz.to_path_buf(),
            base.to_path_buf(),
            Config::desde_proceso(),
        )
    }
}

impl Demonio for DemonioReal {
    fn sigue_vivo(&self, raiz: &Path, base: &Path) -> bool {
        // La regla (tubería o PID declarado, un PID ilegible cuenta como terminado) es del dueño de
        // la parada del demonio; aquí solo se guarda el PID entre sondeos.
        demonio_sigue_vivo(&Self::sistema(raiz, base), &self.pid)
    }

    fn pedir_cierre(&self, raiz: &Path, base: &Path) -> bool {
        Self::sistema(raiz, base).apagar_demonio("relevo a Engram 5")
    }
}

/// Los procesos reales del sistema, por su dueño único ([`crate::proceso`]).
struct ProcesosReales;

/// Tope para confirmar que un proceso de escucha terminado ha muerto.
const TOPE_TERMINAR: std::time::Duration = std::time::Duration::from_secs(10);

impl Procesos for ProcesosReales {
    fn listar(&self) -> Result<Vec<ProcesoConOrden>, String> {
        crate::proceso::listar()
    }

    fn terminar(&self, proceso: Proceso) -> bool {
        crate::proceso::terminar(proceso, TOPE_TERMINAR)
    }

    fn ancestros_propios(&self) -> Vec<u32> {
        crate::proceso::ancestros()
            .into_iter()
            .map(|p| p.pid)
            .collect()
    }
}

/// Lo que se lee de la configuración de los clientes de ESTE usuario (raíces de Node a las que
/// apuntan y bases que pasan en su `env`), de un solo recorrido. Sin directorio personal no hay
/// configuración de cliente que mirar: sin rastro, no es un fallo.
fn pistas_de_clientes_del_proceso() -> PistasDeClientes {
    // La raíz del entorno no se usa (solo se leen rutas de cliente) y el ejecutor de `claude` no
    // se invoca nunca: el rastro es de solo lectura.
    Entorno::del_proceso(String::new(), Box::new(|_| None))
        .map(|e| pistas_de_clientes(&e))
        .unwrap_or_default()
}

/// Busca instalaciones de Node con las señales del proceso (`desde`, si se da, manda: ver
/// [`super::hallazgo`]). No escribe nada. Es la búsqueda de `engram relevo --hallar` y la de la
/// propuesta de `engram instalar`: una sola, para que las dos digan lo mismo.
///
/// # Errors
/// El motivo si no se puede leer el directorio de trabajo.
pub fn hallar_del_proceso(desde: Option<PathBuf>) -> Result<Hallazgo, String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("No se puede leer el directorio de trabajo: {e}"))?;
    // Misma búsqueda que `engram relevo` (sello del destino incluido): si esta
    // viera menos, `--hallar` «perdería» la 4.x tras recablear los clientes y la propuesta del
    // instalador no la ofrecería.
    Ok(buscar_el_origen(
        Pistas {
            indicada: desde,
            directorios: vec![cwd],
            entrada_de_arranque: None,
            entradas_de_cliente: pistas_de_clientes_del_proceso().raices,
            base_del_entorno: base_del_entorno(),
            ..Pistas::default()
        },
        carpeta_de_la_5().as_deref(),
    ))
}

/// El hallazgo como JSON: `{"encontradas":[{"raiz","version"}],"descartadas":[{"raiz","motivo"}]}`.
/// Toda 4.x encontrada es trasladable (el relevo no pone suelo de versión), así que no se anuncia
/// un veredicto por instalación; el `motivo` de lo descartado lo redacta [`super::hallazgo`].
pub fn json_del_hallazgo(h: &Hallazgo) -> Valor {
    let ruta = |p: &Path| Valor::Texto(p.to_string_lossy().into_owned());
    let encontradas = h
        .encontradas
        .iter()
        .map(|n| {
            objeto([
                ("raiz", ruta(n.raiz())),
                ("version", Valor::Texto(n.version().to_string())),
            ])
        })
        .collect();
    let descartadas = h
        .descartadas
        .iter()
        .map(|(raiz, motivo)| {
            objeto([
                ("raiz", ruta(raiz)),
                ("motivo", Valor::Texto(motivo.clone())),
            ])
        })
        .collect();
    objeto([
        ("encontradas", Valor::Lista(encontradas)),
        ("descartadas", Valor::Lista(descartadas)),
    ])
}

/// `--hallar`: imprime el hallazgo como una línea de JSON. Sale con 0 si la búsqueda se pudo hacer.
fn hallar(desde: Option<PathBuf>, consola: &mut Consola) -> i32 {
    let impreso = hallar_del_proceso(desde)
        .and_then(|h| escribir(&json_del_hallazgo(&h)).map_err(|e| e.to_string()));
    match impreso {
        Ok(json) => {
            consola.linea(&json);
            0
        }
        Err(motivo) => {
            consola.log(Nivel::Error, &motivo);
            1
        }
    }
}

/// Ejecuta el relevo con el mundo real (demonio de Node por su tubería, arranque del sistema,
/// primera instalación de verdad). Lo usan `engram relevo` y la propuesta de `engram instalar`.
pub fn ejecutar_real(opciones: &Opciones, consola: &mut Consola) -> i32 {
    let Ok(directorio_de_trabajo) = std::env::current_dir() else {
        consola.log(Nivel::Error, "No se puede leer el directorio de trabajo.");
        return 2;
    };
    let clientes = pistas_de_clientes_del_proceso();
    let mundo = Mundo {
        directorio_de_trabajo,
        carpeta_por_defecto: carpeta_de_la_5(),
        entradas_de_cliente: clientes.raices,
        bases_en_clientes: clientes.bases_en_env,
        base_del_entorno: base_del_entorno(),
        ahora_ms: ahora_ms(),
        demonio_node: &DemonioReal::nuevo(),
        demonio_destino: &DemonioReal::nuevo(),
        procesos: &ProcesosReales,
        tiempos: Tiempos::REALES,
        arranque: &crate::servicio::entorno::montaje_para,
        instalar_raiz: &flujo::instalar_raiz_real,
        orden: &crate::instalador::orden_en_path::orden_del_proceso,
    };
    flujo::ejecutar(opciones, &mundo, consola)
}

/// Ejecuta `engram relevo` sobre el proceso en marcha.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let mut consola = Consola::estandar();
    let leidos = match GRAMATICA.leer_en_proceso(args) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    if leidos.hay("hallar") {
        return hallar(leidos.valor("desde").map(PathBuf::from), &mut consola);
    }
    ejecutar_real(&opciones_de(&leidos), &mut consola)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;
    use crate::relevo::hallazgo::buscar;
    use std::path::PathBuf;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    fn leer(v: &[&str]) -> Lectura {
        GRAMATICA.analizar(&a(v))
    }

    /// Sin `--en`, el destino es la 5.0 ya instalada (la del ejecutable en marcha) y no la carpeta por
    /// defecto del sistema: con `--desde <carpeta>` y una instalación en otro sitio, el relevo no la
    /// veía y se proponía instalar una segunda. Un clon de desarrollo (lleva el `package.json` de
    /// Engram) nunca cuenta como instalación.
    #[test]
    fn el_destino_sin_en_es_la_instalacion_del_ejecutable_y_no_la_de_por_defecto() {
        use crate::almacen::pruebas_comunes::Carpeta;
        use crate::rutas::{instalacion, Rutas};
        let c = Carpeta::nueva();
        let instalada = c.fichero("instalada");
        std::fs::create_dir_all(instalada.join("bin")).unwrap();
        instalacion::marcar(&instalada).unwrap();
        let rutas = Rutas::desde_ubicacion(&instalada.join("bin"));
        assert_eq!(raiz_instalada(rutas), Some(instalada));

        // Un ejecutable suelto, sin marcador: no hay instalación que ver.
        let suelto = c.fichero("suelto");
        std::fs::create_dir_all(suelto.join("bin")).unwrap();
        assert_eq!(
            raiz_instalada(Rutas::desde_ubicacion(&suelto.join("bin"))),
            None
        );

        // Un clon de desarrollo (con marcador y `package.json` de Engram) no es una instalación.
        let clon = c.fichero("clon");
        std::fs::create_dir_all(clon.join("bin")).unwrap();
        crate::relevo::hallazgo::pruebas::fabricar(&clon, "5.0.0");
        instalacion::marcar(&clon).unwrap();
        assert_eq!(
            raiz_instalada(Rutas::desde_ubicacion(&clon.join("bin"))),
            None
        );
    }

    #[test]
    fn se_analizan_las_opciones_en_sus_dos_formas() {
        match leer(&["--desde", "/n", "--en=/x", "--apply", "--sin-arranque"]) {
            Lectura::Leidos(l) => assert_eq!(
                opciones_de(&l),
                Opciones {
                    desde: Some(PathBuf::from("/n")),
                    en: Some(PathBuf::from("/x")),
                    aplicar: true,
                    sin_modelo: false,
                    sin_arranque: true,
                    cerrar_clientes: false,
                    dejar_atras: false,
                }
            ),
            otra => panic!("{otra:?}"),
        }
        assert!(matches!(leer(&["-h"]), Lectura::Ayuda(_)));
        match leer(&[]) {
            Lectura::Leidos(l) => assert_eq!(opciones_de(&l), Opciones::default()),
            otra => panic!("{otra:?}"),
        }
    }

    #[test]
    fn lo_desconocido_o_sin_valor_es_un_error_de_uso() {
        for malo in [
            &["--borrar-todo"][..],
            &["--desde"],
            &["--desde", "--apply"],
            &["--en"],
        ] {
            assert!(matches!(leer(malo), Lectura::Uso { .. }), "{malo:?}");
        }
        match leer(&["--borrar-todo"]) {
            Lectura::Uso { motivo, .. } => assert!(motivo.contains("--borrar-todo")),
            otra => panic!("{otra:?}"),
        }
    }

    /// `--cerrar-clientes` solo tiene sentido al aplicar: sin `--apply` es un error de uso.
    #[test]
    fn cerrar_clientes_solo_vale_con_apply() {
        assert!(matches!(leer(&["--cerrar-clientes"]), Lectura::Uso { .. }));
        match leer(&["--apply", "--cerrar-clientes"]) {
            Lectura::Leidos(l) => assert!(opciones_de(&l).cerrar_clientes),
            otra => panic!("{otra:?}"),
        }
        assert!(GRAMATICA.ayuda().contains("--cerrar-clientes"));
        assert!(!GRAMATICA.ayuda().to_lowercase().contains("no se modifica"));
        assert!(GRAMATICA.ayuda().contains(crate::relevo::LA_4X_QUEDA));
    }

    #[test]
    fn hallar_es_una_bandera_que_no_se_combina_con_apply() {
        match leer(&["--hallar", "--desde", "/n"]) {
            Lectura::Leidos(l) => {
                assert!(l.hay("hallar"));
                assert_eq!(l.valor("desde"), Some("/n"));
            }
            otra => panic!("{otra:?}"),
        }
        assert!(matches!(
            leer(&["--hallar", "--apply"]),
            Lectura::Uso { .. }
        ));
        assert!(GRAMATICA.ayuda().contains("--hallar"));
    }

    #[test]
    fn el_json_del_hallazgo_lleva_raiz_y_version_de_toda_4x_y_los_descartes() {
        use crate::almacen::pruebas_comunes::Carpeta;
        use crate::relevo::hallazgo::pruebas::fabricar;
        let c = Carpeta::nueva();
        let (buena, vieja, nueva) = (c.fichero("buena"), c.fichero("vieja"), c.fichero("nueva"));
        fabricar(&buena, "4.23.1");
        fabricar(&vieja, "4.22.0");
        fabricar(&nueva, "5.0.0");
        let h = buscar(&Pistas {
            entradas_de_cliente: vec![buena, vieja, nueva],
            ..Pistas::default()
        });
        let j = json_del_hallazgo(&h);
        let enc = j.campo("encontradas").and_then(Valor::como_lista).unwrap();
        assert_eq!(enc.len(), 2);
        assert_eq!(
            enc[0].campo("version").and_then(Valor::como_texto),
            Some("4.23.1")
        );
        // Una 4.22 se ofrece igual que una 4.23: no hay veredicto por versión en el JSON.
        assert_eq!(
            enc[1].campo("version").and_then(Valor::como_texto),
            Some("4.22.0")
        );
        for e in enc {
            assert!(e.campo("trasladable").is_none() && e.campo("motivo").is_none());
        }
        let des = j.campo("descartadas").and_then(Valor::como_lista).unwrap();
        assert_eq!(des.len(), 1);
        assert!(des[0]
            .campo("motivo")
            .and_then(Valor::como_texto)
            .unwrap()
            .contains("5.0.0"));
        // Es JSON de una sola línea que vuelve a leerse igual.
        let texto = escribir(&j).unwrap();
        assert!(!texto.contains('\n'));
        assert_eq!(crate::json::leer(&texto).unwrap(), j);
    }

    /// Un usuario que solo tiene Cursor cableado con la 4.x (como manda el README de la 4.x) la ve
    /// encontrada por esa única pista: el rastro de los clientes incluye la tabla de clientes.
    #[test]
    fn un_usuario_que_solo_tiene_cursor_ve_su_4x_como_entrada_de_cliente() {
        use crate::almacen::pruebas_comunes::Carpeta;
        use crate::relevo::hallazgo::{pruebas::fabricar, Evidencia};
        let c = Carpeta::nueva();
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.22.0");
        let home = c.fichero("home");
        std::fs::create_dir_all(home.join(".cursor")).unwrap();
        let servidor = nodo.join("src").join("server.js");
        std::fs::write(
            home.join(".cursor").join("mcp.json"),
            format!(
                r#"{{"mcpServers":{{"engram":{{"command":"node","args":[{}]}}}}}}"#,
                escribir(&Valor::Texto(servidor.to_string_lossy().into_owned())).unwrap()
            ),
        )
        .unwrap();
        let ws = c.fichero("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let texto = |p: &Path| p.to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: crate::tuberia::Plataforma::actual(),
            home: texto(&home),
            cwd: texto(&ws),
            cwd_origen: texto(&ws),
            raiz: texto(&c.fichero("raiz")),
            variables: Default::default(),
            reloj: crate::instalador::entorno::Reloj::escalonado(0, 1),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "5.0.0".into(),
        };
        let h = buscar(&Pistas {
            entradas_de_cliente: pistas_de_clientes(&entorno).raices,
            ..Pistas::default()
        });
        assert_eq!(h.encontradas.len(), 1, "{:?}", h.descartadas);
        assert!(h.encontradas[0].es_la_misma(&nodo));
        assert_eq!(h.encontradas[0].evidencias(), [Evidencia::EntradaDeCliente]);
    }
}
