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
//!
//! Cada proceso trae también el PID de su padre, para poder decir QUIÉN lo lanzó ([`padre_de`]).

use super::vida::Proceso;

/// Un proceso en marcha y los argumentos con que se lanzó (el primero, el programa).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcesoConOrden {
    /// El proceso.
    pub proceso: Proceso,
    /// Su línea de órdenes, ya partida en argumentos. Vacía si el sistema no la da (procesos del
    /// sistema o de otro usuario).
    pub argumentos: Vec<String>,
    /// PID del padre según el sistema, si lo da. Ojo: en Windows no se actualiza al morir el padre
    /// y el número puede ser ya de otro; por eso solo se interpreta con [`padre_de`].
    pub padre: Option<u32>,
}

/// Los procesos en marcha con su línea de órdenes.
///
/// # Errors
/// Por qué no se pudieron enumerar (el programa del sistema no respondió a tiempo, falló o dio una
/// salida que no se entiende): quien pregunta lo dice, no lo calla.
pub fn listar() -> Result<Vec<ProcesoConOrden>, String> {
    listar_sistema()
}

/// Qué le pasó a la orden del sistema que lista los procesos, en palabras.
#[cfg(any(windows, all(unix, not(target_os = "linux"))))]
fn por_que(programa: &str, r: &super::Resultado) -> String {
    use super::Desenlace;
    let que = match r.desenlace {
        _ if r.truncada => "dio una salida demasiado larga".to_string(),
        Desenlace::Termino(Some(c)) => format!("salió con el código {c}"),
        Desenlace::Termino(None) => "terminó sin código de salida".to_string(),
        Desenlace::NoEncontrado => "no se encontró".to_string(),
        Desenlace::Vencio => format!("no respondió en {} s", TOPE_LISTADO.as_secs()),
        Desenlace::Fallo => "no se pudo lanzar".to_string(),
    };
    format!("{programa} {que}")
}

/// El padre REAL de `hijo` dentro de `lista` (un listado de [`listar`]), o `None` si no se sabe.
///
/// Misma regla que la cadena de ancestros: un proceso que arrancó DESPUÉS que su hijo no es su
/// padre (el real murió y Windows, que no reasigna el padre de los huérfanos, dejó su número a
/// otro). En Unix un huérfano pasa al proceso 1, así que el padre declarado siempre vive; sin
/// instante de arranque en alguno de los dos no hay nada que descartar y se da por bueno.
pub fn padre_de<'a>(
    lista: &'a [ProcesoConOrden],
    hijo: &ProcesoConOrden,
) -> Option<&'a ProcesoConOrden> {
    let pid = hijo.padre.filter(|p| *p != 0 && *p != hijo.proceso.pid)?;
    lista.iter().find(|p| p.proceso.pid == pid).filter(|p| {
        match (p.proceso.arranque, hijo.proceso.arranque) {
            (Some(padre), Some(hijo)) => padre <= hijo,
            _ => true,
        }
    })
}

/// Guion de PowerShell: una lista JSON de
/// `{p: pid, q: pid del padre, t: "<creación en FILETIME>", c: "<línea>"}`.
/// La creación va como texto porque un FILETIME no cabe en un número JSON sin perder precisión; la
/// salida se fuerza a UTF-8 porque la consola usaría la página de códigos del sistema y rompería
/// cualquier ruta con caracteres no ASCII.
#[cfg(windows)]
const GUION_LISTADO: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; \
ConvertTo-Json -Compress -InputObject @(Get-CimInstance Win32_Process | ForEach-Object { \
[pscustomobject]@{ p = [uint32]$_.ProcessId; q = [uint32]$_.ParentProcessId; \
t = $(if ($_.CreationDate) { [string]$_.CreationDate.ToFileTimeUtc() } else { $null }); \
c = $_.CommandLine } })";

