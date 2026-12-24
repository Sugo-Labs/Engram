//! El demonio y el arranque automático vistos desde el instalador: al instalar, reiniciar el demonio
//! que se quedó con el ejecutable anterior; al desinstalar, parar el propio por su cauce limpio y
//! quitar la entrada de arranque si es de esta instalación.
//!
//! Dueños que se USAN, no se repiten: el servicio por sistema ([`crate::servicio`]: consulta de
//! «¿registrado y de quién?», retirada de la entrada) y el cierre limpio del demonio
//! (`Sistema::apagar_demonio`, el `admin.shutdown` de la tubería). Aquí solo se ordena la secuencia.
//!
//! Reglas, cada una con su porqué:
//! - El demonio se para ANTES de tocar nada más, por el cauce limpio y NUNCA por PID ni por nombre:
//!   `Servicio::desinstalar` termina el proceso por PID en Windows si no responde, así que aquí solo se usa la
//!   retirada de la entrada sin parada y, si el demonio reaparece, se detiene el plan (código 3). Si no se deja parar
//!   en plazo, el plan se detiene sin haber tocado nada (acción [`Tipo::Parar`]).
//! - Se para aunque el arranque automático no esté registrado: un cliente que lo lanza a demanda
//!   lo deja vivo con el ejecutable y los modelos abiertos, y en Windows eso impide borrarlos.
//! - Solo se retira una entrada de arranque que es de ESTA instalación
//!   ([`crate::servicio::Registro::es_propio`]): el supervisor es global por usuario y su nombre no
//!   lleva la raíz, así que la entrada puede ser de otra instalación (la de Node, por ejemplo) y
//!   quitarla la dejaría sin arranque.
//!
//! Al instalar, el reinicio ([`reiniciar_demonio_anterior`]) es de [`Mando`], el mismo del
//! actualizador: aquí solo se decide si hace falta y se cuenta.
//!
//! Puerta pública: [`planificar_parada`], [`planificar_retirada`], [`aplicar_parada`],
//! [`aplicar_retirada`], [`reiniciar_demonio_anterior`], [`sanear_entrada_huerfana`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use super::orden_en_path::orden;
use crate::actualizador::cerrojo;
use crate::rutas::datos_de;
use crate::servicio::ciclo::parar_por_tuberia;
use crate::servicio::consola::Montaje;
use crate::servicio::mando::version_declarada;
use crate::servicio::{Espera, Mando, Mensaje};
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

/// Planifica la retirada de la entrada de arranque automático. Una entrada de OTRA instalación sale
/// como «sin cambios» y no se toca.
pub fn planificar_retirada(montaje: Option<&Montaje>) -> Option<Accion> {
    let (servicio, sistema) = montaje?;
    let registro = servicio.esta_registrado(sistema.as_ref());
    let titulo = "Arranque automático del demonio";
    if let Some(otra) = registro.ajeno {
        return Some(Accion {
            titulo: titulo.to_string(),
            ruta: otra,
            tipo: Tipo::Omitir,
            descripcion: "la entrada registrada es de OTRA instalación: no se toca".to_string(),
            efecto: Efecto::Ninguno,
        });
    }
    registro.es_propio().then(|| Accion {
        titulo: titulo.to_string(),
        ruta: servicio.definicion().raiz.clone(),
        tipo: Tipo::Retirar,
        descripcion: format!(
            "quitar la entrada de arranque de esta instalación ({}); sin ella el demonio ya no arranca con la sesión",
            servicio.plataforma()
        ),
        efecto: Efecto::RetirarArranque,
    })
}

/// Aplica la parada: pide el cierre limpio y espera, con tope, a que deje de responder.
///
/// # Errors
/// [`ErrorInstalador::Externo`] si sigue respondiendo pasado el plazo.
pub fn aplicar_parada(
    montaje: &Montaje,
    espera: Espera,
    cx: &mut Contexto,
) -> Result<(), ErrorInstalador> {
    let (_, sistema) = montaje;
    if sistema.consultar_demonio().is_none() {
        return Ok(());
    }
    cx.consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio por su tubería (admin.shutdown).",
    );
    // La espera a que el demonio haya salido (tubería muda y proceso muerto) es del dueño de la parada.
    parar_por_tuberia(sistema.as_ref(), espera, "desinstalar").map_err(|_| {
        ErrorInstalador::Externo(format!(
            "El demonio sigue en marcha tras {} s: no lo mato. Cierra los clientes que lo usan (Claude Code, tu editor) y repite la desinstalación. No se ha tocado nada más.",
            espera.tope.as_secs()
        ))
    })
}

/// Aplica la retirada de la entrada de arranque (solo la propia: la guarda es del servicio).
///
/// Solo quita la entrada ([`crate::servicio::Servicio::retirar_entrada_propia`]): `retirar_propio`
/// pararía el demonio y en Windows lo mataría por PID si un cliente lo relanzó tras la parada. Si
/// al terminar el demonio responde, se dice y se detiene el plan en vez de matarlo.
///
/// # Errors
/// [`ErrorInstalador::Externo`] con la causa si el supervisor no la quita;
/// [`ErrorInstalador::DemonioVivo`] si el demonio responde tras quitarla.
pub fn aplicar_retirada(montaje: &Montaje, cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let (servicio, sistema) = montaje;
    let mut emitir = |m: Mensaje| cx.consola.linea(m.texto.trim_end());
    servicio
        .retirar_entrada_propia(sistema.as_ref(), &mut emitir)
        .map_err(|e| {
            ErrorInstalador::Externo(format!(
                "No se pudo quitar la entrada de arranque: {e}. Quítala con `{}`.",
                orden(cx.entorno, "servicio uninstall")
            ))
        })?;
    if sistema.consultar_demonio().is_some() {
        return Err(ErrorInstalador::DemonioVivo(
            "La entrada de arranque se quitó, pero el demonio sigue vivo (un cliente lo relanzó): no lo mato. Cierra Claude Code y tu editor y repite la desinstalación. No se ha borrado el motor ni los datos.".to_string(),
        ));
    }
    Ok(())
}

