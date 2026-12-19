//! Acciones sobre los ficheros markdown de reglas: `CLAUDE.md` del workspace, `AGENTS.md`,
//! `GEMINI.md` global de Antigravity, `CLAUDE.md` global (el `@import` del espejo) y la purga del
//! fósil `.agents/rules/engram.md`.
//!
//! DECISIÓN de la mesa de paridad de Antigravity (31-10-2026), que gobierna el `AGENTS.md`:
//! el instalador escribía el MISMO bloque PULL en el `AGENTS.md` del workspace (siempre) y en
//! `~/.gemini/GEMINI.md` (si hay Antigravity). Antigravity carga los dos, así que su agente veía
//! los reflejos DOS veces; y Claude Code no lee `AGENTS.md`. Con la semilla global escrita, el
//! bloque del workspace solo se escribe si hay OTRO lector de `AGENTS.md` que el detector sepa
//! afirmar o si el usuario lo pide, y si ya no procede se RETIRA en la reinstalación (el arreglo
//! lo hereda cualquiera que reinstale). Antipatrón que evita: sembrar «por si acaso» la misma
//! instrucción en dos ficheros que lee el mismo cliente.
//!
//! La desinstalación ([`planificar_retirada`]) deshace cada una con el mismo reconocimiento que las
//! hace: el bloque entre marcadores y la plantilla exacta; lo que no se reconoce no se borra.
//!
//! Puerta pública: las funciones `planificar_*` y `aplicar_*` de cada acción.
//!
//! D-702: desinstalar devuelve al usuario su `.claude/CLAUDE.md` original (la copia que dejó la
//! instalación) en vez de borrar el generado y dejar la copia huérfana.

use super::accion::{Accion, Efecto, Tipo};
use super::bloques::{
    bloque_claude_global, es_claude_md_de_engram, es_claude_md_generado, generar_agents_md,
    generar_claude_md, retirar_bloque, tiene_bloque_sle, upsert_bloque,
};
use super::contexto::Contexto;
use super::deteccion::Deteccion;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{nombre_base, norm_path};
use super::respaldo::{escribir_texto, leer_texto, leer_texto_laxo, original_del_usuario};
use crate::bloque_semilla::marcadores;
use crate::compat_js::recortar_js;
use crate::lectura_acotada::TOPE_FICHERO_DE_USUARIO;
use std::collections::HashSet;
use std::path::Path;

/// Título común de las acciones sobre el `AGENTS.md` del workspace.
const TITULO_AGENTS_MD: &str = "AGENTS.md (carril PULL agnóstico)";

/// Por qué no se escribe el bloque cuando no procede (va en la descripción del plan).
const MOTIVO_SIN_AGENTS_MD: &str = "Antigravity ya recibe estas reglas por ~/.gemini/GEMINI.md y no se detecta otro lector de AGENTS.md (para forzarlo: --agents-md o ENGRAM_AGENTS_MD=1)";

fn existe(ruta: &str) -> bool {
    Path::new(ruta).exists()
}

/// ¿Escribe el instalador la semilla PULL GLOBAL de Antigravity (`~/.gemini/GEMINI.md`)?
///
/// Gate ÚNICO que comparten esa acción y la decisión sobre el `AGENTS.md` del workspace: con dos
/// condiciones escritas por separado, una divergencia volvería a sembrar el doble o, peor, a no
/// sembrar ninguno. Se exige `~/.gemini` o tooling de Antigravity para no crear un directorio de
/// Gemini a quien no lo usa.
pub fn escribe_semilla_global(entorno: &Entorno, deteccion: &Deteccion) -> bool {
    existe(&entorno.unir(&[&entorno.home, ".gemini"])) || deteccion.antigravity_instalado
}

/// ¿Procede el bloque SLE en el `AGENTS.md` del workspace? Sin semilla global, siempre; con ella,
/// solo si el usuario lo fuerza o si el cliente detectado lee `AGENTS.md` (el instalador no adivina
/// lectores que el detector no sabe afirmar).
pub fn procede_bloque_agents_md(semilla_global: bool, deteccion: &Deteccion, forzar: bool) -> bool {
    !semilla_global || forzar || deteccion.lee_agents_md
}

/// Ruta de las reglas globales que el usuario escribe a mano para Antigravity
/// (`~/.gemini/config/AGENTS.md`): NO son de Engram y el instalador jamás escribe ni borra ahí.
pub fn ruta_reglas_propias_antigravity(entorno: &Entorno) -> String {
    entorno.unir(&[&entorno.home, ".gemini", "config", "AGENTS.md"])
}

