//! La secuencia del relevo y sus textos: un orquestador fino que pide cada cosa a su dueño.
//!
//! Orden de los pasos y por qué (cada uno es idempotente y ninguno toca la carpeta de Node):
//! 1. Hallazgo y precondiciones, SIN escribir: una carpeta destino ajena detiene el relevo antes de
//!    copiar nada. Sin `--desde` y sin ninguna 4.x a la vista (tras un relevo hecho ningún cliente
//!    apunta ya a ella), se busca la de su sello
//!    ([`super::origen`]; los procesos en marcha nunca deciden el origen); un relevo ya hecho desde esa 4.x se dice («ya se hizo el …») y se repasa.
//!    El plan enseña lo que hay: demonio de Node en marcha, procesos de esa 4.x
//!    ([`super::procesos`]), estado del corpus de la nueva y Colmena. Detienen el relevo ya en el
//!    plan (también en simulación, porque nada lo arreglaría): `MCP_MEMORY_DB` definida en el
//!    entorno (la 5.0 la leería igual y abriría, y migraría, la base de la 4.x) y una instalación
//!    nueva que ya tiene memorias mientras a la 4.x le quedan otras ([`super::recuento`]; dos
//!    corpus no se fusionan) o cuya base no se puede examinar.
//! 2. Solo con `--apply`. Clientes abiertos de esa 4.x (servidor MCP, panel, REST…) = precondición:
//!    escriben en la base vieja sin pasar por la tubería de su demonio, así que el relevo NO empieza
//!    con ellos vivos, salvo con `--cerrar-clientes`. Después, el cerrojo de la instalación nueva
//!    (el del actualizador y el del relevo) si ya existe su carpeta de datos: con ellos tomados, ni
//!    los hooks ni el oído ni el puente de una sesión 5.0 abierta pueden relanzar su demonio, y el
//!    propio demonio no arranca aunque lo relance un gestor de servicios, mientras se para y se copia.
//!    Se para el demonio de la nueva si su corpus vacío se va a sustituir, y se pone la marca
//!    «traslado en curso» ([`marca`]; una ya presente y válida se respeta). Quien la pone la retira
//!    si el relevo no termina bien; una ya presente no es suya y no la retira salvo al confirmar.
//! 3. Limpieza de procesos de la 4.x ([`procesos::barrer`]): los de escucha se cierran por su
//!    identidad (y los de clientes, con `--cerrar-clientes`), y se vuelve a buscar hasta que no
//!    queda ninguno. Se hace justo antes de pedir el cierre a su demonio, después de pararlo (solo
//!    si estaba en marcha: sin parada no ha pasado nada entre medias) y después de copiar el
//!    corpus. Al demonio se le PARA por su tubería ([`super::parada`]) y se vigila que nadie lo
//!    relance; jamás se le mata.
//! 4. Raíz nueva con su marcador, `.env` (con las rutas puestas al día; dice dónde van el corpus y
//!    los modelos) y corpus: instantánea consistente y verificada ([`super::base`]), con la foto
//!    de la base de origen para la comprobación final. Una base SIN memorias se aparta con nombre
//!    fechado; una con memorias solo llega aquí si ya tiene todo el corpus de la 4.x (pasada
//!    idempotente) o si nadie la ha usado desde un relevo anterior (la huella de su `memories` es la
//!    que anotó el sello): es la copia de ese relevo y se sustituye por una nueva
//!    ([`base::sustituir`]; la vieja sigue en su sitio hasta que la nueva ocupa el suyo). Al
//!    terminar se escribe el sello del traslado ([`super::sello`]).
//! 5. Modelos y ficheros del usuario ([`super::traslado`]); un modelo que no se pueda copiar con
//!    su huella se descarta y lo descargará `engram preparar`.
//! 6. Se sueltan los cerrojos y se llama a la primera instalación (`instalar --en`), que coloca el
//!    ejecutable, cablea los clientes y prepara la base (la primera apertura MIGRA la copia).
//! 7. Solo si Node ya tenía arranque automático, se sustituye su entrada por la de esta instalación,
//!    anunciándolo; sin entrada previa no se registra nada.
//! 8. Comprobación final ([`super::comprobacion`]): el demonio de la 4.x no ha vuelto, no queda
//!    ningún proceso suyo y su base no ha cambiado desde la copia. Solo entonces «Relevo terminado».
//!
//! Tras un fallo ANTERIOR a la primera instalación los clientes siguen apuntando a la 4.x y se dice
//! cómo volver a arrancar su demonio; tras uno POSTERIOR pueden apuntar ya a la 5.0 y se remite a la
//! vuelta atrás del README.
//!
//! Códigos de salida: 0 hecho, simulación o nada que repasar; 1 falló un paso (repetir el relevo
//! lo completa, salvo que el mensaje diga otra cosa), o el relevo está HECHO pero la instalación
//! dejó clientes que siguen arrancando la 4.x (`primera::Instalado::QuedaNode`; el repaso lo
//! reevalúa), o está HECHO pero no se pudieron listar los procesos para comprobar que la 4.x esté
//! parada, o está HECHO pero el sistema no tiene gestor de servicios de usuario para el arranque
//! automático (Linux sin bus de systemd: se dice cómo arrancar el demonio a mano); 2 no hay una
//! instalación de Node que relevar, hay varias o el uso es erróneo; 3 la 4.x
//! sigue viva o en uso (clientes abiertos, un proceso que no se deja cerrar, un demonio que no para
//! o vuelve, su base con memorias nuevas tras la copia), `MCP_MEMORY_DB` está en el entorno o en la
//! configuración de un cliente de esa 4.x, o la base de la nueva es la de la 4.x o cae dentro de
//! ella; 4 hecho, pero falta bajar el modelo ([`primera::SALIDA_SIN_MODELO`]); 5
//! ([`SALIDA_SIN_FUSION`]) la instalación nueva ya tiene memorias y a la 4.x le quedan otras (o no
//! se puede saber): no se ha tocado nada.
//!
//! Todo lo que toca el mundo entra por [`Mundo`] para probarlo sin sistema real.
//!
//! Puerta pública: [`ejecutar`], [`Opciones`], [`Mundo`], [`SALIDA_SIN_FUSION`],
//! [`instalar_raiz_real`].

use super::base::{self, Destino, Foto, Resultado as ResultadoBase};
use super::comprobacion::{self, salidas_sin_fusion, Comprobado, Vigilado};
use super::config::{self, Informe};
use super::error::ErrorRelevo;
use super::hallazgo::{Evidencia, Hallazgo, InstalacionNode, Pistas};
use super::inventario::ficheros_del_usuario;
use super::marca::{self, Puesta};
use super::origen::buscar_el_origen;
use super::parada::{self, parar_destino, parar_node, Demonio, Tiempos, CIERRA_LAS_SESIONES};
use super::procesos::{self, Clase, Hallado, Procesos};
use super::recuento::{self, Recuento};
use super::sello::{self, Sello};
use super::traslado::{
    prever, trasladar, Clase as ClaseTraslado, Motivo, Previsto, Resultado as ResultadoTraslado,
};
use super::LA_4X_QUEDA;
use crate::actualizador::cerrojo::{self, Testigo, TestigoRelevo};
use crate::colmena::colmena_activada;
use crate::error::ErrorServicio;
use crate::formato::formatear_bytes;
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::opciones::Opciones as InstalarOpciones;
use crate::instalador::primera::{self, Instalado};
use crate::instalador::rastro_node::BaseEnCliente;
use crate::modelos::descarga::Modelo;
use crate::rutas::{instalacion, Rutas, VARIABLE_BD};
use crate::servicio::{consola::Montaje, Mensaje};
use std::path::{Path, PathBuf};

/// Código de salida cuando la instalación nueva ya tiene memorias y a la 4.x le quedan otras que no
/// están en ella (o no se puede saber): dos corpus todavía no se fusionan. Distinto del 3 («la 4.x
/// sigue viva»), que se arregla cerrando clientes y repitiendo; este no.
pub const SALIDA_SIN_FUSION: i32 = 5;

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
    /// Cerrar los procesos de clientes de la 4.x en vez de detenerse (`--cerrar-clientes`, para
    /// procesos huérfanos de clientes ya cerrados).
    pub cerrar_clientes: bool,
    /// Seguir aunque la nueva ya tenga memorias y a la 4.x le queden otras (`--dejar-atras`): se
    /// quedan en la 4.x, sin borrarse, y la pasada idempotente se completa.
    pub dejar_atras: bool,
}

/// Todo lo que el relevo toma del mundo exterior.
pub struct Mundo<'a> {
    /// Directorio de trabajo (una de las señales del hallazgo).
    pub directorio_de_trabajo: PathBuf,
    /// Carpeta de la instalación nueva cuando no se da `--en`: la 5.0 ya instalada desde la que corre
    /// el ejecutable o, si no hay, la carpeta por defecto del sistema (si la hay).
    pub carpeta_por_defecto: Option<PathBuf>,
    /// Raíces a las que apuntan las entradas viejas de Node en la configuración de los clientes
    /// (las lee `instalador::rastro_node`): otra señal del hallazgo, la que encuentra una 4.x que
    /// no está en el directorio de trabajo.
    pub entradas_de_cliente: Vec<PathBuf>,
    /// `MCP_MEMORY_DB` del entorno del proceso, si está definida (ver
    /// [`Pistas::base_del_entorno`]).
    pub base_del_entorno: Option<String>,
    /// Entradas de cliente que lanzan una 4.x con `MCP_MEMORY_DB` en su `env` (del mismo recorrido
    /// que `entradas_de_cliente`): si alguna es de la 4.x del relevo, el relevo copiaría otra base.
    pub bases_en_clientes: Vec<BaseEnCliente>,
    /// Hora actual en ms: fecha los comentarios del `.env`, los nombres fechados y el sello (es
    /// anterior a la copia, que es lo que el sello necesita).
    pub ahora_ms: i64,
    /// El demonio de Node sobre el corpus de esa instalación.
    pub demonio_node: &'a dyn Demonio,
    /// El demonio de la 5.0 de la instalación nueva (solo importa si su corpus está vacío y se va a
    /// sustituir).
    pub demonio_destino: &'a dyn Demonio,
    /// Los procesos del sistema (los de la 4.x se buscan, se cierran o se esperan).
    pub procesos: &'a dyn Procesos,
    /// Plazos de su parada.
    pub tiempos: Tiempos,
    /// Monta el servicio de arranque de la instalación nueva (`None` si el sistema no lo admite).
    pub arranque: &'a dyn Fn(&Path) -> Option<Montaje>,
    /// Primera instalación sobre la raíz nueva (`instalar --en --apply`); el `bool` es si prepara el
    /// modelo al terminar (falso con `--sin-modelo`). Devuelve su desenlace con su tipo.
    pub instalar_raiz: &'a dyn Fn(&Path, bool, &mut Consola) -> Instalado,
    /// Cómo se teclea `engram <resto>` para la instalación de esa raíz: el nombre a secas si el PATH
    /// lo resuelve y, si no, la ruta completa (la decide `instalador::orden_en_path`, dueño único).
    pub orden: &'a dyn Fn(&Path, &str) -> String,
}