/// Reinicia el demonio en marcha si corre con un ejecutable anterior al instalado: un proceso conserva
/// el ejecutable con el que arrancó, y sin esto la versión nueva no se notaría hasta reiniciarlo a mano.
///
/// Es anterior si declara otra versión o si el de `bin/` se acaba de sustituir (`colocado`: una
/// recompilación lleva el mismo número). Sin demonio en marcha no se arranca ninguno, el de otra
/// instalación no se toca y tras `engram actualizar`, que ya lo reinició, no hay nada que hacer.
///
/// Un fallo se avisa con lo que hay que hacer y no da la instalación por fallida: lo instalado sirve.
pub fn reiniciar_demonio_anterior(mando: &Mando, colocado: bool, cx: &mut Contexto) {
    let Some(estado) = mando.consultar() else {
        return;
    };
    let viva = version_declarada(&estado);
    if !colocado && viva.as_deref() == Some(cx.entorno.version.as_str()) {
        return;
    }
    if let Some(programa) = mando.programa_ajeno(&estado) {
        cx.consola.log(
            Nivel::Aviso,
            &format!("El demonio en marcha es de otra instalación que usa la misma base de datos ({programa}): no lo toco. Esta versión empezará a usarse cuando ese demonio se cierre."),
        );
        return;
    }
    match reiniciar(mando, cx) {
        Ok(version) => cx.consola.log(
            Nivel::Exito,
            &format!("Demonio reiniciado: ya funciona con la versión {version}."),
        ),
        Err(motivo) => cx.consola.log(Nivel::Aviso, &motivo),
    }
}

/// La parada y el arranque bajo el cerrojo de la instalación; `Err` es el aviso para el usuario.
fn reiniciar(mando: &Mando, cx: &mut Contexto) -> Result<String, String> {
    let sin_parar = |motivo: String| {
        format!(
            "El demonio sigue con el ejecutable anterior: {} Para reiniciarlo, repite `{}`.",
            frase(&motivo),
            orden(cx.entorno, "instalar --apply")
        )
    };
    let _testigo = cerrojo::tomar(&datos_de(Path::new(&cx.entorno.raiz)))
        .map_err(|e| sin_parar(e.to_string()))?;
    cx.consola.log(
        Nivel::Info,
        "El demonio en marcha es el anterior: lo reinicio para que use el ejecutable instalado.",
    );
    mando
        .parar("instalar")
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

/// Pide al servicio que retire una entrada de arranque propia que quedó rota (ver
/// [`crate::servicio::entorno::sanear_entrada_huerfana`]); aquí solo se cuenta lo que diga.
///
/// De MEJOR ESFUERZO, a propósito: un fallo se muestra como aviso y la instalación sigue y acaba
/// igual. Corre también sobre una raíz ya instalada (`instalar` es idempotente y es lo que relanza
/// el actualizador), que es justo donde puede haber quedado una entrada colgando de una versión
/// anterior.
pub fn sanear_entrada_huerfana(raiz: &Path, consola: &mut super::consola::Consola) {
    let mut emitir = |m: Mensaje| consola.log(Nivel::Aviso, &m.texto);
    if let Err(e) = crate::servicio::entorno::sanear_entrada_huerfana(raiz, &mut emitir) {
        consola.log(
            Nivel::Aviso,
            &format!("No se pudo revisar la entrada de arranque del servicio: {e}"),
        );
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::consola::Consola;
    use crate::instalador::pruebas_node::Maquina;
    use crate::servicio::doble::SistemaFalso;
    use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Reinicia en una máquina de juguete (instalada: la versión de su entorno) con el demonio que
    /// monta `demonio`, y devuelve lo que se dijo y lo que se pidió al sistema.
    fn correr(
        nombre: &str,
        colocado: bool,
        demonio: impl FnOnce(SistemaFalso) -> SistemaFalso,
    ) -> (String, Vec<String>) {
        let m = Maquina::nueva(nombre, false);
        assert_eq!(m.entorno.version, INSTALADA);
        let datos = datos_de(Path::new(&m.entorno.raiz));
        std::fs::create_dir_all(&datos).unwrap();
        let notas = Rc::new(RefCell::new(Vec::new()));
        let sistema = demonio(SistemaFalso::nuevo(None, notas.clone()).vigilando_cerrojo(datos));
        let definicion = Definicion {
            raiz: m.entorno.raiz.clone(),
            orden: OrdenLanzada::demonio_de_rust("engram"),
            home: None,
            xdg_config: None,
            log_demonio: String::new(),
        };
        let servicio = crear(PlataformaServicio::Windows, definicion).unwrap();
        let mando = Mando::de_montaje((servicio, Box::new(sistema)));
        // La consulta del registro al montar el mando no es del reinicio.
        notas.borrow_mut().clear();
        let (mut consola, memoria) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &m.entorno,
            consola: &mut consola,
        };
        reiniciar_demonio_anterior(&mando, colocado, &mut cx);
        let pedido = notas.borrow().clone();
        (memoria.texto(), pedido)
    }

    /// La versión de [`Maquina`], que es la instalada.
    const INSTALADA: &str = "9.9.9";
    const REINICIO: [&str; 3] = ["apagar_demonio instalar", "cerrojo true", "lanzar_demonio"];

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
}
