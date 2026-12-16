//! Los procesos en marcha con su línea de órdenes, para localizar procesos por lo que ejecutan.
//!
//! Se usa poco (el relevo, una vez por ejecución), así que se prefiere lo que ya trae el sistema a
//! leer la memoria de otros procesos:
//! - Windows: PowerShell con `Get-CimInstance Win32_Process` (presente en Windows 10 y 11; `wmic`
//!   está retirado). Da la línea de órdenes como un solo texto, que se parte en argumentos con las
//!   reglas de la biblioteca C de Windows ([`argumentos_de_linea_windows`]).
//! - Linux: `/proc/<pid>/cmdline`, que ya separa los argumentos con bytes nulos.
//! - macOS: `ps -axww -o pid=,command=`, que los une con espacios: un argumento con espacios
//!   llega partido en varios. Quien busca una ruta concreta simplemente no la encuentra (nunca la
//!   confunde con otra), y el instante de arranque va vacío.

use super::vida::Proceso;

/// Un proceso en marcha y los argumentos con que se lanzó (el primero, el programa).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcesoConOrden {
    /// El proceso.
    pub proceso: Proceso,
    /// Su línea de órdenes, ya partida en argumentos. Vacía si el sistema no la da (procesos del
    /// sistema o de otro usuario).
    pub argumentos: Vec<String>,
}

/// Los procesos en marcha con su línea de órdenes. `None` si no se pudieron enumerar.
pub fn listar() -> Option<Vec<ProcesoConOrden>> {
    listar_sistema()
}

/// Guion de PowerShell: una lista JSON de `{p: pid, t: "<creación en FILETIME>", c: "<línea>"}`.
/// La creación va como texto porque un FILETIME no cabe en un número JSON sin perder precisión; la
/// salida se fuerza a UTF-8 porque la consola usaría la página de códigos del sistema y rompería
/// cualquier ruta con caracteres no ASCII.
#[cfg(windows)]
const GUION_LISTADO: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process | ForEach-Object { \
[pscustomobject]@{ p = [uint32]$_.ProcessId; \
t = $(if ($_.CreationDate) { [string]$_.CreationDate.ToFileTimeUtc() } else { $null }); \
c = $_.CommandLine } })";

/// Tope del listado: PowerShell tarda en arrancar (uno o dos segundos en una máquina cargada).
#[cfg(any(windows, all(unix, not(target_os = "linux"))))]
const TOPE_LISTADO: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(windows)]
fn listar_sistema() -> Option<Vec<ProcesoConOrden>> {
    use crate::json::Valor;
    // Por la ruta del sistema y no por el `PATH`: un `powershell` ajeno antes en el `PATH` no debe
    // ser quien diga qué procesos hay.
    let programa = std::env::var_os("SystemRoot")
        .map(|r| {
            std::path::PathBuf::from(r)
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        })
        .filter(|p| p.is_file())
        .map_or_else(
            || "powershell".to_string(),
            |p| p.to_string_lossy().into_owned(),
        );
    let r = super::lanzar(
        &programa,
        [
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            GUION_LISTADO,
        ],
        None,
        TOPE_LISTADO,
    );
    if !r.exito() || r.truncada {
        return None;
    }
    let lista = crate::json::leer(r.stdout.trim_start_matches('\u{feff}').trim()).ok()?;
    let lista = lista.como_lista()?;
    let mut salida = Vec::with_capacity(lista.len());
    for e in lista {
        let pid = e
            .campo("p")
            .and_then(Valor::como_numero)
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))?
            as u32;
        let arranque = e
            .campo("t")
            .and_then(Valor::como_texto)
            .and_then(|t| t.parse().ok());
        let argumentos = e
            .campo("c")
            .and_then(Valor::como_texto)
            .map(argumentos_de_linea_windows)
            .unwrap_or_default();
        salida.push(ProcesoConOrden {
            proceso: Proceso { pid, arranque },
            argumentos,
        });
    }
    Some(salida)
}

#[cfg(target_os = "linux")]
fn listar_sistema() -> Option<Vec<ProcesoConOrden>> {
    /// Tope de lo que se lee de una línea de órdenes: las reales caben de sobra.
    const TOPE_CMDLINE: u64 = 1 << 20;
    let mut salida = Vec::new();
    for entrada in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entrada
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        // Un proceso que termina mientras se recorre `/proc` desaparece sin más.
        let Some(st) = super::vida::leer_stat(pid) else {
            continue;
        };
        let crudo =
            crate::lectura_acotada::leer_acotado(entrada.path().join("cmdline"), TOPE_CMDLINE)
                .unwrap_or_default();
        let argumentos = crudo
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        salida.push(ProcesoConOrden {
            proceso: Proceso {
                pid,
                arranque: Some(st.arranque),
            },
            argumentos,
        });
    }
    Some(salida)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn listar_sistema() -> Option<Vec<ProcesoConOrden>> {
    let r = super::lanzar("ps", ["-axww", "-o", "pid=,command="], None, TOPE_LISTADO);
    if !r.exito() || r.truncada {
        return None;
    }
    Some(
        r.stdout
            .lines()
            .filter_map(|l| {
                let mut partes = l.split_whitespace();
                let pid = partes.next()?.parse().ok()?;
                Some(ProcesoConOrden {
                    proceso: Proceso {
                        pid,
                        arranque: None,
                    },
                    argumentos: partes.map(str::to_string).collect(),
                })
            })
            .collect(),
    )
}