/// Cómo acabó la parte que actúa del relevo: el código y si ya se llamó a la primera instalación
/// (desde ese momento los clientes pueden apuntar ya a la 5.0, y cambia lo que se dice al fallar).
struct Salida {
    codigo: i32,
    tras_cablear: bool,
    /// ¿Lo paró este relevo? Solo entonces se dice cómo volver a arrancarlo (si falló su parada,
    /// sigue en marcha y decir «sigue parado» sería falso).
    node_parado: bool,
    /// ¿Se cerró como hecho (todo copiado e instalado, la 4.x quieta y su marca retirada)? Puede
    /// cerrarse con un código distinto de 0: falta el modelo, o quedan clientes en la 4.x. Si no,
    /// la marca propia se suelta y se dice cómo volver.
    cerrado: bool,
}

impl Salida {
    fn antes(codigo: i32) -> Self {
        Salida {
            codigo,
            tras_cablear: false,
            node_parado: false,
            cerrado: false,
        }
    }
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

    let nodo = match elegir(opciones, mundo, &destino, entrada_ajena.clone(), consola) {
        Ok(n) => n,
        Err(codigo) => return codigo,
    };
    // Un relevo ya hecho desde esta misma 4.x: se dice, para que lo que sigue (el plan, que enseña
    // lo que quedaría) se lea como un repaso y no como un traslado nuevo.
    if let Some(s) = sello_de_este_origen(&destino, &nodo) {
        consola.log(
            Nivel::Info,
            &format!(
                "El relevo desde {} ya se hizo el {}: se repasa lo que pueda quedar (memorias que la 4.x haya guardado desde entonces, clientes o procesos suyos que sigan abiertos).",
                nodo.raiz().display(),
                s.dia()
            ),
        );
    }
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
    // Se buscan una vez para el plan y la precondición (solo lectura); la limpieza vuelve a buscar.
    let hallados = procesos::buscar(mundo.procesos, &nodo);
    // Una base de destino que es la de la 4.x no se examina siquiera: abrirla dejaría laterales en
    // su carpeta (el bloqueo lo explica).
    let corpus = if base_nueva_en_el_origen(&destino, &nodo).is_none() {
        CorpusNuevo::examinar(&destino, &nodo, mundo)
    } else {
        None
    };
    let veredicto = bloqueo(opciones, mundo, &nodo, &destino, corpus.as_ref());
    // Con `--apply`, clientes de la 4.x abiertos = el relevo no empieza (ni marca, ni oídos, ni
    // parada): mientras sigan abiertos pueden volver a arrancar la 4.x y guardar en su base.
    let clientes: Vec<&Hallado> = hallados
        .as_deref()
        .map(|h| procesos::de_clase(h, Clase::Cliente))
        .unwrap_or_default();
    let clientes_bloquean = opciones.aplicar && !opciones.cerrar_clientes && !clientes.is_empty();
    imprimir_plan(
        consola,
        &Previo {
            nodo: &nodo,
            destino: &destino,
            corpus: corpus.as_ref(),
            tenia_arranque,
            arranque_sin_comprobar,
            en_marcha,
            hallados: hallados.as_deref().map_err(String::as_str),
            bloqueado: veredicto.codigo.is_some() || clientes_bloquean,
            orden: mundo.orden,
        },
        opciones,
    );
    for (nivel, linea) in &veredicto.lineas {
        consola.log(*nivel, linea);
    }
    if let Some(codigo) = veredicto.codigo {
        return codigo;
    }
    if !opciones.aplicar {
        consola.log(Nivel::Info, "Añade --apply para hacerlo.");
        return 0;
    }
    if clientes_bloquean {
        procesos::avisar_de_clientes(&clientes, "No se ha tocado nada.", consola);
        return 3;
    }
    // El cerrojo de la nueva ANTES de parar su demonio y hasta terminar la copia: con él tomado,
    // una sesión 5.0 abierta no puede relanzarlo (`tuberia::arranque::lanzar_demonio` lo respeta)
    // ni el demonio arranca aunque lo relance su gestor de servicios (mira el del relevo).
    // Si su carpeta de datos aún no existe, no hay 5.0 que relanzar: se toma al crearla.
    let datos = Rutas::desde_raiz(&destino).datos();
    let testigo = if datos.is_dir() {
        // El cerrojo se escribe dentro: antes, la carpeta queda solo para el usuario.
        if let Err(motivo) = primera::cerrar_carpeta(&destino, consola) {
            consola.log(Nivel::Error, &format!("{motivo} No se ha tocado nada."));
            return 1;
        }
        match tomar_cerrojo(&datos) {
            Ok(t) => Some(t),
            Err(e) => {
                consola.log(Nivel::Error, &format!("{e}"));
                return 1;
            }
        }
    } else {
        None
    };
    // Cuadernos de relevos o consultas que murieron sin limpiar el suyo: con el cerrojo tomado ya
    // no hay otro relevo que los use.
    if testigo.is_some() {
        for f in base::limpiar_cuadernos_de_muertos(&datos) {
            consola.log(
                Nivel::Aviso,
                &format!("No se pudo borrar un cuaderno temporal abandonado: {f}."),
            );
        }
    }
    if let Some(c) = corpus.as_ref().filter(|c| c.demonio_en_marcha) {
        if let Err(codigo) = parar_destino(
            mundo.demonio_destino,
            mundo.tiempos,
            &destino,
            &c.ruta,
            consola,
        ) {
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
    let contexto = Contexto {
        opciones,
        mundo,
        nodo: &nodo,
        destino: &destino,
        tenia_arranque,
        decision: corpus
            .as_ref()
            .map_or(Decision::Copiar, |c| c.decision(opciones.dejar_atras)),
        foto_del_plan: corpus.as_ref().map(|c| c.foto.clone()),
        repaso: desde_del_sello(&destino, &nodo).is_some(),
    };
    // También si arrancó después del plan: entonces también hay que pararlo.
    let en_marcha = en_marcha || mundo.demonio_node.sigue_vivo(nodo.raiz(), &nodo.base());
    let salida = parar_y_trasladar(&contexto, en_marcha, testigo, montaje, consola);
    // Una sola regla: quien pone la marca la retira si el relevo no termina bien. Si se cerró como
    // hecho (también con el modelo por bajar o con clientes en la 4.x) la retiró la confirmación.
    // Si no, nadie más la quitaría y Node se quedaría sin demonio ni memoria en silencio hasta
    // repetir el relevo con éxito. Una marca ya presente no es nuestra.
    if !salida.cerrado {
        soltar_marca_propia(&nodo, marca_propia, consola);
        if salida.tras_cablear {
            consola.log(Nivel::Info, VOLVER_TRAS_CABLEAR);
        } else if salida.node_parado {
            let clientes_en_la_4x = nodo.evidencias().contains(&Evidencia::EntradaDeCliente);
            consola.log(
                Nivel::Info,
                &volver_a_arrancar_node(tenia_arranque, clientes_en_la_4x),
            );
        }
    }
    salida.codigo
}

/// Lo que el relevo ya sabe al empezar a actuar.
struct Contexto<'a> {
    opciones: &'a Opciones,
    mundo: &'a Mundo<'a>,
    nodo: &'a InstalacionNode,
    destino: &'a Path,
    tenia_arranque: bool,
    /// Qué se hace con el corpus de la nueva: la MISMA decisión que anunció el plan.
    decision: Decision,
    /// Foto de la base de la 4.x tomada al contar en el plan: la comprobación final la compara si
    /// en esta pasada no se copia (con copia, manda la de la copia).
    foto_del_plan: Option<Foto>,
    /// Repaso de un relevo ya hecho (la nueva tiene el sello de esta 4.x).
    repaso: bool,
}

/// Los dos cerrojos de la instalación nueva mientras el relevo trabaja en ella: el de la
/// actualización (lo respetan los clientes antes de lanzar el demonio) y el del relevo (lo respeta
/// el propio demonio al arrancar, también cuando lo relanza un gestor de servicios). Se toman y se
/// sueltan juntos, así que no hay dos vidas que mantener al día.
struct Cerrojos {
    _actualizacion: Testigo,
    _relevo: TestigoRelevo,
}

/// Toma los [`Cerrojos`] de la instalación nueva (`datos` es su carpeta de datos).
fn tomar_cerrojo(datos: &Path) -> Result<Cerrojos, ErrorRelevo> {
    let error = |e: cerrojo::ErrorCerrojo| ErrorRelevo::Destino {
        motivo: format!("no se pudo tomar el cerrojo de la instalación nueva: {e}"),
    };
    Ok(Cerrojos {
        _actualizacion: cerrojo::tomar(datos).map_err(error)?,
        _relevo: cerrojo::tomar_relevo(datos).map_err(error)?,
    })
}

/// Pasos 3 a 8: limpieza de procesos, parada de Node, copia, instalación y comprobación final.
fn parar_y_trasladar(
    cx: &Contexto<'_>,
    en_marcha: bool,
    testigo: Option<Cerrojos>,
    montaje: Option<Montaje>,
    consola: &mut Consola,
) -> Salida {
    let m = cx.mundo;
    let barrer = |consola: &mut Consola| {
        procesos::barrer(
            m.procesos,
            cx.nodo,
            cx.opciones.cerrar_clientes,
            "No se ha copiado nada.",
            consola,
        )
    };
    // Los oídos, antes que el demonio: con ellos vivos, lo relanzarían a los pocos segundos de
    // pararlo (y también, sin demonio en marcha, durante la copia).
    if let Err(codigo) = barrer(consola) {
        return Salida::antes(codigo);
    }
    if en_marcha {
        if let Err(codigo) = parar_node(
            m.demonio_node,
            m.tiempos,
            cx.nodo,
            cx.tenia_arranque,
            consola,
        ) {
            return Salida::antes(codigo);
        }
        // Otra vez tras pararlo: durante la parada y su vigilancia una sesión puede haber lanzado
        // un oído nuevo. Sin parada no hay «entre tanto» y repetirla sería otro listado de procesos
        // sin nada que ver (en Windows cuesta segundos cada uno; antes se hacía siempre). Si falla,
        // Node ya está parado por este relevo y el aviso de cómo volver a arrancarlo es verdad.
        if let Err(codigo) = barrer(consola) {
            return Salida {
                node_parado: true,
                ..Salida::antes(codigo)
            };
        }
        if cx.repaso {
            // Tras un relevo hecho, la 4.x solo vuelve si algo abierto desde antes la relanza.
            consola.log(
                Nivel::Aviso,
                "El demonio de la 4.x estaba otra vez en marcha: lo ha vuelto a arrancar una sesión o un cliente abierto desde antes del traslado. Ciérralo y vuelve a abrirlo para que use la 5.0.",
            );
        }
    }
    // Desde aquí, si lo estaba, el demonio de Node está parado por este relevo.
    let mut salida = copiar_e_instalar(cx, testigo, montaje, consola);
    salida.node_parado = en_marcha;
    salida
}

/// Pasos 4 a 8, con el demonio de Node ya parado y sus oídos cerrados.
fn copiar_e_instalar(
    cx: &Contexto<'_>,
    testigo: Option<Cerrojos>,
    montaje: Option<Montaje>,
    consola: &mut Consola,
) -> Salida {
    let foto = match copiar_datos(cx, testigo, consola) {
        Ok(Copia::Completa { foto }) => foto,
        Ok(Copia::Cortada(codigo)) => return Salida::antes(codigo),
        Ok(Copia::NodeVolvio) => {
            consola.log(
                Nivel::Error,
                &format!(
                    "El demonio de Node ha vuelto a responder, o su base ha cambiado, mientras se copiaba el corpus (lo relanza una sesión abierta de un cliente que lo usa, o su gestor de arranque): la copia pudo ser en caliente y se ha descartado. {CIERRA_LAS_SESIONES}{}, y repite este comando. El corpus no se ha copiado.",
                    parada::parar_su_servicio()
                ),
            );
            return Salida::antes(3);
        }
        Ok(Copia::DestinoVivo) => {
            consola.log(
                Nivel::Error,
                "El demonio de Engram 5.0 de la instalación nueva está en marcha (un cliente que lo lanza a demanda lo ha arrancado): su corpus vacío no se ha tocado y el tuyo no se ha copiado. Cierra los clientes que lo usan (Claude Code, tu editor) y repite este comando.",
            );
            return Salida::antes(3);
        }
        Ok(Copia::DestinoPropio) => {
            consola.log(
                Nivel::Error,
                "La instalación nueva se ha usado desde que empezó el relevo: su corpus no se sustituye y el de la 4.x no se ha copiado. Cierra los clientes que usan la 5.0 y repite este comando.",
            );
            return Salida::antes(1);
        }
        Ok(Copia::DestinoOcupado(ruta)) => {
            consola.log(
                Nivel::Error,
                &format!(
                    "Ha aparecido un corpus en la instalación nueva ({}) mientras se preparaba la copia: lo ha creado otro proceso. No se pisa y el tuyo no se ha copiado. Cierra los clientes que usan la 5.0 y repite este comando.",
                    ruta.display()
                ),
            );
            return Salida::antes(1);
        }
        Err(e) => {
            consola.log(Nivel::Error, &format!("{e}"));
            consola.log(
                Nivel::Info,
                if matches!(e, ErrorRelevo::OrigenInvalido { .. }) {
                    "Tu instalación 4.x no se ha tocado y sigue siendo tu copia buena, pero su base está dañada o es de una versión que esta no entiende: repetir el relevo no lo arregla. Revísala con la propia 4.x (en su carpeta, `npm run doctor`) antes de volver a intentarlo."
                } else {
                    "La carpeta de Node no se ha tocado. Lo ya copiado es consistente y repetir el relevo lo completa sin duplicar ni pisar nada."
                },
            );
            return Salida::antes(1);
        }
    };
    instalar_y_confirmar(cx, foto.as_ref(), montaje, consola)
}

/// Pasos 6 a 8: primera instalación, arranque, comprobación final y confirmación. `foto` es la de
/// la copia de esta pasada (`None` si no se copió: entonces se compara la del plan).
fn instalar_y_confirmar(
    cx: &Contexto<'_>,
    foto: Option<&Foto>,
    montaje: Option<Montaje>,
    consola: &mut Consola,
) -> Salida {
    let tras = |codigo| Salida {
        codigo,
        tras_cablear: true,
        node_parado: false,
        cerrado: false,
    };
    let copiado = foto.is_some();
    // Instalar la raíz: ejecutable, datos de producto, cableado de clientes y `preparar`.
    consola.seccion("Instalación de Engram 5.0");
    let instalado = (cx.mundo.instalar_raiz)(cx.destino, !cx.opciones.sin_modelo, consola);
    let base_nueva = config::base_de_la_nueva(cx.destino)
        .unwrap_or_else(|_| Rutas::desde_raiz(cx.destino).datos().join("memories.db"));
    // La instalación migra la copia: se rehace su huella, termine como termine, para que la nueva
    // se siga reconociendo como intacta si el relevo no llega al final.
    if copiado {
        if let Err(e) = rehacer_huella(cx.destino, &base_nueva) {
            consola.log(Nivel::Aviso, &format!("{e}"));
        }
    }
    // «Instalado, falta el modelo» y «quedan clientes en la 4.x» no son fallos: el corpus está
    // copiado y el motor instalado, así que el relevo sigue (arranque, comprobación final) y se
    // cierra como hecho, con su propio código para que quien lo lance sepa qué falta.
    let (sin_modelo, quedan_en_node) = match instalado {
        Instalado::Hecha => (false, None),
        Instalado::SinModelo => (true, None),
        Instalado::QuedaNode { sitios, sin_modelo } => (sin_modelo, Some(sitios)),
        Instalado::Fallo(codigo) => {
            consola.log(
                Nivel::Error,
                &format!(
                    "La instalación no terminó. Los datos ya están copiados; repite `{}` para completarla (es idempotente).",
                    (cx.mundo.orden)(cx.destino, "relevo --apply")
                ),
            );
            return tras(codigo);
        }
    };
    let mut sin_supervisor = false;
    if cx.tenia_arranque {
        if let Some(montaje) = montaje {
            let orden = |resto: &str| (cx.mundo.orden)(cx.destino, resto);
            match sustituir_arranque(&montaje, &orden, consola) {
                Arranque::Sustituido => {}
                Arranque::SinSupervisor => sin_supervisor = true,
                Arranque::Fallido => return tras(1),
            }
        }
    }
    let orden = |resto: &str| (cx.mundo.orden)(cx.destino, resto);
    let vigilado = Vigilado {
        orden: &orden,
        nodo: cx.nodo,
        demonio: cx.mundo.demonio_node,
        procesos: cx.mundo.procesos,
        tiempos: cx.mundo.tiempos,
        tenia_arranque: cx.tenia_arranque,
    };
    // Repetir arregla lo que falte si la nueva sigue siendo una copia que nadie ha usado: la de
    // esta pasada o la de un relevo anterior (la repetición la sustituiría por otra).
    let repetir_lo_arregla = copiado
        || sello_de_este_origen(cx.destino, cx.nodo)
            .is_some_and(|s| sello::destino_intacto(&s, &base_nueva));
    let comprobado = match comprobacion::comprobar(
        &vigilado,
        foto.or(cx.foto_del_plan.as_ref()),
        &base_nueva,
        &cuaderno(cx.destino),
        // Solo lo creado desde que empezó esta pasada (antes de la foto): lo anterior ya lo contó
        // el plan, y lo que se deja atrás con `--dejar-atras` no debe volver a contar como fallo.
        cx.mundo.ahora_ms,
        repetir_lo_arregla,
        consola,
    ) {
        Ok(c) => c,
        Err(codigo) => return tras(codigo),
    };
    // Confirmado (todo copiado, instalado, el arranque sustituido si procede y la 4.x quieta): Node
    // ya no tiene nada que esperar. Si la marca no se puede retirar no se da por terminado: dejarla
    // bloquearía el demonio de Node para siempre y repetir el relevo la reintenta.
    if let Err(e) = marca::retirar(cx.nodo) {
        consola.log(Nivel::Error, &format!("{e}"));
        return tras(1);
    }
    let cerrado = |codigo| Salida {
        codigo,
        tras_cablear: true,
        node_parado: false,
        cerrado: true,
    };
    let aviso_modelo = |consola: &mut Consola| {
        if sin_modelo {
            consola.log(
                Nivel::Aviso,
                &format!(
                    "Relevo hecho, pero falta bajar el modelo: ejecuta `{}` con red (el motor no responderá hasta entonces).",
                    (cx.mundo.orden)(cx.destino, "preparar")
                ),
            );
        }
    };
    // Hecho, pero no bueno: los dos casos se cierran igual (sin la vuelta atrás, porque no hay nada
    // que deshacer, y con 1, como el instalador; el repaso los reevalúa).
    let mut peros = Vec::new();
    if let Some(sitios) = quedan_en_node {
        peros.push(format!(
            "Relevo terminado, pero quedan {sitios} sitio(s) que siguen arrancando la 4.x (ver arriba): lo que guarden esos clientes irá a la base vieja. Arréglalos como se indica y repite `{}` para comprobarlo.",
            (cx.mundo.orden)(cx.destino, "relevo --apply")
        ));
    }
    if sin_supervisor {
        peros.push(sin_arranque_automatico(&|resto| {
            (cx.mundo.orden)(cx.destino, resto)
        }));
    }
    // Sin poder listar procesos no se puede afirmar que la 4.x esté parada: callarlo daría por
    // buena una 4.x quizá viva (antes, un listado fallido se tomaba por «no queda ninguno»).
    if let Comprobado::SinPoderComprobar(causa) = &comprobado {
        peros.push(format!(
            "Relevo terminado, pero sin poder comprobar que la 4.x esté parada: no se han podido listar los procesos del sistema ({causa}). Comprueba tú que no queda ningún proceso de Node de {} y repite `{}` para comprobarlo: lo que guarde la 4.x desde la copia no estará en la 5.0.",
            cx.nodo.raiz().display(),
            (cx.mundo.orden)(cx.destino, "relevo --apply")
        ));
    }
    // Una nueva sin corpus porque la 4.x no tenía base donde dice su `.env`: se repite al cerrar,
    // donde se lee, lo que ya avisó el plan.
    let sin_corpus = (cx.decision == Decision::Copiar && !base::tiene_contenido(&cx.nodo.base()))
        .then(|| {
            sin_corpus_en_la_4x(
                &cx.nodo.base(),
                &(cx.mundo.orden)(cx.destino, "relevo --apply"),
            )
        });
    if !peros.is_empty() {
        for pero in &peros {
            consola.log(Nivel::Aviso, pero);
        }
        if let Some(aviso) = &sin_corpus {
            consola.log(Nivel::Aviso, aviso);
        }
        if colmena_activada(cx.nodo.config()) {
            consola.log(Nivel::Aviso, AVISO_COLMENA);
        }
        aviso_modelo(consola);
        return cerrado(1);
    }
    anunciar_exito(cx.nodo, consola);
    if let Some(aviso) = &sin_corpus {
        consola.log(Nivel::Aviso, aviso);
    }
    aviso_modelo(consola);
    cerrado(if sin_modelo {
        primera::SALIDA_SIN_MODELO
    } else {
        0
    })
}

/// Los textos del éxito: dónde queda la 4.x, qué conserva y cómo volver atrás.
fn anunciar_exito(nodo: &InstalacionNode, consola: &mut Consola) {
    consola.log(
        Nivel::Exito,
        &format!(
            "Relevo terminado. La 4.x de {} queda parada y sin cablear, y no se ha modificado: conserva tus memorias hasta este momento.",
            nodo.raiz().display()
        ),
    );
    consola.log(
        Nivel::Info,
        "Lo que guardes desde ahora solo estará en la 5.0. Para volver atrás, mira la sección «Volver a la 4.x» del README.",
    );
    consola.log(
        Nivel::Info,
        "Reinicia tus clientes (Claude Code, etc.) para que usen la instalación nueva. Si alguno apuntaba a Node por un cable que Engram no gestiona (p. ej. un `claude mcp add` de usuario), cámbialo a mano.",
    );
    if colmena_activada(nodo.config()) {
        consola.log(Nivel::Aviso, AVISO_COLMENA);
    }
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

/// Cómo volver a arrancar el demonio de Node que el relevo ha parado, tras un fallo ANTERIOR a la
/// primera instalación. Cada consejo solo se da si es verdad AHORA: `node bin/service.js start` solo
/// si la entrada de arranque sigue siendo de la 4.x (tras sustituirla, esa orden arranca la 5.0, que
/// ya es la dueña de la unidad: visto en Linux), y «se arranca solo» solo si algún cliente sigue
/// apuntando a la 4.x (en una repetición tras un relevo hecho ya apuntan a la 5.0).
fn volver_a_arrancar_node(tenia_arranque: bool, clientes_en_la_4x: bool) -> String {
    let mut t = "El demonio de Node sigue parado: el relevo no lo relanza.".to_string();
    if tenia_arranque {
        t.push_str(" Para volver a arrancarlo, en su carpeta: `node bin/service.js start`.");
    }
    if clientes_en_la_4x {
        t.push_str(" Se arranca solo al abrir un cliente que lo use.");
    }
    if !tenia_arranque && !clientes_en_la_4x {
        t.push_str(" Tus clientes ya no apuntan a la 4.x: para volver a ella, mira la sección «Volver a la 4.x» del README.");
    }
    t
}

/// Tras un fallo POSTERIOR a llamar a la primera instalación: los clientes pueden apuntar ya a la
/// 5.0, así que la 4.x no vuelve sola (y arrancar su servicio a mano levantaría un demonio sobre la
/// base vieja mientras los clientes usan la nueva).
const VOLVER_TRAS_CABLEAR: &str = "La 4.x sigue parada y tus clientes pueden apuntar ya a la 5.0: no vuelve a arrancar sola. Para volver a ella, mira la sección «Volver a la 4.x» del README.";

/// Aviso de la Colmena cuando la 4.x la tenía activa. Comprobado contra los dos protocolos: la 5.0
/// solo habla el relé cifrado del bróker (`colmena::protocolo`, capacidad `relay/1`, sin WebRTC) y
/// un nodo 4.x solo WebRTC, así que no se intercambian; y la 5.0 exige el bróker 0.8.0.
const AVISO_COLMENA: &str = "Tu 4.x tenía la Colmena activada: la 5.0 necesita el bróker 0.8.0 o posterior y solo intercambia memorias con nodos 5.x. Hasta que tus compañeros pasen a la 5 no veréis vuestras memorias compartidas.";

/// Ruta del cuaderno temporal de este proceso en la instalación nueva (lectura del origen por
/// copia de bytes, para la copia y para el recuento; nunca a la vez). El nombre es de
/// [`base::cuaderno_en`].
fn cuaderno(destino: &Path) -> PathBuf {
    base::cuaderno_en(&Rutas::desde_raiz(destino).datos())
}

/// Lo que se sabe, antes de empezar, de la base de la instalación nueva (la regla es de
/// [`base::examinar_destino`] y la cuenta de [`recuento`]; aquí solo se guarda para el plan, el
/// bloqueo y la parada).
struct CorpusNuevo {
    /// Ruta de la base según el `.env` de la nueva.
    ruta: PathBuf,
    /// Qué hay en ella.
    estado: Destino,
    /// ¿Está en marcha el demonio de la nueva? Solo se mira si el relevo va a tocar su base (vacía
    /// o sustituible).
    demonio_en_marcha: bool,
    /// Si tiene memorias: cuántas, y cuántas de la 4.x le faltan (o por qué no se pudo contar).
    recuento: Option<Result<Recuento, ErrorRelevo>>,
    /// ¿Está exactamente como la dejó un relevo anterior desde ESTA 4.x (nadie ha usado la 5.0)?
    /// Lo demuestra la huella de su `memories` guardada en el sello ([`sello::destino_intacto`]).
    intacto: bool,
    /// ¿Ha cambiado la base de la 4.x desde ese sello (o no se puede saber)?
    origen_cambiado: bool,
    /// Foto de la base de la 4.x tomada al contar (antes de abrir nada): la comprobación final la
    /// compara aunque en esta pasada no se copie.
    foto: Foto,
}

/// Qué se hace con el corpus de la instalación nueva. Una sola decisión para el plan, el bloqueo y
/// la ejecución ([`CorpusNuevo::decision`]): lo que el plan anuncia es lo que se hace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// No hay corpus (o está vacío): se copia el de la 4.x.
    Copiar,
    /// Ya tiene todo el corpus de la 4.x: no se toca.
    YaCompleto,
    /// Está intacto desde un relevo anterior y la 4.x ha cambiado desde entonces: se sustituye por
    /// una copia nueva. Sin pérdida (nadie ha usado la 5.0) y cubre también lo editado o borrado en
    /// la 4.x, que el recuento por filas no ve.
    Recopiar,
    /// Se ha usado, a la 4.x le quedan memorias y el usuario acepta dejarlas (`--dejar-atras`).
    DejarAtras,
    /// Se ha usado y a la 4.x le quedan memorias, o no se puede examinar o contar: se detiene.
    Detener,
}

impl CorpusNuevo {
    /// `None` si el `.env` de la nueva no se puede leer: el plan no lo adivina y la copia lo dirá
    /// con su error.
    fn examinar(destino: &Path, nodo: &InstalacionNode, mundo: &Mundo<'_>) -> Option<Self> {
        let ruta = config::base_de_la_nueva(destino).ok()?;
        let estado = base::examinar_destino(&ruta);
        // La foto antes de contar: lo que se escriba en la 4.x desde aquí lo verá la comprobación
        // final, también en una pasada que no copia.
        let foto = Foto::de(&nodo.base());
        let sello = sello_de_este_origen(destino, nodo);
        let desde = sello.as_ref().map(|s| s.copiada_ms);
        let recuento = (estado == Destino::ConMemorias).then(|| {
            let cuaderno = cuaderno(destino);
            recuento::contar(&nodo.base(), &ruta, &cuaderno, desde).map(|r| {
                // Sin sello, la cuenta exacta si el origen no ha cambiado desde la copia: lo que
                // falte en el destino se borró allí (ver `recuento::origen_como_al_copiar`).
                let exacta = desde.is_none()
                    && r.sin_trasladar > 0
                    && recuento::origen_como_al_copiar(&nodo.base(), &ruta, &cuaderno);
                if exacta {
                    Recuento {
                        sin_trasladar: 0,
                        ..r
                    }
                } else {
                    r
                }
            })
        });
        let intacto = estado == Destino::ConMemorias
            && sello
                .as_ref()
                .is_some_and(|s| sello::destino_intacto(s, &ruta));
        let origen_cambiado = !sello.as_ref().is_some_and(sello::origen_como_al_sellar);
        let mut corpus = Self {
            ruta,
            estado,
            demonio_en_marcha: false,
            recuento,
            intacto,
            origen_cambiado,
            foto,
        };
        // Solo importa si el relevo va a tocar su base: vacía (se aparta) o sustituible.
        corpus.demonio_en_marcha = (corpus.estado == Destino::SinMemorias
            || corpus.decision(false) == Decision::Recopiar)
            && mundo.demonio_destino.sigue_vivo(destino, &corpus.ruta);
        Some(corpus)
    }

