//! ¿Es esta orden de consola un `git commit`, y con qué mensaje? Lo necesitan la nota tras el commit y
//! el fin de turno, en Claude Code (Bash y PowerShell) y en Antigravity: la regla vive solo aquí.
//!
//! No es un intérprete de órdenes: reconoce las formas con las que un modelo escribe un commit
//! (`-m "…"`, documento incrustado de Bash, cadena de varias líneas de PowerShell). El mensaje que no
//! se ve en la orden (`-F fichero`, `--amend`) sale del resumen que imprime git, que también dice si no
//! llegó a guardarse ([`mensaje_guardado`]).
//!
//! Puerta pública: [`mensaje_de_commit`], [`mensaje_guardado`] y [`CONSOLAS`].

/// Herramientas de Claude Code que ejecutan órdenes de consola.
pub const CONSOLAS: [&str; 2] = ["Bash", "PowerShell"];

/// Opciones de git que llevan su valor en la palabra siguiente.
const OPCIONES_CON_VALOR: [&str; 4] = ["-C", "-c", "--git-dir", "--work-tree"];

/// Una palabra de la orden, ya sin comillas, y dónde empieza.
struct Palabra {
    texto: String,
    inicio: usize,
    /// Abre una orden nueva (va detrás de `;`, `&`, `|`, un salto de línea...).
    abre: bool,
}

/// Un texto de varias líneas incrustado en la orden.
struct Bloque {
    cuerpo: String,
    /// Dónde estaba, contado en la orden ya sin bloques.
    posicion: usize,
}

/// El mensaje del commit de `orden`: `None` si no guarda ninguno (o solo lo ensaya con `--dry-run`) y
/// vacío si lo guarda pero su mensaje no está en la orden.
pub fn mensaje_de_commit(orden: &str) -> Option<String> {
    if !orden.contains("commit") {
        return None;
    }
    let (limpia, bloques) = sin_bloques(orden);
    let palabras = palabras(&limpia);
    let donde = palabras.iter().enumerate().find_map(|(i, p)| {
        es_git(&p.texto)
            .then(|| sigue_commit(&palabras, i))
            .flatten()
    })?;
    let argumentos: Vec<&str> = palabras[donde + 1..]
        .iter()
        .take_while(|p| !p.abre)
        .map(|p| p.texto.as_str())
        .collect();
    if argumentos.contains(&"--dry-run") {
        return None;
    }
    let inicio = palabras[donde].inicio;
    let fin = palabras[donde + 1..]
        .iter()
        .find(|p| p.abre)
        .map_or(limpia.len(), |p| p.inicio);
    let en_linea = en_linea(&argumentos);
    let de_bloque = bloques
        .iter()
        .find(|b| (inicio..=fin).contains(&b.posicion))
        // Una cadena de varias líneas guardada antes en una variable.
        .or_else(|| {
            bloques
                .iter()
                .rfind(|b| b.posicion < inicio && en_linea.starts_with('$'))
        });
    let mensaje = de_bloque.map_or(en_linea, |b| b.cuerpo.clone());
    Some(mensaje.trim().to_string())
}

/// `git`, `git.exe` o una ruta que acaba en uno de los dos.
fn es_git(palabra: &str) -> bool {
    let nombre = palabra.rsplit(['/', '\\']).next().unwrap_or(palabra);
    nombre.eq_ignore_ascii_case("git") || nombre.eq_ignore_ascii_case("git.exe")
}

/// Posición de `commit` si es la orden de ese git, saltando sus opciones.
fn sigue_commit(palabras: &[Palabra], git: usize) -> Option<usize> {
    let mut i = git + 1;
    loop {
        let p = palabras.get(i).filter(|p| !p.abre)?;
        if p.texto == "commit" {
            return Some(i);
        }
        if !p.texto.starts_with('-') {
            return None;
        }
        i += if OPCIONES_CON_VALOR.contains(&p.texto.as_str()) {
            2
        } else {
            1
        };
    }
}

