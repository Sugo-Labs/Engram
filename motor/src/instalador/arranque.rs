//! El demonio y el arranque automático en la desinstalación: parar el demonio propio por su cauce
//! limpio y quitar la entrada de arranque si es de esta instalación.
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
//! Puerta pública: [`Tiempos`], [`planificar_parada`], [`planificar_retirada`], [`aplicar_parada`],
//! [`aplicar_retirada`], [`sanear_entrada_huerfana`].

use super::accion::{Accion, Efecto, Tipo};
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use crate::servicio::ciclo::parar_de_verdad;
use crate::servicio::consola::Montaje;
use crate::servicio::{Espera, Mensaje};
use std::time::Duration;

/// Plazos de la parada del demonio.
#[derive(Debug, Clone, Copy)]
pub struct Tiempos {
    /// Cuánto se espera a que el demonio deje de responder tras pedirle el cierre.
    pub parada: Duration,
    /// Intervalo de sondeo.
    pub sondeo: Duration,
}

impl Tiempos {
    /// Los plazos del producto.
    pub const REALES: Tiempos = Tiempos {
        parada: Espera::PARADA.tope,
        sondeo: Espera::PARADA.sondeo,
    };
}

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
    tiempos: Tiempos,
    cx: &mut Contexto,
) -> Result<(), ErrorInstalador> {
    let (_, sistema) = montaje;
    if sistema.consultar_demonio().is_none() {
        return Ok(());
    }
    cx.consola.log(
        super::consola::Nivel::Info,
        "Pido el cierre limpio al demonio por su tubería (admin.shutdown).",
    );
    // La espera a que el demonio haya salido (tubería muda y proceso muerto) es del dueño de la parada.
    let espera = Espera {
        tope: tiempos.parada,
        sondeo: tiempos.sondeo,
    };
    parar_de_verdad(sistema.as_ref(), espera, &mut || {
        sistema.apagar_demonio("desinstalar");
        Ok(Mensaje::detalle("cierre pedido por la tubería"))
    })
    .map(|_| ())
    .map_err(|_| {
        ErrorInstalador::Externo(format!(
            "El demonio sigue en marcha tras {} s: no lo mato. Cierra los clientes que lo usan (Claude Code, tu editor) y repite la desinstalación. No se ha tocado nada más.",
            tiempos.parada.as_secs()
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
                "No se pudo quitar la entrada de arranque: {e}. Quítala con `engram servicio uninstall`."
            ))
        })?;
    if sistema.consultar_demonio().is_some() {
        return Err(ErrorInstalador::DemonioVivo(
            "La entrada de arranque se quitó, pero el demonio sigue vivo (un cliente lo relanzó): no lo mato. Cierra Claude Code y tu editor y repite la desinstalación. No se ha borrado el motor ni los datos.".to_string(),
        ));
    }
    Ok(())
}

/// Pide al servicio que retire una entrada de arranque propia que quedó rota (ver
/// [`crate::servicio::entorno::sanear_entrada_huerfana`]); aquí solo se cuenta lo que diga.
///
/// De MEJOR ESFUERZO, a propósito: un fallo se muestra como aviso y la instalación sigue y acaba
/// igual. Corre también sobre una raíz ya instalada (`instalar` es idempotente y es lo que relanza
/// el actualizador), que es justo donde puede haber quedado una entrada colgando de una versión
/// anterior.
pub fn sanear_entrada_huerfana(raiz: &std::path::Path, consola: &mut super::consola::Consola) {
    let mut emitir = |m: Mensaje| consola.log(super::consola::Nivel::Aviso, &m.texto);
    if let Err(e) = crate::servicio::entorno::sanear_entrada_huerfana(raiz, &mut emitir) {
        consola.log(
            super::consola::Nivel::Aviso,
            &format!("No se pudo revisar la entrada de arranque del servicio: {e}"),
        );
    }
}