/// `CLAUDE.md` del workspace: se reescribe ENTERO con su plantilla (sin marcadores), con copia
/// previa. La plantilla depende de `puede_empujar` del cliente DETECTADO, no del cableado real:
/// ejecutado desde una terminal normal con Claude Code instalado se escribe la versión PULL aunque
/// los hooks se cableen (rareza de Node conservada a propósito).
pub fn planificar_claude_md(
    entorno: &Entorno,
    workspace: &str,
    deteccion: &Deteccion,
    topics: &str,
) -> Accion {
    let ruta = entorno.unir(&[workspace, ".claude", "CLAUDE.md"]);
    let ya_existe = existe(&ruta);
    Accion {
        titulo: ".claude/CLAUDE.md".to_string(),
        efecto: Efecto::ClaudeMd {
            ruta: ruta.clone(),
            puede_empujar: deteccion.puede_empujar,
            topics: topics.to_string(),
        },
        ruta,
        tipo: if ya_existe {
            Tipo::Fusionar
        } else {
            Tipo::Crear
        },
        descripcion: if ya_existe {
            "YA EXISTE → se reescribe con el template (con copia .bak solo si el contenido cambia)"
                .to_string()
        } else {
            "crear con topics + estrategia del cliente".to_string()
        },
    }
}

/// Aplica la reescritura del `CLAUDE.md` del workspace.
///
/// # Errors
///
/// [`ErrorInstalador`] si falla la lectura, la copia previa o la escritura del fichero, o no se
/// puede componer su contenido.
pub fn aplicar_claude_md(
    cx: &mut Contexto,
    ruta: &str,
    puede_empujar: bool,
    topics: &str,
) -> Result<(), ErrorInstalador> {
    escribir_texto(cx.entorno, ruta, &generar_claude_md(puede_empujar, topics))
}

/// Acción del `AGENTS.md` del workspace según proceda o no el bloque SLE: escribirlo (fusión por
/// bloque), retirarlo (solo el bloque; borrar el fichero si no queda nada más) u omitirlo.
pub fn planificar_agents_md(ruta: &str, topics: &str, procede: bool) -> Accion {
    let ya_existe = existe(ruta);
    let actual = if ya_existe {
        leer_texto_laxo(ruta)
    } else {
        String::new()
    };
    let accion = |tipo: Tipo, descripcion: String, efecto: Efecto| Accion {
        titulo: TITULO_AGENTS_MD.to_string(),
        ruta: ruta.to_string(),
        tipo,
        descripcion,
        efecto,
    };
    if procede {
        let descripcion = if !ya_existe {
            "crear con los behavioral hooks de SLE (lo leen Cursor/Windsurf/Gemini-nativo/Cline)"
        } else if tiene_bloque_sle(&actual) {
            "actualizar SOLO el bloque SLE delimitado (preserva tu contenido)"
        } else {
            "anexar el bloque SLE al final (preserva tu contenido)"
        };
        return accion(
            if ya_existe {
                Tipo::Fusionar
            } else {
                Tipo::Crear
            },
            descripcion.to_string(),
            Efecto::BloqueReglas {
                ruta: ruta.to_string(),
                topics: topics.to_string(),
            },
        );
    }
    if !tiene_bloque_sle(&actual) {
        let prefijo = if ya_existe {
            "no se añade el bloque SLE: "
        } else {
            "no se genera: "
        };
        return accion(
            Tipo::Omitir,
            format!("{prefijo}{MOTIVO_SIN_AGENTS_MD}"),
            Efecto::Ninguno,
        );
    }
    // Si retirar el bloque falla (marcadores ilegibles) se presenta como fusión: el error
    // saldría igual al aplicar.
    let queda_vacio = retirar_bloque(&actual).is_ok_and(|r| recortar_js(&r).is_empty());
    let (tipo, texto) = if queda_vacio {
        (
            Tipo::Borrar,
            "borrar: solo contenía el bloque SLE que ya no procede — ",
        )
    } else {
        (
            Tipo::Fusionar,
            "retirar SOLO el bloque SLE (preserva tu contenido) — ",
        )
    };
    accion(
        tipo,
        format!("{texto}{MOTIVO_SIN_AGENTS_MD}"),
        Efecto::RetirarBloque {
            ruta: ruta.to_string(),
        },
    )
}