/// Los mensajes de `-m`, `-am`, `--message` y `--message=`, uno por línea.
fn en_linea(argumentos: &[&str]) -> String {
    let mut mensajes = Vec::new();
    let mut siguiente = false;
    for a in argumentos {
        if siguiente {
            mensajes.push(*a);
            siguiente = false;
        } else if let Some(m) = a.strip_prefix("--message=") {
            mensajes.push(m);
        } else {
            siguiente = *a == "--message"
                || a.strip_prefix('-').is_some_and(|letras| {
                    letras.ends_with('m') && letras.chars().all(|c| c.is_ascii_alphabetic())
                });
        }
    }
    mensajes.join("\n")
}

/// Separa las palabras respetando las comillas. Unas comillas sin cerrar llegan hasta el final.
fn palabras(orden: &str) -> Vec<Palabra> {
    let mut lista = Vec::new();
    let mut actual: Option<Palabra> = None;
    let mut comilla: Option<char> = None;
    let mut abre = true;
    let mut letras = orden.char_indices().peekable();
    while let Some((i, c)) = letras.next() {
        if comilla.is_none() {
            // Al final de una línea, la barra (Bash) y el acento grave (PowerShell) la unen con la siguiente.
            if matches!(c, '\\' | '`') && letras.next_if(|(_, s)| *s == '\n').is_some() {
                lista.extend(actual.take());
                continue;
            }
            let separa = matches!(c, ';' | '&' | '|' | '\n' | '(' | ')' | '{' | '}');
            if separa || c.is_whitespace() {
                lista.extend(actual.take());
                abre |= separa;
                continue;
            }
        }
        let palabra = actual.get_or_insert_with(|| Palabra {
            texto: String::new(),
            inicio: i,
            abre: std::mem::take(&mut abre),
        });
        match comilla {
            Some(q) if c == q => comilla = None,
            None if c == '"' || c == '\'' => comilla = Some(c),
            // Solo se deshace el escape de unas comillas: la barra de una ruta de Windows se queda.
            Some('"') if c == '\\' && letras.peek().is_some_and(|(_, s)| *s == '"') => {
                palabra.texto.extend(letras.next().map(|(_, s)| s));
            }
            _ => palabra.texto.push(c),
        }
    }
    lista.extend(actual);
    lista
}

/// La orden sin sus documentos incrustados (`<<EOF`) ni sus cadenas de varias líneas de PowerShell
/// (`@'…'@`), y el cuerpo de cada uno: dentro puede haber comillas sueltas o la palabra `commit`.
fn sin_bloques(orden: &str) -> (String, Vec<Bloque>) {
    let lineas: Vec<&str> = orden.lines().collect();
    let mut limpia = String::with_capacity(orden.len());
    let mut bloques = Vec::new();
    let mut i = 0;
    while let Some(linea) = lineas.get(i) {
        i += 1;
        let cierre = fin_de_documento(linea)
            .map(|fin| (fin.to_string(), linea.len()))
            .or_else(|| cadena_de_powershell(linea).map(|(fin, corte)| (fin.to_string(), corte)));
        let hasta = cierre.as_ref().and_then(|(fin, _)| {
            lineas[i..]
                .iter()
                .position(|l| cierra(l, fin))
                .map(|n| (i + n, fin.len()))
        });
        match (cierre, hasta) {
            (Some((_, corte)), Some((ultima, largo))) => {
                limpia.push_str(&linea[..corte]);
                bloques.push(Bloque {
                    cuerpo: lineas[i..ultima].join("\n"),
                    posicion: limpia.len(),
                });
                // Lo que sigue al cierre en su misma línea aún es parte de la orden.
                limpia.push_str(&lineas[ultima].trim_start()[largo..]);
                i = ultima + 1;
            }
            _ => limpia.push_str(linea),
        }
        limpia.push('\n');
    }
    (limpia, bloques)
}

