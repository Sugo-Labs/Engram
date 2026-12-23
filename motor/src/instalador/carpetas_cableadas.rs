//! Registro propio de las carpetas de proyecto donde ESTA instalación cableó algo
//! (`data/carpetas-cableadas.json`). Dueño único de su nombre, su formato, su lectura y su
//! escritura, y de qué carpetas del plan de instalación entran en él.
//!
//! Para qué: `engram desinstalar` deshacía lo de la carpeta de trabajo, la raíz y los proyectos que
//! Claude Code conoce (`~/.claude.json`). Una carpeta donde se instaló y que Claude Code no
//! registró (otro cliente, un proyecto sin abrir) quedaba con su `.mcp.json`, su `.claude/CLAUDE.md`,
//! el bloque de su `AGENTS.md` y sus hooks huérfanos si la orden se lanzaba desde otra carpeta. La
//! instalación apunta aquí cada carpeta ANTES de escribir en ella, y la desinstalación la lee como
//! una fuente más de carpetas (ver `plan_retirada`).
//!
//! Qué entra: el workspace y las carpetas de proyecto que reescribe el pase de la 4.x
//! ([`Efecto::McpCliente`] sobre un `.mcp.json` y [`Efecto::HooksNodeProyecto`]). Nunca la raíz de
//! la instalación ni nada dentro de ella: la primera instalación relanzada corre con la carpeta de
//! datos como carpeta de trabajo y apuntarla haría que la desinstalación «retirase» de dentro de lo
//! que está borrando. Un apunte es solo «aquí pude escribir»: lo que se retira lo decide, fichero a
//! fichero, el dueño de cada formato con las marcas de ESTA instalación.
//!
//! Hoja a propósito: no depende del resto del instalador salvo los tipos del plan y las reglas de
//! rutas de sus dueños (`estilo_ruta`, `ejecutables::es_absoluta` y `rutas::identidad`).
//!
//! Puerta pública: [`NOMBRE`], [`leer`], [`leer_con_ignoradas`], [`apuntar`], [`olvidar`],
//! [`del_plan`], [`planificar_olvido`], [`aplicar_olvido`].

use super::accion::{Accion, Efecto, Plan, Tipo};
use super::ejecutables::es_absoluta;
use super::error::ErrorInstalador;
use super::estilo_ruta::{nombre_base, norm_path};
use crate::escritura_atomica;
use crate::json::{self, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_CONFIGURACION};
use crate::rutas::identidad::{dentro_de_con, resolver_real};
use crate::rutas::Rutas;
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Nombre del fichero dentro de la carpeta `data/` de la instalación.
pub const NOMBRE: &str = "carpetas-cableadas.json";

/// Versión del formato del fichero: un número desconocido se rechaza en vez de interpretarlo.
const FORMATO: f64 = 1.0;

/// Tope de carpetas apuntadas. Una máquina real tiene un puñado; el tope solo corta un registro que
/// crece sin control (p. ej. un bucle de carpetas temporales) antes de que el fichero deje de
/// leerse por tamaño.
const MAX_CARPETAS: usize = 1024;

/// Ruta del registro de la instalación `raiz`.
pub(super) fn ruta(raiz: &Path) -> PathBuf {
    Rutas::desde_raiz(raiz).datos().join(NOMBRE)
}

/// Lee las carpetas apuntadas en la instalación `raiz`, en el orden en que se apuntaron. Ausente
/// es vacío. NO comprueba que existan: quien las usa decide qué hacer con una que ya no está.
///
/// # Errors
/// El motivo, con la ruta del fichero, si existe y no se puede leer o no tiene el formato del
/// registro.
pub fn leer(raiz: &Path) -> Result<Vec<PathBuf>, String> {
    leer_con_ignoradas(raiz).map(|(carpetas, _)| carpetas)
}

