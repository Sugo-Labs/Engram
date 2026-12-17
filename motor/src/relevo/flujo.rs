//! La secuencia del relevo y sus textos: un orquestador fino que pide cada cosa a su dueño.
//!
//! Orden de los pasos y por qué (cada uno es idempotente y ninguno toca la carpeta de Node):
//! 1. Hallazgo y precondiciones, SIN escribir: una carpeta destino ajena detiene el relevo antes de
//!    copiar nada. Un demonio de Node en marcha se anuncia como un paso más del plan.
//! 2. Solo con `--apply`: se pone la marca «traslado en curso» ([`marca`]; una ya presente y válida
//!    se respeta) para que un Node que la conozca no reabra su base durante la copia.
//!    Quien la pone la retira si el relevo no termina bien (nadie más lo hace); una ya presente no
//!    es suya y no la retira salvo al confirmar. Después se cierran los procesos de escucha («oídos»)
//!    de ESA instalación de Node: uno por sesión de cliente abierta, conectado a su demonio y que lo
//!    vuelve a arrancar a los pocos segundos de pararlo (la 4.x no ofrece ningún cauce para pedirles
//!    que salgan ni respeta la marca). No guardan datos, así que se terminan por PID y se confirma
//!    que han muerto ([`Procesos`]; se reconocen por su guion, `<raíz>/bin/hook-oido.js`, con la
//!    regla de rutas de [`super::hallazgo`]). Si alguno no muere, código 3 sin copiar nada. Y solo
//!    entonces se PARA el demonio de Node por su cauce propio (`admin.shutdown` por su tubería, la
//!    orden que usa su `service stop`) y se espera, con tope, a que deje de responder. Va antes de
//!    leer el corpus para que la copia no sea en caliente. Al DEMONIO jamás se le mata por PID ni
//!    por nombre de proceso (tiene la base abierta). Si un gestor de arranque (o una sesión de un
//!    cliente que lo lanza a demanda) lo relanza, se detecta en una ventana de vigilancia y se sale
//!    sin copiar: copiar con él vivo es lo que esta parada existe para evitar.
//! 3. Raíz nueva con su marcador y el cerrojo de la instalación (el mismo del actualizador).
//! 4. `.env` con las rutas puestas al día; es lo primero porque dice dónde van el corpus y los
//!    modelos de la nueva.
//! 5. Corpus: instantánea consistente y verificada ([`super::base`]); nunca pisa un corpus con
//!    memorias del destino (ni uno que no se pueda examinar). Una base SIN memorias (la que deja
//!    `instalar --sin-trasladar`) no cuenta como corpus: se aparta junto a ella con nombre fechado
//!    y en su sitio va el del usuario (D-737). Si el demonio de la 5.0 de ese destino está en
//!    marcha, se le pide el cierre limpio por el mismo cauce que al de Node ANTES de tocar nada
//!    (antes incluso de poner la marca o parar a Node); si no para, código 3. Justo antes de
//!    apartarla se vuelve a preguntar: un cliente puede haberlo relanzado a demanda.
//! 6. Modelos y ficheros del usuario ([`super::traslado`]); un modelo que no se pueda copiar con
//!    su huella se descarta y lo descargará `engram preparar`.
//! 7. Se suelta el cerrojo y se llama a la primera instalación (`instalar --en`), que coloca el
//!    ejecutable, cablea los clientes y prepara la base: la primera apertura MIGRA la copia (con su
//!    copia previa en `pre-5.0.0/`).
//! 8. Solo si Node ya tenía arranque automático, se sustituye su entrada por la de esta instalación,
//!    anunciándolo; sin entrada previa no se registra nada.
//!
//! Si no para en plazo, o vuelve a responder en la vigilancia, se explica qué hacer y se sale con 3
//! sin haber copiado nada. La vigilancia no cubre la propia copia: un cliente que lo lance a demanda
//! mientras se copia dejaría una copia que pudo ser en caliente sin saberlo. Por eso, al terminar la
//! copia del corpus se vuelve a preguntar; si responde, se descarta la copia (recién hecha, nuestra)
//! y se sale con 3 igualmente. Tras haberlo parado, termine bien o mal, el último mensaje dice
//! cómo volver a arrancarlo (el relevo no lo relanza: la carpeta de Node no se toca).
//!
//! Códigos de salida: 0 hecho o simulación; 1 falló un paso (lo hecho es consistente y repetir el
//! relevo lo completa); 2 no hay una instalación de Node que relevar, hay varias o el uso es
//! erróneo; 3 una precondición no se cumple (un proceso de escucha de Node no se deja cerrar, Node
//! o el demonio de la instalación nueva no se dejan parar, o Node vuelve a responder durante la
//! copia) y no se ha copiado nada;
//! 4 hecho, pero falta bajar el modelo (el código de la primera instalación, que el relevo propaga:
//! [`primera::SALIDA_SIN_MODELO`]).
//!
//! Todo lo que toca el mundo entra por [`Mundo`] para probarlo sin sistema real.
//!
//! Puerta pública: [`ejecutar`], [`Opciones`], [`Mundo`], [`Demonio`], [`Procesos`], [`Tiempos`].

