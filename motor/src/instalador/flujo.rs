//! Flujo del instalador: detectar, preguntar, planificar, confirmar, aplicar y verificar.
//!
//! Orquesta el recorrido de `main` de `bin/init-engram.js` con la misma secuencia de pasos, textos
//! y códigos de salida:
//! - 0 en todos los caminos normales: cancelación, simulación y también una verificación en rojo.
//! - 1 si el plan no se puede calcular (error al planificar) o si alguna acción falló al aplicar
//!   (diferencia con Node, que no tenía ese segundo caso: ver [`super::aplicar`]). También si al
//!   terminar queda un sitio que arranca la 4.x trasladada y el instalador no ha podido cambiar
//!   (ver [`super::politica_node`]): seguiría guardando en la base vieja.
//!
//! Las preguntas se leen de una entrada inyectable. Como `readline` de Node, sin respuesta (fin de
//! la entrada) el proceso termina en silencio con código 0 sin haber aplicado nada.
//!
//! Puerta pública: [`ejecutar`].

use super::accion::{Efecto, Plan};
use super::aplicar::{aplicar_plan, ResumenAplicacion};
use super::arranque;
use super::carpetas_cableadas;
use super::consola::{Consola, Nivel};
use super::contexto::Contexto;
use super::datos_producto;
use super::deteccion::{detectar, Cliente};
use super::entorno::Entorno;
use super::entradas::{Ambito, Entradas};
use super::error::ErrorInstalador;
use super::inventario_node::{inventariar, Alcance};
use super::opciones::Opciones;
use super::orden_en_path::{nota_de_cierre, orden};
use super::origen::Origen;
use super::plan::{cablea_claude, contexto_node, planificar, Momento};
use super::politica_node::{describir, pendientes, Pendiente};
use super::presentacion::{cableado_manual, imprimir_plan, verificar, Veredicto};
use super::resultado::{self, Resultado};
use crate::carpeta_privada::{self, Esfuerzo};
use crate::compat_js::recortar_js;
use crate::config::Config;
use crate::consola::respuesta::{interpretar, Respuesta};
use crate::rutas::{instalacion, Rutas};
use crate::servicio::Mando;
use std::io::BufRead;
use std::path::Path;

/// Preguntas al usuario sobre una entrada de texto. En modo no interactivo devuelven su valor por
/// defecto sin leer nada.
struct Preguntador<'a> {
    entrada: &'a mut dyn BufRead,
    sin_preguntas: bool,
}

/// El usuario no contestó (fin de la entrada).
struct SinRespuesta;

impl Preguntador<'_> {
    /// Pregunta de texto libre.
    fn texto(
        &mut self,
        consola: &mut Consola,
        pregunta: &str,
        defecto: &str,
    ) -> Result<String, SinRespuesta> {
        if self.sin_preguntas {
            return Ok(defecto.to_string());
        }
        consola.pregunta(pregunta);
        let mut linea = String::new();
        match self.entrada.read_line(&mut linea) {
            Ok(0) | Err(_) => Err(SinRespuesta),
            Ok(_) => {
                let t = recortar_js(&linea);
                Ok(if t.is_empty() { defecto } else { t }.to_string())
            }
        }
    }

    /// Pregunta sí/no (`s`, `si`, `sí`, `y`, `yes`; Enter = el valor por defecto).
    fn si_no(
        &mut self,
        consola: &mut Consola,
        pregunta: &str,
        por_defecto_si: bool,
    ) -> Result<bool, SinRespuesta> {
        if self.sin_preguntas {
            return Ok(por_defecto_si);
        }
        let sufijo = if por_defecto_si {
            " (S/n): "
        } else {
            " (s/N): "
        };
        let respuesta = self.texto(consola, &format!("{pregunta}{sufijo}"), "")?;
        if respuesta.is_empty() {
            return Ok(por_defecto_si);
        }
        // Las respuestas aceptadas son las de `consola::respuesta`, dueño único de la regla.
        Ok(interpretar(&respuesta) == Respuesta::Si)
    }
}