/// [`leer`] más las entradas que descarta por no ser rutas absolutas, tal como están escritas.
///
/// # Errors
/// Los de [`leer`].
pub fn leer_con_ignoradas(raiz: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let ruta = ruta(raiz);
    let texto = match leer_texto_estricto(&ruta, TOPE_CONFIGURACION) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
        Err(e) => return Err(format!("no se puede leer {}: {e}", ruta.display())),
    };
    let mal = || {
        format!(
            "{} no tiene el formato del registro de carpetas cableadas",
            ruta.display()
        )
    };
    let v = json::leer(&texto).map_err(|_| mal())?;
    if v.campo("formato").and_then(Valor::como_numero) != Some(FORMATO) {
        return Err(mal());
    }
    let lista = v
        .campo("carpetas")
        .and_then(Valor::como_lista)
        .ok_or_else(mal)?;
    let carpetas: Vec<PathBuf> = lista
        .iter()
        .map(|c| c.como_texto().map(PathBuf::from).ok_or_else(mal))
        .collect::<Result<_, _>>()?;
    // Invariante: el fichero es entrada no fiable y una ruta sin raíz se resolvería contra la
    // carpeta de trabajo de quien lance la orden, retirando cosas de una carpeta nunca apuntada.
    // Se acepta la forma de la plataforma de este proceso y la de Windows (unidad o UNC), que es
    // la que escribe el instalador allí; el resto se descarta.
    let (validas, ignoradas): (Vec<PathBuf>, Vec<PathBuf>) = carpetas.into_iter().partition(|c| {
        let texto = c.to_string_lossy();
        c.is_absolute() || es_absoluta(Plataforma::Windows, &texto)
    });
    let ignoradas = ignoradas
        .iter()
        .map(|c| c.to_string_lossy().into_owned())
        .collect();
    Ok((validas, ignoradas))
}

/// ¿Es `carpeta` la raíz de la instalación `raiz` o algo dentro de ella? La contención es la del
/// dueño de la identidad de rutas (enlaces, nombres cortos y grafías de la misma carpeta incluidos).
fn es_de_la_instalacion(raiz: &Path, carpeta: &Path) -> bool {
    dentro_de_con(
        &carpeta.to_string_lossy(),
        &raiz.to_string_lossy(),
        resolver_real,
    )
}

/// Apunta `carpeta` en el registro de la instalación `raiz`. Idempotente: una carpeta ya apuntada
/// (misma ruta según `norm_path`) no reescribe nada. Una carpeta de la propia instalación se ignora
/// (ver la cabecera del módulo).
///
/// # Errors
/// El motivo si el registro existente no se puede leer (no se sobrescribe a ciegas: podría guardar
/// carpetas que aún hay que deshacer), si ya tiene el máximo de carpetas o si no se puede escribir.
pub fn apuntar(raiz: &Path, carpeta: &Path) -> Result<(), String> {
    if es_de_la_instalacion(raiz, carpeta) {
        return Ok(());
    }
    let mut carpetas = leer(raiz)?;
    let nueva = norm_path(&carpeta.to_string_lossy());
    if carpetas
        .iter()
        .any(|c| norm_path(&c.to_string_lossy()) == nueva)
    {
        return Ok(());
    }
    if carpetas.len() >= MAX_CARPETAS {
        return Err(format!(
            "el registro de carpetas cableadas ({}) ya tiene {MAX_CARPETAS} carpetas",
            ruta(raiz).display()
        ));
    }
    carpetas.push(carpeta.to_path_buf());
    escribir(raiz, &carpetas)
}

/// Escribe el registro entero, de forma atómica.
fn escribir(raiz: &Path, carpetas: &[PathBuf]) -> Result<(), String> {
    let ruta = ruta(raiz);
    let contenido = json::objeto([
        ("formato", Valor::Numero(FORMATO)),
        (
            "carpetas",
            Valor::Lista(
                carpetas
                    .iter()
                    .map(|c| Valor::Texto(c.to_string_lossy().into_owned()))
                    .collect(),
            ),
        ),
    ]);
    let texto = json::escribir(&contenido).map_err(|e| format!("{e:?}"))?;
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta).map_err(|e| format!("{}: {e}", carpeta.display()))?;
    }
    escritura_atomica::escribir(&ruta, texto.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", ruta.display()))
}

/// Borra el registro de la instalación `raiz`. Ausente no es error (idempotente).
///
/// # Errors
/// El motivo si el fichero existe y no se puede borrar.
pub fn olvidar(raiz: &Path) -> Result<(), String> {
    let ruta = ruta(raiz);
    match std::fs::remove_file(&ruta) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("no se pudo borrar {}: {e}", ruta.display()))
        }
        _ => Ok(()),
    }
}