use super::base::{self, Destino, Resultado as ResultadoBase};
use super::config::{self, Informe};
use super::error::ErrorRelevo;
use super::hallazgo::{buscar, Hallazgo, InstalacionNode, Pistas};
use super::inventario::ficheros_del_usuario;
use super::marca::{self, Puesta};
use super::procesos::{self, Clase, Procesos};
use super::traslado::{trasladar, Clase as ClaseTraslado, Resultado as ResultadoTraslado};
use crate::actualizador::cerrojo;
use crate::formato::formatear_bytes;
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::opciones::Opciones as InstalarOpciones;
use crate::instalador::primera;
use crate::modelos::descarga::Modelo;
use crate::plazos::limite_tras;
use crate::proceso::Proceso;
use crate::rutas::{instalacion, Rutas};
use crate::servicio::{consola::Montaje, Mensaje};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Lo que pide el usuario.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opciones {
    /// Carpeta de la instalación de Node (`--desde`); sin ella se busca.
    pub desde: Option<PathBuf>,
    /// Carpeta de la instalación nueva (`--en`); sin ella, la de por defecto del sistema.
    pub en: Option<PathBuf>,
    /// Aplicar de verdad; sin ello es una simulación.
    pub aplicar: bool,
    /// No preparar el modelo al terminar la instalación.
    pub sin_modelo: bool,
    /// No mirar ni tocar el arranque automático.
    pub sin_arranque: bool,
}

/// Un demonio de Engram visto desde el relevo: el de la 4.x (Node) o el de la 5.0 de la instalación
/// nueva. Los dos hablan el mismo protocolo por la tubería que sale de la ruta de su base, así que
/// un solo cauce sirve para ambos. `raiz` y `base` dicen de qué instalación es.
pub trait Demonio {
    /// ¿Sigue vivo el demonio de esa instalación? Responder por su tubería o, si ya no responde
    /// pero se le conoce el PID, que ese proceso siga existiendo (cierra la base DESPUÉS de dejar
    /// de contestar). Solo lee: preguntar no lo arranca.
    fn sigue_vivo(&self, raiz: &Path, base: &Path) -> bool;

    /// Le pide el cierre limpio (`admin.shutdown`). `false` si no había nadie que lo oyera. Nunca
    /// mata nada: si no obedece, lo detecta [`Tiempos::parada`].
    fn pedir_cierre(&self, raiz: &Path, base: &Path) -> bool;
}

/// Plazos de la parada de Node.
#[derive(Debug, Clone, Copy)]
pub struct Tiempos {
    /// Cuánto se espera a que Node termine tras pedirle el cierre.
    pub parada: Duration,
    /// Intervalo de sondeo.
    pub sondeo: Duration,
    /// Ventana en la que se comprueba que no lo relanza un cliente que lo lanza a demanda.
    pub vigilancia: Duration,
    /// Ventana si Node tenía arranque automático: un supervisor con reintento tarda en relanzar
    /// (launchd espera unos diez segundos), así que mirar poco daría un falso «ya está parado».
    pub vigilancia_con_arranque: Duration,
}

impl Tiempos {
    /// Los plazos del producto.
    pub const REALES: Tiempos = Tiempos {
        parada: Duration::from_secs(30),
        sondeo: Duration::from_millis(200),
        vigilancia: Duration::from_secs(2),
        vigilancia_con_arranque: Duration::from_secs(12),
    };
}

/// Todo lo que el relevo toma del mundo exterior.
pub struct Mundo<'a> {
    /// Directorio de trabajo (una de las señales del hallazgo).
    pub directorio_de_trabajo: PathBuf,
    /// Carpeta de instalación por defecto del sistema, si la hay.
    pub carpeta_por_defecto: Option<PathBuf>,
    /// Raíces a las que apuntan las entradas viejas de Node en la configuración de los clientes
    /// (las lee `instalador::rastro_node`): otra señal del hallazgo, la que encuentra una 4.x que
    /// no está en el directorio de trabajo.
    pub entradas_de_cliente: Vec<PathBuf>,
    /// Hora actual en ms (fecha los comentarios del `.env` y el nombre de una base vacía apartada).
    pub ahora_ms: i64,
    /// El demonio de Node sobre el corpus de esa instalación.
    pub demonio_node: &'a dyn Demonio,
    /// El demonio de la 5.0 de la instalación nueva (solo importa si su corpus está vacío y se va a
    /// sustituir).
    pub demonio_destino: &'a dyn Demonio,
    /// Los procesos del sistema (los de escucha de la 4.x se cierran antes de parar su demonio).
    pub procesos: &'a dyn Procesos,
    /// Plazos de su parada.
    pub tiempos: Tiempos,
    /// Monta el servicio de arranque de la instalación nueva (`None` si el sistema no lo admite).
    pub arranque: &'a dyn Fn(&Path) -> Option<Montaje>,
    /// Primera instalación sobre la raíz nueva (`instalar --en --apply`); el `bool` es si prepara el
    /// modelo al terminar (falso con `--sin-modelo`). Devuelve su código de salida.
    pub instalar_raiz: &'a dyn Fn(&Path, bool, &mut Consola) -> i32,
}

