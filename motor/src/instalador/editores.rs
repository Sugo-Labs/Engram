//! Los editores de la familia VS Code: dueño ÚNICO de qué editores hay, dónde guardan sus
//! extensiones y con qué orden de consola se manejan.
//!
//! Por qué un módulo propio: varias preguntas miran las mismas carpetas (¿dónde está el ejecutable
//! de Claude Code que trae su extensión?, ¿hay herramientas de Antigravity?, ¿qué extensión de
//! Engram tiene cada editor?) y cada una recorría `~/.vscode/extensions` por su cuenta, así que
//! añadir un editor obligaba a tocar varias listas. Quien necesite un editor se lo pide aquí.
//!
//! Verificado en un equipo real: la carpeta `.antigravity/extensions` (sin orden de consola en esa
//! instalación: sale «no se encuentra su orden de consola»); la carpeta `.antigravity-ide/extensions`
//! de «Antigravity IDE», cuya orden `antigravity-ide` no está en el PATH de Windows y vive en
//! `%LOCALAPPDATA%\Programs\Antigravity IDE\bin\antigravity-ide.cmd`; y, en Windows, la orden
//! `%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd`.
//! NO verificado (siguen el esquema habitual de cada editor): el resto de nombres de orden y de carpetas, y las ubicaciones fijas de
//! `%ProgramFiles%` y de macOS. Una ubicación o una orden que no exista simplemente se salta.
//!
//! También dice cómo se llama cada editor para el usuario ([`Editor::nombre`]) y con qué programa
//! corre ([`Editor::ejecutables`], [`Editor::de_proceso`]): lo usa el relevo para decir qué aplicación
//! cerrar. Verificado en un equipo real: `Code.exe` (VS Code); el resto de nombres de programa siguen
//! el esquema de Electron (el binario se llama como el producto) y, si no existen, simplemente no
//! coinciden con nada. El programa de macOS (`Electron`, con ayudantes de nombre propio) no se
//! reconoce a propósito: no está comprobado.
//!
//! Puerta pública: [`EDITORES`], [`Editor`], [`carpetas_de_extensiones`], [`editores_en_uso`],
//! [`UbicacionFija`], [`localizar_orden`], [`extensiones_con_prefijo`], [`extensiones_de`], [`Extension`],
//! [`version_en`].

use super::ejecutables::en_path;
use super::entorno::Entorno;
use crate::compat_js::{a_minusculas, nombres_de_carpeta};
use crate::json::Valor;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Dónde está la orden de un editor cuando no aparece en el PATH. Es un DATO de cada [`Editor`]:
/// añadir un editor con lanzador fuera del PATH no obliga a tocar la lógica de búsqueda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UbicacionFija {
    /// Sistema en el que vale esta ubicación.
    pub plataforma: Plataforma,
    /// Variable de entorno cuya carpeta es el comienzo de la ruta; `None` si `tramos` ya es
    /// absoluta.
    pub base: Option<&'static str>,
    /// Tramos de la ruta, uno por componente: se unen con `join` para no depender del separador
    /// del sistema que ejecute el código (las pruebas simulan Windows desde Linux).
    pub tramos: &'static [&'static str],
}

/// Editor sin ubicación fija conocida: solo se le busca en el PATH.
const SIN_FIJAS: &[UbicacionFija] = &[];

