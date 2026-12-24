//! El demonio y la entrada de arranque heredada vistos desde el instalador: al instalar, quitar esa
//! entrada y reiniciar el demonio que se quedó con el ejecutable anterior; al desinstalar, parar el
//! propio por su cauce limpio y quitar la entrada si es de esta instalación. El instalador no
//! registra ninguna.
//!
//! Dueños que se USAN, no se repiten: la entrada por sistema ([`crate::servicio`]) y la parada y el
//! arranque por la tubería ([`crate::servicio::ciclo`]). Aquí solo se ordena la secuencia.
//!
//! Reglas, cada una con su porqué:
//! - El demonio se para ANTES de tocar nada más, por el cauce limpio y NUNCA por PID ni por nombre.
//!   Si no se deja parar en plazo, el plan se detiene (acción [`Tipo::Parar`]) sin haber tocado más
//!   que la entrada de arranque donde el sistema lo supervisa, y eso se dice.
//! - Se para aunque no haya entrada de arranque: un cliente que lo lanza a demanda lo deja vivo con
//!   el ejecutable y los modelos abiertos, y en Windows eso impide borrarlos.
//! - Solo se retira una entrada que es de ESTA instalación
//!   ([`crate::servicio::Registro::es_propio`]): el supervisor es global por usuario y su nombre no
//!   lleva la raíz, así que puede ser de otra instalación (la de Node, por ejemplo).
//!
//! Al instalar, el reinicio ([`poner_al_dia_demonio`]) es de [`Mando`], el mismo del actualizador:
//! aquí solo se decide si hace falta y se cuenta.
//!
//! Puerta pública: [`planificar_parada`], [`planificar_retirada`], [`aplicar_parada`],
//! [`aplicar_retirada`], [`anunciar_retirada`], [`poner_al_dia_demonio`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::{Consola, Nivel};
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use super::orden_en_path::orden;
use crate::actualizador::cerrojo;
use crate::rutas::datos_de;
use crate::servicio::consola::Montaje;
use crate::servicio::mando::version_declarada;
use crate::servicio::mensaje::Nivel as NivelServicio;
use crate::servicio::{ciclo, AlNoCerrar, Espera, Mando, Mensaje, Registro};
use std::path::Path;

/// Planifica la parada del demonio propio: solo si responde ahora. Preguntar no lo arranca.
pub fn planificar_parada(montaje: Option<&Montaje>) -> Option<Accion> {
    let (servicio, sistema) = montaje?;
    sistema.consultar_demonio()?;
    Some(Accion {
        titulo: "Parar el demonio de Engram".to_string(),
        ruta: servicio.definicion().raiz.clone(),
        tipo: Tipo::Parar,
        descripcion: "cierre limpio por su tubería (admin.shutdown), nunca matándolo por PID; si no se deja parar en plazo, no se toca nada más".to_string(),
        efecto: Efecto::PararDemonio,
    })
}

/// Planifica la retirada de la entrada de arranque automático que dejó una versión anterior. Una de
/// OTRA instalación sale como «sin cambios» y no se toca.
pub fn planificar_retirada(montaje: Option<&Montaje>) -> Option<Accion> {
    let (entrada, sistema) = montaje?;
    let titulo = "Arranque automático del demonio".to_string();
    match entrada.consultar(sistema.as_ref()) {
        Registro::Ajena(otra) => Some(Accion {
            titulo,
            ruta: otra,
            tipo: Tipo::Omitir,
            descripcion: "la entrada registrada es de OTRA instalación: no se toca".to_string(),
            efecto: Efecto::Ninguno,
        }),
        Registro::Propia => Some(Accion {
            titulo,
            ruta: entrada.definicion().raiz.clone(),
            tipo: Tipo::Retirar,
            descripcion: format!(
                "quitar la entrada de arranque de esta instalación ({})",
                entrada.plataforma()
            ),
            efecto: Efecto::RetirarArranque,
        }),
        Registro::Ausente | Registro::SinComprobar(_) => None,
    }
}