/// Las carpetas de proyecto en las que `plan` (de `engram instalar`) va a escribir, para apuntarlas
/// ANTES de aplicarlo: `workspace` y las de las acciones que reescriben el proyecto de la 4.x
/// trasladada. De un `.mcp.json` sale su carpeta; de un `settings.json` de proyecto
/// (`<carpeta>/.claude/settings*.json`), la que cuelga de `.claude`. El fichero de servidores de
/// otro cliente (Cursor, Gemini CLI…) vive en el directorio personal y no es una carpeta de
/// proyecto: no entra. Sin repetir y en orden de aparición; la raíz de la instalación se filtra al
/// apuntar ([`apuntar`]).
pub fn del_plan(workspace: &str, plan: &Plan) -> Vec<String> {
    let mut carpetas = vec![workspace.to_string()];
    for accion in &plan.acciones {
        let carpeta = match &accion.efecto {
            Efecto::McpCliente { ruta, .. } if nombre_de(ruta) == ".mcp.json" => {
                Path::new(ruta).parent()
            }
            Efecto::HooksNodeProyecto { ruta, .. } => Path::new(ruta)
                .parent()
                .filter(|claude| nombre_de(&claude.to_string_lossy()) == ".claude")
                .and_then(Path::parent),
            _ => None,
        };
        if let Some(c) = carpeta.map(|c| c.to_string_lossy().into_owned()) {
            if !carpetas.iter().any(|v| norm_path(v) == norm_path(&c)) {
                carpetas.push(c);
            }
        }
    }
    carpetas
}

/// Último componente de una ruta del plan, con la regla de `basename` que admite `\` y `/`: las
/// rutas del plan llevan la forma de la plataforma del entorno y aquí no hay entorno a mano.
fn nombre_de(ruta: &str) -> String {
    nombre_base(Plataforma::Windows, ruta)
}

/// Acción de DESINSTALACIÓN que borra el registro al terminar; `None` si no hay registro. Va tras
/// el punto de no retorno del plan: si una retirada de cliente falla, el plan se retiene y el
/// registro sigue ahí para repetir la orden con las mismas carpetas.
pub fn planificar_olvido(raiz: &Path) -> Option<Accion> {
    let fichero = ruta(raiz);
    fichero.is_file().then(|| Accion {
        titulo: "Registro de carpetas cableadas".to_string(),
        ruta: fichero.to_string_lossy().into_owned(),
        tipo: Tipo::Borrar,
        descripcion: "borrar el registro de las carpetas de proyecto donde esta instalación cableó algo (ya retirado; los datos no se tocan)".to_string(),
        efecto: Efecto::OlvidarCarpetas {
            raiz: raiz.to_string_lossy().into_owned(),
        },
    })
}