    /// Qué se hace con este corpus (ver [`Decision`]). Con la nueva intacta gana la recopia, también
    /// con `--dejar-atras`: no hay nada que dejar atrás.
    fn decision(&self, dejar_atras: bool) -> Decision {
        match (&self.estado, &self.recuento) {
            (Destino::Libre | Destino::SinMemorias, _) => Decision::Copiar,
            (Destino::ConMemorias, Some(Ok(r))) => {
                if self.intacto && (r.sin_trasladar > 0 || self.origen_cambiado) {
                    Decision::Recopiar
                } else if r.sin_trasladar == 0 {
                    Decision::YaCompleto
                } else if dejar_atras {
                    Decision::DejarAtras
                } else {
                    Decision::Detener
                }
            }
            (Destino::ConMemorias, _) | (Destino::Dudosa(_), _) => Decision::Detener,
        }
    }
}

/// El sello de `destino` si es de ESTA 4.x y de su misma base. Sin él (o de otro origen) se cuenta
/// todo y no se puede demostrar que la nueva esté intacta.
fn sello_de_este_origen(destino: &Path, nodo: &InstalacionNode) -> Option<Sello> {
    sello::leer(destino)
        .ok()
        .flatten()
        .filter(|s| nodo.es_la_misma(&s.raiz_origen) && s.base_origen == nodo.base())
}

/// El instante del sello de `destino` si es de ESTA 4.x: solo lo creado desde entonces puede faltar.
fn desde_del_sello(destino: &Path, nodo: &InstalacionNode) -> Option<i64> {
    sello_de_este_origen(destino, nodo).map(|s| s.copiada_ms)
}

/// Si la base de la instalación nueva (según su `.env`) es la de la 4.x o cae dentro de su carpeta,
/// esa ruta. Lo que nunca puede ser: el recuento daría 0, no se copiaría nada y la primera
/// instalación la MIGRARÍA dentro de la 4.x. Se mira ANTES de abrir nada (examinarla ya dejaría sus
/// laterales en la carpeta de la 4.x). Una relativa se mira como la resolvería quien la abra: contra
/// el directorio de trabajo (este proceso) y contra la raíz nueva (la instalación relanzada y el
/// demonio corren ahí).
fn base_nueva_en_el_origen(destino: &Path, nodo: &InstalacionNode) -> Option<PathBuf> {
    let ruta = config::base_de_la_nueva(destino).ok()?;
    [std::path::absolute(&ruta).ok(), Some(destino.join(&ruta))]
        .into_iter()
        .flatten()
        .find(|r| nodo.es_suya(r))
}

/// Lo que detiene el relevo ya en el plan (también en simulación: nada de lo que haga el usuario con
/// `--apply` lo arreglaría) y los avisos que lo acompañan. Se decide ANTES de imprimir el plan, para
/// que un plan bloqueado no anuncie acciones que no van a ocurrir, y se imprime después.
struct Veredicto {
    /// Código con el que salir, o `None` si se puede seguir.
    codigo: Option<i32>,
    /// Lo que se dice tras el plan.
    lineas: Vec<(Nivel, String)>,
}

/// Decide el [`Veredicto`] del plan.
fn bloqueo(
    opciones: &Opciones,
    mundo: &Mundo<'_>,
    nodo: &InstalacionNode,
    destino: &Path,
    corpus: Option<&CorpusNuevo>,
) -> Veredicto {
    let seguir = |lineas| Veredicto {
        codigo: None,
        lineas,
    };
    let parar = |codigo, lineas| Veredicto {
        codigo: Some(codigo),
        lineas,
    };
    if let Some(valor) = mundo.base_del_entorno.as_deref().filter(|v| !v.is_empty()) {
        // La 5.0 también antepone el entorno a su `.env` (`Rutas::base_de_la_instalacion`): su
        // primera instalación, aquí mismo, abriría y MIGRARÍA esa base en vez de la copia.
        return parar(
            3,
            vec![(
                Nivel::Error,
                format!(
                    "La variable de entorno {VARIABLE_BD} está definida ({valor}): la 4.x la usa en lugar de su .env, y la 5.0 también la leería, así que abriría (y migraría) esa base en vez de la copia. Quítala de tu entorno (y de la configuración de tus clientes, si la pusiste allí) y repite este comando. Si esa es la base que usa tu 4.x, anótala antes en su .env (línea {VARIABLE_BD}={valor}): el relevo la leerá de ahí. No se ha tocado nada."
                ),
            )],
        );
    }
    // Un cliente que lanza esta 4.x con otra base en su `env`: la 4.x la antepone a su `.env`, así
    // que lo que ese cliente guarda está en una base que el relevo no copiaría (antes se copiaba la
    // del `.env`, a menudo inexistente, y la 5.0 empezaba vacía). Mismo remedio que con la variable
    // del entorno. Una relativa no se puede resolver (depende del directorio del cliente): cuenta.
    let en_clientes: Vec<&BaseEnCliente> = mundo
        .bases_en_clientes
        .iter()
        .filter(|b| nodo.es_la_misma(&b.raiz))
        .filter(|b| {
            let p = Path::new(&b.base);
            !(p.is_absolute() && nodo.es_su_base(p))
        })
        .collect();
    if let Some(b) = en_clientes.first() {
        let mut lineas = vec![(
            Nivel::Error,
            format!(
                "Un cliente lanza esta 4.x con {VARIABLE_BD}={} en su configuración ({}): la 4.x usa esa base en lugar de la de su .env ({}), así que el relevo copiaría otra. Si esa es la base que usa tu 4.x, anótala en su .env (línea {VARIABLE_BD}={}) y quítala de la configuración de ese cliente; después repite este comando. No se ha tocado nada.",
                b.base,
                b.fichero,
                nodo.base().display(),
                b.base
            ),
        )];
        for otro in en_clientes.iter().skip(1) {
            lineas.push((
                Nivel::Info,
                format!("También en {}: {VARIABLE_BD}={}.", otro.fichero, otro.base),
            ));
        }
        return parar(3, lineas);
    }
    if let Some(r) = base_nueva_en_el_origen(destino, nodo) {
        return parar(
            3,
            vec![(
                Nivel::Error,
                format!(
                    "La base de la instalación nueva ({}) es la de la 4.x o está dentro de su carpeta ({}): abrirla la migraría ahí. Quita MCP_MEMORY_DB del .env de la instalación nueva (o pon una ruta fuera de la 4.x) y repite este comando. No se ha tocado nada.",
                    r.display(),
                    nodo.raiz().display()
                ),
            )],
        );
    }
    let Some(corpus) = corpus else {
        return seguir(Vec::new());
    };
    let origen = nodo.base();
    let decision = corpus.decision(opciones.dejar_atras);
    let (motivo, quedan) = match (decision, &corpus.estado, &corpus.recuento) {
        // Con la nueva intacta, `--dejar-atras` no hace falta: se sustituye y no se deja nada.
        (Decision::Recopiar, _, _) if opciones.dejar_atras => {
            return seguir(vec![(
                Nivel::Aviso,
                "--dejar-atras no hace falta: la instalación nueva está tal como la dejó el relevo (nadie la ha usado), así que se sustituye su corpus por una copia nueva del de la 4.x y no se deja nada atrás.".to_string(),
            )]);
        }
        (Decision::Copiar | Decision::YaCompleto | Decision::Recopiar, _, _) => {
            return seguir(Vec::new())
        }
        // `--dejar-atras` (solo con `--apply`, solo aquí): la parada pasa a aviso y la pasada
        // idempotente sigue entera; esas memorias no se borran.
        (Decision::DejarAtras, _, Some(Ok(r))) => {
            return seguir(vec![(
                Nivel::Aviso,
                format!(
                    "Se dejan en la 4.x {} memoria(s) que no están en la instalación nueva: no se borran, siguen en {}.",
                    r.sin_trasladar,
                    origen.display()
                ),
            )]);
        }
        (_, _, Some(Err(e))) => {
            return parar(
                1,
                vec![(
                    Nivel::Error,
                    format!(
                        "No se ha podido comprobar qué memorias de la 4.x faltan en la instalación nueva ({e}). No se ha tocado nada."
                    ),
                )],
            );
        }
        (_, Destino::Dudosa(m), _) => (
            format!(
                "La base de la instalación nueva ({}) no se puede examinar ({m}): no se puede saber si a la 4.x le quedan memorias que no están en ella.",
                corpus.ruta.display()
            ),
            None,
        ),
        (_, _, Some(Ok(r))) => (
            format!(
                "La instalación nueva ya tiene memorias ({}) y a la 4.x le quedan {} que no están en ella.",
                recuento::registros(r.en_destino),
                r.sin_trasladar
            ),
            Some(r.sin_trasladar),
        ),
        (_, _, None) => return seguir(Vec::new()),
    };
    parar(
        SALIDA_SIN_FUSION,
        vec![
            (Nivel::Error, format!("{motivo} No se ha tocado nada.")),
            (
                Nivel::Info,
                salidas_sin_fusion(quedan, &origen, &|resto| (mundo.orden)(destino, resto)),
            ),
        ],
    )
}

/// Sin 4.x utilizable: lo que se le dice al usuario y el código de salida. Si el destino guarda el
/// sello de un relevo ya hecho (y no se indicó `--desde`), la verdad es esa y no «no he encontrado»:
/// el relevo se hizo y su carpeta de origen ya no está (nada que repasar, código 0) o ya no es una 4.x
/// completa (código 2, con el motivo que dio la búsqueda). La 4.x de un sello cuya carpeta sigue
/// siendo válida no llega aquí: la encuentra [`origen::buscar_el_origen`].
fn sin_origen(
    opciones: &Opciones,
    destino: &Path,
    orden: &dyn Fn(&Path, &str) -> String,
    consola: &mut Consola,
) -> i32 {
    let sello = sello::leer(destino)
        .ok()
        .flatten()
        .filter(|_| opciones.desde.is_none());
    let Some(s) = sello else {
        consola.log(
            Nivel::Error,
            &format!(
                "No he encontrado una instalación de Node de Engram que relevar. Si la tienes en otra carpeta, indícala con `{}`. Para instalar desde cero: {}.",
                orden(destino, "relevo --desde <carpeta de tu 4.x>"),
                orden(destino, "instalar --en <carpeta>")
            ),
        );
        return 2;
    };
    if !s.raiz_origen.exists() {
        consola.log(
            Nivel::Exito,
            &format!(
                "El relevo desde {} ya se hizo el {} y esa 4.x ya no está: no hay nada que repasar.",
                s.raiz_origen.display(),
                s.dia()
            ),
        );
        return 0;
    }
    consola.log(
        Nivel::Error,
        &format!(
            "El relevo desde {} ya se hizo el {}, pero esa carpeta ya no es una instalación 4.x de Engram completa, así que no se puede repasar. Si tienes otra, indícala con --desde <carpeta>.",
            s.raiz_origen.display(),
            s.dia()
        ),
    );
    2
}

/// Decide cuál es LA instalación de Node, o el código con el que salir (ya explicado).
fn elegir(
    opciones: &Opciones,
    mundo: &Mundo<'_>,
    destino: &Path,
    entrada_de_arranque: Option<PathBuf>,
    consola: &mut Consola,
) -> Result<InstalacionNode, i32> {
    let Hallazgo {
        mut encontradas,
        descartadas,
        otras,
    } = buscar_el_origen(
        Pistas {
            indicada: opciones.desde.clone(),
            directorios: vec![mundo.directorio_de_trabajo.clone()],
            entrada_de_arranque,
            entradas_de_cliente: mundo.entradas_de_cliente.clone(),
            base_del_entorno: mundo.base_del_entorno.clone(),
            ..Pistas::default()
        },
        Some(destino),
    );
    for (dir, motivo) in &descartadas {
        consola.log(
            Nivel::Aviso,
            &format!("{} descartada: {motivo}.", dir.display()),
        );
    }
    // La indicada con --desde manda (regla del hallazgo): las demás solo se nombran.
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
        0 => Err(sin_origen(opciones, destino, mundo.orden, consola)),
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
    /// Los procesos de la 4.x, o por qué no se pudieron buscar.
    hallados: Result<&'a [Hallado], &'a str>,
    /// El relevo no va a seguir (un 3 o un 5 ya decidido): el plan no anuncia acciones.
    bloqueado: bool,
    /// [`Mundo::orden`].
    orden: &'a dyn Fn(&Path, &str) -> String,
}

fn imprimir_plan(consola: &mut Consola, previo: &Previo<'_>, opciones: &Opciones) {
    let Previo {
        nodo,
        destino,
        corpus,
        tenia_arranque,
        arranque_sin_comprobar,
        en_marcha,
        hallados,
        bloqueado,
        orden,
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
    consola.log(Nivel::Plan, LA_4X_QUEDA);
    if bloqueado {
        // Un plan que no va a ejecutarse no anuncia paradas, copias ni cableados: lo que lo impide
        // se explica justo debajo.
        consola.log(
            Nivel::Aviso,
            "El relevo no puede seguir tal como está: no se hará nada de lo previsto (ni parar la 4.x, ni copiar, ni instalar). El motivo va a continuación.",
        );
        return;
    }
    procesos::anunciar(hallados, opciones.cerrar_clientes, consola);
    if en_marcha {
        consola.log(
            Nivel::Aviso,
            "El demonio de Node está en marcha y tiene el corpus abierto: se parará el Engram de Node (cierre limpio por su tubería, nunca matándolo) antes de copiar, para que la copia no sea en caliente. No se vuelve a arrancar.",
        );
    }
    imprimir_corpus(
        consola,
        nodo,
        corpus,
        opciones.dejar_atras,
        &orden(destino, "relevo --apply"),
    );
    imprimir_modelos(consola, nodo, destino);
    consola.log(
        Nivel::Plan,
        "Traer el .env (con sus rutas puestas al día; si la nueva ya tiene uno, solo las claves que le falten)",
    );
    imprimir_ficheros_del_usuario(consola, nodo, destino);
    if colmena_activada(nodo.config()) {
        consola.log(Nivel::Aviso, AVISO_COLMENA);
    }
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
            &format!(
                "No se pudo comprobar si Node tenía arranque automático: no se toca ni se registra ninguno. Revisa su entrada de arranque con `{}`.",
                orden(destino, "servicio status")
            ),
        );
    } else if tenia_arranque {
        consola.log(
            Nivel::Aviso,
            "Node tenía arranque automático: SUSTITUIRÉ su entrada de arranque por la de esta instalación y arrancaré el demonio de Rust.",
        );
    } else {
        consola.log(
            Nivel::Plan,
            &format!(
                "Node no tenía arranque automático: no se registra ninguno (si lo quieres: {})",
                orden(destino, "servicio install")
            ),
        );
    }
    consola.log(Nivel::Plan, "Las skills no se reparten");
    consola.log(
        Nivel::Plan,
        "Al final se comprueba que la 4.x sigue quieta (ni su demonio ni sus procesos han vuelto, su base no ha cambiado desde la copia); si no, el relevo no se da por terminado",
    );
}