/// Un editor de la familia VS Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editor {
    /// Carpeta de usuario bajo el directorio personal (`.vscode`); sus extensiones viven en
    /// `<carpeta>/extensions`.
    pub carpeta: &'static str,
    /// Orden de consola que instala y quita extensiones. `None` si el editor no se maneja así (la
    /// carpeta del servidor remoto de VS Code la llena el cliente, no una orden local).
    pub orden: Option<&'static str>,
    /// Sitios donde buscar la orden si no está en el PATH (el instalador de Windows de estos
    /// editores no siempre la añade). Solo los verificados; el resto se salta.
    pub fijas: &'static [UbicacionFija],
    /// Nombre legible del editor, para decirle al usuario qué aplicación cerrar.
    pub nombre: &'static str,
    /// Nombres del programa del editor tal como aparecen en una línea de órdenes, en minúsculas y
    /// sin extensión (`Code.exe` es `code`). Vacío si el editor no corre como un programa propio
    /// (el servidor remoto de VS Code lo ejecuta `node`).
    pub ejecutables: &'static [&'static str],
    /// Carpeta de otro editor en [`EDITORES`] que sustituye a este (p. ej. `.antigravity-ide`
    /// frente a `.antigravity`); si ese sucesor está en uso y aquí no hay extensión, esta carpeta
    /// residual se ignora.
    pub sustituido_por: Option<&'static str>,
}

/// Todos los editores, en el orden en que se recorren.
pub const EDITORES: [Editor; 8] = [
    Editor {
        carpeta: ".vscode",
        orden: Some("code"),
        nombre: "VS Code",
        ejecutables: &["code"],
        sustituido_por: None,
        fijas: &[
            UbicacionFija {
                plataforma: Plataforma::Windows,
                base: Some("LOCALAPPDATA"),
                tramos: &["Programs", "Microsoft VS Code", "bin", "code.cmd"],
            },
            UbicacionFija {
                plataforma: Plataforma::Windows,
                base: Some("ProgramFiles"),
                tramos: &["Microsoft VS Code", "bin", "code.cmd"],
            },
            UbicacionFija {
                plataforma: Plataforma::Posix,
                base: None,
                tramos: &["/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"],
            },
        ],
    },
    Editor {
        carpeta: ".vscode-insiders",
        orden: Some("code-insiders"),
        nombre: "VS Code Insiders",
        ejecutables: &["code - insiders", "code-insiders"],
        sustituido_por: None,
        fijas: SIN_FIJAS,
    },
    Editor {
        carpeta: ".vscode-oss",
        orden: Some("codium"),
        nombre: "VSCodium",
        ejecutables: &["vscodium", "codium"],
        sustituido_por: None,
        fijas: SIN_FIJAS,
    },
    Editor {
        carpeta: ".cursor",
        orden: Some("cursor"),
        nombre: "Cursor",
        ejecutables: &["cursor"],
        sustituido_por: None,
        fijas: SIN_FIJAS,
    },
    Editor {
        carpeta: ".windsurf",
        orden: Some("windsurf"),
        nombre: "Windsurf",
        ejecutables: &["windsurf"],
        sustituido_por: None,
        fijas: SIN_FIJAS,
    },
    Editor {
        carpeta: ".antigravity",
        orden: Some("antigravity"),
        nombre: "Antigravity",
        ejecutables: &["antigravity"],
        sustituido_por: Some(".antigravity-ide"),
        fijas: SIN_FIJAS,
    },
    // Causa raíz: el editor derivado de VS Code pasó a llamarse «Antigravity IDE» (carpeta
    // `.antigravity-ide`, orden `antigravity-ide`) y en Windows su lanzador no está en el PATH, así
    // que sin esta fila no se le ponía la extensión nueva ni se le quitaba la antigua. La fila
    // antigua se conserva: hay equipos que aún tienen la carpeta vieja.
    Editor {
        carpeta: ".antigravity-ide",
        orden: Some("antigravity-ide"),
        nombre: "Antigravity IDE",
        ejecutables: &["antigravity ide", "antigravity-ide"],
        sustituido_por: None,
        fijas: &[UbicacionFija {
            plataforma: Plataforma::Windows,
            base: Some("LOCALAPPDATA"),
            tramos: &["Programs", "Antigravity IDE", "bin", "antigravity-ide.cmd"],
        }],
    },
    Editor {
        carpeta: ".vscode-server",
        orden: None,
        nombre: "VS Code (servidor remoto)",
        ejecutables: &[],
        sustituido_por: None,
        fijas: SIN_FIJAS,
    },
];