/// Recoge los datos del usuario (con sus valores por defecto en modo no interactivo).
fn recoger_entradas(
    p: &mut Preguntador,
    consola: &mut Consola,
    entorno: &Entorno,
    cliente: Cliente,
    opciones: &Opciones,
) -> Result<Entradas, SinRespuesta> {
    // Workspace destino (CLAUDE.md, .mcp.json, hooks de proyecto). Por defecto el directorio actual.
    let mut workspace = entorno.cwd.clone();
    if workspace == entorno.raiz {
        if !opciones.sin_preguntas() {
            consola.log(
                Nivel::Aviso,
                "Estás ejecutando desde el repo de sugo-labs-engram.",
            );
        }
        workspace = p.texto(
            consola,
            "Ruta del workspace donde instalar (Enter = aquí mismo): ",
            &workspace,
        )?;
    }
    // Topics: solo alimentan la sección «Topics frecuentes» de los ficheros generados.
    if !opciones.sin_preguntas() {
        consola.seccion("Temas a recordar");
        consola.log(
            Nivel::Info,
            "¿Qué temas técnicos aparecen a menudo en tu trabajo?",
        );
        consola.log(
            Nivel::Info,
            "Ejemplos: \"arquitectura refactor\", \"debugging performance\", \"testing CI/CD\"",
        );
    }
    let topics = p.texto(
        consola,
        "\nTemas (separados por comas, Enter = defaults): ",
        "",
    )?;
    // Clave de API (solo para los clientes que la necesitan).
    let mut api_key = None;
    if cliente != Cliente::ClaudeCode {
        if !opciones.sin_preguntas() {
            consola.seccion("API Key (opcional)");
            consola.log(
                Nivel::Info,
                "Claude Code usa tu sesión; otros clientes (p.ej. Antigravity) necesitan GEMINI_API_KEY.",
            );
        }
        let k = p.texto(consola, "GEMINI_API_KEY (Enter para saltar): ", "")?;
        api_key = (!k.is_empty()).then_some(k);
    }
    // Ámbito de los hooks (solo aplica a Claude Code).
    let mut ambito = Ambito::Global;
    if cliente == Cliente::ClaudeCode {
        if !opciones.sin_preguntas() {
            consola.seccion("Ámbito de los hooks");
            consola.log(
                Nivel::Info,
                "Global (~/.claude): SLE activo en TODOS tus proyectos (memoria transversal).",
            );
            consola.log(
                Nivel::Info,
                "Proyecto (.claude del workspace): solo en este workspace.",
            );
        }
        if !p.si_no(consola, "\n¿Registrar los hooks de forma GLOBAL?", true)? {
            ambito = Ambito::Proyecto;
        }
    }
    Ok(Entradas {
        workspace,
        topics,
        api_key,
        ambito,
        agents_md: opciones.agents_md,
    })
}

/// Ejecuta el instalador y devuelve el código de salida.
pub fn ejecutar(
    opciones: &Opciones,
    entorno: &Entorno,
    consola: &mut Consola,
    entrada: &mut dyn BufRead,
) -> i32 {
    match recorrer(opciones, entorno, consola, entrada) {
        Ok(codigo) => codigo,
        Err(e) => {
            eprintln!("\n\u{274C} Error durante la instalación:");
            eprintln!("{e}");
            1
        }
    }
}