/// La marca que cierra el documento incrustado que abre la línea, si abre uno.
fn fin_de_documento(linea: &str) -> Option<&str> {
    let tras = linea.split_once("<<")?.1;
    let tras = tras.strip_prefix('-').unwrap_or(tras).trim_start();
    let tras = tras.trim_start_matches(['\'', '"']);
    let largo = tras
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(tras.len());
    (largo > 0).then(|| &tras[..largo])
}

/// Si la línea acaba abriendo una cadena de PowerShell: cómo se cierra y dónde empieza.
fn cadena_de_powershell(linea: &str) -> Option<(&'static str, usize)> {
    let recta = linea.trim_end();
    [("@'", "'@"), ("@\"", "\"@")]
        .into_iter()
        .find(|(abre, _)| recta.ends_with(abre))
        .map(|(abre, cierra)| (cierra, recta.len() - abre.len()))
}

/// ¿Es `linea` la que cierra el bloque? La marca puede llevar detrás el resto de la orden (`EOF)"`).
fn cierra(linea: &str, fin: &str) -> bool {
    linea
        .trim_start()
        .strip_prefix(fin)
        .is_some_and(|resto| !resto.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

/// Lo que imprime git cuando no hay nada que guardar.
const NADA_QUE_GUARDAR: [&str; 3] = [
    "nothing to commit",
    "no changes added to commit",
    "nothing added to commit",
];

/// El mensaje del commit una vez vista la `salida` de su orden: `None` si consta que no se guardó o si
/// el mensaje no estaba en la orden (`de_la_orden` vacío) ni sale en ella.
///
/// El código de salida no basta: en `git commit …; git status` manda el de la última orden. Y no se
/// exige el resumen de git, porque `-q` o `| tail -1` lo quitan: solo cuenta en contra una señal de que
/// falló.
pub fn mensaje_guardado(de_la_orden: String, salida: &str) -> Option<String> {
    let asunto = asunto_en_la_salida(salida);
    if asunto.is_none() && no_se_guardo(salida) {
        return None;
    }
    if de_la_orden.is_empty() {
        return asunto.map(str::to_owned);
    }
    Some(de_la_orden)
}

fn no_se_guardo(salida: &str) -> bool {
    NADA_QUE_GUARDAR.iter().any(|s| salida.contains(s))
        || salida.lines().any(|l| {
            let l = l.trim_start();
            l.starts_with("fatal:") || l.starts_with("error:")
        })
}

/// El asunto del commit en lo que imprime git al guardarlo: `[rama 1a2b3c4] Asunto`.
fn asunto_en_la_salida(salida: &str) -> Option<&str> {
    salida.lines().find_map(|l| {
        let (cabecera, asunto) = l.strip_prefix('[')?.split_once("] ")?;
        let sha = cabecera.rsplit(' ').next()?;
        let es_sha = sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit());
        (es_sha && !asunto.trim().is_empty()).then(|| asunto.trim())
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn mensaje(orden: &str) -> Option<String> {
        mensaje_de_commit(orden)
    }

    #[test]
    fn las_formas_de_escribir_un_commit() {
        let casos = [
            (r#"git commit -m "Arregla el pie""#, "Arregla el pie"),
            ("git commit -m 'Arregla el pie'", "Arregla el pie"),
            (r#"git add a.rs && git commit -am "Uno""#, "Uno"),
            (r#"git commit -m "Uno" -m "Dos""#, "Uno\nDos"),
            (r#"git commit --message="Uno y dos""#, "Uno y dos"),
            (r#"git -C "C:\mi web" commit -m "Uno""#, "Uno"),
            (r#"cd web; git -c user.name=x commit -q -m "Uno""#, "Uno"),
            (r#"git commit -m "Dice \"hola\"""#, "Dice \"hola\""),
            (
                "git commit -m \"$(cat <<'EOF'\nTítulo\n\nCuerpo con \"comillas\" y l'altra\nEOF\n)\" && git log",
                "Título\n\nCuerpo con \"comillas\" y l'altra",
            ),
            (
                "git commit -F - <<EOF\nTítulo\nEOF\ngit status",
                "Título",
            ),
            ("git commit -m @'\nTítulo\n\nCuerpo\n'@", "Título\n\nCuerpo"),
            ("$m = @\"\nTítulo\n\"@\ngit commit -m $m", "Título"),
            (
                "git commit -m 'Uno'\ncat > a.md <<EOF\nOtra cosa\nEOF",
                "Uno",
            ),
            ("& 'C:\\Program Files\\Git\\bin\\git.exe' commit -m 'Uno'", "Uno"),
            ("if ($?) { git commit -m 'Uno' }", "Uno"),
            ("git -C repo \\\n  commit -m \"Uno\"", "Uno"),
            ("git -C repo `\r\n  commit `\r\n  -m 'Uno'", "Uno"),
            ("git commit -a \\\n -F - <<EOF\nTítulo\nEOF", "Título"),
        ];
        for (orden, esperado) in casos {
            assert_eq!(mensaje(orden).as_deref(), Some(esperado), "{orden}");
        }
    }

    #[test]
    fn un_commit_cuyo_mensaje_no_se_ve_es_un_commit() {
        for orden in [
            "git commit --amend --no-edit",
            "git commit -F msg.txt",
            "git commit",
        ] {
            assert_eq!(mensaje(orden).as_deref(), Some(""), "{orden}");
        }
    }

    #[test]
    fn lo_que_nombra_un_commit_sin_guardarlo_no_cuenta() {
        for orden in [
            "git log --grep commit",
            "git show commit",
            r#"echo "git commit -m x""#,
            r#"rg "git commit" src"#,
            "git commit --dry-run -m 'Uno'",
            "git commit-tree abc",
            "git log\ncommit",
            "cat > guia.md <<'EOF'\ngit commit -m \"x\"\nEOF",
            "ls",
        ] {
            assert_eq!(mensaje(orden), None, "{orden}");
        }
    }

    #[test]
    fn el_asunto_sale_de_lo_que_imprime_git() {
        let salida = "warning: LF\n[entrega-5.2.0 1a2b3c4] Arregla el pie\n 1 file changed";
        assert_eq!(asunto_en_la_salida(salida), Some("Arregla el pie"));
        let raiz = "[master (root-commit) 1a2b3c4d] Primero";
        assert_eq!(asunto_en_la_salida(raiz), Some("Primero"));
        for otra in [
            "",
            "[1] algo",
            "[master] texto",
            "[INFO abcdefg] no",
            "[a 1234567] ",
        ] {
            assert_eq!(asunto_en_la_salida(otra), None, "{otra}");
        }
    }

    #[test]
    fn un_commit_que_git_dice_que_no_guardo_no_cuenta() {
        let con = |salida: &str| mensaje_guardado("Uno".into(), salida);
        for salida in [
            "On branch master\nnothing to commit, working tree clean",
            "Changes not staged for commit:\n\nno changes added to commit (use \"git add\")",
            "nothing added to commit but untracked files present",
            "fatal: not a git repository",
            "error: pathspec 'x' did not match\nOn branch master",
        ] {
            assert_eq!(con(salida), None, "{salida}");
        }
        for salida in [
            "",
            " 1 file changed, 2 insertions(+)",
            "corrige el error: era otro",
            // El `git status` de detrás no desmiente un commit que sí consta.
            "[master 1a2b3c4] Uno\n 1 file changed\nnothing to commit, working tree clean",
        ] {
            assert_eq!(con(salida).as_deref(), Some("Uno"), "{salida}");
        }
        let sin_mensaje = |salida: &str| mensaje_guardado(String::new(), salida);
        assert_eq!(sin_mensaje("[master 1a2b3c4] Dos").as_deref(), Some("Dos"));
        assert_eq!(sin_mensaje(""), None);
    }

    #[test]
    fn una_orden_rota_no_se_atasca() {
        for orden in [
            "git commit -m \"sin cerrar",
            "git commit -m",
            "<<",
            "git commit <<EOF\nx",
        ] {
            let _ = mensaje(orden);
        }
        assert_eq!(
            mensaje("git commit -m \"sin cerrar").as_deref(),
            Some("sin cerrar")
        );
    }
}