/// Ejecuta el relevo y devuelve el código de salida (ver la cabecera del módulo).
pub fn ejecutar(opciones: &Opciones, mundo: &Mundo<'_>, consola: &mut Consola) -> i32 {
    consola.linea(&format!(
        "\n  SUGO Engram — relevo desde Node{}",
        if opciones.aplicar {
            ""
        } else {
            "  [simulación: no se escribe nada sin --apply]"
        }
    ));
    let Some(destino) = opciones
        .en
        .clone()
        .or_else(|| mundo.carpeta_por_defecto.clone())
    else {
        consola.log(
            Nivel::Error,
            "No hay carpeta de instalación por defecto en este sistema: indica una con --en <carpeta>.",
        );
        return 2;
    };
    let destino = std::path::absolute(&destino).unwrap_or(destino);

    // Entrada de arranque ajena: es una señal del hallazgo y, si es de Node, la decisión de si
    // hay que sustituirla. Se mira UNA vez (solo lectura).
    let montaje = if opciones.sin_arranque {
        None
    } else {
        (mundo.arranque)(&destino)
    };
    let registro = montaje
        .as_ref()
        .map(|(s, sis)| s.esta_registrado(sis.as_ref()));
    // Una consulta que no llegó a hacerse no es un «no»: se dice en el plan, no se da por ausente.
    let arranque_sin_comprobar = registro.as_ref().is_some_and(|r| r.sin_comprobar);
    let entrada_ajena = registro.and_then(|r| r.ajeno).map(PathBuf::from);

    let nodo = match elegir(opciones, mundo, entrada_ajena.clone(), consola) {
        Ok(n) => n,
        Err(codigo) => return codigo,
    };
    let tenia_arranque = entrada_ajena
        .as_deref()
        .is_some_and(|r| nodo.es_la_misma(r));
    if let Some(r) = entrada_ajena.as_deref().filter(|_| !tenia_arranque) {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Hay una entrada de arranque de otra instalación ({}) que no es la de Node: no se toca.",
                r.display()
            ),
        );
    }

    if let Err(motivo) = comprobar_destino(&nodo, &destino) {
        consola.log(Nivel::Error, &motivo);
        return 3;
    }
    let en_marcha = mundo.demonio_node.sigue_vivo(nodo.raiz(), &nodo.base());
    // Se buscan una vez (solo lectura): el plan los cuenta y la parada cierra esos mismos.
    let oidos = oidos_de_node(&nodo, mundo);
    let corpus = CorpusNuevo::examinar(&destino, mundo);
    imprimir_plan(
        consola,
        &Previo {
            nodo: &nodo,
            destino: &destino,
            corpus: corpus.as_ref(),
            tenia_arranque,
            arranque_sin_comprobar,
            en_marcha,
            oidos: oidos.as_deref(),
        },
        opciones,
    );
    if !opciones.aplicar {
        consola.log(Nivel::Info, "Añade --apply para hacerlo.");
        return 0;
    }
    // Lo primero que se hace de verdad: si el demonio de la nueva no se deja parar, no se ha tocado
    // nada (ni la marca de Node ni su demonio).
    if let Some(c) = corpus.as_ref().filter(|c| c.demonio_en_marcha) {
        if let Err(codigo) = parar_destino(mundo, &destino, &c.ruta, consola) {
            return codigo;
        }
    }
    // Antes de parar a Node: es lo que impide que se relance y escriba durante todo lo que sigue.
    // Sin ella el relevo no empieza; una ya presente y válida se respeta y no es nuestra.
    let marca_propia = match marca::poner(&nodo, mundo.ahora_ms) {
        Ok(p) => p == Puesta::Nueva,
        Err(e) => {
            consola.log(Nivel::Error, &format!("{e}"));
            return 1;
        }
    };
    // Los oídos, antes que el demonio: con ellos vivos, lo relanzarían a los pocos segundos de
    // pararlo (y también, sin demonio en marcha, durante la copia).
    let parada = cerrar_oidos(mundo, oidos.as_deref(), consola).and_then(|()| {
        if en_marcha {
            parar_node(mundo, &nodo, tenia_arranque, consola)
        } else {
            Ok(())
        }
    });
    let codigo = match parada {
        Err(codigo) => codigo,
        Ok(()) => copiar_e_instalar(
            opciones,
            mundo,
            &nodo,
            &destino,
            montaje,
            tenia_arranque,
            consola,
        ),
    };
    // Una sola regla: quien pone la marca la retira si el relevo no termina bien. En éxito (y en
    // «instalado, falta el modelo», que ya pasó por la confirmación) la retiró `copiar_e_instalar`.
    // Si no, nadie más la quitaría y Node se quedaría sin demonio ni memoria en silencio hasta
    // repetir el relevo con éxito. Una marca ya presente no es nuestra.
    if codigo != 0 && codigo != primera::SALIDA_SIN_MODELO {
        soltar_marca_propia(&nodo, marca_propia, consola);
    }
    // Tras la parada Node queda apagado, haya salido bien o mal: el usuario tiene que saber cómo
    // volver a él.
    if en_marcha {
        consola.log(Nivel::Info, VOLVER_A_ARRANCAR_NODE);
    }
    codigo
}

/// Quita la marca si la puso este relevo y no terminó bien: Node sigue siendo la instalación
/// viva y la marca lo bloquearía sin motivo. Una marca ya presente no es nuestra y no se toca. Si
/// no se puede quitar, se avisa con la ruta (el código de salida es el del fallo original).
fn soltar_marca_propia(nodo: &InstalacionNode, propia: bool, consola: &mut Consola) {
    if !propia {
        return;
    }
    if let Err(e) = marca::retirar(nodo) {
        consola.log(
            Nivel::Aviso,
            &format!("{e}. Bórrala a mano: {}", marca::ruta(nodo).display()),
        );
    }
}

/// Cómo volver a arrancar el demonio de Node que el relevo ha parado.
const VOLVER_A_ARRANCAR_NODE: &str = "El demonio de Node sigue parado: el relevo no lo relanza. Para volver a arrancarlo, en su carpeta: `node bin/service.js start` si lo tenías como servicio; si no, se arranca solo al abrir un cliente que lo use.";

/// Qué hacer cuando algo vuelve a arrancar el demonio de Node: la causa habitual son las sesiones
/// abiertas de los clientes que lo usan (cada una lo relanza a demanda). Una sola redacción para
/// todos los mensajes que lo aconsejan.
const CIERRA_LAS_SESIONES: &str = "Cierra las sesiones de los clientes que usan la 4.x (Claude Code, tu editor), o no las uses durante el traslado";

/// Los procesos de escucha de ESTA instalación de Node (la clase la decide [`procesos`]). `None`
/// si no se pudieron enumerar los procesos.
fn oidos_de_node(nodo: &InstalacionNode, mundo: &Mundo<'_>) -> Option<Vec<Proceso>> {
    let lista = mundo.procesos.listar()?;
    Some(
        procesos::de_la_instalacion(nodo, &lista)
            .into_iter()
            .filter(|h| h.clase == Clase::Oido)
            .map(|h| h.proceso)
            .collect(),
    )
}

