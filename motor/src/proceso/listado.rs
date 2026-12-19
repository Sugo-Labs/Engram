//! Los procesos en marcha con su línea de órdenes, para localizar procesos por lo que ejecutan.
//!
//! Se pregunta al sistema directamente, sin leer la memoria de otros procesos:
//! - Windows: instantánea de Toolhelp y, por proceso, una consulta limitada (tiempo de creación y
//!   línea de órdenes de `NtQueryInformationProcess`), en `sistema_windows`. Milisegundos frente al
//!   medio segundo o más de PowerShell con `Get-CimInstance`, y sin depender de que PowerShell
//!   arranque. Da la línea de órdenes como un solo texto, que se parte en argumentos con las reglas
//!   de la biblioteca C de Windows ([`argumentos_de_linea_windows`]). Un proceso que no se deja
//!   leer (de otro usuario o protegido) sale sin argumentos ni arranque.
//! - Linux: `/proc/<pid>/cmdline`, que ya separa los argumentos con bytes nulos.
//! - macOS: `ps -axww -o pid=,ppid=,command=`, que une los argumentos con espacios. La orden se
//!   lee entera tras las columnas fijas (`analizar_linea_ps`), pero sin saber dónde acaba cada
//!   argumento `argumentos` se parte por blancos: uno con espacios llega en varios trozos. Por eso
//!   el proceso conserva además la línea entera ([`ProcesoConOrden::linea`]), con la que quien
//!   busca una ruta con espacios la reconoce de forma estricta. El instante de arranque va vacío.
//!   No probado en un Mac real.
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
    /// La línea de órdenes ENTERA tal como la dio el sistema, solo donde `argumentos` no es
    /// exacto: en macOS `ps` une los argumentos con espacios y no dice dónde acaba cada uno, así
    /// que uno con espacios llega partido en `argumentos`. `None` donde el sistema da los
    /// argumentos exactos (Windows y Linux): ahí no hace falta ni se inventa.
    pub linea: Option<String>,
    /// PID del padre según el sistema, si lo da. Ojo: en Windows no se actualiza al morir el padre
    /// y el número puede ser ya de otro; por eso solo se interpreta con [`padre_de`].
    pub padre: Option<u32>,
}

/// Los procesos en marcha con su línea de órdenes.
///
/// # Errors
/// Por qué no se pudieron enumerar (el sistema no dio la tabla de procesos, o el programa que la
/// da no respondió a tiempo, falló o dio una salida que no se entiende): quien pregunta lo dice, no
/// lo calla.
pub fn listar() -> Result<Vec<ProcesoConOrden>, String> {
    listar_sistema()
}

/// Qué le pasó a la orden del sistema que lista los procesos, en palabras.
#[cfg(all(unix, not(target_os = "linux")))]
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

/// Tope del listado de `ps`.
#[cfg(all(unix, not(target_os = "linux")))]
const TOPE_LISTADO: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(windows)]
fn listar_sistema() -> Result<Vec<ProcesoConOrden>, String> {
    Ok(super::sistema_windows::procesos()?
        .into_iter()
        .map(|p| ProcesoConOrden {
            proceso: Proceso {
                pid: p.pid,
                arranque: p.creacion,
            },
            argumentos: p
                .linea
                .as_deref()
                .map(argumentos_de_linea_windows)
                .unwrap_or_default(),
            linea: None,
            padre: Some(p.padre),
        })
        .collect())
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
            linea: None,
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
    Ok(procesos_de_ps(&r.stdout))
}

/// Una línea de `ps -o pid=,ppid=,command=`.
#[cfg(any(all(unix, not(target_os = "linux")), test))]
struct LineaPs<'a> {
    pid: u32,
    /// `None` si la columna no es un número.
    padre: Option<u32>,
    /// La línea de órdenes ENTERA, tal cual: todo lo que va tras las dos columnas fijas.
    orden: &'a str,
}

/// Analiza una línea de `ps`; `None` si no es la de un proceso (sin PID legible o sin columna del
/// padre). La orden se toma entera tras las columnas fijas y no trozo a trozo: partirla por blancos
/// y volver a unirla perdía los dobles espacios y los tabuladores de una ruta.
#[cfg(any(all(unix, not(target_os = "linux")), test))]
fn analizar_linea_ps(linea: &str) -> Option<LineaPs<'_>> {
    /// La primera columna de `texto` (tras los blancos de alineación) y lo que le sigue, sin los
    /// blancos que las separan.
    fn columna(texto: &str) -> Option<(&str, &str)> {
        let texto = texto.trim_start();
        let (col, resto) = texto.split_once(char::is_whitespace).unwrap_or((texto, ""));
        (!col.is_empty()).then(|| (col, resto.trim_start()))
    }
    let (pid, resto) = columna(linea)?;
    let (padre, orden) = columna(resto)?;
    Some(LineaPs {
        pid: pid.parse().ok()?,
        padre: padre.parse().ok(),
        orden,
    })
}