/// Aplica [`planificar_olvido`].
///
/// # Errors
/// [`ErrorInstalador::Externo`] con el motivo si no se puede borrar el registro.
pub fn aplicar_olvido(raiz: &str) -> Result<(), ErrorInstalador> {
    olvidar(Path::new(raiz)).map_err(ErrorInstalador::Externo)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn ida_y_vuelta_idempotente_y_sin_registro_es_vacio() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        assert_eq!(leer(&raiz), Ok(Vec::new()));
        let (a, b) = (c.fichero("a"), c.fichero("b"));
        apuntar(&raiz, &a).unwrap();
        apuntar(&raiz, &b).unwrap();
        apuntar(&raiz, &a).unwrap();
        assert_eq!(leer(&raiz), Ok(vec![a.clone(), b.clone()]));
        // La segunda vez no reescribe: el fichero queda byte a byte igual.
        let antes = std::fs::read(ruta(&raiz)).unwrap();
        apuntar(&raiz, &b).unwrap();
        assert_eq!(std::fs::read(ruta(&raiz)).unwrap(), antes);
        olvidar(&raiz).unwrap();
        assert_eq!(leer(&raiz), Ok(Vec::new()));
        olvidar(&raiz).unwrap();
    }

    #[test]
    fn la_misma_carpeta_con_otra_grafia_cuenta_una_vez() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        // Una ruta con forma de Windows no distingue mayúsculas ni barras, en cualquier sistema.
        apuntar(&raiz, Path::new("C:\\Proyectos\\App")).unwrap();
        apuntar(&raiz, Path::new("c:/proyectos/app/")).unwrap();
        assert_eq!(leer(&raiz).unwrap().len(), 1);
    }

    #[test]
    fn la_raiz_y_lo_de_dentro_no_se_apuntan_pero_un_hermano_si() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        // La primera instalación relanzada corre con la carpeta de datos como carpeta de trabajo.
        apuntar(&raiz, &raiz).unwrap();
        apuntar(&raiz, &raiz.join("data")).unwrap();
        assert_eq!(leer(&raiz), Ok(Vec::new()));
        let hermano = c.fichero("raiz-otra");
        apuntar(&raiz, &hermano).unwrap();
        assert_eq!(leer(&raiz), Ok(vec![hermano]));
    }

    #[test]
    fn ilegible_o_de_otro_formato_es_un_error_con_la_ruta_y_no_se_pisa() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        for malo in [
            "",
            "{ roto",
            "{}",
            r#"{"formato":2,"carpetas":[]}"#,
            r#"{"formato":1,"carpetas":[3]}"#,
            r#"{"formato":1}"#,
        ] {
            std::fs::write(ruta(&raiz), malo).unwrap();
            let e = leer(&raiz).unwrap_err();
            assert!(e.contains(NOMBRE), "{malo}: {e}");
            assert!(apuntar(&raiz, &c.fichero("a")).is_err(), "{malo}");
            assert_eq!(std::fs::read_to_string(ruta(&raiz)).unwrap(), malo);
        }
    }

    /// Causa raíz: una entrada relativa (`.`, `../x`, `proyecto`) se resolvía contra la carpeta de
    /// trabajo de quien lanza la desinstalación y habría retirado cosas de una carpeta que nunca se
    /// apuntó. Una ruta sin raíz no vale como apunte: se descarta al leer.
    #[test]
    fn una_entrada_relativa_se_descarta_al_leer_y_las_absolutas_se_conservan() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        let absoluta = c.fichero("a");
        let de_windows = PathBuf::from("C:\\Proyectos\\App");
        let todas: Vec<PathBuf> = ["relativa", "../x", ".", "", "\\sin\\unidad"]
            .iter()
            .map(PathBuf::from)
            .chain([absoluta.clone(), de_windows.clone()])
            .collect();
        escribir(&raiz, &todas).unwrap();
        let ignoradas = ["relativa", "../x", ".", "", "\\sin\\unidad"].map(String::from);
        assert_eq!(
            leer_con_ignoradas(&raiz),
            Ok((
                vec![absoluta.clone(), de_windows.clone()],
                ignoradas.to_vec()
            ))
        );
        assert_eq!(leer(&raiz), Ok(vec![absoluta, de_windows]));
    }

    #[test]
    fn el_registro_tiene_tope() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        let todas: Vec<PathBuf> = (0..MAX_CARPETAS)
            .map(|i| c.fichero(format!("p-{i}")))
            .collect();
        escribir(&raiz, &todas).unwrap();
        assert!(apuntar(&raiz, &c.fichero("p-de-mas")).is_err());
        // Una ya apuntada sigue siendo idempotente aunque el registro esté lleno.
        apuntar(&raiz, &c.fichero("p-0")).unwrap();
    }

    fn accion(efecto: Efecto) -> Accion {
        Accion {
            titulo: "t".into(),
            ruta: String::new(),
            tipo: Tipo::Fusionar,
            descripcion: String::new(),
            efecto,
        }
    }

    #[test]
    fn del_plan_toma_el_workspace_y_los_proyectos_pero_no_los_clientes_personales() {
        let mcp = |ruta: &str| Efecto::McpCliente {
            ruta: ruta.into(),
            clave: "mcpServers",
            origen: "/n".into(),
        };
        let hooks = |ruta: &str| Efecto::HooksNodeProyecto {
            ruta: ruta.into(),
            origen: "/n".into(),
        };
        let plan = Plan {
            acciones: vec![
                accion(mcp("/p/uno/.mcp.json")),
                accion(mcp("/home/u/.cursor/mcp.json")),
                accion(hooks("/p/dos/.claude/settings.json")),
                accion(hooks("/p/dos/.claude/settings.local.json")),
                accion(mcp("/ws/.mcp.json")),
                accion(Efecto::Espejo),
            ],
            ..Plan::default()
        };
        assert_eq!(del_plan("/ws", &plan), ["/ws", "/p/uno", "/p/dos"]);
    }

    #[test]
    fn el_olvido_solo_se_planifica_con_registro_y_lo_borra() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        assert!(planificar_olvido(&raiz).is_none());
        apuntar(&raiz, &c.fichero("a")).unwrap();
        let a = planificar_olvido(&raiz).unwrap();
        assert_eq!(a.tipo, Tipo::Borrar);
        assert!(matches!(&a.efecto, Efecto::OlvidarCarpetas { .. }));
        aplicar_olvido(&raiz.to_string_lossy()).unwrap();
        assert!(planificar_olvido(&raiz).is_none());
    }
}