/// Aplica la escritura del bloque SLE (`AGENTS.md` o `GEMINI.md`): parte de lo que hay en disco
/// AHORA, no de lo que había al planificar.
///
/// # Errors
///
/// [`ErrorInstalador`] si no se puede componer el bloque, el fichero existente no es UTF-8, o falla
/// la copia previa o la escritura.
pub fn aplicar_bloque_reglas(
    cx: &mut Contexto,
    ruta: &str,
    topics: &str,
) -> Result<(), ErrorInstalador> {
    let existente = leer_texto(ruta)?.unwrap_or_default();
    let cuerpo = generar_agents_md(&cx.entorno.raiz, topics)?;
    escribir_texto(cx.entorno, ruta, &upsert_bloque(&existente, &cuerpo)?)
}

/// Aplica la retirada del bloque SLE del `AGENTS.md`.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero no es UTF-8, no se puede leer, o falla la escritura o el
/// borrado.
pub fn aplicar_retirar_bloque(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let resto = retirar_bloque(&leer_texto(ruta)?.unwrap_or_default())?;
    if recortar_js(&resto).is_empty() {
        // Sin copia a propósito: todo lo que había lo generó el instalador y se regenera con el
        // opt-in; un `.bak` quedaría para siempre junto a un fichero que ya no existe (la
        // retención conserva las dos últimas copias, no las retira).
        return aplicar_borrar(ruta);
    }
    // Queda contenido del usuario: escritura segura con copia y retención.
    escribir_texto(cx.entorno, ruta, &resto)
}

/// Purga del fósil `.agents/rules/engram.md`: fue una copia A MANO del ADN (v1.0, carril PULL
/// anterior al compositor) que derivaba; el ADN solo vive en `recursos/adn.json` y entra dinámico
/// (hook PUSH) o generado (`AGENTS.md`). Ese fichero rancio solo corrompe el ADN que se inyecta
/// después. Se retira de la instalación y del workspace si existe; no toca el resto de `.agents/`.
pub fn planificar_fosiles(entorno: &Entorno, workspace: &str) -> Vec<Accion> {
    let mut vistas = HashSet::new();
    let mut acciones = Vec::new();
    for base in [entorno.raiz.as_str(), workspace] {
        let fosil = entorno.unir(&[base, ".agents", "rules", "engram.md"]);
        if !existe(&fosil) || !vistas.insert(norm_path(&fosil)) {
            continue;
        }
        acciones.push(Accion {
            titulo: "Purga fósil .agents/rules/engram.md".to_string(),
            efecto: Efecto::Borrar { ruta: fosil.clone() },
            ruta: fosil,
            tipo: Tipo::Borrar,
            descripcion: "retirar la copia stale del ADN (v1.0); hoy el ADN es PULL/PUSH dinámico (fuente única recursos/adn.json)".to_string(),
        });
    }
    acciones
}

/// Aplica el borrado de un fichero residual (sin copia). ÚNICO dueño del borrado de un fichero
/// suelto del instalador: `Efecto::Borrar` y la retirada del bloque del `AGENTS.md` pasan por aquí.
///
/// Causa raíz (M8-01): antes el resultado se tiraba (`let _ =`) y el flujo imprimía el tic de éxito
/// y «Desinstalación completada» aunque un permiso, un bloqueo o un fichero de solo lectura
/// hubieran dejado el `.env` (con sus claves) en disco tras un `--borrar-datos`. Que el fichero ya
/// no esté (`NotFound`) es el objetivo cumplido, no un error; cualquier otro fallo se propaga.
///
/// # Errors
/// [`ErrorInstalador::Io`] si el borrado falla por algo distinto de que el fichero ya no exista.
pub fn aplicar_borrar(ruta: &str) -> Result<(), ErrorInstalador> {
    match std::fs::remove_file(ruta) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ErrorInstalador::io(ruta, e)),
        _ => Ok(()),
    }
}