/// Tope del listado: PowerShell tarda en arrancar (uno o dos segundos en una máquina cargada).
#[cfg(any(windows, all(unix, not(target_os = "linux"))))]
const TOPE_LISTADO: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(windows)]
fn listar_sistema() -> Result<Vec<ProcesoConOrden>, String> {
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
        return Err(por_que("PowerShell", &r));
    }
    let ilegible = || "la lista de procesos de PowerShell no se entiende".to_string();
    let lista = crate::json::leer(r.stdout.trim_start_matches('\u{feff}').trim())
        .map_err(|_| ilegible())?;
    let lista = lista.como_lista().ok_or_else(ilegible)?;
    let mut salida = Vec::with_capacity(lista.len());
    for e in lista {
        let pid = e
            .campo("p")
            .and_then(Valor::como_numero)
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
            .ok_or_else(ilegible)? as u32;
        let arranque = e
            .campo("t")
            .and_then(Valor::como_texto)
            .and_then(|t| t.parse().ok());
        let argumentos = e
            .campo("c")
            .and_then(Valor::como_texto)
            .map(argumentos_de_linea_windows)
            .unwrap_or_default();
        let padre = e
            .campo("q")
            .and_then(Valor::como_numero)
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
            .map(|n| n as u32);
        salida.push(ProcesoConOrden {
            proceso: Proceso { pid, arranque },
            argumentos,
            padre,
        });
    }
    Ok(salida)
}

#[cfg(target_os = "linux")]
fn listar_sistema() -> Result<Vec<ProcesoConOrden>, String> {
    /// Tope de lo que se lee de una línea de órdenes: las reales caben de sobra.
    const TOPE_CMDLINE: u64 = 1 << 20;
    let mut salida = Vec::new();
    let entradas =
        std::fs::read_dir("/proc").map_err(|e| format!("no se puede leer /proc: {e}"))?;
    for entrada in entradas.flatten() {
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
            padre: Some(st.padre),
        });
    }
    Ok(salida)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn listar_sistema() -> Result<Vec<ProcesoConOrden>, String> {
    let r = super::lanzar(
        "ps",
        ["-axww", "-o", "pid=,ppid=,command="],
        None,
        TOPE_LISTADO,
    );
    if !r.exito() || r.truncada {
        return Err(por_que("ps", &r));
    }
    Ok(r.stdout
        .lines()
        .filter_map(|l| {
            let mut partes = l.split_whitespace();
            let pid = partes.next()?.parse().ok()?;
            let padre = partes.next()?.parse().ok();
            Some(ProcesoConOrden {
                proceso: Proceso {
                    pid,
                    arranque: None,
                },
                argumentos: partes.map(str::to_string).collect(),
                padre,
            })
        })
        .collect())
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
        // El padre que da el listado es el de verdad (en Windows, el primer eslabón de la cadena).
        #[cfg(unix)]
        assert_eq!(yo.padre, Some(std::os::unix::process::parent_id()));
        #[cfg(windows)]
        assert_eq!(
            yo.padre,
            super::super::ancestros::ancestros().first().map(|p| p.pid)
        );
    }

    fn con(pid: u32, arranque: Option<u64>, padre: Option<u32>) -> ProcesoConOrden {
        ProcesoConOrden {
            proceso: Proceso { pid, arranque },
            argumentos: Vec::new(),
            padre,
        }
    }

    /// Un padre que arrancó después que su hijo es otro proceso con el número reutilizado; sin
    /// instantes no hay nada que descartar; sin padre, o con uno que no está, no se inventa.
    #[test]
    fn el_padre_solo_vale_si_no_arranco_despues_que_su_hijo() {
        let lista = [
            con(10, Some(100), Some(1)),
            con(20, Some(300), Some(10)),
            con(30, Some(50), Some(20)),
            con(40, None, Some(10)),
            con(50, Some(400), Some(99)),
            con(60, Some(500), None),
        ];
        assert_eq!(padre_de(&lista, &lista[1]).map(|p| p.proceso.pid), Some(10));
        assert_eq!(
            padre_de(&lista, &lista[2]),
            None,
            "padre más joven que el hijo"
        );
        assert_eq!(padre_de(&lista, &lista[3]).map(|p| p.proceso.pid), Some(10));
        assert_eq!(padre_de(&lista, &lista[4]), None, "padre fuera del listado");
        assert_eq!(padre_de(&lista, &lista[5]), None, "sin padre");
    }
}
