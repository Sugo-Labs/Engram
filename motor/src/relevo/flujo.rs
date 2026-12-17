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
use super::traslado::{trasladar, Clase, Resultado as ResultadoTraslado};
use crate::actualizador::cerrojo;
use crate::formato::formatear_bytes;
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::opciones::Opciones as InstalarOpciones;
use crate::instalador::primera;
use crate::modelos::descarga::Modelo;
use crate::plazos::limite_tras;
use crate::proceso::{Proceso, ProcesoConOrden};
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

/// Los procesos del sistema vistos desde el relevo: solo para localizar y cerrar los procesos de
/// escucha de la 4.x (ver la cabecera del módulo). Qué procesos son de ESA instalación lo decide
/// el relevo con [`InstalacionNode::es_su_guion_de_oido`], no quien implementa esto.
pub trait Procesos {
    /// Los procesos en marcha con su línea de órdenes; `None` si no se pudieron enumerar.
    fn listar(&self) -> Option<Vec<ProcesoConOrden>>;

    /// Termina `proceso` y confirma que ya no vive. `false` si sigue vivo.
    fn terminar(&self, proceso: Proceso) -> bool;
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

/// Los procesos de escucha de ESTA instalación de Node: los que llevan su guion del oído como
/// argumento. `None` si no se pudieron enumerar los procesos.
fn oidos_de_node(nodo: &InstalacionNode, mundo: &Mundo<'_>) -> Option<Vec<Proceso>> {
    let procesos = mundo.procesos.listar()?;
    Some(
        procesos
            .into_iter()
            .filter(|p| p.argumentos.iter().any(|a| nodo.es_su_guion_de_oido(a)))
            .map(|p| p.proceso)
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
        let r = trasladar(&nodo.modelo(m), &m.ruta(&cfg, destino), Clase::Modelo)?;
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
            Clase::Reservado,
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

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::cifra::Huella;
    use crate::relevo::base::pruebas::{base_de_node, contar};
    use crate::relevo::hallazgo::pruebas::fabricar;
    use crate::servicio::doble::SistemaFalso;
    use crate::servicio::{crear, Definicion, OrdenLanzada, PlataformaServicio};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::time::Duration;

    /// Demonio de juguete (de Node o de la instalación nueva): no toca ninguna tubería. Anota los
    /// cierres pedidos y se comporta como se le configure (obedece, ignora o es relanzado tras
    /// cerrarse).
    struct DemonioFalso {
        vivo: Cell<bool>,
        obedece: bool,
        /// Tras el cierre, en qué consulta «resucita» (un gestor de arranque que lo relanza).
        revive_en: Option<u32>,
        cierres: Cell<u32>,
        consultas_tras_cierre: Cell<u32>,
        /// Resucita en cuanto existe este fichero: un cliente que lo lanza a demanda MIENTRAS se
        /// copia el corpus (la vigilancia previa a la copia no lo ve).
        revive_con: Option<PathBuf>,
        /// ¿Estaba la marca puesta cuando se le pidió el cierre (antes de copiar nada)?
        marca_al_cerrar: Cell<bool>,
        /// Diario compartido con [`ProcesosFalsos`]: anota «cierre» al pedírselo, para comprobar
        /// el orden respecto a los procesos de escucha terminados.
        diario: Option<Rc<RefCell<Vec<String>>>>,
    }

    impl DemonioFalso {
        fn nuevo(vivo: bool, obedece: bool, revive_en: Option<u32>) -> Self {
            DemonioFalso {
                vivo: Cell::new(vivo),
                obedece,
                revive_en,
                cierres: Cell::new(0),
                consultas_tras_cierre: Cell::new(0),
                revive_con: None,
                marca_al_cerrar: Cell::new(false),
                diario: None,
            }
        }
    }

    /// Procesos de juguete: no toca ningún proceso real. Lista lo que se le da y «termina» a todos
    /// salvo a los `tercos`, anotándolo en su diario.
    struct ProcesosFalsos {
        /// `None` = no se pueden enumerar.
        lista: Option<Vec<ProcesoConOrden>>,
        tercos: Vec<u32>,
        diario: Rc<RefCell<Vec<String>>>,
    }

    impl ProcesosFalsos {
        fn con(lista: Option<Vec<ProcesoConOrden>>) -> Self {
            ProcesosFalsos {
                lista,
                tercos: Vec::new(),
                diario: Rc::default(),
            }
        }

        /// Sin ningún proceso de escucha: el relevo de siempre.
        fn ninguno() -> Self {
            Self::con(Some(Vec::new()))
        }

        fn terminados(&self) -> Vec<String> {
            self.diario
                .borrow()
                .iter()
                .filter(|n| n.starts_with("terminar"))
                .cloned()
                .collect()
        }
    }

    impl Procesos for ProcesosFalsos {
        fn listar(&self) -> Option<Vec<ProcesoConOrden>> {
            self.lista.clone()
        }
        fn terminar(&self, p: Proceso) -> bool {
            self.diario.borrow_mut().push(format!("terminar {}", p.pid));
            !self.tercos.contains(&p.pid)
        }
    }

    /// Un proceso de la lista de juguete.
    fn proceso(pid: u32, argumentos: &[&str]) -> ProcesoConOrden {
        ProcesoConOrden {
            proceso: Proceso {
                pid,
                arranque: None,
            },
            argumentos: argumentos.iter().map(|a| (*a).to_string()).collect(),
        }
    }

    impl Demonio for DemonioFalso {
        fn sigue_vivo(&self, _raiz: &Path, _base: &Path) -> bool {
            if self.revive_con.as_deref().is_some_and(Path::exists) {
                self.vivo.set(true);
            }
            if self.cierres.get() > 0 {
                let c = self.consultas_tras_cierre.get() + 1;
                self.consultas_tras_cierre.set(c);
                if self.revive_en == Some(c) {
                    self.vivo.set(true);
                }
            }
            self.vivo.get()
        }
        fn pedir_cierre(&self, raiz: &Path, _base: &Path) -> bool {
            self.marca_al_cerrar.set(marca::ruta_en(raiz).exists());
            if let Some(d) = &self.diario {
                d.borrow_mut().push("cierre".to_string());
            }
            self.cierres.set(self.cierres.get() + 1);
            if self.obedece {
                self.vivo.set(false);
            }
            true
        }
    }

    /// Plazos de prueba: la espera real no aporta nada.
    const TIEMPOS: Tiempos = Tiempos {
        parada: Duration::from_millis(60),
        sondeo: Duration::from_millis(2),
        vigilancia: Duration::from_millis(30),
        vigilancia_con_arranque: Duration::from_millis(30),
    };

    /// Instalación de Node de juguete: clon mínimo, `.env`, corpus de 4 memorias, dos GGUF falsos
    /// con su cabecera, identidad de la Colmena y un residuo que no debe viajar.
    fn nodo_de_juguete(c: &Carpeta) -> PathBuf {
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.23.0");
        let datos = nodo.join("data");
        std::fs::create_dir_all(datos.join("models")).unwrap();
        base_de_node(&datos.join("memories.db"), 4);
        for m in [
            "Qwen3-Embedding-0.6B-Q8_0.gguf",
            "bge-reranker-v2-m3-Q8_0.gguf",
        ] {
            std::fs::write(
                datos.join("models").join(m),
                [b"GGUF".as_slice(), &[3u8; 5000]].concat(),
            )
            .unwrap();
        }
        std::fs::write(datos.join("hive-identity.json"), "{\"id\":\"n1\"}").unwrap();
        std::fs::write(datos.join("daemon.token"), "no-debe-viajar").unwrap();
        // La ruta del modelo como la dejaría `use-embedder`: absoluta y dentro de la instalación.
        let modelo = datos.join("models").join("Qwen3-Embedding-0.6B-Q8_0.gguf");
        std::fs::write(
            nodo.join(".env"),
            format!(
                "GEMINI_API_KEY=clave
ENGRAM_QWEN_GGUF={}
",
                modelo.display()
            ),
        )
        .unwrap();
        nodo
    }

    /// Huella de cada fichero del árbol: la prueba de que una carpeta no cambió ni en un byte.
    fn arbol(dir: &Path) -> BTreeMap<String, (u64, Huella)> {
        fn rec(base: &Path, dir: &Path, salida: &mut BTreeMap<String, (u64, Huella)>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    rec(base, &p, salida);
                } else {
                    let rel = p
                        .strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    salida.insert(
                        rel,
                        (
                            std::fs::metadata(&p).unwrap().len(),
                            Huella::de_fichero(&p).unwrap(),
                        ),
                    );
                }
            }
        }
        let mut s = BTreeMap::new();
        rec(dir, dir, &mut s);
        s
    }