/// `~/.gemini/GEMINI.md`: las reglas globales de Antigravity, con el MISMO cuerpo que el
/// `AGENTS.md` (DRY) pero en la configuración GLOBAL para que apliquen a cualquier workspace.
/// Hoy es el respaldo PULL del carril PUSH de `hooks.json` (cubre al Gemini nativo y a cualquier
/// superficie que no ejecute hooks).
pub fn planificar_gemini(entorno: &Entorno, topics: &str) -> Accion {
    let ruta = entorno.unir(&[&entorno.home, ".gemini", "GEMINI.md"]);
    let ya_existe = existe(&ruta);
    let marca = marcadores()
        .map(|m| m.prefijo_apertura.clone())
        .unwrap_or_default();
    // `includes` y no la regexp: así se decidía en Node (equivalente para un prefijo literal).
    let tiene_bloque = ya_existe && leer_texto_laxo(&ruta).contains(&marca);
    Accion {
        titulo: "GEMINI.md de Antigravity (~/.gemini · carril PULL)".to_string(),
        efecto: Efecto::BloqueReglas {
            ruta: ruta.clone(),
            topics: topics.to_string(),
        },
        ruta,
        tipo: if ya_existe { Tipo::Fusionar } else { Tipo::Crear },
        descripcion: if !ya_existe {
            "crear las user rules globales de Antigravity con los behavioral hooks de SLE (Bootloader)"
        } else if tiene_bloque {
            "actualizar SOLO el bloque SLE delimitado (preserva tu contenido)"
        } else {
            "anexar el bloque SLE al final (preserva tu contenido)"
        }
        .to_string(),
    }
}

/// `~/.claude/CLAUDE.md` GLOBAL: bloque SLE con el `@import` del espejo de preferencias. Con él el
/// arranque de Claude Code queda SIN llamadas a herramientas. La 1.ª sesión pide aprobar el import
/// (diálogo del cliente, una vez).
pub fn planificar_claude_global(entorno: &Entorno) -> Accion {
    let ruta = entorno.unir(&[&entorno.home, ".claude", "CLAUDE.md"]);
    let ya_existe = existe(&ruta);
    let marca = marcadores()
        .map(|m| m.prefijo_apertura.clone())
        .unwrap_or_default();
    let tiene_bloque = ya_existe && leer_texto_laxo(&ruta).contains(&marca);
    Accion {
        titulo: "CLAUDE.md GLOBAL (~/.claude · @import del espejo)".to_string(),
        efecto: Efecto::BloqueClaudeGlobal { ruta: ruta.clone() },
        ruta,
        tipo: if ya_existe {
            Tipo::Fusionar
        } else {
            Tipo::Crear
        },
        descripcion: if !ya_existe {
            "crear con el bloque SLE que importa el espejo de preferencias"
        } else if tiene_bloque {
            "actualizar SOLO el bloque SLE delimitado (preserva tu contenido)"
        } else {
            "anexar el bloque SLE con el @import al final (preserva tu contenido)"
        }
        .to_string(),
    }
}

/// Aplica el bloque del `CLAUDE.md` global.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existente no es UTF-8, o falla la copia previa o la escritura.
pub fn aplicar_claude_global(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let existente = leer_texto(ruta)?.unwrap_or_default();
    escribir_texto(
        cx.entorno,
        ruta,
        &upsert_bloque(&existente, &bloque_claude_global())?,
    )
}

/// Planifica la retirada del bloque de Engram de un markdown que comparte con el usuario
/// (`AGENTS.md`, `GEMINI.md`, `CLAUDE.md` global): solo lo que hay entre nuestros marcadores, el
/// resto del fichero queda tal cual. Un bloque a medias (apertura sin cierre) no se puede delimitar:
/// sale como «revisar a mano».
fn planificar_retirada_de_bloque(titulo: &str, ruta: &str) -> Option<Accion> {
    if !existe(ruta) {
        return None;
    }
    let actual = leer_texto_laxo(ruta);
    if !tiene_bloque_sle(&actual) {
        let marca = marcadores()
            .map(|m| m.prefijo_apertura.clone())
            .unwrap_or_default();
        return (!marca.is_empty() && actual.contains(&marca)).then(|| {
            Accion::manual(
                titulo,
                ruta,
                "hay una apertura del bloque de engram sin su cierre: no se puede delimitar lo nuestro; retira a mano lo que generó el instalador",
            )
        });
    }
    let (tipo, descripcion) = match retirar_bloque(&actual) {
        Ok(resto) if recortar_js(&resto).is_empty() => (
            Tipo::Borrar,
            "borrar el fichero: solo contenía el bloque de engram",
        ),
        _ => (
            Tipo::Retirar,
            "quitar SOLO el bloque delimitado de engram (preserva tu contenido; copia previa a .bak-<fecha>)",
        ),
    };
    Some(Accion {
        titulo: titulo.to_string(),
        ruta: ruta.to_string(),
        tipo,
        descripcion: descripcion.to_string(),
        efecto: Efecto::RetirarBloque {
            ruta: ruta.to_string(),
        },
    })
}