/// Aplica la parada: pide el cierre limpio y espera, con tope, a que deje de responder. Donde el
/// sistema supervisa al demonio quita antes la entrada propia, porque launchd lo relanzaría; con
/// `sin_arranque` (el usuario pide no tocarla) no.
///
/// # Errors
/// [`ErrorInstalador::Externo`] si sigue respondiendo pasado el plazo.
pub fn aplicar_parada(
    montaje: &Montaje,
    sin_arranque: bool,
    espera: Espera,
    cx: &mut Contexto,
) -> Result<(), ErrorInstalador> {
    let (entrada, sistema) = montaje;
    if sistema.consultar_demonio().is_none() {
        return Ok(());
    }
    cx.consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio por su tubería (admin.shutdown).",
    );
    // La espera a que el demonio haya salido (tubería muda y proceso muerto) es del dueño de la parada.
    ciclo::parar(
        sistema.as_ref(),
        (!sin_arranque).then_some(entrada.as_ref()),
        AlNoCerrar::Esperar,
        espera,
        "desinstalar",
        &mut |m| contar(cx.consola, &m),
    )
    .map(|_| ())
    .map_err(|_| {
        ErrorInstalador::Externo(format!(
            "El demonio sigue en marcha tras {} s: no lo mato. Cierra los clientes que lo usan (Claude Code, tu editor) y repite la desinstalación. No se ha tocado nada más.",
            espera.tope.as_secs()
        ))
    })
}

/// Aplica la retirada de la entrada de arranque, solo la propia. No para el demonio: si un cliente lo
/// relanzó tras la parada, se dice y se detiene el plan en vez de matarlo.
///
/// # Errors
/// [`ErrorInstalador::Externo`] con la causa si el sistema no la quita;
/// [`ErrorInstalador::DemonioVivo`] si el demonio responde tras quitarla.
pub fn aplicar_retirada(montaje: &Montaje, cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let (entrada, sistema) = montaje;
    let mut emitir = |m: Mensaje| cx.consola.linea(m.texto.trim_end());
    entrada
        .quitar_si_es_propia(sistema.as_ref(), &mut emitir)
        .map_err(|e| {
            ErrorInstalador::Externo(format!(
                "No se pudo quitar la entrada de arranque: {e}. Para quitarla a mano: {}",
                entrada.como_quitarla_a_mano()
            ))
        })?;
    if sistema.consultar_demonio().is_some() {
        return Err(ErrorInstalador::DemonioVivo(
            "La entrada de arranque se quitó, pero el demonio sigue vivo (un cliente lo relanzó): no lo mato. Cierra Claude Code y tu editor y repite la desinstalación. No se ha borrado el motor ni los datos.".to_string(),
        ));
    }
    Ok(())
}

/// La línea del plan que anuncia que se quitará la entrada de arranque propia; no toca nada.
pub fn anunciar_retirada(mando: &Mando, consola: &mut Consola) {
    if mando.arranque_heredado().is_some() {
        consola.log(
            Nivel::Plan,
            "Se quitará el arranque automático de Engram que dejó una versión anterior: ya no hace falta.",
        );
    }
}