impl Editor {
    /// Carpeta `extensions` de este editor bajo `home`.
    pub fn extensiones(&self, home: &str) -> PathBuf {
        Path::new(home).join(self.carpeta).join("extensions")
    }

    /// ¿Está ya en uso bajo `home` el editor que sustituye a este (existe
    /// `<sustituido_por>/extensions`)?
    pub fn sustituido_en(&self, home: &str) -> bool {
        self.sustituido_por
            .is_some_and(|nueva| Path::new(home).join(nueva).join("extensions").is_dir())
    }

    /// El editor cuyo programa es `programa` (el primer argumento de la línea de órdenes de un
    /// proceso: con o sin carpeta, con o sin `.exe`, sin distinguir mayúsculas), o `None`. Es la
    /// correspondencia ejecutable → aplicación, con UN solo dueño (la tabla [`EDITORES`]): el relevo
    /// la usa para decir qué aplicación hay que cerrar para soltar un proceso de la 4.x.
    pub fn de_proceso(programa: &str) -> Option<Editor> {
        let nombre = programa.rsplit(['/', '\\']).next()?.trim().to_lowercase();
        let nombre = nombre.strip_suffix(".exe").unwrap_or(&nombre);
        EDITORES
            .iter()
            .find(|e| e.ejecutables.contains(&nombre))
            .copied()
    }
}

/// Una carpeta de extensión cuyo nombre declara una versión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    /// `X.Y.Z` de `<prefijo>X.Y.Z[-plataforma]`.
    pub version: String,
    /// Carpeta de la extensión (su padre es la carpeta `extensions` del editor).
    pub carpeta: PathBuf,
}