/// Planifica la retirada del `.claude/CLAUDE.md` del workspace. El instalador lo reescribe ENTERO
/// con su plantilla (sin marcadores) dejando antes una copia `.bak-<fecha>` del fichero del usuario
/// (D-702), así que:
/// - idéntico a la plantilla y con un original del usuario en las copias
///   ([`original_del_usuario`]): se RESTAURA ese original byte a byte y se retira la copia ya
///   consumida;
/// - idéntico a la plantilla y sin original: se borra (no había nada del usuario que devolver);
/// - editado o de otro origen: no se pisa, «revisar a mano», nombrando la copia con su original si
///   existe.
///
/// El plan dice exactamente lo que hará [`aplicar_restaurar_claude_md`]: la copia elegida viaja en
/// el efecto, no se vuelve a decidir al aplicar.
fn planificar_retirada_de_claude_md(entorno: &Entorno, ruta: &str) -> Option<Accion> {
    if !existe(ruta) {
        return None;
    }
    let titulo = ".claude/CLAUDE.md";
    let original = original_del_usuario(entorno, ruta, es_claude_md_de_engram);
    let es_generado = es_claude_md_generado(&leer_texto_laxo(ruta));
    Some(match (es_generado, original) {
        (true, Some(respaldo)) => Accion {
            titulo: titulo.to_string(),
            ruta: ruta.to_string(),
            tipo: Tipo::Retirar,
            descripcion: format!(
                "restaurar tu CLAUDE.md original desde {} (idéntico byte a byte) y retirar esa copia; el generado por el instalador se descarta",
                nombre_base(entorno.plataforma, &respaldo)
            ),
            efecto: Efecto::RestaurarClaudeMd {
                ruta: ruta.to_string(),
                respaldo,
            },
        },
        (true, None) => Accion {
            titulo: titulo.to_string(),
            ruta: ruta.to_string(),
            tipo: Tipo::Borrar,
            descripcion: "borrar el CLAUDE.md que generó el instalador (idéntico a su plantilla; no hay copia de ningún fichero tuyo que restaurar)".to_string(),
            efecto: Efecto::Borrar {
                ruta: ruta.to_string(),
            },
        },
        (false, original) => {
            let donde = original.map_or(String::new(), |r| {
                format!(
                    "; tu original está en la copia {}: recupéralo a mano",
                    nombre_base(entorno.plataforma, &r)
                )
            });
            Accion::manual(
                titulo,
                ruta,
                &format!("no es idéntico a la plantilla que genera el instalador (editado o de otro origen): no se borra ni se pisa{donde}"),
            )
        }
    })
}

/// Aplica la restauración del `CLAUDE.md` original del usuario desde `respaldo` y retira esa copia.
///
/// Parte de lo que hay en disco AHORA: si el fichero actual ya no es la plantilla intacta (alguien
/// lo editó entre el plan y la aplicación) no se pisa. Se copian los BYTES de la copia (no se pasa
/// por texto) para devolver el original exacto, y la copia solo se borra tras escribir con éxito.
///
/// # Errors
///
/// [`ErrorInstalador::Estructura`] si el fichero actual ya no es la plantilla intacta;
/// [`ErrorInstalador`] de E/S si falla la lectura de la copia, la escritura o su borrado.
pub fn aplicar_restaurar_claude_md(ruta: &str, respaldo: &str) -> Result<(), ErrorInstalador> {
    if !es_claude_md_generado(&leer_texto(ruta)?.unwrap_or_default()) {
        return Err(ErrorInstalador::Estructura {
            ruta: ruta.to_string(),
            detalle:
                "ya no es la plantilla del instalador (se editó): no se restaura el original encima"
                    .to_string(),
        });
    }
    let original = crate::lectura_acotada::leer_acotado(respaldo, TOPE_FICHERO_DE_USUARIO)
        .map_err(|e| ErrorInstalador::io(respaldo, e))?;
    crate::escritura_atomica::escribir(Path::new(ruta), &original)
        .map_err(|e| ErrorInstalador::io(ruta, e))?;
    // Ya restaurado: si la copia no se puede borrar se dice, en vez de dejarla huérfana sin aviso.
    aplicar_borrar(respaldo)
}