/// Los procesos de la salida de `ps`. `ps` no dice dónde acaba cada argumento, así que la orden se
/// parte por blancos (un argumento con espacios llega en varios trozos) y además se conserva
/// ENTERA en [`ProcesoConOrden::linea`]: quien busca una ruta con espacios (el relevo, para la 4.x
/// instalada en una carpeta con espacios) la reconoce sobre la línea, no sobre los trozos.
///
/// NOTA: macOS no está probado en un Mac real; la forma de la salida de `ps` es la documentada.
#[cfg(any(all(unix, not(target_os = "linux")), test))]
pub(crate) fn procesos_de_ps(salida: &str) -> Vec<ProcesoConOrden> {
    salida
        .lines()
        .filter_map(analizar_linea_ps)
        .map(|l| ProcesoConOrden {
            proceso: Proceso {
                pid: l.pid,
                arranque: None,
            },
            argumentos: l.orden.split_whitespace().map(str::to_string).collect(),
            linea: Some(l.orden.to_string()),
            padre: l.padre,
        })
        .collect()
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

    /// Hijo de [`el_listado_da_la_linea_de_un_hijo_con_espacios_comillas_y_no_ascii`]: solo se
    /// queda vivo (60 s como mucho, por si la prueba muere antes) para que lo listen.
    #[test]
    #[ignore = "hijo de las pruebas del listado"]
    fn hijo_dormido() {
        if super::super::pruebas_hijos::es_hijo() {
            std::thread::sleep(std::time::Duration::from_secs(60));
            std::process::exit(0);
        }
    }

    /// Un hijo propio lanzado con argumentos difíciles (espacios, comillas, barra final y letras no
    /// ASCII) sale en el listado con sus argumentos exactos, su padre (este proceso) y su arranque.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn el_listado_da_la_linea_de_un_hijo_con_espacios_comillas_y_no_ascii() {
        use super::super::pruebas_hijos::orden_de_hijo;
        let extra = [
            "con espacio",
            r#"comilla"dentro"#,
            r"carpeta con espacio\",
            "ñandú €",
        ];
        let c = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let mut hijo = orden_de_hijo("proceso::listado::pruebas::hijo_dormido", c.ruta())
            .args(extra)
            .spawn()
            .unwrap();
        let lista = listar();
        let real = super::super::vida::identificar(hijo.id());
        let _ = hijo.kill();
        let _ = hijo.wait();
        let lista = lista.expect("el listado de procesos debe funcionar");
        let visto = lista
            .iter()
            .find(|p| p.proceso.pid == hijo.id())
            .expect("el hijo está en el listado");
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            std::path::Path::new(&visto.argumentos[0]).file_name(),
            exe.file_name(),
            "{visto:?}"
        );
        let mut esperado = super::super::pruebas_hijos::argumentos_de_hijo(
            "proceso::listado::pruebas::hijo_dormido",
        )
        .to_vec();
        esperado.extend(extra.iter().map(|a| (*a).to_string()));
        assert_eq!(visto.argumentos[1..], esperado[..]);
        assert_eq!(visto.padre, Some(std::process::id()));
        let real = real.expect("el hijo vivía al listar");
        assert!(visto.proceso.arranque.is_some(), "{visto:?}");
        assert!(visto.proceso.coincide(real.arranque), "{visto:?} {real:?}");
    }

    /// Salida de `ps -axww -o pid=,ppid=,command=` de ejemplo: columnas alineadas con blancos y una
    /// orden con una ruta con espacios (dobles incluidos), una vacía, una con padre ilegible y una
    /// línea que no es de un proceso.
    const SALIDA_PS: &str = "    1     0 /sbin/launchd\n  \
        812   640 /usr/local/bin/node /Users/usuario/Mis  Apps/engram/src/server.js --stdio\n  \
        913     1 \n   \
        77 x\t/bin/zsh -l\n  basura\n";

    /// Tras las dos columnas fijas va la línea de órdenes ENTERA, con sus espacios tal cual.
    #[test]
    fn la_linea_de_ps_conserva_la_orden_entera_tras_las_columnas_fijas() {
        let lineas: Vec<LineaPs<'_>> = SALIDA_PS.lines().filter_map(analizar_linea_ps).collect();
        let esperado = [
            (1, Some(0), "/sbin/launchd"),
            (
                812,
                Some(640),
                "/usr/local/bin/node /Users/usuario/Mis  Apps/engram/src/server.js --stdio",
            ),
            (913, Some(1), ""),
            (77, None, "/bin/zsh -l"),
        ];
        let vistas: Vec<(u32, Option<u32>, &str)> =
            lineas.iter().map(|l| (l.pid, l.padre, l.orden)).collect();
        assert_eq!(vistas, esperado);
        let procesos = procesos_de_ps(SALIDA_PS);
        assert_eq!(procesos.len(), 4);
        assert_eq!(procesos[0].argumentos, a(&["/sbin/launchd"]));
        assert_eq!(
            procesos[0].proceso,
            Proceso {
                pid: 1,
                arranque: None
            }
        );
        assert_eq!(procesos[1].padre, Some(640));
        assert!(procesos[2].argumentos.is_empty());
    }

    /// Donde `ps` une los argumentos con espacios, el proceso conserva además la línea entera (con
    /// sus dobles espacios), para reconocer rutas con espacios que `argumentos` parte en trozos.
    #[test]
    fn el_proceso_de_ps_conserva_la_linea_entera() {
        let procesos = procesos_de_ps(SALIDA_PS);
        assert_eq!(
            procesos[1].linea.as_deref(),
            Some("/usr/local/bin/node /Users/usuario/Mis  Apps/engram/src/server.js --stdio")
        );
        assert_eq!(procesos[2].linea.as_deref(), Some(""));
    }

    fn con(pid: u32, arranque: Option<u64>, padre: Option<u32>) -> ProcesoConOrden {
        ProcesoConOrden {
            proceso: Proceso { pid, arranque },
            argumentos: Vec::new(),
            linea: None,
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