    struct Banco {
        c: Carpeta,
        nodo: PathBuf,
        destino: PathBuf,
        llamadas: Rc<RefCell<Vec<bool>>>,
        notas: Rc<RefCell<Vec<String>>>,
        /// Los procesos del sistema de juguete (por defecto, ningún proceso de escucha).
        procesos: ProcesosFalsos,
        /// `reg query` no llega a lanzarse (la consulta del arranque queda sin comprobar).
        reg_roto: std::cell::Cell<bool>,
    }

    impl Banco {
        fn nuevo() -> Self {
            let c = Carpeta::nueva();
            let nodo = nodo_de_juguete(&c);
            let destino = c.fichero("nueva");
            Banco {
                reg_roto: std::cell::Cell::new(false),
                c,
                nodo,
                destino,
                llamadas: Rc::default(),
                notas: Rc::default(),
                procesos: ProcesosFalsos::ninguno(),
            }
        }

        /// Corre el relevo. `arranque_de_node`: ¿hay una entrada de arranque de Node en el
        /// «registro»? `vivo`: ¿responde un demonio de Node? `codigo_instalar`: lo que devuelve la
        /// primera instalación simulada.
        fn correr(
            &self,
            opciones: &Opciones,
            arranque_de_node: Option<&Path>,
            vivo: bool,
            codigo_instalar: i32,
        ) -> (i32, String) {
            self.correr_con(
                opciones,
                arranque_de_node,
                &DemonioFalso::nuevo(vivo, true, None),
                codigo_instalar,
            )
        }

        /// Como [`Banco::correr`], con el demonio de Node de juguete a medida (el de la instalación
        /// nueva, apagado).
        fn correr_con(
            &self,
            opciones: &Opciones,
            arranque_de_node: Option<&Path>,
            node: &DemonioFalso,
            codigo_instalar: i32,
        ) -> (i32, String) {
            let apagado = DemonioFalso::nuevo(false, true, None);
            self.correr_con_destino(opciones, arranque_de_node, node, &apagado, codigo_instalar)
        }