/// Carpeta de datos de la 4.x: la de su base (que su `.env` puede haber movido) o, sin ella, la
/// de por defecto. De ahí salen los ficheros del usuario.
fn carpeta_vieja(nodo: &InstalacionNode) -> PathBuf {
    nodo.base()
        .parent()
        .map_or_else(|| nodo.rutas().datos(), Path::to_path_buf)
}

/// Las líneas del plan sobre los modelos. Lo anunciado sale de [`prever`], el mismo dueño que lo
/// aplica después: un modelo ya presente no se anuncia como copia (el traslado lo deja como está).
fn imprimir_modelos(consola: &mut Consola, nodo: &InstalacionNode, destino: &Path) {
    // Sin el `.env` de la nueva (aún no existe) valen las rutas por defecto, como en la copia; si
    // existe y no se puede leer no se sabe dónde irían, y eso se dice en cada modelo en vez de
    // anunciar una copia que no se sabe si ocurrirá.
    let cfg = config::de_la_instalacion_nueva(destino);
    for (m, nombre) in [
        (Modelo::Embebedor, "embebedor"),
        (Modelo::Reranker, "reranker"),
    ] {
        let origen = nodo.modelo(m);
        let previsto = cfg
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|c| prever(&origen, &m.ruta(c, destino), ClaseTraslado::Modelo));
        linea_del_modelo(consola, nombre, &origen, previsto);
    }
}