/// Deja el demonio al día tras instalar: quita la entrada de arranque propia que dejó una versión
/// anterior y reinicia el que corre con un ejecutable anterior al instalado (un proceso conserva el
/// ejecutable con el que arrancó).
///
/// Es anterior si declara otra versión o si el de `bin/` se acaba de sustituir (`colocado`: una
/// recompilación lleva el mismo número). Sin demonio en marcha no se arranca ninguno y el de otra
/// instalación no se toca. Donde el sistema lo supervisa, quitar la entrada lo para: entonces se
/// vuelve a lanzar aunque ya estuviera al día.
///
/// Un fallo se avisa con lo que hay que hacer y no da la instalación por fallida: lo instalado sirve.
pub fn poner_al_dia_demonio(mando: &Mando, colocado: bool, cx: &mut Contexto) {
    let Some(estado) = mando.consultar() else {
        retirar(mando, cx);
        return;
    };
    let ajeno = mando.programa_ajeno(&estado);
    // En ese caso la entrada la quita la parada del propio reinicio, ya bajo el cerrojo.
    let para_al_quitar =
        ajeno.is_none() && mando.arranque_heredado().is_some_and(|e| e.supervisa());
    if !para_al_quitar {
        retirar(mando, cx);
    }
    let anterior =
        colocado || version_declarada(&estado).as_deref() != Some(cx.entorno.version.as_str());
    if !anterior && !para_al_quitar {
        return;
    }
    if let Some(programa) = ajeno {
        cx.consola.log(
            Nivel::Aviso,
            &format!("El demonio en marcha es de otra instalación que usa la misma base de datos ({programa}): no lo toco. Esta versión empezará a usarse cuando ese demonio se cierre."),
        );
        return;
    }
    match reiniciar(mando, anterior, cx) {
        Ok(version) => cx.consola.log(
            Nivel::Exito,
            &format!("Demonio reiniciado: ya funciona con la versión {version}."),
        ),
        Err(motivo) => cx.consola.log(Nivel::Aviso, &motivo),
    }
}

/// Quita la entrada de arranque propia, si la hay; no poder es un aviso.
fn retirar(mando: &Mando, cx: &mut Contexto) {
    let Some(a_mano) = mando.arranque_heredado().map(|e| e.como_quitarla_a_mano()) else {
        return;
    };
    let resultado = mando.retirar_arranque(&mut |m| contar(cx.consola, &m));
    if let Err(e) = resultado {
        cx.consola.log(
            Nivel::Aviso,
            &format!(
                "No se pudo quitar el arranque automático: {} Para quitarlo a mano: {a_mano}",
                frase(&e.to_string())
            ),
        );
    }
}

/// Un mensaje del servicio con la marca del instalador que le corresponde.
fn contar(consola: &mut Consola, m: &Mensaje) {
    let nivel = match m.nivel {
        NivelServicio::Exito => Nivel::Exito,
        NivelServicio::Aviso => Nivel::Aviso,
        NivelServicio::Detalle => Nivel::Info,
    };
    consola.log(nivel, &m.texto);
}

/// La parada y el arranque bajo el cerrojo de la instalación; `Err` es el aviso para el usuario.
fn reiniciar(mando: &Mando, anterior: bool, cx: &mut Contexto) -> Result<String, String> {
    let (como_sigue, anuncio) = if anterior {
        (
            "con el ejecutable anterior",
            "El demonio en marcha es el anterior: lo reinicio para que use el ejecutable instalado.",
        )
    } else {
        (
            "como estaba",
            "Quitar el arranque automático para el demonio: lo vuelvo a lanzar.",
        )
    };
    let sin_parar = |motivo: String| {
        format!(
            "El demonio sigue {como_sigue}: {} Para reiniciarlo, repite `{}`.",
            frase(&motivo),
            orden(cx.entorno, "instalar --apply")
        )
    };
    let _testigo = cerrojo::tomar(&datos_de(Path::new(&cx.entorno.raiz)))
        .map_err(|e| sin_parar(e.to_string()))?;
    cx.consola.log(Nivel::Info, anuncio);
    mando
        .parar("instalar", &mut |m| contar(cx.consola, &m))
        .map_err(|e| sin_parar(e.to_string()))?;
    mando.arrancar().map_err(|e| {
        format!(
            "El demonio anterior está parado, pero el nuevo no ha arrancado: {} El siguiente cliente que use Engram volverá a intentarlo.",
            frase(&e.to_string())
        )
    })
}