/// Cierra los procesos de escucha de la 4.x y confirma que han muerto. `Err(3)` (ya explicado) si
/// alguno sigue vivo: con él, el demonio de Node volvería a arrancar durante la copia. Sin oídos (o
/// sin poder buscarlos, ya avisado en el plan) no hace nada.
fn cerrar_oidos(
    mundo: &Mundo<'_>,
    oidos: Option<&[Proceso]>,
    consola: &mut Consola,
) -> Result<(), i32> {
    let Some(oidos) = oidos.filter(|o| !o.is_empty()) else {
        return Ok(());
    };
    consola.seccion("Procesos de escucha de la 4.x");
    let vivos: Vec<String> = oidos
        .iter()
        .filter(|p| !mundo.procesos.terminar(**p))
        .map(|p| p.pid.to_string())
        .collect();
    if !vivos.is_empty() {
        consola.log(
            Nivel::Error,
            &format!(
                "No se han podido cerrar {} de los {} procesos de escucha de la 4.x (PID {}): mientras sigan vivos volverían a arrancar su demonio durante la copia. {CIERRA_LAS_SESIONES}, y repite este comando. No se ha copiado nada.",
                vivos.len(),
                oidos.len(),
                vivos.join(", ")
            ),
        );
        return Err(3);
    }
    consola.log(
        Nivel::Exito,
        &format!("{} proceso(s) de escucha de la 4.x cerrados.", oidos.len()),
    );
    Ok(())
}

/// Pide a Node el cierre limpio y comprueba que termina y que nadie lo relanza. `Err(3)` (ya
/// explicado) si no para en plazo o vuelve a responder: en ambos casos no se ha copiado nada.
fn parar_node(
    mundo: &Mundo<'_>,
    nodo: &InstalacionNode,
    tenia_arranque: bool,
    consola: &mut Consola,
) -> Result<(), i32> {
    consola.seccion("Parada del demonio de Node");
    consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio de Node por su tubería (admin.shutdown).",
    );
    let t = mundo.tiempos;
    let (raiz, base) = (nodo.raiz(), nodo.base());
    if !pedir_y_esperar_parada(mundo.demonio_node, raiz, &base, t) {
        // Lo que de verdad ocurre casi siempre: el demonio obedece, pero una sesión abierta de un
        // cliente lo vuelve a arrancar a demanda antes de que venza el plazo, y la consulta ve al
        // nuevo. Decir solo «sigue en marcha» mandaba a pararlo a mano, que no sirve de nada.
        consola.log(
            Nivel::Error,
            &format!(
                "El demonio de Node sigue respondiendo {} s después de pedirle el cierre: o no lo ha atendido o, lo más habitual, una sesión abierta de un cliente lo ha vuelto a arrancar al verlo parado. Tiene el corpus abierto y no lo mato. {CIERRA_LAS_SESIONES}, y repite este comando; si lo registraste como servicio, páralo también en su carpeta con `node bin/service.js stop`. No se ha copiado nada.",
                t.parada.as_secs()
            ),
        );
        return Err(3);
    }
    let vigilar = if tenia_arranque {
        t.vigilancia_con_arranque
    } else {
        t.vigilancia
    };
    let fin = limite_tras(Instant::now(), vigilar);
    while Instant::now() < fin {
        if mundo.demonio_node.sigue_vivo(raiz, &base) {
            consola.log(
                Nivel::Error,
                &format!(
                    "El demonio de Node ha vuelto a arrancar tras pararlo (lo relanza su gestor de arranque o una sesión abierta de un cliente que lo usa): copiar el corpus con él vivo lo dejaría desfasado. {CIERRA_LAS_SESIONES}, o desactiva su arranque (en su carpeta, `node bin/service.js uninstall`), y repite este comando. No se ha copiado nada."
                ),
            );
            return Err(3);
        }
        std::thread::sleep(t.sondeo);
    }
    consola.log(Nivel::Exito, "Demonio de Node parado.");
    Ok(())
}

/// Pide el cierre limpio a un demonio y espera, con tope, a que deje de estar vivo. `true` si paró.
/// Una sola espera para los dos demonios del relevo: misma regla, mismo cauce, nunca se mata.
fn pedir_y_esperar_parada(demonio: &dyn Demonio, raiz: &Path, base: &Path, t: Tiempos) -> bool {
    demonio.pedir_cierre(raiz, base);
    let limite = limite_tras(Instant::now(), t.parada);
    while demonio.sigue_vivo(raiz, base) {
        if Instant::now() >= limite {
            return false;
        }
        std::thread::sleep(t.sondeo);
    }
    true
}

/// Para el demonio de la 5.0 de la instalación nueva, cuyo corpus vacío se va a sustituir: con él
/// vivo, apartar la base le quitaría el fichero que tiene abierto. `Err(3)` (ya explicado) si no
/// para en plazo; entonces no se ha tocado nada.
fn parar_destino(
    mundo: &Mundo<'_>,
    destino: &Path,
    base: &Path,
    consola: &mut Consola,
) -> Result<(), i32> {
    consola.seccion("Parada del demonio de la instalación nueva");
    consola.log(
        Nivel::Info,
        "Pido el cierre limpio al demonio de Engram 5.0 de la instalación nueva por su tubería (admin.shutdown): su corpus está vacío y se va a sustituir por el tuyo.",
    );
    if !pedir_y_esperar_parada(mundo.demonio_destino, destino, base, mundo.tiempos) {
        consola.log(
            Nivel::Error,
            &format!(
                "El demonio de la instalación nueva sigue en marcha tras {} s: no lo mato. Cierra los clientes que lo usan (Claude Code, tu editor) y repite este comando. No se ha tocado nada.",
                mundo.tiempos.parada.as_secs()
            ),
        );
        return Err(3);
    }
    consola.log(Nivel::Exito, "Demonio de la instalación nueva parado.");
    Ok(())
}