/// La línea del plan sobre un modelo según lo que decide el traslado. Cada desenlace dice lo que
/// pasará de verdad: antes `Descartar` compartía la línea de «Copiar el modelo…» y `prever` fallido
/// se convertía en copia sin avisar.
fn linea_del_modelo(
    consola: &mut Consola,
    nombre: &str,
    origen: &Path,
    previsto: Result<Previsto, ErrorRelevo>,
) {
    match previsto {
        Ok(Previsto::YaEsta) => consola.log(
            Nivel::Plan,
            &format!("El modelo {nombre} ya está en la instalación nueva: no se copia"),
        ),
        Ok(Previsto::Copiar) => consola.log(
            Nivel::Plan,
            &format!(
                "Copiar el modelo {nombre} ({}) y comprobar su huella SHA-256; si no cuadra, se descarta y se descarga por el cauce normal",
                tamano(origen)
            ),
        ),
        // El mismo texto del motivo que usa el traslado al contarlo: una sola redacción.
        Ok(Previsto::Descartar(motivo)) => consola.log(
            Nivel::Plan,
            &format!(
                "El modelo {nombre} no se copiará ({}){}",
                motivo.texto(),
                consecuencia_en_modelo(&motivo)
            ),
        ),
        Err(e) => consola.log(
            Nivel::Aviso,
            &format!(
                "No se pudo comparar el modelo {nombre} con la instalación nueva ({e}): se decidirá al aplicar el relevo"
            ),
        ),
    }
}