/// `texto` cerrado con un solo punto, para seguir con otra frase.
fn frase(texto: &str) -> String {
    format!("{}.", texto.trim_end_matches('.'))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::pruebas_node::Maquina;
    use crate::servicio::doble::SistemaFalso;
    use crate::servicio::{crear, Definicion, PlataformaServicio};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Reinicia en una máquina de juguete (instalada: la versión de su entorno) con el demonio que
    /// monta `demonio`, y devuelve lo que se dijo y lo que se pidió al sistema.
    fn correr(
        nombre: &str,
        colocado: bool,
        demonio: impl FnOnce(SistemaFalso) -> SistemaFalso,
    ) -> (String, Vec<String>) {
        correr_en(PlataformaServicio::Windows, nombre, colocado, |s, _| {
            demonio(s)
        })
    }

    /// [`correr`] en el sistema `plataforma`; `demonio` recibe además la raíz de la máquina. Las
    /// consultas al registro no se devuelven.
    fn correr_en(
        plataforma: PlataformaServicio,
        nombre: &str,
        colocado: bool,
        demonio: impl FnOnce(SistemaFalso, &str) -> SistemaFalso,
    ) -> (String, Vec<String>) {
        let m = Maquina::nueva(nombre, false);
        assert_eq!(m.entorno.version, INSTALADA);
        let datos = datos_de(Path::new(&m.entorno.raiz));
        std::fs::create_dir_all(&datos).unwrap();
        let notas = Rc::new(RefCell::new(Vec::new()));
        let sistema = demonio(
            SistemaFalso::nuevo(None, notas.clone()).vigilando_cerrojo(datos),
            &m.entorno.raiz,
        );
        let definicion = Definicion {
            raiz: m.entorno.raiz.clone(),
            home: Some(m.entorno.raiz.clone()),
            xdg_config: None,
            log_demonio: String::new(),
        };
        let entrada = crear(plataforma, definicion).unwrap();
        let mando = Mando::de_montaje((entrada, Box::new(sistema)));
        let (mut consola, memoria) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        };
        poner_al_dia_demonio(&mando, colocado, &mut cx);
        let pedido = notas
            .borrow()
            .iter()
            .filter(|n| !n.starts_with("reg query"))
            .cloned()
            .collect();
        (memoria.texto(), pedido)
    }

    /// El fichero de una entrada de arranque de la instalación `raiz`, como lo escribe cada sistema.
    fn fichero_de_arranque(plataforma: PlataformaServicio, raiz: &str) -> String {
        match plataforma {
            PlataformaServicio::Linux => format!("[Service]\nWorkingDirectory={raiz}\n"),
            _ => format!("<key>WorkingDirectory</key>\n<string>{raiz}</string>\n"),
        }
    }

    /// La versión de [`Maquina`], que es la instalada.
    const INSTALADA: &str = "9.9.9";
    const REINICIO: [&str; 3] = [
        "apagar_demonio instalar",
        "cerrojo true",
        "lanzar_demonio Tomado",
    ];

    /// Un demonio de otra versión se para y se arranca, con el cerrojo tomado para que ningún
    /// cliente lo relance en medio; uno de la misma versión, solo si el ejecutable es otro.
    #[test]
    fn reinicia_el_demonio_anterior_bajo_el_cerrojo() {
        let (texto, pedido) = correr("reinicio-otra", false, |s| {
            s.con_demonio(true).con_versiones("0.0.1", Some(INSTALADA))
        });
        assert_eq!(pedido, REINICIO, "{texto}");
        assert!(
            texto.contains(&format!("ya funciona con la versión {INSTALADA}")),
            "{texto}"
        );
        let (texto, pedido) = correr("reinicio-misma-colocado", true, |s| {
            s.con_demonio(true)
                .con_versiones(INSTALADA, Some(INSTALADA))
        });
        assert_eq!(pedido, REINICIO, "{texto}");
    }

    /// Sin demonio no se arranca ninguno, y el que ya es de esta versión (lo dejó `actualizar`) no
    /// se toca ni se menciona.
    #[test]
    fn sin_demonio_o_ya_al_dia_no_hace_ni_dice_nada() {
        for (nombre, colocado, vivo) in [("nadie", true, false), ("al-dia", false, true)] {
            let (texto, pedido) = correr(&format!("reinicio-{nombre}"), colocado, |s| {
                let s = s.con_versiones(INSTALADA, Some(INSTALADA));
                if vivo {
                    s.con_demonio(true)
                } else {
                    s
                }
            });
            assert!(
                pedido.is_empty() && texto.is_empty(),
                "{nombre}: {pedido:?} {texto}"
            );
        }
    }

    /// El que no termina no se mata ni se lanza otro encima; el nuevo que no arranca se dice. En los
    /// dos casos es un aviso con lo que toca hacer.
    #[test]
    fn si_no_se_puede_reiniciar_avisa_sin_matar_nada() {
        let (texto, pedido) = correr("reinicio-terco", false, |s| {
            s.con_demonio(false).con_versiones("0.0.1", Some(INSTALADA))
        });
        assert_eq!(pedido, REINICIO[..2], "{texto}");
        assert!(
            texto.contains("sigue con el ejecutable anterior")
                && texto.contains("instalar --apply`"),
            "{texto}"
        );
        let (texto, pedido) = correr("reinicio-no-arranca", false, |s| {
            s.con_demonio(true).con_versiones("0.0.1", None)
        });
        assert_eq!(pedido, REINICIO, "{texto}");
        assert!(texto.contains("el nuevo no ha arrancado"), "{texto}");
        assert!(!texto.contains("ya funciona"), "{texto}");
    }

    /// Con una entrada propia que supervisa (Linux y macOS), quitarla para el demonio: se quita y, si
    /// estaba en marcha, se vuelve a lanzar y se comprueba aunque ya fuera de esta versión.
    #[test]
    fn donde_el_sistema_supervisa_quita_la_entrada_y_relanza_el_demonio() {
        for plataforma in [PlataformaServicio::Linux, PlataformaServicio::Mac] {
            for vivo in [true, false] {
                let nombre = format!("supervisa-{plataforma:?}-{vivo}");
                let (texto, pedido) = correr_en(plataforma, &nombre, false, |s, raiz| {
                    let s = s
                        .con_unidad(fichero_de_arranque(plataforma, raiz))
                        .con_versiones(INSTALADA, Some(INSTALADA));
                    if vivo {
                        s.con_demonio(true)
                    } else {
                        s
                    }
                });
                assert!(
                    pedido.iter().any(|n| n.starts_with("borrar ")),
                    "{nombre}: {pedido:?} {texto}"
                );
                assert!(
                    texto.contains("se ha quitado el arranque automático"),
                    "{nombre}: {texto}"
                );
                let relanzado = pedido.last().map(String::as_str) == Some("lanzar_demonio Tomado");
                assert_eq!(relanzado, vivo, "{nombre}: {pedido:?} {texto}");
                assert_eq!(
                    texto.contains("ya funciona con la versión"),
                    vivo,
                    "{nombre}: {texto}"
                );
            }
        }
    }

    /// Al desinstalar, la entrada que supervisa se quita ANTES de pedir el cierre (launchd relanzaría
    /// el demonio y la parada no acabaría nunca), salvo que el usuario pida no tocarla.
    #[test]
    fn al_desinstalar_la_entrada_que_supervisa_se_quita_antes_de_parar() {
        for plataforma in [PlataformaServicio::Linux, PlataformaServicio::Mac] {
            for sin_arranque in [false, true] {
                let nombre = format!("parada-{plataforma:?}-{sin_arranque}");
                let m = Maquina::nueva(&nombre, false);
                let raiz = m.entorno.raiz.clone();
                let notas = Rc::new(RefCell::new(Vec::new()));
                let sistema = SistemaFalso::nuevo(None, notas.clone())
                    .con_unidad(fichero_de_arranque(plataforma, &raiz))
                    .con_demonio(true);
                let definicion = Definicion {
                    home: Some(raiz.clone()),
                    raiz,
                    xdg_config: None,
                    log_demonio: String::new(),
                };
                let montaje: Montaje = (crear(plataforma, definicion).unwrap(), Box::new(sistema));
                let (mut consola, memoria) = Consola::en_memoria();
                let mut cx = Contexto {
                    entorno: &m.entorno,
                    consola: &mut consola,
                };
                let espera = Espera {
                    tope: std::time::Duration::ZERO,
                    sondeo: std::time::Duration::ZERO,
                };
                aplicar_parada(&montaje, sin_arranque, espera, &mut cx).unwrap();
                let (pedido, texto) = (notas.borrow().clone(), memoria.texto());
                let quitada = pedido.iter().any(|n| n.starts_with("borrar "));
                let pedida = pedido.iter().any(|n| n == "apagar_demonio desinstalar");
                assert_eq!(
                    (quitada, pedida),
                    (!sin_arranque, sin_arranque),
                    "{nombre}: {pedido:?} {texto}"
                );
                // La retirada posterior ya no la encuentra: si no se dice aquí, no se dice.
                assert_eq!(
                    texto.contains("arranque automático"),
                    !sin_arranque,
                    "{nombre}: {texto}"
                );
            }
        }
    }

    /// El plan lo anuncia solo si hay entrada propia, y anunciarlo no toca nada.
    #[test]
    fn el_plan_anuncia_la_retirada_sin_tocar_nada() {
        let m = Maquina::nueva("anuncio-arranque", false);
        for hay_entrada in [true, false] {
            let notas = Rc::new(RefCell::new(Vec::new()));
            let vbs = format!("{}\\data\\daemon-launcher.vbs", m.entorno.raiz);
            let sistema = SistemaFalso::nuevo(hay_entrada.then_some(vbs), notas.clone());
            let definicion = Definicion {
                raiz: m.entorno.raiz.clone(),
                home: None,
                xdg_config: None,
                log_demonio: String::new(),
            };
            let entrada = crear(PlataformaServicio::Windows, definicion).unwrap();
            let mando = Mando::de_montaje((entrada, Box::new(sistema)));
            let (mut consola, memoria) = Consola::en_memoria();
            anunciar_retirada(&mando, &mut consola);
            let texto = memoria.texto();
            assert_eq!(
                texto.contains("Se quitará el arranque automático"),
                hay_entrada,
                "{texto}"
            );
            assert!(
                notas.borrow().iter().all(|n| n.starts_with("reg query")),
                "{:?}",
                notas.borrow()
            );
        }
    }

    /// En Windows nada supervisa: quitar la entrada no reinicia el demonio que ya está al día.
    #[test]
    fn en_windows_quitar_la_entrada_no_reinicia() {
        let m = Maquina::nueva("windows-sin-reinicio-vbs", false);
        let vbs = format!("{}\\data\\daemon-launcher.vbs", m.entorno.raiz);
        let notas = Rc::new(RefCell::new(Vec::new()));
        let sistema = SistemaFalso::nuevo(Some(vbs), notas.clone())
            .con_demonio(true)
            .con_versiones(INSTALADA, Some(INSTALADA));
        let definicion = Definicion {
            raiz: m.entorno.raiz.clone(),
            home: None,
            xdg_config: None,
            log_demonio: String::new(),
        };
        let entrada = crear(PlataformaServicio::Windows, definicion).unwrap();
        let mando = Mando::de_montaje((entrada, Box::new(sistema)));
        let (mut consola, memoria) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        };
        poner_al_dia_demonio(&mando, false, &mut cx);
        let (pedido, texto) = (notas.borrow().join("\n"), memoria.texto());
        assert!(pedido.contains("reg delete"), "{pedido} {texto}");
        assert!(!pedido.contains("lanzar_demonio"), "{pedido} {texto}");
        assert!(!pedido.contains("apagar_demonio"), "{pedido} {texto}");
        assert!(
            texto.contains("se ha quitado el arranque automático"),
            "{texto}"
        );
    }
}