/// Versión `X.Y.Z` que EMPIEZA en `inicio` dentro de `b`: su longitud en bytes. Dueño del patrón
/// numérico; lo usan las carpetas de extensión y la salida de `claude --version`.
pub fn version_en(b: &[u8], inicio: usize) -> Option<usize> {
    let digitos = |desde: usize| b[desde..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut pos = inicio;
    for lleva_punto in [true, true, false] {
        let n = digitos(pos);
        if n == 0 {
            return None;
        }
        pos += n;
        if lleva_punto {
            if b.get(pos) != Some(&b'.') {
                return None;
            }
            pos += 1;
        }
    }
    Some(pos - inicio)
}

/// Las carpetas `extensions` de todos los editores bajo `home`, existan o no, en el orden de la
/// lista.
pub fn carpetas_de_extensiones(home: &str) -> Vec<PathBuf> {
    EDITORES.iter().map(|e| e.extensiones(home)).collect()
}

/// Los editores EN USO: su carpeta `extensions` existe. También los que no se manejan con una orden
/// de consola (la carpeta del servidor remoto de VS Code): no se les puede instalar nada desde
/// aquí, pero lo que tengan se mira.
///
/// Causa raíz (7): se exigía la orden de consola y `.vscode-server` no se miraba nunca, así que una
/// extensión de la 4.x ahí (dañina: puede volver a arrancar la 4.x) pasaba sin paso fallido ni
/// aviso de salud.
pub fn editores_en_uso(home: &str) -> Vec<Editor> {
    EDITORES
        .iter()
        .filter(|e| e.extensiones(home).is_dir())
        .copied()
        .collect()
}

/// Ubicaciones FIJAS de la orden de `editor` en la plataforma del entorno, por si no está en el
/// PATH (el instalador de VS Code para Windows solo lo añade si se marca esa casilla). Salen de los
/// datos de [`Editor::fijas`]; una variable de entorno ausente descarta esa ubicación.
fn ubicaciones_fijas(entorno: &Entorno, editor: &Editor) -> Vec<PathBuf> {
    editor
        .fijas
        .iter()
        .filter(|u| u.plataforma == entorno.plataforma)
        .filter_map(|u| {
            let inicio = match u.base {
                Some(variable) => PathBuf::from(entorno.variable(variable)?),
                None => PathBuf::new(),
            };
            Some(u.tramos.iter().fold(inicio, |ruta, t| ruta.join(t)))
        })
        .collect()
}

/// La orden de consola de `editor`, si se encuentra: primero en el PATH y después en sus
/// ubicaciones fijas. `None` si no tiene orden o no está.
pub fn localizar_orden(entorno: &Entorno, editor: &Editor) -> Option<PathBuf> {
    let nombre = editor.orden?;
    en_path(
        entorno.plataforma,
        entorno.variable("PATH"),
        entorno.variable("PATHEXT"),
        nombre,
    )
    .or_else(|| {
        ubicaciones_fijas(entorno, editor)
            .into_iter()
            .find(|f| f.is_file())
    })
}

/// Lo que el editor ya dio por desinstalado en una carpeta `extensions`.
///
/// Causa raíz (hechos medidos con un VS Code real en una caja aislada): el editor NO borra la
/// carpeta al desinstalar ni al sustituir. Tras `--uninstall-extension` la carpeta sigue en disco y
/// solo `extensions.json` (la lista de lo instalado) deja de nombrarla; tras instalar una versión
/// encima, la carpeta vieja queda apuntada en `.obsolete` (`{"<carpeta>": true}`) y se borra en un
/// arranque posterior. Decidir solo por los nombres de carpeta daba por instalada una extensión
/// recién quitada (una obsoleta dañina «sobrevivía» y la salud alarmaba hasta reiniciar el editor).
#[derive(Default)]
struct Vigentes {
    /// Carpetas (en minúsculas) apuntadas en `.obsolete`.
    obsoletas: Vec<String>,
    /// Carpetas (en minúsculas) de `extensions.json`; `None` si no existe o no se entiende.
    instaladas: Option<Vec<String>>,
}

impl Vigentes {
    /// Lee `.obsolete` y `extensions.json` de `dir`. Conservador: un fichero que falta o no se
    /// entiende no filtra nada (mejor una alarma de más que dar por quitada una extensión dañina).
    fn de(dir: &Path) -> Self {
        let leer = |nombre: &str| {
            leer_texto_laxo(dir.join(nombre), TOPE_FICHERO_DE_USUARIO)
                .ok()
                .and_then(|t| crate::json::leer(t.trim_start_matches('\u{feff}')).ok())
        };
        let obsoletas = match leer(".obsolete") {
            Some(Valor::Objeto(o)) => o
                .iter()
                .filter(|(_, v)| matches!(v, Valor::Booleano(true)))
                .map(|(k, _)| a_minusculas(k))
                .collect(),
            _ => Vec::new(),
        };
        let instaladas = match leer("extensions.json") {
            Some(Valor::Lista(entradas)) => entradas
                .iter()
                .map(carpeta_de_entrada)
                .collect::<Option<Vec<_>>>(),
            _ => None,
        };
        Self {
            obsoletas,
            instaladas,
        }
    }

    /// ¿Cuenta como instalada la carpeta `nombre`?
    fn cuenta(&self, nombre: &str) -> bool {
        let n = a_minusculas(nombre);
        !self.obsoletas.contains(&n) && self.instaladas.as_ref().is_none_or(|i| i.contains(&n))
    }
}

/// Nombre de carpeta (en minúsculas) de una entrada de `extensions.json`: `relativeLocation` si
/// la trae y, si no, el último tramo de la ruta de `location`. `None` si no se entiende.
fn carpeta_de_entrada(entrada: &Valor) -> Option<String> {
    if let Some(r) = entrada
        .campo("relativeLocation")
        .and_then(Valor::como_texto)
    {
        return Some(a_minusculas(r));
    }
    let ruta = entrada
        .campo("location")
        .and_then(|l| l.campo("fsPath").or_else(|| l.campo("path")))
        .and_then(Valor::como_texto)?;
    let ultimo = ruta.rsplit(['/', '\\']).find(|t| !t.is_empty())?;
    Some(a_minusculas(ultimo))
}

/// Las carpetas de extensión de `dir` (una carpeta `extensions`) cuyo nombre, sin distinguir
/// mayúsculas, es `<prefijo>X.Y.Z[...]`. `prefijo` va en minúsculas. Un `dir` que falte o no se
/// pueda listar, o un nombre sin versión, se saltan; también lo que el editor ya dio por
/// desinstalado (ver `Vigentes`).
pub fn extensiones_de(dir: &Path, prefijo: &str) -> Vec<Extension> {
    let Ok(nombres) = nombres_de_carpeta(dir) else {
        return Vec::new();
    };
    let vigentes = Vigentes::de(dir);
    nombres
        .into_iter()
        .filter(|nombre| vigentes.cuenta(nombre))
        .filter_map(|nombre| {
            let minus = a_minusculas(&nombre);
            let resto = minus.strip_prefix(prefijo)?;
            let n = version_en(resto.as_bytes(), 0)?;
            Some(Extension {
                version: resto[..n].to_string(),
                carpeta: dir.join(&nombre),
            })
        })
        .collect()
}

/// [`extensiones_de`] sobre todos los editores bajo `home`.
pub fn extensiones_con_prefijo(home: &str, prefijo: &str) -> Vec<Extension> {
    carpetas_de_extensiones(home)
        .iter()
        .flat_map(|dir| extensiones_de(dir, prefijo))
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    #[cfg(windows)]
    use crate::instalador::entorno::Reloj;

    #[cfg(windows)]
    fn entorno(home: &Path, variables: &[(&str, &str)]) -> Entorno {
        Entorno {
            plataforma: Plataforma::actual(),
            home: home.to_string_lossy().into_owned(),
            cwd: String::new(),
            cwd_origen: String::new(),
            raiz: String::new(),
            variables: variables
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: super::super::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "5.0.0".into(),
        }
    }

    fn base(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-edit-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// El programa de una línea de órdenes da su editor, sin importar carpeta, `.exe` ni mayúsculas;
    /// lo que no es un editor conocido (`agy.exe`, `node`, el servidor remoto) no da ninguno.
    #[test]
    fn el_programa_de_un_proceso_da_su_editor() {
        let nombre = |p: &str| Editor::de_proceso(p).map(|e| e.nombre);
        assert_eq!(nombre("Code.exe"), Some("VS Code"));
        assert_eq!(
            nombre("C:\\Programas\\Microsoft VS Code\\Code.exe"),
            Some("VS Code")
        );
        assert_eq!(nombre("/usr/share/code/code"), Some("VS Code"));
        assert_eq!(
            nombre("C:\\x\\Code - Insiders.exe"),
            Some("VS Code Insiders")
        );
        assert_eq!(nombre("CURSOR.EXE"), Some("Cursor"));
        assert_eq!(nombre("agy.exe"), None);
        assert_eq!(nombre("node"), None);
        assert_eq!(nombre(""), None);
        // Cada nombre de programa es de un solo editor: la tabla no puede dar dos dueños.
        let mut vistos: Vec<&str> = EDITORES
            .iter()
            .flat_map(|e| e.ejecutables)
            .copied()
            .collect();
        let total = vistos.len();
        vistos.sort_unstable();
        vistos.dedup();
        assert_eq!(vistos.len(), total);
    }

    /// Cuentan los editores con carpeta `extensions`, también el que no tiene orden de consola (7).
    #[test]
    fn en_uso_es_la_carpeta_de_extensiones_aunque_no_haya_orden() {
        let b = base("uso");
        for c in [".vscode", ".cursor", ".vscode-server"] {
            std::fs::create_dir_all(b.join(c).join("extensions")).unwrap();
        }
        std::fs::create_dir_all(b.join(".windsurf")).unwrap();
        let en_uso: Vec<&str> = editores_en_uso(&b.to_string_lossy())
            .iter()
            .map(|e| e.carpeta)
            .collect();
        assert_eq!(en_uso, [".vscode", ".cursor", ".vscode-server"]);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// La orden se halla en el PATH; si no, VS Code estable en su ubicación fija (solo Windows aquí:
    /// la variable de entorno es lo que la fija); un editor sin ubicación fija, solo por PATH.
    #[cfg(windows)]
    #[test]
    fn la_orden_se_halla_en_el_path_o_en_la_ubicacion_fija() {
        let b = base("orden");
        let code = &EDITORES[0];
        let cursor = &EDITORES[3];
        let fija = b.join("Programs").join("Microsoft VS Code").join("bin");
        std::fs::create_dir_all(&fija).unwrap();
        std::fs::write(fija.join("code.cmd"), b"x").unwrap();
        let local = b.to_string_lossy().into_owned();
        let e = entorno(&b, &[("LOCALAPPDATA", &local)]);
        assert_eq!(localizar_orden(&e, code), Some(fija.join("code.cmd")));
        assert_eq!(localizar_orden(&e, cursor), None);
        let en_path = b.join("ruta");
        std::fs::create_dir_all(&en_path).unwrap();
        std::fs::write(en_path.join("code.cmd"), b"x").unwrap();
        let path = en_path.to_string_lossy().into_owned();
        let e = entorno(&b, &[("LOCALAPPDATA", &local), ("PATH", &path)]);
        assert_eq!(localizar_orden(&e, code), Some(en_path.join("code.cmd")));
        assert_eq!(localizar_orden(&entorno(&b, &[]), code), None);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Invariante de `EDITORES`: todo `sustituido_por` apunta a una carpeta existente en
    /// `EDITORES`, distinta de la propia y sin ciclos.
    #[test]
    fn sustituido_por_apunta_a_un_editor_valido_y_sin_ciclos() {
        for editor in &EDITORES {
            let mut visitados = vec![editor.carpeta];
            let mut actual = editor;
            while let Some(siguiente) = actual.sustituido_por {
                assert_ne!(
                    siguiente, actual.carpeta,
                    "{} no puede sustituirse a sí mismo",
                    actual.carpeta
                );
                assert!(
                    !visitados.contains(&siguiente),
                    "ciclo en sustituido_por desde {}: {visitados:?} -> {siguiente}",
                    editor.carpeta
                );
                let destino = EDITORES
                    .iter()
                    .find(|e| e.carpeta == siguiente)
                    .unwrap_or_else(|| {
                        panic!(
                            "{} apunta a una carpeta inexistente en EDITORES: {siguiente}",
                            actual.carpeta
                        )
                    });
                visitados.push(siguiente);
                actual = destino;
            }
        }
    }

    /// `sustituido_en` solo devuelve `true` si el editor tiene sucesor y existe `<nueva>/extensions`.
    #[test]
    fn sustituido_en_exige_sucesor_y_carpeta_extensions() {
        let b = base("sustituido");
        let h = b.to_string_lossy().into_owned();
        let code = EDITORES.iter().find(|e| e.carpeta == ".vscode").unwrap();
        let agy = EDITORES
            .iter()
            .find(|e| e.carpeta == ".antigravity")
            .unwrap();
        let agy_ide = EDITORES
            .iter()
            .find(|e| e.carpeta == ".antigravity-ide")
            .unwrap();

        assert!(!code.sustituido_en(&h));
        assert!(!agy.sustituido_en(&h));
        assert!(!agy_ide.sustituido_en(&h));

        // La carpeta padre sin `extensions` aún no cuenta como editor en uso.
        std::fs::create_dir_all(b.join(".antigravity-ide")).unwrap();
        assert!(!agy.sustituido_en(&h));

        std::fs::create_dir_all(b.join(".antigravity-ide").join("extensions")).unwrap();
        assert!(!code.sustituido_en(&h));
        assert!(agy.sustituido_en(&h));
        assert!(!agy_ide.sustituido_en(&h));
        let _ = std::fs::remove_dir_all(&b);
    }
}

#[cfg(test)]
mod pruebas_vigentes {
    use super::*;

    /// Carpeta `extensions` falsa con carpetas y ficheros dados: nunca el `~` real.
    fn caja(nombre: &str, carpetas: &[&str], ficheros: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-vig-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for c in carpetas {
            std::fs::create_dir_all(d.join(c)).unwrap();
        }
        for (n, t) in ficheros {
            std::fs::write(d.join(n), t).unwrap();
        }
        d
    }

    fn versiones(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = extensiones_de(d, "sugo-labs.sugo-engram-")
            .into_iter()
            .map(|e| e.version)
            .collect();
        v.sort();
        let _ = std::fs::remove_dir_all(d);
        v
    }

    fn lista(carpetas: &[&str]) -> String {
        let e: Vec<String> = carpetas
            .iter()
            .map(|c| format!(r#"{{"identifier":{{"id":"x"}},"version":"1.0.0","location":{{"fsPath":"c:\\u\\ext\\{c}","path":"/c:/u/ext/{c}"}}}}"#))
            .collect();
        format!("[{}]", e.join(","))
    }

    /// Desinstalada: la carpeta sigue pero `extensions.json` ya no la nombra → no cuenta.
    #[test]
    fn la_desinstalada_no_cuenta_aunque_la_carpeta_siga() {
        let d = caja(
            "desinst",
            &["sugo-labs.sugo-engram-0.9.1"],
            &[("extensions.json", "[]")],
        );
        assert!(versiones(&d).is_empty());
    }

    /// Sustituida: la vieja está en `.obsolete` y la nueva en la lista → solo cuenta la nueva.
    #[test]
    fn la_marcada_obsoleta_no_cuenta_y_la_nueva_si() {
        let d = caja(
            "sustit",
            &["sugo-labs.sugo-engram-0.9.1", "sugo-labs.sugo-engram-5.0.0"],
            &[
                (".obsolete", r#"{"sugo-labs.sugo-engram-0.9.1":true}"#),
                ("extensions.json", &lista(&["sugo-labs.sugo-engram-5.0.0"])),
            ],
        );
        assert_eq!(versiones(&d), ["5.0.0"]);
    }

    /// Ficheros ilegibles, o entradas que no se entienden: se decide por carpetas, como siempre.
    #[test]
    fn un_fichero_corrupto_o_ausente_decide_por_carpetas() {
        for (n, ficheros) in [
            ("sin", vec![]),
            (
                "rotos",
                vec![(".obsolete", "{ no"), ("extensions.json", "[ no")],
            ),
            (
                "forma",
                vec![
                    ("extensions.json", r#"[{"identifier":{"id":"x"}}]"#),
                    (".obsolete", "[1]"),
                ],
            ),
        ] {
            let d = caja(n, &["sugo-labs.sugo-engram-0.9.1"], &ficheros);
            assert_eq!(versiones(&d), ["0.9.1"], "{n}");
        }
    }

    /// Las comparaciones no distinguen mayúsculas (el editor puede escribir otra caja que el disco).
    #[test]
    fn la_comparacion_ignora_la_caja() {
        let d = caja(
            "caja",
            &["Sugo-Labs.Sugo-Engram-5.0.0"],
            &[("extensions.json", &lista(&["sugo-labs.sugo-engram-5.0.0"]))],
        );
        assert_eq!(versiones(&d), ["5.0.0"]);
        let d = caja(
            "caja2",
            &["sugo-labs.sugo-engram-5.0.0"],
            &[(".obsolete", r#"{"SUGO-labs.sugo-engram-5.0.0":true}"#)],
        );
        assert!(versiones(&d).is_empty());
    }
}