/// Lo que se sabe, antes de empezar, de la base de la instalación nueva (la regla es de
/// [`base::examinar_destino`]; aquí solo se guarda para el plan y la parada).
struct CorpusNuevo {
    /// Ruta de la base según el `.env` de la nueva.
    ruta: PathBuf,
    /// Qué hay en ella.
    estado: Destino,
    /// ¿Está en marcha el demonio de la nueva? Solo se mira si la base está vacía (es el único caso
    /// en que el relevo la toca).
    demonio_en_marcha: bool,
}

impl CorpusNuevo {
    /// `None` si el `.env` de la nueva no se puede leer: el plan no lo adivina y la copia lo dirá
    /// con su error.
    fn examinar(destino: &Path, mundo: &Mundo<'_>) -> Option<Self> {
        let ruta = config::base_de_la_nueva(destino).ok()?;
        let estado = base::examinar_destino(&ruta);
        let demonio_en_marcha =
            estado == Destino::SinMemorias && mundo.demonio_destino.sigue_vivo(destino, &ruta);
        Some(Self {
            ruta,
            estado,
            demonio_en_marcha,
        })
    }
}

/// Pasos 2 a 7: copia de los datos, primera instalación y sustitución del arranque.
fn copiar_e_instalar(
    opciones: &Opciones,
    mundo: &Mundo<'_>,
    nodo: &InstalacionNode,
    destino: &Path,
    montaje: Option<Montaje>,
    tenia_arranque: bool,
    consola: &mut Consola,
) -> i32 {
    match copiar_datos(nodo, destino, mundo, consola) {
        Ok(Copia::Completa) => {}
        Ok(Copia::NodeVolvio) => {
            consola.log(
                Nivel::Error,
                &format!(
                    "El demonio de Node ha vuelto a responder mientras se copiaba el corpus (lo relanza una sesión abierta de un cliente que lo usa, o su gestor de arranque): la copia pudo ser en caliente y se ha descartado. {CIERRA_LAS_SESIONES}, o desactiva su arranque, y repite este comando. El corpus no se ha copiado."
                ),
            );
            return 3;
        }
        Ok(Copia::DestinoVivo) => {
            consola.log(
                Nivel::Error,
                "El demonio de Engram 5.0 de la instalación nueva está en marcha (un cliente que lo lanza a demanda lo ha arrancado): su corpus vacío no se ha tocado y el tuyo no se ha copiado. Cierra los clientes que lo usan (Claude Code, tu editor) y repite este comando.",
            );
            return 3;
        }
        Err(e) => {
            consola.log(Nivel::Error, &format!("{e}"));
            consola.log(
                Nivel::Info,
                "La carpeta de Node no se ha tocado. Lo ya copiado es consistente y repetir el relevo lo completa sin duplicar ni pisar nada.",
            );
            return 1;
        }
    }

    // Instalar la raíz: ejecutable, datos de producto, cableado de clientes y `preparar`.
    consola.seccion("Instalación de Engram 5.0");
    let codigo = (mundo.instalar_raiz)(destino, !opciones.sin_modelo, consola);
    // «Instalado, falta el modelo» no es un fallo: el relevo sigue (arranque, aviso final) y lo
    // propaga como su propio código de salida, para que quien lo lance sepa que falta `preparar`.
    let sin_modelo = codigo == primera::SALIDA_SIN_MODELO;
    if codigo != 0 && !sin_modelo {
        consola.log(
            Nivel::Error,
            "La instalación no terminó. Los datos ya están copiados; repite `engram relevo --apply` para completarla (es idempotente).",
        );
        return codigo;
    }

    if tenia_arranque {
        if let Some(montaje) = montaje {
            if !sustituir_arranque(&montaje, consola) {
                return 1;
            }
        }
    }
    // Confirmado (todo copiado, instalado y, si procede, el arranque sustituido): Node ya no tiene
    // nada que esperar. Si la marca no se puede retirar no se da por terminado: dejarla bloquearía
    // el demonio de Node para siempre y repetir el relevo la reintenta.
    if let Err(e) = marca::retirar(nodo) {
        consola.log(Nivel::Error, &format!("{e}"));
        return 1;
    }
    consola.log(
        Nivel::Exito,
        &format!(
            "Relevo terminado. La instalación de Node de {} no se ha modificado.",
            nodo.raiz().display()
        ),
    );
    consola.log(
        Nivel::Info,
        "Reinicia tus clientes (Claude Code, etc.) para que usen la instalación nueva. Si alguno apuntaba a Node por un cable que Engram no gestiona (p. ej. un `claude mcp add` de usuario), cámbialo a mano.",
    );
    if sin_modelo {
        consola.log(
            Nivel::Aviso,
            "Relevo hecho, pero falta bajar el modelo: ejecuta `engram preparar` con red (el motor no responderá hasta entonces).",
        );
        return primera::SALIDA_SIN_MODELO;
    }
    0
}