fn recorrer(
    opciones: &Opciones,
    entorno: &Entorno,
    consola: &mut Consola,
    entrada: &mut dyn BufRead,
) -> Result<i32, ErrorInstalador> {
    let mut p = Preguntador {
        entrada,
        sin_preguntas: opciones.sin_preguntas(),
    };
    let sufijo_simulacro = if opciones.dry_run {
        "  [DRY-RUN: no se escribe nada]"
    } else {
        ""
    };
    consola.linea(&format!("\n  SUGO Engram — instalador{sufijo_simulacro}"));

    // 1) Detectar el cliente (sin sonda de red: irrelevante con stdio).
    consola.seccion("Paso 1 · Detectar tu cliente");
    let deteccion = detectar(entorno);
    consola.log(
        Nivel::Info,
        &format!(
            "Cliente detectado: {} (confianza {}%)",
            deteccion.cliente.nombre(),
            deteccion.confianza
        ),
    );
    consola.log(
        Nivel::Info,
        &format!("Estrategia: {}", deteccion.estrategia()),
    );
    let Ok(correcto) = p.si_no(consola, "¿Es correcto?", true) else {
        return Ok(0);
    };
    if !correcto {
        consola.log(
            Nivel::Aviso,
            "Instalación cancelada. Ajusta tu entorno y reintenta.",
        );
        return Ok(0);
    }

    // 2) Entradas del usuario.
    let Ok(entradas) = recoger_entradas(&mut p, consola, entorno, deteccion.cliente, opciones)
    else {
        return Ok(0);
    };

    // 2b) Datos del producto y marcador de raíz: NO se escriben antes de confirmar. El plan lee el
    // genoma por `datos_producto::adn_para_plan` (el incrustado si falta en disco), así que
    // planificar no necesita ficheros y un «no» deja el disco intacto (D-704).
    let raiz = Path::new(&entorno.raiz);
    let privada = carpeta_privada::Ambito::de_la_instalacion(raiz);
    if opciones.dry_run || !opciones.apply {
        let faltan = datos_producto::faltantes(raiz);
        if !faltan.is_empty() {
            let lista: Vec<String> = faltan.iter().map(|r| r.display().to_string()).collect();
            consola.log(
                Nivel::Aviso,
                &format!(
                    "Faltan datos del producto ({}): se crearán al aplicar.",
                    lista.join(", ")
                ),
            );
        }
        if let Some(s) = datos_producto::sustitucion(raiz) {
            consola.log(Nivel::Aviso, &s.aviso());
        }
        for hallazgo in privada.examinar(true).hallazgos {
            consola.log(Nivel::Aviso, &hallazgo.texto());
        }
    }

    // 3) Plan.
    consola.seccion("Paso 2 · Plan");
    let plan = planificar(entorno, &deteccion, &entradas)?;
    for aviso in &plan.avisos {
        consola.log(Nivel::Aviso, aviso);
    }
    imprimir_plan(consola, &plan);
    if opciones.dry_run {
        consola.log(Nivel::Exito, "\nDry-run: no se ha escrito nada.");
        return Ok(0);
    }

    // 4) Confirmar y aplicar: `--apply` aplica sin preguntar; si no, se confirma (por defecto NO).
    if !opciones.apply {
        let Ok(aplicar) = p.si_no(consola, "\n¿Aplicar este plan?", false) else {
            return Ok(0);
        };
        if !aplicar {
            consola.log(Nivel::Aviso, "Instalación cancelada. No se ha tocado nada.");
            return Ok(0);
        }
    }
    // Solo aquí (con `--apply` o tras el «sí») se escribe: ficheros del propio producto, creados
    // si faltan (y el genoma anterior, sustituido), y la señal con la que `Rutas` reconocerá esta raíz sin repositorio (silenciosa).
    // Van antes de aplicar el plan: la acción del ejecutable toma el cerrojo en `data/`.
    // Antes que nada, la carpeta queda solo para el usuario; si es de otra cuenta no se escribe.
    let permisos = privada.asegurar(Esfuerzo::Completo);
    if let Some(motivo) = permisos.negativa() {
        return Err(ErrorInstalador::Entorno(motivo));
    }
    for linea in permisos.lineas() {
        consola.log(Nivel::Aviso, &linea);
    }
    let datos = datos_producto::materializar(raiz)?;
    for creada in &datos.creados {
        consola.log(
            Nivel::Exito,
            &format!("Datos del producto: creado {}", creada.display()),
        );
    }
    if let Some(s) = &datos.sustituido {
        consola.log(
            Nivel::Exito,
            &format!(
                "Datos del producto: genoma ADN {} sustituido por el {} (copia en {})",
                s.instalada,
                s.nueva,
                s.copia.as_deref().unwrap_or(&s.ruta).display()
            ),
        );
    }
    instalacion::marcar(raiz).map_err(|e| ErrorInstalador::io(&entorno.raiz, e))?;
    // Cada carpeta de proyecto se apunta ANTES de escribir en ella: así un `apply` que se corta a
    // medias también se puede deshacer desde otra carpeta (`engram desinstalar`). Un fallo al
    // apuntar (disco, permisos) no impide instalar: se avisa de lo que se pierde y se sigue.
    for carpeta in carpetas_cableadas::del_plan(&entradas.workspace, &plan) {
        if let Err(motivo) = carpetas_cableadas::apuntar(raiz, Path::new(&carpeta)) {
            consola.log(
                Nivel::Aviso,
                &format!(
                    "No se pudo apuntar {carpeta} en el registro de carpetas cableadas ({motivo}): `{}` no la limpiará solo si se lanza desde otra carpeta.",
                    orden(entorno, "desinstalar")
                ),
            );
        }
    }
    consola.seccion("Paso 3 · Aplicando");
    let resumen = {
        let mut cx = Contexto { entorno, consola };
        let resumen = aplicar_plan(&mut cx, &plan);
        if !resumen.detenido {
            let config = Config::desde_pares(&entorno.variables);
            let base = Rutas::desde_raiz(raiz).base_con_env(&config);
            let colocado = opciones.recien_colocado || coloca_ejecutable(&plan);
            arranque::reiniciar_demonio_anterior(
                &Mando::nuevo(raiz, &base, &config),
                colocado,
                &mut cx,
            );
        }
        resumen
    };
    // Mejor esfuerzo: el servicio es quien sabe si hay una entrada de arranque rota.
    arranque::sanear_entrada_huerfana(raiz, consola);

    // 5) Verificar y cerrar. Lo que sigue en la 4.x se mira DESPUÉS de aplicar y con las mismas
    // reglas que el plan: es lo que de verdad queda.
    consola.seccion("Paso 4 · Verificación");
    let quedan = pendientes(
        &inventariar(&Alcance::de_entorno(entorno)),
        Origen::de_la_instalacion(&entorno.raiz).as_ref(),
        &contexto_node(
            entorno,
            &entradas,
            cablea_claude(entorno, &deteccion),
            Momento::Cierre,
        ),
    );
    let veredicto = verificar(consola, entorno, &quedan);
    cableado_manual(consola, entorno, &deteccion, &entradas);
    cierre_node(consola, entorno, &plan, &resumen, &quedan);
    // Para quien relanzó esta instalación (`instalar --en`, el relevo): el desenlace con su tipo,
    // porque «quedan clientes en la 4.x» y «falló un paso» comparten el código 1.
    let sitios = quedan.iter().filter(|q| q.bloquea).count() as u64;
    let r = Resultado::de(resumen.errores as u64, veredicto, sitios);
    if let Err(e) = resultado::escribir(raiz, &r) {
        consola.log(Nivel::Aviso, &e);
    }

    if resumen.errores > 0 {
        consola.seccion("Instalación terminada con errores");
        consola.log(
            Nivel::Error,
            &format!(
                "{} acción(es) no se pudieron aplicar{}; el resto del plan sí. Los ficheros afectados no se han modificado: corrige lo indicado arriba y vuelve a ejecutar el instalador (es idempotente).",
                resumen.errores,
                if resumen.detenido { " y se detuvo el plan" } else { "" }
            ),
        );
        return Ok(1);
    }
    consola.seccion("Instalación completada");
    // Un ✅ solo con la validación en verde: sin ningún cliente detectado no hay hooks ni servidor
    // MCP que cablear y la validación sale en rojo por diseño, así que afirmar «configurado» le
    // diría al usuario lo contrario de lo que ve justo encima (hallazgo H10).
    if veredicto == Veredicto::Verde {
        consola.log(Nivel::Exito, "SUGO Engram configurado.");
    } else if veredicto == Veredicto::QuedaNode {
        consola.log(
            Nivel::Aviso,
            "SUGO Engram instalado, pero quedan clientes usando la 4.x (ver arriba).",
        );
    } else if veredicto == Veredicto::PorHacer {
        // Nada falló: la instalación está hecha y funciona; lo que queda lo tiene que hacer el
        // usuario y repetir el instalador no lo arregla (la validación ya lo explicó).
        consola.log(
            Nivel::Aviso,
            "SUGO Engram instalado y funcionando. Queda algo por hacer a mano (ver arriba).",
        );
    } else if deteccion.cliente == Cliente::Desconocido {
        consola.log(
            Nivel::Aviso,
            &format!(
                "SUGO Engram instalado, pero no se detectó ningún cliente: no hay nada cableado todavía. Abre tu cliente (Claude Code, Antigravity, VS Code o Cursor) y vuelve a ejecutar `{}`.",
                orden(entorno, "instalar --apply")
            ),
        );
    } else {
        consola.log(
            Nivel::Aviso,
            "SUGO Engram instalado, pero la validación tiene comprobaciones en rojo (ver arriba).",
        );
    }
    if deteccion.cliente == Cliente::ClaudeCode {
        consola.log(
            Nivel::Info,
            "Reinicia Claude Code para que cargue los hooks y el servidor MCP.",
        );
    }
    // Cómo se llama `engram` en esta máquina lo decide su dueño: el nombre solo si esta terminal lo
    // resuelve; si no, la ruta completa y por qué (antes se sugería `engram doctor` aunque no
    // estuviera en el PATH y daba «orden no encontrada»).
    if let Some(nota) = nota_de_cierre(entorno) {
        consola.log(Nivel::Info, &nota);
    }
    consola.log(
        Nivel::Info,
        &format!("Diagnóstico del entorno: {}", orden(entorno, "doctor")),
    );
    // Un cliente que aún arranca la 4.x trasladada guarda en la base vieja: no es un éxito, aunque
    // todo lo demás lo sea. Mismo código que «falló un paso».
    Ok(i32::from(veredicto == Veredicto::QuedaNode))
}