/// Planifica la desinstalación de los ficheros markdown: el bloque del `AGENTS.md` del workspace
/// (salvo que sea el de reglas propias de Antigravity, que el instalador no toca), el de
/// `~/.gemini/GEMINI.md`, el `@import` del `~/.claude/CLAUDE.md` global y el `.claude/CLAUDE.md`
/// generado del workspace.
pub fn planificar_retirada(entorno: &Entorno, workspace: &str) -> Vec<Accion> {
    let mut acciones = Vec::new();
    let agents_md = entorno.unir(&[workspace, "AGENTS.md"]);
    if norm_path(&agents_md) != norm_path(&ruta_reglas_propias_antigravity(entorno)) {
        acciones.extend(planificar_retirada_de_bloque(TITULO_AGENTS_MD, &agents_md));
    }
    acciones.extend(planificar_retirada_de_bloque(
        "GEMINI.md de Antigravity (~/.gemini)",
        &entorno.unir(&[&entorno.home, ".gemini", "GEMINI.md"]),
    ));
    let global = entorno.unir(&[&entorno.home, ".claude", "CLAUDE.md"]);
    acciones.extend(planificar_retirada_de_bloque(
        "CLAUDE.md GLOBAL (~/.claude · @import del espejo)",
        &global,
    ));
    acciones.extend(retirada_de_claude_md_de(entorno, workspace));
    acciones
}

/// El `.claude/CLAUDE.md` generado de `carpeta`, salvo que sea el global (con la carpeta en `~` ese
/// fichero y el global son el mismo: ahí solo manda el bloque).
fn retirada_de_claude_md_de(entorno: &Entorno, carpeta: &str) -> Option<Accion> {
    let global = entorno.unir(&[&entorno.home, ".claude", "CLAUDE.md"]);
    let de_la_carpeta = entorno.unir(&[carpeta, ".claude", "CLAUDE.md"]);
    if norm_path(&de_la_carpeta) == norm_path(&global) {
        return None;
    }
    planificar_retirada_de_claude_md(entorno, &de_la_carpeta)
}

/// Lo que la instalación pudo dejar en OTRA carpeta que hizo de workspace (la propia raíz, en la
/// instalación que lanza el relevo): el bloque de su `AGENTS.md` y su `.claude/CLAUDE.md` generado.
/// Sin lo global, que ya retira [`planificar_retirada`].
pub fn planificar_retirada_de_carpeta(entorno: &Entorno, carpeta: &str) -> Vec<Accion> {
    let agents_md = entorno.unir(&[carpeta, "AGENTS.md"]);
    let mut acciones = Vec::new();
    if norm_path(&agents_md) != norm_path(&ruta_reglas_propias_antigravity(entorno)) {
        acciones.extend(planificar_retirada_de_bloque(TITULO_AGENTS_MD, &agents_md));
    }
    acciones.extend(retirada_de_claude_md_de(entorno, carpeta));
    acciones
}