        /// Como [`Banco::correr_con`], con también el demonio de la instalación nueva a medida.
        fn correr_con_destino(
            &self,
            opciones: &Opciones,
            arranque_de_node: Option<&Path>,
            node: &DemonioFalso,
            destino: &DemonioFalso,
            codigo_instalar: i32,
        ) -> (i32, String) {
            let (mut consola, memoria) = Consola::en_memoria();
            let notas = self.notas.clone();
            let entrada =
                arranque_de_node.map(|r| format!("{}\\data\\daemon-launcher.vbs", r.display()));
            let reg_roto = self.reg_roto.get();
            let arranque = move |destino: &Path| -> Option<Montaje> {
                let def = Definicion {
                    raiz: destino.to_string_lossy().into_owned(),
                    orden: OrdenLanzada::demonio_de_rust(
                        &destino.join("bin").join("engram").to_string_lossy(),
                    ),
                    home: None,
                    xdg_config: None,
                    log_demonio: String::new(),
                };
                let mut sistema = SistemaFalso::nuevo(entrada.clone(), notas.clone());
                if reg_roto {
                    sistema = sistema.con_reg_sin_lanzar();
                }
                Some((
                    crear(PlataformaServicio::Windows, def).unwrap(),
                    Box::new(sistema),
                ))
            };
            let llamadas = self.llamadas.clone();
            let instalar = move |_d: &Path, con_modelo: bool, _c: &mut Consola| {
                llamadas.borrow_mut().push(con_modelo);
                codigo_instalar
            };
            let mundo = Mundo {
                directorio_de_trabajo: self.c.fichero("ws"),
                carpeta_por_defecto: None,
                entradas_de_cliente: Vec::new(),
                ahora_ms: 0,
                demonio_node: node,
                demonio_destino: destino,
                procesos: &self.procesos,
                tiempos: TIEMPOS,
                arranque: &arranque,
                instalar_raiz: &instalar,
            };
            let codigo = ejecutar(opciones, &mundo, &mut consola);
            (codigo, memoria.texto())
        }

        fn opciones(&self, aplicar: bool) -> Opciones {
            Opciones {
                desde: Some(self.nodo.clone()),
                en: Some(self.destino.clone()),
                aplicar,
                sin_modelo: true,
                sin_arranque: false,
            }
        }

        fn base_nueva(&self) -> PathBuf {
            self.destino.join("data").join("memories.db")
        }
    }

    #[test]
    fn relevo_limpio_copia_todo_verifica_y_deja_la_carpeta_de_node_intacta() {
        let b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(
            arbol(&b.nodo),
            antes,
            "la instalación de Node cambió: {texto}"
        );
        // Corpus, modelos, `.env` y ficheros del usuario llegaron; el residuo no.
        assert_eq!(contar(&b.base_nueva()), 4);
        let datos = b.destino.join("data");
        for m in [
            "Qwen3-Embedding-0.6B-Q8_0.gguf",
            "bge-reranker-v2-m3-Q8_0.gguf",
        ] {
            assert_eq!(
                std::fs::read(datos.join("models").join(m)).unwrap(),
                std::fs::read(b.nodo.join("data").join("models").join(m)).unwrap()
            );
        }
        assert!(datos.join("hive-identity.json").is_file());
        assert!(!datos.join("daemon.token").exists());
        let env = std::fs::read_to_string(b.destino.join(".env")).unwrap();
        assert!(env.contains("GEMINI_API_KEY=clave"));
        assert!(
            !env.lines()
                .any(|l| !l.starts_with('#') && l.contains("nodo")),
            "ninguna ruta activa debe apuntar a Node: {env}"
        );
        // La primera instalación se llamó una vez, con --apply y --sin-modelo; sin arranque previo
        // no se registró nada.
        assert_eq!(*b.llamadas.borrow(), [false]);
        assert!(
            !b.notas.borrow().iter().any(|n| n.starts_with("reg add")),
            "sin entrada previa no se registra arranque: {:?}",
            b.notas.borrow()
        );
        assert!(texto.contains("no se ha modificado"));
    }