/// Decide cuál es LA instalación de Node, o el código con el que salir (ya explicado).
fn elegir(
    opciones: &Opciones,
    mundo: &Mundo<'_>,
    entrada_de_arranque: Option<PathBuf>,
    consola: &mut Consola,
) -> Result<InstalacionNode, i32> {
    let Hallazgo {
        mut encontradas,
        descartadas,
        otras,
    } = buscar(&Pistas {
        indicada: opciones.desde.clone(),
        directorios: vec![mundo.directorio_de_trabajo.clone()],
        entrada_de_arranque,
        entradas_de_cliente: mundo.entradas_de_cliente.clone(),
    });
    for (dir, motivo) in &descartadas {
        consola.log(
            Nivel::Aviso,
            &format!("{} descartada: {motivo}.", dir.display()),
        );
    }
    // La indicada con --desde manda (regla del hallazgo, D-738): las demás solo se nombran.
    if !otras.is_empty() {
        let nombres: Vec<String> = otras
            .iter()
            .map(|n| format!("{} (versión {})", n.raiz().display(), n.version()))
            .collect();
        consola.log(
            Nivel::Aviso,
            &format!(
                "Hay otras instalaciones de Node a la vista que no se tocan: {}. Se usa la indicada con --desde.",
                nombres.join("; ")
            ),
        );
    }
    match encontradas.len() {
        0 => {
            consola.log(
                Nivel::Error,
                "No he encontrado una instalación de Node de Engram que relevar. Si la tienes en otra carpeta, indícala con --desde <carpeta>. Para instalar desde cero: engram instalar --en <carpeta>.",
            );
            Err(2)
        }
        1 => Ok(encontradas.remove(0)),
        _ => {
            consola.log(
                Nivel::Error,
                "Hay varias instalaciones de Node y no voy a elegir por ti (ni a fundir sus corpus). Indica cuál con --desde <carpeta>:",
            );
            for n in &encontradas {
                let por_que: Vec<&str> = n.evidencias().iter().map(|e| e.texto()).collect();
                consola.log(
                    Nivel::Info,
                    &format!(
                        "{} (versión {}; {})",
                        n.raiz().display(),
                        n.version(),
                        por_que.join("; ")
                    ),
                );
            }
            Err(2)
        }
    }
}

/// El destino no puede ser ni estar dentro de la carpeta de Node (escribir ahí la modificaría) y
/// debe admitir la instalación (el dueño de esa regla es la primera instalación).
fn comprobar_destino(nodo: &InstalacionNode, destino: &Path) -> Result<(), String> {
    if nodo.es_la_misma(destino) || nodo.contiene(&destino.to_string_lossy()).is_some() {
        return Err(format!(
            "La carpeta de destino ({}) es la de Node o está dentro de ella: la instalación de Node no se toca. Elige otra con --en <carpeta>.",
            destino.display()
        ));
    }
    primera::examinar(destino).map(|_| ())
}

/// Tamaño legible de un fichero, o «no existe».
fn tamano(ruta: &Path) -> String {
    std::fs::metadata(ruta)
        .ok()
        .filter(|m| m.is_file())
        .map_or("no existe".to_string(), |m| formatear_bytes(m.len() as f64))
}

/// Lo que se sabe antes de empezar y enseña el plan (todo de solo lectura).
#[derive(Clone, Copy)]
struct Previo<'a> {
    nodo: &'a InstalacionNode,
    destino: &'a Path,
    corpus: Option<&'a CorpusNuevo>,
    tenia_arranque: bool,
    /// No se pudo consultar el arranque automático de Node (no es lo mismo que «no tenía»).
    arranque_sin_comprobar: bool,
    en_marcha: bool,
    /// Los procesos de escucha de la 4.x; `None` si no se pudieron buscar.
    oidos: Option<&'a [Proceso]>,
}

fn imprimir_plan(consola: &mut Consola, previo: &Previo<'_>, opciones: &Opciones) {
    let Previo {
        nodo,
        destino,
        corpus,
        tenia_arranque,
        arranque_sin_comprobar,
        en_marcha,
        oidos,
    } = *previo;
    consola.seccion("Plan");
    consola.log(
        Nivel::Info,
        &format!(
            "Instalación de Node (versión {}): {}",
            nodo.version(),
            nodo.raiz().display()
        ),
    );
    consola.log(
        Nivel::Info,
        &format!("Instalación nueva: {}", destino.display()),
    );
    consola.log(
        Nivel::Plan,
        "La carpeta de Node NO se modifica: ni se borra ni se mueve nada; el corpus y los modelos se COPIAN.",
    );
    match oidos {
        Some([]) => {}
        Some(o) => consola.log(
            Nivel::Aviso,
            &format!(
                "Se cerrarán {} proceso(s) de escucha de la 4.x (uno por sesión abierta de un cliente que la usa); no guardan datos. Se cierran antes que su demonio porque, si no, lo vuelven a arrancar a los pocos segundos.",
                o.len()
            ),
        ),
        None => consola.log(
            Nivel::Aviso,
            &format!(
                "No se han podido buscar los procesos de escucha de la 4.x: si queda abierta alguna sesión de un cliente que la usa, puede volver a arrancar su demonio durante el traslado. {CIERRA_LAS_SESIONES}."
            ),
        ),
    }
    if en_marcha {
        consola.log(
            Nivel::Aviso,
            "El demonio de Node está en marcha y tiene el corpus abierto: se parará el Engram de Node (cierre limpio por su tubería, nunca matándolo) antes de copiar, para que la copia no sea en caliente. No se vuelve a arrancar.",
        );
    }
    match corpus.map(|c| &c.estado) {
        Some(Destino::ConMemorias) => consola.log(
            Nivel::Plan,
            "La instalación nueva ya tiene memorias: su corpus no se toca y el de Node no se copia",
        ),
        Some(Destino::Dudosa(motivo)) => consola.log(
            Nivel::Aviso,
            &format!(
                "La base de la instalación nueva no se puede examinar ({motivo}): no se toca y el corpus de Node no se copia."
            ),
        ),
        estado => {
            if estado == Some(&Destino::SinMemorias) {
                consola.log(
                    Nivel::Plan,
                    "La instalación nueva tiene un corpus vacío (sin memorias): se apartará junto a él con un nombre fechado y se sustituirá por el tuyo",
                );
            }
            if corpus.is_some_and(|c| c.demonio_en_marcha) {
                consola.log(
                    Nivel::Aviso,
                    "El demonio de Engram 5.0 de la instalación nueva está en marcha: se le pedirá un cierre limpio (nunca matándolo) antes de sustituir su corpus vacío.",
                );
            }
            consola.log(
                Nivel::Plan,
                &format!(
                    "Copiar el corpus ({}) con copia consistente y verificada; la primera apertura lo migra, conservando su copia previa en pre-5.0.0/",
                    tamano(&nodo.base())
                ),
            );
        }
    }
    for (m, nombre) in [
        (Modelo::Embebedor, "embebedor"),
        (Modelo::Reranker, "reranker"),
    ] {
        consola.log(
            Nivel::Plan,
            &format!(
                "Copiar el modelo {nombre} ({}) y comprobar su huella SHA-256; si no cuadra, se descarta y se descarga por el cauce normal",
                tamano(&nodo.modelo(m))
            ),
        );
    }
    consola.log(
        Nivel::Plan,
        "Traer el .env (con sus rutas puestas al día) y los ficheros del usuario (identidad de la Colmena, anclajes medidos)",
    );
    consola.log(
        Nivel::Plan,
        "Instalar el ejecutable, cablear los clientes y preparar la base (engram instalar --en)",
    );
    if opciones.sin_arranque {
        consola.log(
            Nivel::Plan,
            "No se mira el arranque automático (--sin-arranque)",
        );
    } else if arranque_sin_comprobar {
        consola.log(
            Nivel::Aviso,
            "No se pudo comprobar si Node tenía arranque automático: no se toca ni se registra ninguno. Revisa su entrada de arranque con `engram servicio status`.",
        );
    } else if tenia_arranque {
        consola.log(
            Nivel::Aviso,
            "Node tenía arranque automático: SUSTITUIRÉ su entrada de arranque por la de esta instalación y arrancaré el demonio de Rust.",
        );
    } else {
        consola.log(
            Nivel::Plan,
            "Node no tenía arranque automático: no se registra ninguno (si lo quieres: engram servicio install)",
        );
    }
    consola.log(Nivel::Plan, "Las skills no se reparten");
}