/// La línea del plan sobre los ficheros del usuario (identidad de la Colmena, anclajes medidos):
/// solo los que de verdad se copiarán; si ya están todos, se dice; si la 4.x no tiene ninguno, nada.
/// Un fichero que no se pudo comparar, o que el traslado descartará, se dice aparte con su causa o su
/// motivo y no cuenta como «ya está»: esa línea solo sale si TODOS están ya iguales.
fn imprimir_ficheros_del_usuario(consola: &mut Consola, nodo: &InstalacionNode, destino: &Path) {
    let vieja = carpeta_vieja(nodo);
    let nuevos = Rutas::desde_raiz(destino).datos();
    let nombres = ficheros_del_usuario(&vieja);
    let mut por_copiar: Vec<&str> = Vec::new();
    let mut iguales = 0usize;
    for n in &nombres {
        match prever(&vieja.join(n), &nuevos.join(n), ClaseTraslado::Reservado) {
            Ok(Previsto::Copiar) => por_copiar.push(n.as_str()),
            Ok(Previsto::YaEsta) => iguales += 1,
            // Lo que el traslado contará al aplicar (mismo texto del motivo): por ejemplo, un fichero
            // que ya existe distinto en el destino no se pisa, y no está «igual».
            Ok(Previsto::Descartar(motivo)) => consola.log(
                Nivel::Plan,
                &format!(
                    "Fichero del usuario {n}: no se copiará ({})",
                    motivo.texto()
                ),
            ),
            Err(e) => {
                consola.log(
                    Nivel::Aviso,
                    &format!(
                        "No se pudo comparar el fichero del usuario {n} con la instalación nueva ({e}): se decidirá al aplicar el relevo"
                    ),
                );
            }
        }
    }
    if !por_copiar.is_empty() {
        consola.log(
            Nivel::Plan,
            &format!(
                "Copiar los ficheros del usuario (identidad de la Colmena, anclajes medidos): {}",
                por_copiar.join(", ")
            ),
        );
    } else if !nombres.is_empty() && iguales == nombres.len() {
        consola.log(
            Nivel::Plan,
            "Los ficheros del usuario (identidad de la Colmena, anclajes medidos) ya están en la instalación nueva: no se copian",
        );
    }
}

/// Aviso de una 4.x sin base donde dice su `.env` (`origen`), en el plan y en el cierre. Antes solo
/// salía una línea informativa a mitad del relevo («nada que copiar») y el relevo terminaba con 0:
/// quien tenía la base en otro sitio (en el `env` de un cliente, una ruta mal puesta) estrenaba una
/// 5.0 vacía sin enterarse.
fn sin_corpus_en_la_4x(origen: &Path, repetir: &str) -> String {
    format!(
        "La 4.x no tiene ninguna base con memorias en {} (donde la guarda según su .env): la 5.0 empezará con el corpus vacío. Si tu 4.x guardaba sus memorias en otro sitio, anota esa ruta en su .env (línea MCP_MEMORY_DB=<ruta de la base>) y repite `{repetir}` antes de usar la 5.0.",
        origen.display()
    )
}

/// La parte del plan sobre el corpus de la instalación nueva.
fn imprimir_corpus(
    consola: &mut Consola,
    nodo: &InstalacionNode,
    corpus: Option<&CorpusNuevo>,
    dejar_atras: bool,
    repetir: &str,
) {
    let decision = corpus.map_or(Decision::Copiar, |c| c.decision(dejar_atras));
    let en_destino = corpus
        .and_then(|c| c.recuento.as_ref())
        .and_then(|r| r.as_ref().ok())
        .map_or(0, |r| r.en_destino);
    match decision {
        Decision::YaCompleto => {
            consola.log(
                Nivel::Plan,
                &format!(
                    "La instalación nueva ya tiene todo el corpus de la 4.x ({}): no se vuelve a copiar ni se toca",
                    recuento::registros(en_destino)
                ),
            );
            return;
        }
        Decision::Recopiar => consola.log(
            Nivel::Plan,
            &format!(
                "La instalación nueva está tal como la dejó el relevo ({}; nadie la ha usado) y la 4.x ha cambiado desde entonces: se sustituirá su corpus por una copia nueva del de la 4.x.",
                recuento::registros(en_destino)
            ),
        ),
        // Dejar atrás y detener (también una base que no se puede examinar) los explica el
        // bloqueo que viene justo después del plan.
        Decision::DejarAtras | Decision::Detener => return,
        Decision::Copiar => {
            if corpus.is_some_and(|c| c.estado == Destino::SinMemorias) {
                consola.log(
                    Nivel::Plan,
                    "La instalación nueva tiene un corpus vacío (sin memorias): se apartará junto a él con un nombre fechado y se sustituirá por el tuyo",
                );
            }
        }
    }
    if corpus.is_some_and(|c| c.demonio_en_marcha) {
        consola.log(
            Nivel::Aviso,
            "El demonio de Engram 5.0 de la instalación nueva está en marcha: se le pedirá un cierre limpio (nunca matándolo) antes de sustituir su corpus.",
        );
    }
    // Si la base no está en su sitio por defecto (`MCP_MEMORY_DB` en el `.env` de la 4.x), se dice
    // qué fichero se copia: es el que el usuario tiene que reconocer como suyo.
    let origen = nodo.base();
    if !base::tiene_contenido(&origen) {
        consola.log(Nivel::Aviso, &sin_corpus_en_la_4x(&origen, repetir));
        return;
    }
    let cual = if origen == nodo.rutas().ruta_bd(None) {
        String::new()
    } else {
        format!("de {}, ", origen.display())
    };
    consola.log(
        Nivel::Plan,
        &format!(
            "Copiar el corpus ({cual}{}) con copia consistente y verificada; la primera apertura lo migra, conservando su copia previa en pre-5.0.0/",
            tamano(&origen)
        ),
    );
}