    /// Cambia la versión declarada por el `package.json` del Node de juguete.
    fn poner_version(b: &Banco, version: &str) {
        let p = b.nodo.join("package.json");
        let t = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, t.replace("4.23.0", version)).unwrap();
    }

    /// Sin suelo de versión: el relevo no mira qué 4.x es (lo que importa es el esquema de la
    /// base, que migra cualquiera), así que una 4.22 y anteriores se trasladan como la última.
    #[test]
    fn cualquier_4x_se_traslada_sin_exigir_una_version_minima() {
        for version in ["4.0.0", "4.9.0", "4.22.1", "4.23.1"] {
            let b = Banco::nuevo();
            poner_version(&b, version);
            let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
            assert_eq!(codigo, 0, "{version}: {texto}");
            assert!(texto.contains(version), "{version}: {texto}");
            let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
            assert_eq!(codigo, 0, "{version}: {texto}");
            assert_eq!(contar(&b.base_nueva()), 4, "{version}: se copió el corpus");
            assert_eq!(*b.llamadas.borrow(), [false], "{version}: se instaló");
        }
    }

    #[test]
    fn una_marca_ya_presente_se_retira_al_confirmar_y_no_antes() {
        let b = Banco::nuevo();
        let m = b.nodo.join("data").join(marca::NOMBRE);
        let de_node = r#"{"formato":1,"desde":"x","creada":5}"#;
        std::fs::write(&m, de_node).unwrap();
        // Simulación y fallo de la instalación: la marca no es nuestra y no se toca.
        b.correr(&b.opciones(false), None, false, 0);
        assert!(m.exists(), "la simulación no la toca");
        let (codigo, _) = b.correr(&b.opciones(true), None, false, 7);
        assert_eq!(codigo, 7);
        assert_eq!(std::fs::read_to_string(&m).unwrap(), de_node);
        // Confirmado: se retira, y repetir el relevo sin marca no falla.
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!m.exists(), "{texto}");
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
    }

    #[test]
    fn con_apply_el_relevo_pone_la_marca_antes_de_parar_y_no_queda_ni_al_terminar_ni_al_fallar() {
        let b = Banco::nuevo();
        let m = b.nodo.join("data").join(marca::NOMBRE);
        assert!(!m.exists());
        // Simulación: no escribe nada.
        b.correr(&b.opciones(false), None, true, 0);
        assert!(!m.exists(), "la simulación no pone la marca");
        // Fallo a medias (instalación): la puso el relevo y la quita; Node queda como estaba.
        let antes = arbol(&b.nodo);
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
        assert_eq!(codigo, 7, "{texto}");
        assert!(node.marca_al_cerrar.get(), "puesta antes de parar a Node");
        assert!(!m.exists(), "{texto}");
        assert_eq!(arbol(&b.nodo), antes);
        // Éxito y «instalado, falta el modelo» (ya confirmado): tampoco queda.
        for codigo_instalar in [0, primera::SALIDA_SIN_MODELO] {
            let (_, texto) = b.correr(&b.opciones(true), None, false, codigo_instalar);
            assert!(!m.exists(), "{texto}");
        }
    }

    #[test]
    fn la_marca_nueva_tiene_el_formato_del_contrato_mientras_dura_el_relevo() {
        let b = Banco::nuevo();
        let m = b.nodo.join("data").join(marca::NOMBRE);
        let antes = std::cell::RefCell::new(String::new());
        // La instalación simulada es el único punto con el corpus ya copiado: ahí debe estar.
        let leer = m.clone();
        let (mut consola, _memoria) = Consola::en_memoria();
        let instalar = |_d: &Path, _c: bool, _k: &mut Consola| {
            *antes.borrow_mut() = std::fs::read_to_string(&leer).unwrap_or_default();
            7
        };
        let mundo = Mundo {
            directorio_de_trabajo: b.c.fichero("ws"),
            carpeta_por_defecto: None,
            entradas_de_cliente: Vec::new(),
            ahora_ms: 4321,
            demonio_node: &DemonioFalso::nuevo(false, true, None),
            demonio_destino: &DemonioFalso::nuevo(false, true, None),
            procesos: &ProcesosFalsos::ninguno(),
            tiempos: TIEMPOS,
            arranque: &|_: &Path| None,
            instalar_raiz: &instalar,
        };
        assert_eq!(ejecutar(&b.opciones(true), &mundo, &mut consola), 7);
        let v = crate::json::leer(&antes.borrow()).unwrap();
        assert_eq!(v.campo("formato").and_then(|x| x.como_numero()), Some(1.0));
        assert_eq!(
            v.campo("creada").and_then(|x| x.como_numero()),
            Some(4321.0)
        );
        assert!(!m.exists());
    }

    #[test]
    fn si_el_relevo_no_termina_bien_quita_su_marca_pero_no_la_de_la_4_23() {
        let de_node = r#"{"formato":1,"desde":"x","creada":5}"#;
        for propia in [true, false] {
            // Salidas: 3 al no parar Node, 3 al volver durante la copia y 7 al fallar la instalación.
            for caso in 0..3 {
                let b = Banco::nuevo();
                let m = b.nodo.join("data").join(marca::NOMBRE);
                if !propia {
                    std::fs::write(&m, de_node).unwrap();
                }
                let mut node = DemonioFalso::nuevo(true, caso != 0, None);
                if caso == 1 {
                    node.revive_con = Some(b.base_nueva());
                }
                let esperado = if caso == 2 { 7 } else { 3 };
                let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
                assert_eq!(codigo, esperado, "{texto}");
                assert_eq!(m.exists(), !propia, "propia={propia} caso={caso}: {texto}");
                if !propia {
                    assert_eq!(std::fs::read_to_string(&m).unwrap(), de_node);
                }
            }
        }
    }

    #[test]
    fn instalado_sin_modelo_no_es_un_fallo_el_relevo_termina_y_propaga_el_codigo() {
        let b = Banco::nuevo();
        let raiz = b.nodo.canonicalize().unwrap();
        let (codigo, texto) = b.correr(
            &b.opciones(true),
            Some(&raiz),
            false,
            primera::SALIDA_SIN_MODELO,
        );
        assert_eq!(codigo, primera::SALIDA_SIN_MODELO, "{texto}");
        assert!(texto.contains("falta bajar el modelo"), "{texto}");
        assert!(texto.contains("Relevo terminado"), "{texto}");
        assert!(
            b.notas.borrow().iter().any(|n| n.starts_with("reg add")),
            "el arranque se sustituye igual: {:?}",
            b.notas.borrow()
        );
        assert!(!texto.contains("La instalación no terminó"), "{texto}");
    }

    #[test]
    fn repetir_el_relevo_no_duplica_ni_pisa_un_corpus_de_destino_mas_nuevo() {
        let b = Banco::nuevo();
        assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
        // El destino avanza (Rust escribe después del primer relevo).
        {
            use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
            let c = Conexion::abrir(
                &b.base_nueva(),
                ModoApertura::LecturaEscritura,
                Sincronizacion::Normal,
            )
            .unwrap();
            c.preparar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (900, 't', 'l', 'h900', 0, 0, NULL)")
                .unwrap()
                .ejecutar(&[])
                .unwrap();
            c.punto_de_control(crate::almacen::sqlite::ModoPuntoControl::Truncar)
                .unwrap();
        }
        let antes_nodo = arbol(&b.nodo);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(contar(&b.base_nueva()), 5, "el corpus nuevo no se pisa");
        assert!(texto.contains("no se toca"));
        assert_eq!(arbol(&b.nodo), antes_nodo);
        assert_eq!(
            b.llamadas.borrow().len(),
            2,
            "la instalación se repasa en cada pasada"
        );
    }

    /// Deja en el destino una instalación 5.0 ya hecha con la base que fabrique `base` (lo que
    /// deja `instalar --sin-trasladar`) y devuelve sus bytes.
    fn destino_instalado(b: &Banco, base: impl FnOnce(&Path)) -> Vec<u8> {
        instalacion::marcar(&b.destino).unwrap();
        std::fs::create_dir_all(b.destino.join("data")).unwrap();
        base(&b.base_nueva());
        std::fs::read(b.base_nueva()).unwrap()
    }

    /// Nombres de las bases vacías apartadas en `data/` del destino.
    fn apartadas(b: &Banco) -> Vec<String> {
        std::fs::read_dir(b.destino.join("data"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("memories.vacia-"))
            .collect()
    }

    #[test]
    fn un_corpus_de_destino_vacio_se_anuncia_se_aparta_y_se_sustituye_por_el_del_usuario() {
        let b = Banco::nuevo();
        let vacia = destino_instalado(&b, |r| base_de_node(r, 0));
        // El plan lo anuncia y no escribe nada.
        let (codigo, texto) = b.correr(&b.opciones(false), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("corpus vacío"), "{texto}");
        assert!(texto.contains("se sustituirá por el tuyo"), "{texto}");
        assert!(apartadas(&b).is_empty());
        // Con --apply: las memorias del usuario llegan y la vacía queda apartada, intacta.
        let antes = arbol(&b.nodo);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(contar(&b.base_nueva()), 4, "{texto}");
        // La base apartada (y, si los hay, sus laterales con el mismo nombre).
        let apartadas = apartadas(&b);
        let principal: Vec<&String> = apartadas.iter().filter(|n| n.ends_with(".db")).collect();
        assert_eq!(principal.len(), 1, "{apartadas:?}");
        let apartada = b.destino.join("data").join(principal[0]);
        assert_eq!(std::fs::read(&apartada).unwrap(), vacia);
        assert!(texto.contains("queda apartada en"), "{texto}");
        assert_eq!(arbol(&b.nodo), antes);
    }

    #[test]
    fn un_corpus_de_destino_con_una_memoria_o_ilegible_no_se_toca_ni_un_byte() {
        let fabricas: [fn(&Path); 2] = [
            |r| base_de_node(r, 1),
            |r| std::fs::write(r, "esto no es sqlite ".repeat(40)).unwrap(),
        ];
        for (i, fabricar_base) in fabricas.into_iter().enumerate() {
            let b = Banco::nuevo();
            let bytes = destino_instalado(&b, fabricar_base);
            let (codigo, plan) = b.correr(&b.opciones(false), None, false, 0);
            assert_eq!(codigo, 0, "{plan}");
            assert!(plan.contains("no se toca"), "{plan}");
            assert!(!plan.contains("Copiar el corpus"), "{plan}");
            let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
            assert_eq!(codigo, 0, "caso {i}: {texto}");
            assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes, "caso {i}");
            assert!(apartadas(&b).is_empty(), "caso {i}");
            assert!(texto.contains("no se toca"), "caso {i}: {texto}");
        }
    }

    #[test]
    fn el_demonio_del_destino_se_para_antes_de_tocar_nada_y_si_no_para_sale_con_3() {
        // Obedece: se le pide un cierre, se aparta la vacía y llegan las memorias.
        let b = Banco::nuevo();
        destino_instalado(&b, |r| base_de_node(r, 0));
        let node = DemonioFalso::nuevo(false, true, None);
        let destino = DemonioFalso::nuevo(true, true, None);
        let (codigo, plan) = b.correr_con_destino(&b.opciones(false), None, &node, &destino, 0);
        assert_eq!(codigo, 0, "{plan}");
        assert!(plan.contains("se le pedirá un cierre limpio"), "{plan}");
        assert_eq!(destino.cierres.get(), 0, "la simulación no cierra nada");
        let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(destino.cierres.get(), 1);
        assert!(
            texto.contains("Demonio de la instalación nueva parado"),
            "{texto}"
        );
        assert_eq!(contar(&b.base_nueva()), 4);

        // No obedece: código 3 y nada tocado (ni la base, ni Node, ni su marca, ni su demonio).
        let b = Banco::nuevo();
        let bytes = destino_instalado(&b, |r| base_de_node(r, 0));
        let antes = arbol(&b.nodo);
        let node = DemonioFalso::nuevo(true, true, None);
        let destino = DemonioFalso::nuevo(true, false, None);
        let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("No se ha tocado nada"), "{texto}");
        assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
        assert_eq!(arbol(&b.nodo), antes, "ni siquiera la marca");
        assert_eq!(node.cierres.get(), 0, "Node no se para en balde");
        assert!(b.llamadas.borrow().is_empty());

        // Relanzado a demanda entre la parada y el momento de apartar: no se toca y sale con 3.
        let b = Banco::nuevo();
        let bytes = destino_instalado(&b, |r| base_de_node(r, 0));
        let node = DemonioFalso::nuevo(false, true, None);
        let destino = DemonioFalso::nuevo(true, true, Some(2));
        let (codigo, texto) = b.correr_con_destino(&b.opciones(true), None, &node, &destino, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("su corpus vacío no se ha tocado"), "{texto}");
        assert_eq!(std::fs::read(b.base_nueva()).unwrap(), bytes);
        assert!(apartadas(&b).is_empty());
        assert!(b.llamadas.borrow().is_empty());
    }

    #[test]
    fn la_simulacion_anuncia_la_parada_de_node_y_no_escribe_ni_pide_nada() {
        let b = Banco::nuevo();
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(false), None, &node, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("se parará el Engram de Node"), "{texto}");
        assert!(texto.contains("--apply"));
        assert_eq!(node.cierres.get(), 0, "la simulación no cierra nada");
        assert!(node.vivo.get());
        assert!(!b.destino.exists(), "una simulación no crea ni la carpeta");
        assert!(b.llamadas.borrow().is_empty());

        // Sin demonio vivo el plan no habla de pararlo.
        let (_, texto) = b.correr(&b.opciones(false), None, false, 0);
        assert!(!texto.contains("se parará el Engram de Node"), "{texto}");
    }

    #[test]
    fn con_apply_se_para_node_por_su_cauce_antes_de_copiar_y_se_dice_como_volver() {
        let b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(node.cierres.get(), 1, "un solo cierre pedido");
        assert!(!node.vivo.get());
        assert!(texto.contains("Demonio de Node parado"), "{texto}");
        assert!(texto.contains("node bin/service.js start"), "{texto}");
        // La parada fue antes de la copia (el corpus llegó) y la carpeta de Node no cambió.
        assert_eq!(contar(&b.base_nueva()), 4);
        assert_eq!(arbol(&b.nodo), antes);
    }

    #[test]
    fn si_node_no_obedece_en_plazo_sale_con_3_sin_copiar_nada() {
        let b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        let node = DemonioFalso::nuevo(true, false, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert_eq!(node.cierres.get(), 1);
        assert!(texto.contains("sigue respondiendo"), "{texto}");
        assert!(texto.contains("sesión abierta de un cliente"), "{texto}");
        assert!(texto.contains("No se ha copiado nada"), "{texto}");
        assert!(!b.destino.exists(), "con el demonio vivo no se copia nada");
        assert!(b.llamadas.borrow().is_empty());
        assert_eq!(arbol(&b.nodo), antes);
    }

    /// Ruta del guion del oído de una carpeta, como texto de una línea de órdenes.
    fn guion_oido(raiz: &Path) -> String {
        raiz.join("bin")
            .join("hook-oido.js")
            .to_string_lossy()
            .into_owned()
    }

    /// Procesos de la máquina de juguete: dos oídos de ESTA 4.x (11 y 16) y todo lo que se le parece
    /// y no lo es: el intérprete de órdenes que lanzó un oído, el oído de otra instalación, el
    /// demonio de esta (jamás se termina) y un guion relativo.
    fn maquina_con_oidos(b: &Banco) -> Vec<ProcesoConOrden> {
        let g = guion_oido(&b.nodo);
        let otra = guion_oido(&b.c.fichero("otra"));
        let demonio = b
            .nodo
            .join("bin")
            .join("engramd.js")
            .to_string_lossy()
            .into_owned();
        vec![
            proceso(11, &["node", &g]),
            proceso(12, &["bash", "-c", &format!("node \"{g}\"")]),
            proceso(13, &["node", &otra]),
            proceso(14, &["node", &demonio]),
            proceso(15, &["node", "bin/hook-oido.js"]),
            proceso(16, &["C:\\node.exe", &format!("  {g} ")]),
        ]
    }

    #[test]
    fn los_oidos_de_la_4x_se_cierran_antes_de_pedir_el_cierre_a_su_demonio_y_el_relevo_sigue() {
        let mut b = Banco::nuevo();
        b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b)));
        let mut node = DemonioFalso::nuevo(true, true, None);
        node.diario = Some(b.procesos.diario.clone());
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 0, "{texto}");
        // Solo los dos oídos de esta instalación, y antes del `admin.shutdown`.
        assert_eq!(
            *b.procesos.diario.borrow(),
            ["terminar 11", "terminar 16", "cierre"]
        );
        assert!(
            texto.contains("Se cerrarán 2 proceso(s) de escucha de la 4.x"),
            "{texto}"
        );
        assert!(texto.contains("no guardan datos"), "{texto}");
        assert!(
            texto.contains("2 proceso(s) de escucha de la 4.x cerrados"),
            "{texto}"
        );
        assert_eq!(contar(&b.base_nueva()), 4);

        // Con el demonio de Node parado también se cierran (reconectarían y lo arrancarían).
        let mut b = Banco::nuevo();
        b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b)));
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert_eq!(b.procesos.terminados(), ["terminar 11", "terminar 16"]);
    }

    #[test]
    fn la_simulacion_anuncia_los_oidos_de_la_4x_y_no_cierra_ninguno() {
        let mut b = Banco::nuevo();
        b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b)));
        let (codigo, texto) = b.correr(&b.opciones(false), None, true, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(
            texto.contains("Se cerrarán 2 proceso(s) de escucha de la 4.x"),
            "{texto}"
        );
        assert!(b.procesos.diario.borrow().is_empty(), "no se termina nada");
        assert!(!b.destino.exists());
    }

    #[test]
    fn si_un_oido_no_muere_sale_con_3_sin_copiar_nada_ni_parar_a_node() {
        let mut b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        b.procesos = ProcesosFalsos::con(Some(maquina_con_oidos(&b)));
        b.procesos.tercos = vec![16];
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(
            texto.contains("No se han podido cerrar 1 de los 2 procesos de escucha"),
            "{texto}"
        );
        assert!(texto.contains("PID 16"), "{texto}");
        assert!(texto.contains("No se ha copiado nada"), "{texto}");
        assert_eq!(node.cierres.get(), 0, "su demonio no se para en balde");
        assert!(!b.destino.exists());
        assert!(b.llamadas.borrow().is_empty());
        // La marca que puso el relevo se retira: Node queda como estaba.
        assert_eq!(arbol(&b.nodo), antes);
    }

    #[test]
    fn sin_oidos_el_relevo_es_el_de_siempre_y_si_no_se_pueden_buscar_se_avisa_y_sigue() {
        let b = Banco::nuevo();
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!texto.contains("procesos de escucha"), "{texto}");
        assert!(!texto.contains("proceso(s) de escucha"), "{texto}");
        assert!(b.procesos.diario.borrow().is_empty());
        assert_eq!(node.cierres.get(), 1);

        let mut b = Banco::nuevo();
        b.procesos = ProcesosFalsos::con(None);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(
            texto.contains("No se han podido buscar los procesos de escucha de la 4.x"),
            "{texto}"
        );
        assert!(
            texto.contains("o no las uses durante el traslado"),
            "{texto}"
        );
        assert_eq!(contar(&b.base_nueva()), 4);
    }

    #[test]
    fn si_un_gestor_relanza_node_tras_pararlo_se_detecta_y_no_se_copia() {
        let b = Banco::nuevo();
        let raiz = b.nodo.canonicalize().unwrap();
        // Con arranque automático de Node: resucita en la tercera consulta tras el cierre.
        let node = DemonioFalso::nuevo(true, true, Some(3));
        let (codigo, texto) = b.correr_con(&b.opciones(true), Some(&raiz), &node, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(texto.contains("ha vuelto a arrancar"), "{texto}");
        assert!(!b.destino.exists());
        assert!(b.llamadas.borrow().is_empty());
    }

    #[test]
    fn si_node_vuelve_durante_la_copia_se_descarta_el_corpus_y_se_sale_con_3() {
        for vivo_antes in [true, false] {
            let b = Banco::nuevo();
            let antes = arbol(&b.nodo);
            let mut node = DemonioFalso::nuevo(vivo_antes, true, None);
            node.revive_con = Some(b.base_nueva());
            let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 0);
            assert_eq!(codigo, 3, "{texto}");
            assert!(texto.contains("ha vuelto a responder"), "{texto}");
            assert!(!b.base_nueva().exists(), "la copia dudosa se descarta");
            assert!(!b.destino.join("data").join(".relevo-cuaderno.db").exists());
            assert!(b.llamadas.borrow().is_empty(), "no se instala encima");
            assert_eq!(arbol(&b.nodo), antes);
        }
    }

    #[test]
    fn si_el_relevo_falla_tras_parar_a_node_el_ultimo_mensaje_dice_como_volver() {
        let b = Banco::nuevo();
        let node = DemonioFalso::nuevo(true, true, None);
        let (codigo, texto) = b.correr_con(&b.opciones(true), None, &node, 7);
        assert_eq!(codigo, 7, "{texto}");
        assert!(
            texto
                .trim_end()
                .ends_with("se arranca solo al abrir un cliente que lo use."),
            "{texto}"
        );
    }

    /// Una consulta del arranque que no llegó a hacerse NO es «Node no tenía arranque»: el plan
    /// dice que no se pudo comprobar y no registra ni sustituye nada.
    #[test]
    fn si_no_se_puede_consultar_el_arranque_se_dice_en_vez_de_negarlo() {
        let b = Banco::nuevo();
        b.reg_roto.set(true);
        let raiz = b.nodo.canonicalize().unwrap();
        let (_, texto) = b.correr(&b.opciones(false), Some(&raiz), false, 0);
        assert!(
            texto.contains("No se pudo comprobar si Node tenía arranque automático"),
            "{texto}"
        );
        assert!(
            !texto.contains("Node no tenía arranque automático"),
            "{texto}"
        );
    }
    #[test]
    fn con_arranque_de_node_se_sustituye_anunciado_y_sin_el_no_y_uno_ajeno_no_se_toca() {
        let b = Banco::nuevo();
        let raiz = b.nodo.canonicalize().unwrap();
        let (codigo, texto) = b.correr(&b.opciones(true), Some(&raiz), false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(
            texto.contains("SUSTITUIRÉ su entrada"),
            "anunciado en el plan: {texto}"
        );
        assert!(
            texto.contains("Sustituyo la entrada de arranque"),
            "y en la salida: {texto}"
        );
        let notas = b.notas.borrow().clone();
        assert!(notas.iter().any(|n| n.starts_with("reg add")), "{notas:?}");
        assert!(
            notas.iter().any(|n| n.starts_with("wscript")),
            "se arranca: {notas:?}"
        );

        // Una entrada de OTRA instalación (ni Node ni esta) no se sustituye.
        let b2 = Banco::nuevo();
        let (codigo, texto) = b2.correr(
            &b2.opciones(true),
            Some(Path::new("/otra/instalacion")),
            false,
            0,
        );
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("no se toca"));
        assert!(!b2.notas.borrow().iter().any(|n| n.starts_with("reg add")));

        // `--sin-arranque`: ni se mira el registro.
        let b3 = Banco::nuevo();
        let mut o = b3.opciones(true);
        o.sin_arranque = true;
        assert_eq!(b3.correr(&o, Some(&raiz), false, 0).0, 0);
        assert!(b3.notas.borrow().is_empty());
    }

    #[test]
    fn un_modelo_que_no_es_valido_se_descarta_y_se_sigue_sin_el() {
        let b = Banco::nuevo();
        let reranker = b
            .nodo
            .join("data")
            .join("models")
            .join("bge-reranker-v2-m3-Q8_0.gguf");
        std::fs::write(&reranker, b"truncado, no es un GGUF").unwrap();
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(texto.contains("Modelo reranker: no se copia"), "{texto}");
        assert!(texto.contains("engram preparar"));
        let datos = b.destino.join("data").join("models");
        assert!(
            datos.join("Qwen3-Embedding-0.6B-Q8_0.gguf").is_file(),
            "{texto}"
        );
        assert!(!datos.join("bge-reranker-v2-m3-Q8_0.gguf").exists());
    }

    #[test]
    fn un_corpus_ilegible_para_el_relevo_dejando_el_origen_intacto_y_sin_base_en_destino() {
        let b = Banco::nuevo();
        let base = b.nodo.join("data").join("memories.db");
        std::fs::write(&base, "esto no es sqlite ".repeat(40)).unwrap();
        let antes = arbol(&b.nodo);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 1, "{texto}");
        assert!(texto.contains("no se ha tocado"));
        assert_eq!(arbol(&b.nodo), antes);
        assert!(!b.base_nueva().exists());
        assert!(!b.destino.join("data").join(".relevo-cuaderno.db").exists());
        assert!(
            b.llamadas.borrow().is_empty(),
            "sin corpus no se instala encima"
        );
    }

    #[test]
    fn si_falla_la_instalacion_lo_copiado_queda_consistente_y_repetir_lo_completa() {
        let b = Banco::nuevo();
        let antes = arbol(&b.nodo);
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 7);
        assert_eq!(codigo, 7, "{texto}");
        assert!(texto.contains("repite `engram relevo --apply`"));
        assert_eq!(arbol(&b.nodo), antes);
        assert_eq!(contar(&b.base_nueva()), 4);
        // Repetir con la instalación sana termina y no duplica nada.
        assert_eq!(b.correr(&b.opciones(true), None, false, 0).0, 0);
        assert_eq!(contar(&b.base_nueva()), 4);
    }

    #[test]
    fn destino_dentro_de_node_o_ajeno_se_rechaza_antes_de_escribir_y_sin_nodo_o_con_dos_sin_desde_sale_con_2(
    ) {
        let b = Banco::nuevo();
        let mut o = b.opciones(true);
        o.en = Some(b.nodo.join("data").join("nueva"));
        let (codigo, texto) = b.correr(&o, None, false, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(!b.nodo.join("data").join("nueva").exists());
        // Carpeta ajena con contenido: la rechaza la primera instalación (su dueño).
        std::fs::create_dir_all(&b.destino).unwrap();
        std::fs::write(b.destino.join("mio.txt"), "x").unwrap();
        let (codigo, texto) = b.correr(&b.opciones(true), None, false, 0);
        assert_eq!(codigo, 3, "{texto}");
        assert!(!b.destino.join("data").exists());

        // Ninguna.
        let c = Carpeta::nueva();
        let b2 = Banco {
            c,
            nodo: PathBuf::new(),
            destino: PathBuf::new(),
            llamadas: Rc::default(),
            notas: Rc::default(),
            procesos: ProcesosFalsos::ninguno(),
            reg_roto: std::cell::Cell::new(false),
        };
        let o = Opciones {
            desde: None,
            en: Some(b2.c.fichero("n")),
            ..Opciones::default()
        };
        assert_eq!(b2.correr(&o, None, false, 0).0, 2);
        // Solo Windows: `correr_con_destino` compone la entrada de arranque de Node como
        // `<raíz>\data\daemon-launcher.vbs` (arranque de Windows); en Linux ese doble no se
        // reconoce como instalación de Node y el caso no existe. Fuera de Windows no se compila.
        #[cfg(windows)]
        {
            // Dos distintas a la vista (el directorio de trabajo y una entrada de arranque) y ninguna
            // indicada: no se elige por el usuario.
            let otro = b2.c.fichero("otro");
            fabricar(&otro, "4.0.0");
            fabricar(&b2.c.fichero("ws"), "4.23.0");
            let (codigo, texto) = b2.correr(&o, Some(&otro), false, 0);
            assert_eq!(codigo, 2, "{texto}");
            assert!(texto.contains("Hay varias"));
        }
    }

    /// Criterio único (D-738): la carpeta indicada con `--desde` manda aunque otras 4.x se vean por
    /// otras pistas; antes eso era «hay varias, indica cuál con --desde», un callejón sin salida
    /// para quien tiene dos 4.x. Las otras se nombran en una línea de aviso.
    #[test]
    fn con_desde_manda_la_indicada_aunque_haya_otras_a_la_vista_y_se_avisa_de_ellas() {
        let b = Banco::nuevo();
        let otro = b.c.fichero("otro");
        fabricar(&otro, "4.0.0");
        fabricar(&b.c.fichero("ws"), "4.22.0");
        let (codigo, texto) = b.correr(&b.opciones(false), Some(&otro), false, 0);
        assert_eq!(codigo, 0, "{texto}");
        assert!(!texto.contains("Hay varias"), "{texto}");
        assert!(texto.contains("Hay otras instalaciones de Node"), "{texto}");
        assert!(texto.contains("4.22.0"), "{texto}");
        // Solo Windows: la entrada de arranque de `otro` se compone con el separador de Windows
        // y en Linux no se reconoce como instalación de Node, así que su versión no se cita.
        #[cfg(windows)]
        assert!(texto.contains("4.0.0"), "{texto}");
        assert!(
            texto.contains("4.23.0"),
            "el plan es el de la indicada: {texto}"
        );
        // Una indicada que no vale no se sustituye por la otra.
        poner_version(&b, "5.0.0");
        let (codigo, texto) = b.correr(&b.opciones(false), Some(&otro), false, 0);
        assert_eq!(codigo, 2, "{texto}");
        assert!(texto.contains("descartada"), "{texto}");
    }
}
