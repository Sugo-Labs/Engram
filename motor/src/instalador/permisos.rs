//! Migración del espacio de nombres de las herramientas en las listas de permisos de Claude Code.
//!
//! Tras el cambio de marca, las herramientas pasaron de `mcp__miura-recall__*` a `mcp__engram__*`;
//! un usuario con permisos concedidos con el nombre viejo tendría que volver a aprobarlas una a
//! una. El instalador reescribe las entradas de `permissions.allow|deny|ask` del `settings.json`
//! del ámbito y del `settings.local.json` del workspace, deduplica y conserva el resto.
//! Idempotente: solo escribe si había alguna entrada vieja.
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`migrar_permisos`].

use super::accion::{Accion, Efecto, Tipo};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::hooks_claude::ruta_settings_local;
use super::respaldo::{escribir_json_con_formato, leer_objeto_json};
use crate::json::{Objeto, Valor};
use std::path::Path;

const NOMBRE_VIEJO: &str = "mcp__miura-recall__";
const NOMBRE_NUEVO: &str = "mcp__engram__";

/// Planifica la acción. `settings` es el `settings.json` del ámbito elegido.
pub fn planificar(entorno: &Entorno, settings: &str, workspace: &str) -> Accion {
    let objetivos = vec![
        settings.to_string(),
        ruta_settings_local(entorno, workspace),
    ];
    let existentes: Vec<&str> = objetivos
        .iter()
        .map(String::as_str)
        .filter(|p| Path::new(p).exists())
        .collect();
    Accion {
        titulo: "Allowlist de permisos (rebrand SLE)".to_string(),
        ruta: if existentes.is_empty() {
            settings.to_string()
        } else {
            existentes.join(" · ")
        },
        tipo: Tipo::Fusionar,
        descripcion: "migrar permissions mcp__miura-recall__* → mcp__engram__* (idempotente; preserva el resto)".to_string(),
        efecto: Efecto::Permisos { objetivos },
    }
}

/// `[...new Set(valores)]`: quita los repetidos de valores simples; objetos y listas son siempre
/// distintos entre sí (en JavaScript se comparan por identidad).
fn sin_repetidos(valores: Vec<Valor>) -> Vec<Valor> {
    let mut salida: Vec<Valor> = Vec::with_capacity(valores.len());
    for v in valores {
        let compuesto = matches!(v, Valor::Lista(_) | Valor::Objeto(_));
        if compuesto || !salida.contains(&v) {
            salida.push(v);
        }
    }
    salida
}

/// Reescribe `mcp__miura-recall__` por `mcp__engram__` en `permissions.{allow,deny,ask}`.
/// Devuelve cuántas entradas se reescribieron.
pub fn migrar_permisos(settings: &mut Objeto) -> u32 {
    let Some(Valor::Objeto(permisos)) = settings.obtener_mut("permissions") else {
        return 0;
    };
    let mut cambios = 0;
    for lista in ["allow", "deny", "ask"] {
        let Some(Valor::Lista(entradas)) = permisos.obtener_mut(lista) else {
            continue;
        };
        let reescritas: Vec<Valor> = std::mem::take(entradas)
            .into_iter()
            .map(|e| match e {
                Valor::Texto(t) if t.contains(NOMBRE_VIEJO) => {
                    cambios += 1;
                    Valor::Texto(t.replace(NOMBRE_VIEJO, NOMBRE_NUEVO))
                }
                otro => otro,
            })
            .collect();
        *entradas = sin_repetidos(reescritas);
    }
    cambios
}

/// Aplica la acción sobre cada fichero candidato que exista. Si un fichero no se puede leer se
/// sigue con el siguiente y se devuelve el primer error al final.
///
/// # Errors
///
/// El primer error de entre los ficheros candidatos (lectura no UTF-8, JSON inválido o fallo de
/// escritura): los demás ficheros se procesan igualmente.
pub fn aplicar(cx: &mut Contexto, objetivos: &[String]) -> Result<(), ErrorInstalador> {
    let mut primer_error = None;
    for ruta in objetivos.iter().filter(|p| Path::new(p).exists()) {
        let resultado = (|| {
            let (mut s, formato) = leer_objeto_json(cx, ruta)?;
            if migrar_permisos(&mut s) > 0 {
                escribir_json_con_formato(cx.entorno, ruta, &Valor::Objeto(s), formato)?;
            }
            Ok(())
        })();
        if let Err(e) = resultado {
            primer_error.get_or_insert(e);
        }
    }
    primer_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::{escribir, leer};

    fn migrar(json: &str) -> (u32, String) {
        let Ok(Valor::Objeto(mut o)) = leer(json) else {
            return (0, String::new());
        };
        let n = migrar_permisos(&mut o);
        (n, escribir(&Valor::Objeto(o)).unwrap_or_default())
    }

    #[test]
    fn reescribe_deduplica_y_conserva() {
        let (n, t) = migrar(
            r#"{"permissions":{"allow":["mcp__miura-recall__recall","mcp__engram__recall","Bash(ls)",5,"Bash(ls)"],"deny":["x"],"otro":1},"y":2}"#,
        );
        assert_eq!(n, 1);
        assert_eq!(
            t,
            r#"{"permissions":{"allow":["mcp__engram__recall","Bash(ls)",5],"deny":["x"],"otro":1},"y":2}"#
        );
    }

    #[test]
    fn sin_entradas_viejas_no_cuenta_cambios() {
        assert_eq!(migrar(r#"{"permissions":{"allow":["a","a"]}}"#).0, 0);
        assert_eq!(migrar(r#"{"permissions":[]}"#).0, 0);
        assert_eq!(migrar(r#"{}"#).0, 0);
        // `.split(viejo).join(nuevo)`: todas las apariciones de una entrada.
        let (n, t) =
            migrar(r#"{"permissions":{"ask":["mcp__miura-recall__a mcp__miura-recall__b"]}}"#);
        assert_eq!(n, 1);
        assert!(t.contains("mcp__engram__a mcp__engram__b"));
    }

    /// M8-10: al instalar, el `settings.json` del usuario conserva sus finales de línea CRLF (antes
    /// se reescribía siempre con LF); la marca de orden de bytes se quita a propósito.
    #[test]
    fn la_migracion_conserva_los_finales_de_linea_del_fichero_del_usuario() {
        use crate::instalador::consola::Consola;
        use crate::instalador::entorno::{Entorno, Reloj};
        let dir = std::env::temp_dir().join(format!("engram-permisos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: crate::tuberia::Plataforma::actual(),
            home: d.clone(),
            cwd: d.clone(),
            cwd_origen: d.clone(),
            raiz: d,
            variables: Default::default(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        };
        let ruta = dir.join("settings.json");
        let original =
            "\u{feff}{\r\n  \"permissions\": {\r\n    \"allow\": [\"mcp__miura-recall__recall\"]\r\n  }\r\n}\r\n";
        std::fs::write(&ruta, original).unwrap();
        let (mut consola, _) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &entorno,
            consola: &mut consola,
        };
        aplicar(&mut cx, &[ruta.to_string_lossy().into_owned()]).unwrap();
        let escrito = std::fs::read_to_string(&ruta).unwrap();
        assert!(
            !escrito.starts_with('\u{feff}'),
            "la marca se quita a propósito"
        );
        assert!(escrito.ends_with("}\r\n"), "CRLF y salto final");
        assert!(
            !escrito.replace("\r\n", "").contains('\n'),
            "ningún LF suelto"
        );
        assert!(escrito.contains("mcp__engram__recall"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