/// Cómo terminó la copia de datos.
enum Copia {
    /// Todo copiado. `foto` es la de la base de origen al terminar la copia del corpus (`None` si
    /// en esta pasada no se copió).
    Completa { foto: Option<Foto> },
    /// Node respondía de nuevo, o su base cambió, al acabar la copia del corpus: se descartó.
    NodeVolvio,
    /// El demonio de la instalación nueva estaba en marcha al ir a apartar su corpus vacío: no se
    /// tocó y no se siguió.
    DestinoVivo,
    /// Apareció un corpus en el destino que el plan no vio (lo creó otro proceso): no se pisa.
    DestinoOcupado(PathBuf),
    /// La base que se iba a sustituir ya no está intacta (se usó desde el plan): no se toca.
    DestinoPropio,
    /// Cortada con este código, ya explicado (un proceso de la 4.x tras la copia).
    Cortada(i32),
}

/// Pasos 4 y 5: raíz marcada, `.env`, corpus, sello, modelos y ficheros del usuario. El cerrojo
/// de la nueva (el que llega o, si no había carpeta de datos, el que se toma aquí) se suelta al
/// volver, antes de la primera instalación, que lo toma por su cuenta.
fn copiar_datos(
    cx: &Contexto<'_>,
    testigo: Option<Cerrojos>,
    consola: &mut Consola,
) -> Result<Copia, ErrorRelevo> {
    let (nodo, destino, mundo) = (cx.nodo, cx.destino, cx.mundo);
    consola.seccion("Copiando datos");
    if testigo.is_none() {
        primera::cerrar_carpeta(destino, consola)
            .map_err(|motivo| ErrorRelevo::Destino { motivo })?;
    }
    instalacion::marcar(destino).map_err(|e| ErrorRelevo::io("no se pudo marcar", destino, &e))?;
    let nueva = Rutas::desde_raiz(destino);
    let datos = nueva.datos();
    let _testigo = match testigo {
        Some(t) => t,
        None => tomar_cerrojo(&datos)?,
    };

    let informe = config::trasladar_env(nodo, destino, mundo.ahora_ms)?;
    contar_env(consola, &informe);

    // Con el `.env` ya puesto: dice dónde van el corpus y los modelos de la nueva.
    let cfg = config::de_la_instalacion_nueva(destino)?;
    let base_nueva = nueva.base_de(&cfg);
    let mut foto = None;
    match despejar_destino(destino, &base_nueva, cx, consola)? {
        Despeje::Copiar => {
            match copiar_corpus(nodo, &base_nueva, destino, false, mundo, consola)? {
                Ok(f) => foto = f,
                Err(corte) => return Ok(corte),
            }
        }
        Despeje::Sustituir => {
            match copiar_corpus(nodo, &base_nueva, destino, true, mundo, consola)? {
                Ok(f) => foto = f,
                Err(corte) => return Ok(corte),
            }
        }
        Despeje::YaCompleto => {}
        Despeje::DestinoVivo => return Ok(Copia::DestinoVivo),
        Despeje::Ocupado => return Ok(Copia::DestinoOcupado(base_nueva)),
    }
    // Con `--dejar-atras` el sello se rehace con el instante de esta pasada: lo dejado atrás ya
    // no cuenta como pendiente.
    sellar(
        nodo,
        destino,
        &base_nueva,
        foto.is_some(),
        cx.decision == Decision::DejarAtras,
        foto.as_ref(),
        mundo.ahora_ms,
    )?;
    // Tras la copia, otra limpieza: un oído nuevo relanzaría el demonio durante lo que queda. Lo
    // copiado se conserva (es consistente y está sellado): repetir el relevo no lo vuelve a copiar.
    if let Err(codigo) = procesos::barrer(
        mundo.procesos,
        nodo,
        cx.opciones.cerrar_clientes,
        "El corpus ya copiado se conserva: al repetir no se vuelve a copiar.",
        consola,
    ) {
        return Ok(Copia::Cortada(codigo));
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
            consecuencia_en_modelo,
        );
    }

    let vieja = carpeta_vieja(nodo);
    for nombre in ficheros_del_usuario(&vieja) {
        let r = trasladar(
            &vieja.join(&nombre),
            &datos.join(&nombre),
            ClaseTraslado::Reservado,
        )?;
        contar_traslado(consola, &nombre, &r, |_| "");
    }
    Ok(Copia::Completa { foto })
}

/// Escribe el sello del traslado ANTES de la primera instalación (que ya lo lee): siempre tras una
/// copia recién hecha (`copiado`), con `--dejar-atras` y, si falta o no tiene foto del origen, en
/// una pasada sin copia (el instante es el de esta pasada, en la que el destino ya lo tenía todo).
/// La foto es la de la copia, o la de ahora si en esta pasada no se copió.
///
/// La huella del destino SOLO se pone tras una copia: es la prueba de que la nueva está como la dejó
/// el relevo, y anotarla sobre una base que alguien ya ha usado (dejar atrás, pasada sin copia)
/// permitiría sustituirla después perdiendo lo guardado en ella. En las demás pasadas se conserva
/// la que hubiera.
fn sellar(
    nodo: &InstalacionNode,
    destino: &Path,
    base_nueva: &Path,
    copiado: bool,
    dejando_atras: bool,
    foto: Option<&Foto>,
    ahora_ms: i64,
) -> Result<(), ErrorRelevo> {
    let previo = sello::leer(destino).ok().flatten();
    if !copiado && !dejando_atras && previo.as_ref().is_some_and(|s| s.foto.is_some()) {
        return Ok(());
    }
    let origen = nodo.base();
    let huella_destino = if copiado {
        sello::huella_de_memorias(base_nueva)
    } else {
        previo.and_then(|s| s.huella_destino)
    };
    sello::escribir(
        destino,
        &Sello {
            raiz_origen: nodo.raiz().to_path_buf(),
            foto: Some(foto.cloned().unwrap_or_else(|| Foto::de(&origen))),
            base_origen: origen,
            copiada_ms: ahora_ms,
            huella_destino,
        },
    )
    .map_err(|motivo| ErrorRelevo::Destino { motivo })
}

/// Rehace la huella del destino en el sello tras la primera instalación, que migra la base: sin
/// esto, la copia migrada ya no se reconocería como «intacta» y un relevo cortado después de
/// instalar no podría recopiarse. Solo tras una pasada que copió (ver [`sellar`]).
fn rehacer_huella(destino: &Path, base_nueva: &Path) -> Result<(), ErrorRelevo> {
    let Some(mut s) = sello::leer(destino).ok().flatten() else {
        return Ok(());
    };
    s.huella_destino = sello::huella_de_memorias(base_nueva);
    sello::escribir(destino, &s).map_err(|motivo| ErrorRelevo::Destino { motivo })
}

/// Qué se hace con la base de la instalación nueva antes de copiar el corpus de Node.
enum Despeje {
    /// No hay base (o se acaba de apartar la vacía): se copia.
    Copiar,
    /// Ya tiene todo el corpus de la 4.x (lo comprobó el plan): no se toca ni se copia.
    YaCompleto,
    /// Nadie la ha usado (huella del sello) y la 4.x ha cambiado: su corpus se sustituye por una copia nueva.
    Sustituir,
    /// La base está vacía o se iba a sustituir, pero su demonio está en marcha: no se toca y el
    /// relevo para.
    DestinoVivo,
    /// Tiene un corpus que el plan no vio (o no se puede examinar): no se toca y el relevo para.
    Ocupado,
}