#[cfg(test)]
mod pruebas_retirada {
    use super::*;
    use crate::instalador::bloques::generar_claude_md;
    use crate::instalador::respaldo::respaldos_de;

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-md-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn el_bloque_se_retira_o_se_borra_el_fichero_y_uno_a_medias_se_enseña() {
        let d = carpeta("bloque");
        let ruta = |n: &str| d.join(n).to_string_lossy().into_owned();
        let con = upsert_bloque("# mío\n", "X").unwrap();
        std::fs::write(d.join("a.md"), &con).unwrap();
        let a = planificar_retirada_de_bloque("t", &ruta("a.md")).unwrap();
        assert_eq!(a.tipo, Tipo::Retirar);
        std::fs::write(d.join("b.md"), upsert_bloque("", "X").unwrap()).unwrap();
        assert_eq!(
            planificar_retirada_de_bloque("t", &ruta("b.md"))
                .unwrap()
                .tipo,
            Tipo::Borrar
        );
        // Apertura sin cierre: no se sabe dónde acaba lo nuestro.
        let marca = marcadores().unwrap().prefijo_apertura.clone();
        std::fs::write(d.join("c.md"), format!("hola\n{marca}\nrestos")).unwrap();
        assert_eq!(
            planificar_retirada_de_bloque("t", &ruta("c.md"))
                .unwrap()
                .tipo,
            Tipo::Manual
        );
        // Sin bloque, o sin fichero: nada.
        std::fs::write(d.join("d.md"), "solo mío\n").unwrap();
        assert!(planificar_retirada_de_bloque("t", &ruta("d.md")).is_none());
        assert!(planificar_retirada_de_bloque("t", &ruta("no.md")).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Entorno de pruebas con reloj escalonado (cada copia `.bak-*` con marca distinta) y `home`
    /// aparte del workspace `ws`.
    fn entorno(base: &std::path::Path) -> Entorno {
        let s = |p: &str| base.join(p).to_string_lossy().into_owned();
        Entorno {
            plataforma: crate::tuberia::Plataforma::actual(),
            home: s("home"),
            cwd: s("ws"),
            cwd_origen: s("ws"),
            raiz: s("raiz"),
            variables: Default::default(),
            reloj: crate::instalador::entorno::Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        }
    }

    #[test]
    fn un_borrado_que_falla_es_error_y_no_imprime_exito_pero_lo_ausente_es_exito() {
        use crate::instalador::accion::{Accion, Plan};
        use crate::instalador::aplicar::aplicar_plan;
        let d = carpeta("borrado-falla");
        let e = entorno(&d);
        // Un directorio no se puede borrar con `remove_file` (error que NO es `NotFound`): hace de
        // permiso denegado o bloqueo sin depender del sistema operativo.
        let atascado = d.join("atascado");
        std::fs::create_dir_all(&atascado).unwrap();
        let atascado = atascado.to_string_lossy().into_owned();
        let ausente = d.join("ausente.md").to_string_lossy().into_owned();
        assert!(matches!(
            aplicar_borrar(&atascado),
            Err(ErrorInstalador::Io { .. })
        ));
        assert!(
            aplicar_borrar(&ausente).is_ok(),
            "lo ya ausente es el objetivo cumplido"
        );

        let accion = |titulo: &str, ruta: &str| Accion {
            titulo: titulo.to_string(),
            ruta: ruta.to_string(),
            tipo: Tipo::Borrar,
            descripcion: String::new(),
            efecto: Efecto::Borrar {
                ruta: ruta.to_string(),
            },
        };
        let plan = Plan {
            acciones: vec![accion("FALLA", &atascado), accion("AUSENTE", &ausente)],
            avisos: Vec::new(),
            irreversible_desde: None,
        };
        let (mut consola, memoria) = crate::instalador::consola::Consola::en_memoria();
        let resumen = aplicar_plan(
            &mut Contexto {
                entorno: &e,
                consola: &mut consola,
            },
            &plan,
        );
        assert_eq!(resumen.errores, 1);
        let salida = memoria.texto();
        let exito = "\u{2705}";
        assert!(!salida.contains(&format!("{exito} FALLA")), "{salida}");
        assert!(salida.contains(&format!("{exito} AUSENTE")), "{salida}");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn instalar(e: &Entorno, ruta: &str, topics: &str) {
        let (mut consola, _) = crate::instalador::consola::Consola::en_memoria();
        aplicar_claude_md(
            &mut Contexto {
                entorno: e,
                consola: &mut consola,
            },
            ruta,
            true,
            topics,
        )
        .unwrap();
    }

    /// Planifica la retirada y aplica la acción tal como la aplicaría el flujo.
    fn desinstalar(e: &Entorno, ruta: &str) -> Accion {
        let accion = planificar_retirada_de_claude_md(e, ruta).unwrap();
        match &accion.efecto {
            Efecto::RestaurarClaudeMd { ruta, respaldo } => {
                aplicar_restaurar_claude_md(ruta, respaldo).unwrap();
            }
            Efecto::Borrar { ruta } => aplicar_borrar(ruta).unwrap(),
            _ => {}
        }
        accion
    }

    fn casa(nombre: &str) -> (std::path::PathBuf, Entorno, String) {
        let d = carpeta(nombre);
        std::fs::create_dir_all(d.join("ws").join(".claude")).unwrap();
        let ruta = d.join("ws").join(".claude").join("CLAUDE.md");
        let e = entorno(&d);
        (d, e, ruta.to_string_lossy().into_owned())
    }

    #[test]
    fn el_claude_md_del_workspace_solo_se_borra_si_es_idéntico_a_la_plantilla() {
        let (d, e, ruta) = casa("claude-md");
        std::fs::write(&ruta, generar_claude_md(true, "a, b")).unwrap();
        assert_eq!(
            planificar_retirada_de_claude_md(&e, &ruta).unwrap().tipo,
            Tipo::Borrar
        );
        std::fs::write(
            &ruta,
            format!(
                "{}
mi nota
",
                generar_claude_md(true, "a, b")
            ),
        )
        .unwrap();
        assert_eq!(
            planificar_retirada_de_claude_md(&e, &ruta).unwrap().tipo,
            Tipo::Manual
        );
        std::fs::write(
            &ruta,
            "# Mi CLAUDE.md
",
        )
        .unwrap();
        assert_eq!(
            planificar_retirada_de_claude_md(&e, &ruta).unwrap().tipo,
            Tipo::Manual
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn instalar_y_desinstalar_devuelve_el_original_byte_a_byte() {
        let (d, e, ruta) = casa("restaura");
        // Bytes con CRLF y sin salto final: nada de normalizar.
        let original: &[u8] = b"# Mi CLAUDE.md\r\nreglas propias \xc3\xa9\r\n\r\nfin";
        std::fs::write(&ruta, original).unwrap();
        instalar(&e, &ruta, "a, b");
        assert_ne!(std::fs::read(&ruta).unwrap(), original);
        let accion = desinstalar(&e, &ruta);
        assert_eq!(accion.tipo, Tipo::Retirar);
        assert!(accion
            .descripcion
            .contains("restaurar tu CLAUDE.md original"));
        assert_eq!(std::fs::read(&ruta).unwrap(), original);
        assert!(respaldos_de(&e, &ruta).is_empty(), "copia consumida");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn con_reinstalaciones_y_poda_el_original_sobrevive() {
        let (d, e, ruta) = casa("poda");
        std::fs::write(
            &ruta,
            "# Original del usuario
",
        )
        .unwrap();
        for topics in ["a", "b", "c", "d", "e"] {
            instalar(&e, &ruta, topics);
            crate::instalador::respaldo::podar_respaldos(&e, &ruta);
        }
        // Retención 2 + el original protegido.
        assert_eq!(respaldos_de(&e, &ruta).len(), 3);
        desinstalar(&e, &ruta);
        assert_eq!(
            std::fs::read_to_string(&ruta).unwrap(),
            "# Original del usuario
"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn una_copia_de_plantilla_antigua_no_pasa_por_original() {
        let (d, e, ruta) = casa("antigua");
        std::fs::write(
            &ruta,
            "# Mi fichero
",
        )
        .unwrap();
        instalar(&e, &ruta, "a");
        // Copia de una plantilla de Miura Recall, más reciente que la del usuario.
        std::fs::write(
            format!("{ruta}.bak-2099-01-01T00-00-00-000Z"),
            "# Configuración operativa: Miura Recall (generado)
viejo
",
        )
        .unwrap();
        desinstalar(&e, &ruta);
        assert_eq!(
            std::fs::read_to_string(&ruta).unwrap(),
            "# Mi fichero
"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn con_el_generado_editado_no_se_pisa_y_se_nombra_la_copia() {
        let (d, e, ruta) = casa("editado");
        std::fs::write(
            &ruta,
            "# Original
",
        )
        .unwrap();
        instalar(&e, &ruta, "a");
        let editado = format!(
            "{}
mi nota
",
            std::fs::read_to_string(&ruta).unwrap()
        );
        std::fs::write(&ruta, &editado).unwrap();
        let accion = desinstalar(&e, &ruta);
        assert_eq!(accion.tipo, Tipo::Manual);
        let copia = respaldos_de(&e, &ruta).pop().unwrap();
        assert!(
            accion
                .descripcion
                .contains(&nombre_base(e.plataforma, &copia)),
            "{}",
            accion.descripcion
        );
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), editado);
        assert_eq!(
            std::fs::read_to_string(&copia).unwrap(),
            "# Original
"
        );
        // Si se editó entre el plan y la aplicación, tampoco se pisa.
        assert!(aplicar_restaurar_claude_md(&ruta, &copia).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sin_original_se_borra_el_generado() {
        let (d, e, ruta) = casa("sin-original");
        instalar(&e, &ruta, "a");
        assert!(respaldos_de(&e, &ruta).is_empty());
        let accion = desinstalar(&e, &ruta);
        assert_eq!(accion.tipo, Tipo::Borrar);
        assert!(!std::path::Path::new(&ruta).exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