/// Cómo terminó la copia de datos.
enum Copia {
    /// Todo copiado.
    Completa,
    /// Node respondía de nuevo al acabar la copia del corpus: se descartó y no se siguió.
    NodeVolvio,
    /// El demonio de la instalación nueva estaba en marcha al ir a apartar su corpus vacío: no se
    /// tocó y no se siguió.
    DestinoVivo,
}

/// Pasos 2 a 5: raíz marcada, `.env`, corpus, modelos y ficheros del usuario.
fn copiar_datos(
    nodo: &InstalacionNode,
    destino: &Path,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> Result<Copia, ErrorRelevo> {
    consola.seccion("Copiando datos");
    instalacion::marcar(destino).map_err(|e| ErrorRelevo::io("no se pudo marcar", destino, &e))?;
    let nueva = Rutas::desde_raiz(destino);
    let datos = nueva.datos();
    let _testigo = cerrojo::tomar(&datos).map_err(|e| ErrorRelevo::Destino {
        motivo: format!("no se pudo tomar el cerrojo de la instalación nueva: {e}"),
    })?;

    let informe = config::trasladar_env(nodo, destino, mundo.ahora_ms)?;
    contar_env(consola, &informe);

    // Con el `.env` ya puesto: dice dónde van el corpus y los modelos de la nueva.
    let cfg = config::de_la_instalacion_nueva(destino)?;
    let base_nueva = nueva.base_de(&cfg);
    match despejar_destino(destino, &base_nueva, mundo, consola)? {
        Despeje::Copiar => {
            if let Some(corte) = copiar_corpus(nodo, &base_nueva, &datos, mundo, consola)? {
                return Ok(corte);
            }
        }
        Despeje::NoTocar => {}
        Despeje::DestinoVivo => return Ok(Copia::DestinoVivo),
    }

    for (m, nombre) in [
        (Modelo::Embebedor, "embebedor"),
        (Modelo::Reranker, "reranker"),
    ] {
        let r = trasladar(
            &nodo.modelo(m),
            &m.ruta(&cfg, destino),
            ClaseTraslado::Modelo,
        )?;
        contar_traslado(
            consola,
            &format!("Modelo {nombre}"),
            &r,
            " (se descargará con `engram preparar`)",
        );
    }

    let carpeta_vieja = nodo
        .base()
        .parent()
        .map_or_else(|| nodo.rutas().datos(), Path::to_path_buf);
    for nombre in ficheros_del_usuario(&carpeta_vieja) {
        let r = trasladar(
            &carpeta_vieja.join(&nombre),
            &datos.join(&nombre),
            ClaseTraslado::Reservado,
        )?;
        contar_traslado(consola, &nombre, &r, "");
    }
    Ok(Copia::Completa)
}

/// Qué se hace con la base de la instalación nueva antes de copiar el corpus de Node.
enum Despeje {
    /// No hay base (o se acaba de apartar la vacía): se copia.
    Copiar,
    /// Hay un corpus con memorias, o uno que no se puede examinar: no se toca ni se copia.
    NoTocar,
    /// La base está vacía, pero su demonio está en marcha: no se toca y el relevo para.
    DestinoVivo,
}

/// Deja libre el sitio del corpus en la instalación nueva si procede (regla de [`base`]): un corpus
/// con memorias no se toca; uno vacío se aparta con nombre fechado, salvo que su demonio responda
/// (un cliente pudo relanzarlo a demanda tras la parada del principio).
fn despejar_destino(
    destino: &Path,
    base_nueva: &Path,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> Result<Despeje, ErrorRelevo> {
    match base::examinar_destino(base_nueva) {
        Destino::Libre => Ok(Despeje::Copiar),
        Destino::ConMemorias => {
            consola.log(
                Nivel::Info,
                "La instalación nueva ya tiene memorias: su corpus no se toca (puede ser más nuevo que el de Node).",
            );
            Ok(Despeje::NoTocar)
        }
        Destino::Dudosa(motivo) => {
            consola.log(
                Nivel::Aviso,
                &format!(
                    "La base de la instalación nueva ({}) no se puede examinar ({motivo}): no se toca y el corpus de Node no se copia.",
                    base_nueva.display()
                ),
            );
            Ok(Despeje::NoTocar)
        }
        Destino::SinMemorias => {
            if mundo.demonio_destino.sigue_vivo(destino, base_nueva) {
                return Ok(Despeje::DestinoVivo);
            }
            let apartada = base::apartar_vacia(base_nueva, mundo.ahora_ms)?;
            consola.log(
                Nivel::Info,
                &format!(
                    "La instalación nueva tenía un corpus vacío: queda apartada en {} y en su lugar va el tuyo.",
                    apartada.display()
                ),
            );
            Ok(Despeje::Copiar)
        }
    }
}

/// La instantánea del corpus de Node en `base_nueva`. `Some(Copia::NodeVolvio)` si Node respondía
/// al terminar (la copia, nuestra, se descarta); `None` si se puede seguir.
fn copiar_corpus(
    nodo: &InstalacionNode,
    base_nueva: &Path,
    datos: &Path,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> Result<Option<Copia>, ErrorRelevo> {
    match base::instantanea(&nodo.base(), base_nueva, &datos.join(".relevo-cuaderno.db"))? {
        ResultadoBase::Hecha(h) => {
            // Solo se descarta lo que acabamos de crear (`Hecha`): un corpus preexistente
            // (`YaExiste`) no es nuestro y no se toca jamás. La nueva base no se ha abierto aún,
            // así que no tiene laterales.
            if mundo.demonio_node.sigue_vivo(nodo.raiz(), &nodo.base()) {
                std::fs::remove_file(base_nueva)
                    .map_err(|e| ErrorRelevo::io("no se pudo descartar", base_nueva, &e))?;
                return Ok(Some(Copia::NodeVolvio));
            }
            consola.log(
                Nivel::Exito,
                &format!(
                    "Corpus copiado y verificado ({}, esquema {}, SHA-256 {}…){}",
                    formatear_bytes(h.bytes as f64),
                    h.esquema_origen,
                    h.sha256.chars().take(12).collect::<String>(),
                    if h.en_caliente {
                        "; tenía cambios sin volcar y se copiaron también"
                    } else {
                        ""
                    }
                ),
            );
        }
        ResultadoBase::SinBase => consola.log(
            Nivel::Info,
            "La instalación de Node no tiene corpus (o está vacío): nada que copiar.",
        ),
        // Solo si algo creó la base entre el examen y la copia: tampoco se pisa.
        ResultadoBase::YaExiste => consola.log(
            Nivel::Info,
            "Ya hay un corpus en la instalación nueva: no se toca (puede ser más nuevo que el de Node).",
        ),
    }
    Ok(None)
}

fn contar_env(consola: &mut Consola, i: &Informe) {
    if i.ya_existia {
        consola.log(
            Nivel::Info,
            ".env: ya hay uno en la instalación nueva, no se pisa.",
        );
    } else if i.escrito {
        consola.log(
            Nivel::Exito,
            &format!(
                ".env traído ({} ruta(s) traducida(s), {} retirada(s))",
                i.traducidas.len(),
                i.retiradas.len()
            ),
        );
    }
    for a in &i.avisos {
        consola.log(Nivel::Aviso, a);
    }
}

fn contar_traslado(consola: &mut Consola, que: &str, r: &ResultadoTraslado, si_falta: &str) {
    match r {
        ResultadoTraslado::Copiado { bytes, huella } => consola.log(
            Nivel::Exito,
            &format!(
                "{que}: copiado y huella comprobada ({}, SHA-256 {}…)",
                formatear_bytes(*bytes as f64),
                huella.to_string().chars().take(12).collect::<String>()
            ),
        ),
        ResultadoTraslado::YaEstaba => {
            consola.log(Nivel::Info, &format!("{que}: ya estaba en su sitio."));
        }
        ResultadoTraslado::Descartado(motivo) => consola.log(
            Nivel::Aviso,
            &format!("{que}: no se copia ({}){si_falta}.", motivo.texto()),
        ),
    }
}

/// Paso anunciado: sustituye la entrada de arranque de Node por la de la instalación nueva y
/// arranca su demonio. `false` si la sustitución falló (la de Node queda como estaba).
fn sustituir_arranque((servicio, sistema): &Montaje, consola: &mut Consola) -> bool {
    consola.seccion("Arranque automático");
    consola.log(
        Nivel::Aviso,
        "Sustituyo la entrada de arranque de Node por la de esta instalación (como se anunció en el plan).",
    );
    let mut emitir = |m: Mensaje| consola.linea(m.texto.trim_end());
    // `instalar` y no `registrar_propio`: la guarda de entrada ajena existe justo para que NADA
    // más que este paso anunciado sustituya la entrada de otra instalación.
    if let Err(e) = servicio.instalar(sistema.as_ref(), &mut emitir) {
        consola.log(
            Nivel::Error,
            &format!("No se pudo registrar el arranque de la instalación nueva: {e}"),
        );
        return false;
    }
    let mut emitir = |m: Mensaje| consola.linea(m.texto.trim_end());
    if let Err(e) = servicio.arrancar(sistema.as_ref(), &mut emitir) {
        consola.log(
            Nivel::Aviso,
            &format!("Registrado, pero el demonio no arrancó ahora ({e}); arrancará al iniciar sesión o con `engram servicio start`."),
        );
    }
    true
}

/// La primera instalación real: `instalar --en`, que hereda la terminal.
pub fn instalar_raiz_real(destino: &Path, con_modelo: bool, consola: &mut Consola) -> i32 {
    let aplicar = InstalarOpciones {
        apply: true,
        ..InstalarOpciones::default()
    };
    primera::ejecutar(destino, &aplicar, con_modelo, consola)
}