/// ¿El plan sustituye el ejecutable de `bin/`? (Si fallara, el plan se detiene.)
fn coloca_ejecutable(plan: &Plan) -> bool {
    plan.acciones.iter().any(|a| {
        matches!(
            a.efecto,
            Efecto::Ejecutable {
                origen: Some(_),
                ..
            }
        )
    })
}

/// El cierre de lo que se ha pasado de la 4.x a la 5.0 (lo aplicado sin fallo) y de lo que queda.
fn cierre_node(
    consola: &mut Consola,
    entorno: &Entorno,
    plan: &Plan,
    resumen: &ResumenAplicacion,
    quedan: &[Pendiente],
) {
    let pasados: Vec<&str> = plan
        .acciones
        .iter()
        .enumerate()
        .filter(|(i, a)| {
            !resumen.fallidas.contains(i)
                && matches!(
                    a.efecto,
                    Efecto::McpCliente { .. } | Efecto::HooksNodeProyecto { .. }
                )
        })
        .map(|(_, a)| a.ruta.as_str())
        .collect();
    if !pasados.is_empty() && !resumen.detenido {
        consola.log(
            Nivel::Exito,
            &format!(
                "Clientes pasados de la 4.x a la 5.0 (copia .bak-<fecha> junto a cada uno): {}.",
                pasados.join(", ")
            ),
        );
    }
    if !quedan.is_empty() {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Quedan {} sitio(s) que siguen arrancando la 4.x y guardarían en su base vieja: {}. Arréglalos como indica «REVISAR A MANO» y repite {} para comprobarlo.",
                quedan.len(),
                describir(quedan),
                orden(entorno, "instalar --apply")
            ),
        );
    }
}