/// Parte una línea de órdenes de Windows en argumentos con las reglas de la biblioteca C de
/// Windows (las mismas que `CommandLineToArgvW` y que `std::env::args`):
/// - El primero (el programa) va hasta el primer espacio, o entre comillas sin escapes.
/// - En los demás, `2n` barras inversas seguidas de comillas dan `n` barras y abren o cierran el
///   entrecomillado; `2n+1` barras y comillas dan `n` barras y unas comillas literales; las barras
///   que no preceden a unas comillas son literales; dentro de comillas, `""` es una comilla literal.
#[cfg(any(windows, test))]
pub(super) fn argumentos_de_linea_windows(linea: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut letras = linea.chars().peekable();
    // El programa.
    let mut programa = String::new();
    if letras.peek() == Some(&'"') {
        letras.next();
        for c in letras.by_ref() {
            if c == '"' {
                break;
            }
            programa.push(c);
        }
    }
    while let Some(&c) = letras.peek() {
        if c == ' ' || c == '\t' {
            break;
        }
        programa.push(c);
        letras.next();
    }
    if !linea.is_empty() {
        args.push(programa);
    }
    // Los demás argumentos.
    loop {
        while letras.peek().is_some_and(|c| *c == ' ' || *c == '\t') {
            letras.next();
        }
        if letras.peek().is_none() {
            break;
        }
        let mut arg = String::new();
        let mut entre_comillas = false;
        while let Some(&c) = letras.peek() {
            match c {
                '\\' => {
                    let mut barras = 0usize;
                    while letras.peek() == Some(&'\\') {
                        letras.next();
                        barras += 1;
                    }
                    if letras.peek() == Some(&'"') {
                        arg.extend(std::iter::repeat_n('\\', barras / 2));
                        if barras % 2 == 1 {
                            arg.push('"');
                            letras.next();
                        }
                    } else {
                        arg.extend(std::iter::repeat_n('\\', barras));
                    }
                }
                '"' => {
                    letras.next();
                    if entre_comillas && letras.peek() == Some(&'"') {
                        arg.push('"');
                        letras.next();
                    } else {
                        entre_comillas = !entre_comillas;
                    }
                }
                ' ' | '\t' if !entre_comillas => break,
                otra => {
                    arg.push(otra);
                    letras.next();
                }
            }
        }
        args.push(arg);
    }
    args
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn la_linea_de_windows_se_parte_con_las_reglas_de_la_biblioteca_c() {
        let casos: [(&str, &[&str]); 9] = [
            (
                r#""C:\Program Files\nodejs\node.exe" C:\a\bin\hook-oido.js"#,
                &[
                    r"C:\Program Files\nodejs\node.exe",
                    r"C:\a\bin\hook-oido.js",
                ],
            ),
            (
                r#"node "C:\mi carpeta\bin\hook-oido.js""#,
                &["node", r"C:\mi carpeta\bin\hook-oido.js"],
            ),
            (
                r#"bash.exe -c "node \"C:\x y\hook-oido.js\"""#,
                &["bash.exe", "-c", r#"node "C:\x y\hook-oido.js""#],
            ),
            (r#"p a\\\"b"#, &["p", r#"a\"b"#]),
            (r#"p "a\\" b"#, &["p", r"a\", "b"]),
            (r"p a\\b c\", &["p", r"a\\b", r"c\"]),
            (r#"p "a""b" c"#, &["p", r#"a"b"#, "c"]),
            ("p  \t x  ", &["p", "x"]),
            (r#"p """#, &["p", ""]),
        ];
        for (linea, esperado) in casos {
            assert_eq!(argumentos_de_linea_windows(linea), a(esperado), "{linea}");
        }
        assert!(argumentos_de_linea_windows("").is_empty());
    }

    /// El propio proceso aparece en el listado; en Windows y Linux, con los mismos argumentos que ve
    /// la biblioteca estándar (que parte la línea con las mismas reglas) y con su arranque.
    #[test]
    fn el_listado_incluye_al_proceso_actual_con_su_linea_de_ordenes() {
        let lista = listar().expect("el listado de procesos debe funcionar");
        let yo = lista
            .iter()
            .find(|p| p.proceso.pid == std::process::id())
            .expect("el proceso actual está en el listado");
        if cfg!(any(windows, target_os = "linux")) {
            assert_eq!(yo.argumentos, std::env::args().collect::<Vec<_>>());
            let real = super::super::vida::identificar(std::process::id()).unwrap();
            assert!(yo.proceso.coincide(real.arranque), "{yo:?} {real:?}");
        }
    }
}
