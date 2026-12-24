//! Vectores del instalador de Rust: estado inicial, plan impreso y árbol de ficheros final.
//! Son el ORÁCULO ÚNICO del instalador (ver `tests/instalador/vectores.rs`).
//!
//! No lanza Node ni lo busca en el PATH. Cada vector se ejecuta en un banco aislado (directorio
//! personal, workspace y raíz temporales; entorno construido desde vacío).
//!
//! Los vectores llevan la plataforma en su ruta (`vectores-instalador/windows` o `unix`): las
//! órdenes de los hooks se escriben distinto en cada una. Para generar los de otra plataforma se
//! ejecuta en ella `ENGRAM_REGENERAR_VECTORES="<motivo>" cargo test -p engram --test
//! instalador_vectores regenerar_vectores -- --ignored`; mientras no existan, `vectores_del_instalador` lo
//! avisa a gritos y no comprueba nada en esa plataforma.
//!
//! DIFERENCIA DELIBERADA desde la 5.1.0: los `settings.json` que escribe el instalador llevan, en
//! `PreToolUse`, las herramientas de escritura y `mcp__engram__set_preference` unidas al matcher de los
//! reflejos y, en `PostToolUse`, `mcp__engram__get_preferences` (las guardas de las capas de
//! preferencias necesitan que Claude Code lance el hook para esas herramientas). Los vectores se
//! regeneraron con la herramienta de abajo y un motivo escrito, revisando que lo único que cambia en
//! cada fichero son esas líneas de `matcher`; no se regeneran con Node ni se parchean para que pasen.
//!
//! SEGUNDA DIFERENCIA DELIBERADA (fase 3 de las capas): el espejo de preferencias que escribe el
//! instalador lleva el preámbulo y la cabecera nuevos (capas bajo demanda y `set_preference` con
//! repaso; ya no se nombra `delete_preference`) y los punteros del arranque hablan de capas. Los
//! vectores se regeneraron otra vez con motivo escrito, revisando que lo único que cambia son esos
//! textos.
//!
//! DIFERENCIA DELIBERADA CON NODE (qué carga cada gancho): el diagnóstico que imprime el instalador dice
//! lo que se carga hoy en cada sesión (genoma, preferencias, gancho de turno y `SessionStart`). Los
//! vectores se regeneraron con motivo escrito, comprobando que lo único que cambia son esas frases y
//! el sello de cada salida.
//!
//! DIFERENCIA DELIBERADA CON NODE (qué skills se enlazan): las de la carpeta de trabajo ya no entran
//! en el plan ni en `~/.claude/skills`; en su lugar están las que lleva el ejecutable, materializadas
//! en la raíz, y la verificación del cierre enseña los enlaces a skills de proyectos. Los vectores se
//! regeneraron con motivo escrito, comprobando que solo cambia eso.
//!
//! DIFERENCIA DELIBERADA CON NODE (los pendientes): el matcher de `PostToolUse` lleva además `Bash` y
//! `PowerShell` (el gancho mira si la orden guardó un commit) y la frase de `SessionStart` ya no dice
//! que cargue los pendientes, que se dicen con el primer mensaje. Los vectores se regeneraron con
//! motivo escrito, comprobando que solo cambia eso y el sello de cada fichero.
//!
//! DIFERENCIA DELIBERADA CON NODE (la orden de limpia): el ejecutable lleva también `engram-limpia`,
//! que se materializa y se enlaza como las demás. Los vectores se regeneraron con motivo escrito,
//! comprobando que solo cambian esa carpeta, su enlace y la cuenta de skills.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;
mod instalador;

use instalador::banco::{Banco, Quien, NOMBRES_SIMPLES};
use instalador::casos;
use instalador::vectores::{cargar, carpeta, motivo_de_regeneracion, regenerar, Esperado};
use std::path::Path;

fn exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_engram"))
}

#[test]
fn vectores_del_instalador() {
    if !carpeta().is_dir() {
        eprintln!(
            "\n!!! SIN VECTORES DEL INSTALADOR PARA ESTA PLATAFORMA ({}) !!!\n    Genéralos en ella con ENGRAM_REGENERAR_VECTORES=\"<motivo>\" (ver la cabecera de este fichero).\n",
            carpeta().display()
        );
        return;
    }
    let banco = Banco::solo_rust("vectores", &NOMBRES_SIMPLES, exe());
    let (mut casos, mut fallos) = (0usize, Vec::new());
    for grupo in casos::nombres_de_grupos() {
        let vectores = cargar(grupo);
        assert!(
            !vectores.is_empty(),
            "el grupo de vectores {grupo} está vacío o no existe"
        );
        for v in vectores {
            casos += 1;
            let ahora = Esperado::de(&instalador::observar(&banco, Quien::Rust, &v.estado), exe());
            let dif = v.esperado.diferencias(&ahora);
            if !dif.is_empty() {
                fallos.push(format!(
                    "[{grupo}] {}:\n  {}",
                    v.estado.nombre,
                    dif.join("\n  ")
                ));
            }
        }
    }
    println!(
        "vectores del instalador: {casos} casos, {} fallos",
        fallos.len()
    );
    assert!(fallos.is_empty(), "{}", fallos.join("\n\n"));
}

/// Reescribe los vectores con lo que hace Rust ahora. No es una prueba: sin motivo escrito en
/// `ENGRAM_REGENERAR_VECTORES` no hace nada (salvaguarda contra regenerar «para que pase»).
/// Es una herramienta, no una comprobación: va con `#[ignore]` para no contar como aprobada en la
/// batería normal (sin la variable no comprobaría nada); se lanza con `-- --ignored`.
#[test]
#[ignore = "herramienta de regeneración: exige ENGRAM_REGENERAR_VECTORES y se lanza con --ignored"]
fn regenerar_vectores() {
    let Some(motivo) = motivo_de_regeneracion() else {
        return;
    };
    println!("REGENERANDO VECTORES DEL INSTALADOR. Motivo: {motivo}");
    regenerar(
        &Banco::solo_rust("vectores-regen", &NOMBRES_SIMPLES, exe()),
        exe(),
    );
}