/// Deja libre el sitio del corpus en la instalación nueva si procede (regla de [`base`]): un corpus
/// con memorias solo se acepta si el plan ya vio que lo tiene todo (`ya_completo`); uno vacío se
/// aparta con nombre fechado, salvo que su demonio responda (un cliente pudo relanzarlo a demanda).
fn despejar_destino(
    destino: &Path,
    base_nueva: &Path,
    cx: &Contexto<'_>,
    consola: &mut Consola,
) -> Result<Despeje, ErrorRelevo> {
    let mundo = cx.mundo;
    match base::examinar_destino(base_nueva) {
        Destino::Libre => {
            // Restos de otra base sin su fichero principal (un `-wal` huérfano se aplicaría a la
            // copia al abrirla): fuera antes de colocarla.
            if let Some(apartados) = base::apartar_restos(base_nueva, mundo.ahora_ms)? {
                consola.log(
                    Nivel::Aviso,
                    &format!(
                        "Junto a la base de la instalación nueva había restos de otra base sin su fichero principal (-wal, -shm o -journal): se han apartado a {} para que no se apliquen a la copia.",
                        apartados.display()
                    ),
                );
            }
            Ok(Despeje::Copiar)
        }
        Destino::ConMemorias
            if matches!(cx.decision, Decision::YaCompleto | Decision::DejarAtras) =>
        {
            consola.log(
                Nivel::Info,
                if cx.decision == Decision::DejarAtras {
                    "La instalación nueva se queda con sus memorias (--dejar-atras): no se copia el corpus de la 4.x."
                } else {
                    "La instalación nueva ya tiene todo el corpus de la 4.x: no se vuelve a copiar."
                },
            );
            Ok(Despeje::YaCompleto)
        }
        // Se sustituye por una copia nueva (el plan vio que está intacta), salvo que su demonio
        // responda: tiene la base abierta.
        Destino::ConMemorias if cx.decision == Decision::Recopiar => {
            if mundo.demonio_destino.sigue_vivo(destino, base_nueva) {
                return Ok(Despeje::DestinoVivo);
            }
            Ok(Despeje::Sustituir)
        }
        Destino::ConMemorias | Destino::Dudosa(_) => Ok(Despeje::Ocupado),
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

/// La instantánea del corpus de Node en `base_nueva`. Con `sustituir`, la base que hay (sin nada
/// propio, lo vio el plan) se cambia por la copia nueva con [`base::sustituir`]: la copia se prepara
/// junto a ella y se comprueba ANTES de tocarla. `Ok(foto)` si se puede seguir (con la foto de la
/// base de origen si se copió); `Err(corte)` si hay que parar: Node respondía o su base cambió
/// durante la copia (la copia, nuestra, se descarta), el destino ya tenía base, o la que se iba a
/// sustituir tiene ya algo propio.
fn copiar_corpus(
    nodo: &InstalacionNode,
    base_nueva: &Path,
    destino: &Path,
    sustituir: bool,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> Result<Result<Option<Foto>, Copia>, ErrorRelevo> {
    let origen = nodo.base();
    let cuaderno = cuaderno(destino);
    let antes = Foto::de(&origen);
    let resultado = if sustituir {
        match base::preparar_sustituta(&origen, base_nueva, &cuaderno)? {
            Some(h) => ResultadoBase::Hecha(h),
            None => ResultadoBase::SinBase,
        }
    } else {
        base::instantanea(&origen, base_nueva, &cuaderno)?
    };
    let h = match resultado {
        ResultadoBase::Hecha(h) => h,
        ResultadoBase::SinBase => {
            consola.log(
                Nivel::Info,
                "La instalación de Node no tiene corpus (o está vacío): nada que copiar.",
            );
            return Ok(Ok(None));
        }
        // Algo creó la base entre el examen y la copia (con el cerrojo tomado no debería poder):
        // anomalía, nunca un éxito sin corpus.
        ResultadoBase::YaExiste => return Ok(Err(Copia::DestinoOcupado(base_nueva.to_path_buf()))),
    };
    // Solo se descarta lo que acabamos de crear: un corpus preexistente no es nuestro y no se toca
    // jamás. La copia no se ha abierto aún, así que no tiene laterales. La foto de después es la que
    // se compara al final; la de antes delata a quien escribió MIENTRAS se copiaba (el `-shm` no
    // cuenta: lo toca la propia lectura de SQLite).
    let descartar = || {
        if sustituir {
            base::descartar_sustituta(base_nueva);
            Ok(())
        } else {
            std::fs::remove_file(base_nueva)
                .map_err(|e| ErrorRelevo::io("no se pudo descartar", base_nueva, &e))
        }
    };
    let despues = Foto::de(&origen);
    let escrita = antes.escrita_desde(&despues);
    if escrita || mundo.demonio_node.sigue_vivo(nodo.raiz(), &origen) {
        descartar()?;
        return Ok(Err(Copia::NodeVolvio));
    }
    if sustituir {
        // Justo antes de cambiarla se vuelve a demostrar que está intacta: el plan lo vio hace un
        // rato y la regla es «solo se sustituye lo que nadie ha usado».
        let intacta = sello_de_este_origen(destino, nodo)
            .is_some_and(|s| sello::destino_intacto(&s, base_nueva));
        if !intacta {
            descartar()?;
            return Ok(Err(Copia::DestinoPropio));
        }
        let (antes_m, residuo) = base::sustituir(base_nueva, mundo.ahora_ms)?;
        consola.log(
            Nivel::Exito,
            &format!(
                "Corpus de la instalación nueva sustituido por una copia nueva y verificada del de la 4.x (antes {antes_m} registros, ahora {} registros; se cuentan {}).",
                base::contar_registros(base_nueva)
                    .map_or_else(|| "?".to_string(), |n| n.to_string()),
                recuento::TIPOS_DE_REGISTRO
            ),
        );
        if let Some(r) = residuo {
            consola.log(
                Nivel::Aviso,
                &format!(
                    "No se pudo borrar la copia de seguridad de la base sustituida: bórrala a mano: {}",
                    r.display()
                ),
            );
        }
        // Su copia previa de la migración era de la base sustituida: se aparta para que la nueva
        // migre como la primera vez y nadie lea las huellas de la anterior.
        let sufijo = format!("sustituida-{}", base::fecha_para_nombre(mundo.ahora_ms));
        match crate::almacen::esquema::apartar_previa_de_la_migracion(base_nueva, &sufijo) {
            Ok(Some(p)) => consola.log(
                Nivel::Info,
                &format!(
                    "La copia previa de la migración de la base sustituida queda apartada en {}.",
                    p.display()
                ),
            ),
            Ok(None) => {}
            Err(e) => consola.log(
                Nivel::Aviso,
                &format!(
                    "No se pudo apartar la copia previa de la migración de la base sustituida ({e}): la nueva migrará igual, con su copia previa fechada."
                ),
            ),
        }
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
    Ok(Ok(Some(despues)))
}

fn contar_env(consola: &mut Consola, i: &Informe) {
    if i.escrito {
        consola.log(
            Nivel::Exito,
            &format!(
                ".env traído ({} ruta(s) traducida(s), {} retirada(s))",
                i.traducidas.len(),
                i.retiradas.len()
            ),
        );
    } else if i.ya_existia {
        if i.anadidas.is_empty() {
            consola.log(
                Nivel::Info,
                ".env: ya hay uno en la instalación nueva y no le falta ninguna clave de la 4.x.",
            );
        } else {
            consola.log(
                Nivel::Exito,
                &format!(
                    ".env: ya había uno en la instalación nueva; se le han añadido las claves de la 4.x que le faltaban: {} (copia previa en {}).",
                    i.anadidas.join(", "),
                    i.copia_previa
                        .as_deref()
                        .map_or_else(String::new, |p| p.display().to_string())
                ),
            );
        }
        if !i.difieren.is_empty() {
            consola.log(
                Nivel::Info,
                &format!(
                    ".env: estas claves tienen otro valor en la 4.x y se dejan como están en la nueva: {}.",
                    i.difieren.join(", ")
                ),
            );
        }
    }
    for a in &i.avisos {
        consola.log(Nivel::Aviso, a);
    }
}

/// Qué pasa con un MODELO que no se copia, según el motivo: solo si falta o no vale se descargará;
/// uno distinto ya presente se conserva. `match` sin comodín: un motivo nuevo obliga a decidirlo. Lo
/// comparten el plan y el traslado, para que cada motivo lleve una sola redacción.
#[warn(clippy::wildcard_enum_match_arm)]
fn consecuencia_en_modelo(motivo: &Motivo) -> &'static str {
    match motivo {
        Motivo::OrigenAusente | Motivo::OrigenNoValido | Motivo::HuellaDistinta => {
            " (se descargará con `engram preparar`)"
        }
        Motivo::DestinoDistinto => "",
    }
}

fn contar_traslado(
    consola: &mut Consola,
    que: &str,
    r: &ResultadoTraslado,
    consecuencia: fn(&Motivo) -> &'static str,
) {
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
            &format!(
                "{que}: no se copia ({}){}.",
                motivo.texto(),
                consecuencia(motivo)
            ),
        ),
    }
}

/// Cómo acabó el paso de sustituir la entrada de arranque de Node.
enum Arranque {
    /// Sustituida (el demonio puede no haber arrancado ahora: eso es un aviso, no un fallo).
    Sustituido,
    /// El sistema no tiene un gestor de servicios de usuario utilizable (Linux sin bus de usuario de
    /// systemd o sin systemd): no es un fallo del relevo, es un límite del entorno.
    SinSupervisor,
    /// La sustitución falló por otra causa (la entrada de Node queda como estaba).
    Fallido,
}

/// Lo que dice el relevo cuando todo quedó hecho salvo el arranque automático por falta de gestor de
/// servicios. Causa raíz: ese caso (contenedores, sesiones ssh mínimas) salía con 1 como un fallo
/// cualquiera, sin soltar la marca de Node ni decir qué estaba ya hecho, y el usuario no sabía si
/// repetir el relevo o dar por perdido el traslado. Sale con el mismo código que el resto de los
/// «hecho, con avisos» ([`instalar_y_confirmar`]).
fn sin_arranque_automatico(orden: &dyn Fn(&str) -> String) -> String {
    format!(
        "Relevo terminado, pero sin arranque automático: tus datos están copiados y verificados y tus clientes apuntan ya a la instalación nueva, pero este sistema no tiene un gestor de servicios de usuario que se pueda usar (systemd de usuario sin bus o sin systemd, habitual en contenedores y sesiones ssh mínimas), así que el demonio de la 5.0 no arranca solo. Arráncalo a mano con `{}` cuando lo necesites, o activa systemd de usuario y ejecuta `{}`.",
        orden("demonio"),
        orden("servicio install")
    )
}

/// Paso anunciado: sustituye la entrada de arranque de Node por la de la instalación nueva y
/// arranca su demonio. Ver [`Arranque`] para lo que puede pasar.
fn sustituir_arranque(
    (servicio, sistema): &Montaje,
    orden: &dyn Fn(&str) -> String,
    consola: &mut Consola,
) -> Arranque {
    consola.seccion("Arranque automático");
    consola.log(
        Nivel::Aviso,
        "Sustituyo la entrada de arranque de Node por la de esta instalación (como se anunció en el plan).",
    );
    let mut emitir = |m: Mensaje| consola.linea(m.texto.trim_end());
    // `instalar` y no `registrar_propio`: la guarda de entrada ajena existe justo para que NADA
    // más que este paso anunciado sustituya la entrada de otra instalación.
    if let Err(e) = servicio.instalar(sistema.as_ref(), &mut emitir) {
        if matches!(
            e,
            ErrorServicio::SinBusDeUsuario | ErrorServicio::SinSystemd
        ) {
            consola.log(
                Nivel::Aviso,
                &format!("No hay gestor de servicios de usuario: la entrada de arranque de Node no se sustituye ({e})"),
            );
            return Arranque::SinSupervisor;
        }
        consola.log(
            Nivel::Error,
            &format!("No se pudo registrar el arranque de la instalación nueva: {e}"),
        );
        return Arranque::Fallido;
    }
    let mut emitir = |m: Mensaje| consola.linea(m.texto.trim_end());
    if let Err(e) = servicio.arrancar(sistema.as_ref(), &mut emitir) {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Registrado, pero el demonio no arrancó ahora ({e}); arrancará al iniciar sesión o con `{}`.",
                orden("servicio start")
            ),
        );
    }
    Arranque::Sustituido
}

/// La primera instalación real: `instalar --en`, que hereda la terminal.
pub fn instalar_raiz_real(destino: &Path, con_modelo: bool, consola: &mut Consola) -> Instalado {
    let aplicar = InstalarOpciones {
        apply: true,
        ..InstalarOpciones::default()
    };
    primera::instalar(destino, &aplicar, con_modelo, consola)
}
