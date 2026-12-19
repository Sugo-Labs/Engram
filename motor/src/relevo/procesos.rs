//! Los procesos de UNA instalación 4.x: cuáles son, de qué clase y quién los lanzó.
//!
//! Dueño del catálogo de guiones de la 4.x que el relevo vigila y de su clase; la comparación de
//! rutas (ruta absoluta EXACTA bajo `<raíz>`, mayúsculas y barras según el sistema, argumento
//! entero) es de [`InstalacionNode::es_su_guion`] y aquí no se recalcula. Un proceso es de esa
//! instalación si UNO de sus argumentos es uno de estos guiones; un intérprete intermedio que solo
//! lo lleva dentro de un argumento (`bash -c "node <guion>"`) no lo es y muere con él.
//!
//! Clases y por qué cada una:
//! - [`Clase::Oido`]: `bin/hook-oido.js`, uno por sesión abierta de Claude Code. No guarda datos,
//!   pero reconecta con el demonio y lo vuelve a arrancar a los pocos segundos de pararlo: se
//!   cierra por PID antes de pararlo y se vuelve a buscar hasta que no queda ninguno.
//! - [`Clase::Demonio`]: `bin/engramd.js`. Tiene la base abierta: JAMÁS se mata; se le pide el cierre
//!   por su tubería. Solo se nombra si sigue vivo al final.
//! - [`Clase::Cliente`]: guiones de LARGA vida que mantiene un cliente o el usuario y que escriben en
//!   la base vieja sin pasar por la comprobación de la tubería del demonio:
//!   - `src/server.js`: el servidor MCP que cada cliente (Claude Code, Antigravity, Cursor, VS
//!     Code…) mantiene abierto mientras dura su sesión. Relanza el demonio en su siguiente llamada
//!     y, si no puede, escribe en la base en modo directo.
//!   - `bin/start-mcp-server.js`: lanzador que se queda vivo como padre de `src/server.js`.
//!   - `src/http-server.js` y `bin/panel.js`: el REST y el panel local, que abren la base.
//!   - `bin/hive.js`: `listen` es el respondedor 24/7 de la Colmena y abre la base; las demás
//!     subórdenes (`share`, `ask`…) son cortas pero también la tocan, así que esperar a que acaben
//!     es lo correcto.
//!
//!   - Los hooks (`bin/hook-*.js` salvo el oído): viven segundos, pero uno en marcha delata una
//!     sesión abierta que congeló los hooks de la 4.x y los seguirá lanzando, y cada uno relanza su
//!     demonio. Cuentan como cliente (en la precondición y en la comprobación final).
//!
//!   Las herramientas por lotes (`import`, `reindex`…) no están: las lanza el usuario a mano, y lo
//!   que escriban lo detecta la comprobación final de la base. Un cliente NUNCA se cierra sin que
//!   lo pida el usuario (`--cerrar-clientes`): es su sesión de trabajo.
//!
//! También es dueño de la LIMPIEZA ([`barrer`]: cerrar los oídos, y los clientes si el usuario lo
//! pide, hasta que no quede ninguno) y de los textos sobre esos procesos.
//!
//! Puerta pública: [`Procesos`], [`Clase`], [`Hallado`], [`de_la_instalacion`], [`buscar`],
//! [`de_clase`], [`barrer`], [`anunciar`], [`avisar_de_clientes`].

use super::hallazgo::InstalacionNode;
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::editores::Editor;
use crate::instalador::ordenes_propias::GUION_OIDO;
use crate::proceso::{padre_de, Proceso, ProcesoConOrden};
use std::path::{Path, PathBuf};

/// Los procesos del sistema vistos desde el relevo. Qué procesos son de ESA instalación lo decide
/// [`de_la_instalacion`], no quien implementa esto.
pub trait Procesos {
    /// Los procesos en marcha con su línea de órdenes, o por qué no se pudieron enumerar.
    ///
    /// # Errors
    /// La causa, en palabras (se le dice al usuario).
    fn listar(&self) -> Result<Vec<ProcesoConOrden>, String>;

    /// Termina `proceso` y confirma que ya no vive. `false` si sigue vivo.
    fn terminar(&self, proceso: Proceso) -> bool;

    /// Los PID de los ancestros de ESTE proceso (la terminal desde la que se lanzó el relevo y lo que
    /// la contiene). Sirve para avisar de que cerrar la aplicación de un cliente de la 4.x cerraría
    /// también esta terminal. Vacío si no se sabe (es lo que dan por defecto los dobles de prueba).
    fn ancestros_propios(&self) -> Vec<u32> {
        Vec::new()
    }
}

/// Qué es un proceso de la 4.x para el relevo (ver la cabecera del módulo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Proceso de escucha de una sesión: se cierra siempre.
    Oido,
    /// El demonio: nunca se mata.
    Demonio,
    /// Lo mantiene un cliente o el usuario: solo se cierra si él lo pide.
    Cliente,
}

/// Carpeta y nombre de cada guion vigilado, con su clase. El oído toma su nombre de su dueño, el
/// catálogo de órdenes propias del instalador.
const CATALOGO: [(&str, &str, Clase); 7] = [
    ("bin", GUION_OIDO, Clase::Oido),
    ("bin", "engramd.js", Clase::Demonio),
    ("src", "server.js", Clase::Cliente),
    ("bin", "start-mcp-server.js", Clase::Cliente),
    ("src", "http-server.js", Clase::Cliente),
    ("bin", "panel.js", Clase::Cliente),
    ("bin", "hive.js", Clase::Cliente),
];

/// Un proceso de la 4.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hallado {
    /// Su identidad (PID e instante de arranque): con ella se termina, nunca solo con el número.
    pub proceso: Proceso,
    /// Su clase.
    pub clase: Clase,
    /// El guion, relativo a la raíz (`src/server.js`), para nombrarlo.
    pub guion: String,
    /// Nombre del programa que lo lanzó (`Code.exe`, `claude`…), si se sabe con certeza.
    pub padre: Option<String>,
    /// ¿Ya no tiene quien lo lanzó? Su padre es quien adopta huérfanos (el proceso 1, `init`, `systemd` o `launchd`), no existe o no se pudo saber. Visto en
    /// real: el `src/server.js` de la 4.22 no termina al cerrarse su cliente y queda colgado de
    /// `init`; decirle al usuario «cierra tus clientes» cuando ya los cerró no le deja salida.
    pub huerfano: bool,
    /// El editor o cliente conocido dentro del que corre, si lo hay en su cadena de ancestros.
    /// Causa raíz: el padre inmediato suele ser un intermediario (`agy.exe --hub` bajo `Code.exe`) y
    /// «lanzado por agy.exe» no le dice al usuario qué cerrar.
    pub aplicacion: Option<Aplicacion>,
}

/// La aplicación (un editor de [`EDITORES`](crate::instalador::editores::EDITORES)) dentro de la que
/// corre un proceso de la 4.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aplicacion {
    /// El editor.
    pub editor: Editor,
    /// ¿Es su padre inmediato? Entonces el padre ya la nombra y no hace falta repetirla.
    pub es_su_padre: bool,
    /// ¿Cuelga de ella también la terminal desde la que se lanzó el relevo? Cerrarla cerraría esta
    /// terminal. Lo rellena [`buscar`], que es quien sabe de dónde viene este proceso.
    pub con_esta_terminal: bool,
}

impl Hallado {
    /// «PID 123 (src/server.js, lanzado por agy.exe, dentro de VS Code)»: cómo se nombra en los
    /// mensajes. Un cliente huérfano lo dice en vez de nombrar a un padre que no es su cliente.
    pub fn describir(&self) -> String {
        let dentro = self
            .aplicacion
            .as_ref()
            .filter(|a| !a.es_su_padre)
            .map(|a| format!(", dentro de {}", a.editor.nombre))
            .unwrap_or_default();
        match &self.padre {
            _ if self.huerfano && self.clase == Clase::Cliente => format!(
                "PID {} ({}, sin cliente: se quedó abierto al cerrarse quien lo lanzó)",
                self.proceso.pid, self.guion
            ),
            Some(p) => format!(
                "PID {} ({}, lanzado por {p}{dentro})",
                self.proceso.pid, self.guion
            ),
            None => format!("PID {} ({}{dentro})", self.proceso.pid, self.guion),
        }
    }
}

/// Tope de saltos al subir por la cadena de padres de un proceso en busca de su aplicación: acota el
/// recorrido ante un listado con ciclos (PID reutilizados) y sobra para cualquier lanzador real.
const MAX_SALTOS: usize = 16;

/// El primer editor conocido en la cadena de ancestros de `p` dentro de `lista` (el listado ya
/// obtenido: no se vuelve a listar), con la distancia que lo separa. `padre_de` descarta los padres
/// cuyo PID se reutilizó.
fn aplicacion_de(lista: &[ProcesoConOrden], p: &ProcesoConOrden) -> Option<Aplicacion> {
    let mut actual = p;
    for salto in 0..MAX_SALTOS {
        let padre = padre_de(lista, actual)?;
        if let Some(editor) = nombre_del_programa(padre).and_then(|n| Editor::de_proceso(&n)) {
            return Some(Aplicacion {
                editor,
                es_su_padre: salto == 0,
                con_esta_terminal: false,
            });
        }
        actual = padre;
    }
    None
}

/// Los procesos de `lista` que son de la instalación `nodo`, con su clase.
pub fn de_la_instalacion(nodo: &InstalacionNode, lista: &[ProcesoConOrden]) -> Vec<Hallado> {
    let guiones: Vec<(PathBuf, Clase)> = CATALOGO
        .iter()
        .map(|(carpeta, nombre, clase)| (Path::new(carpeta).join(nombre), *clase))
        .collect();
    lista
        .iter()
        .filter_map(|p| {
            let (relativo, clase) = guiones
                .iter()
                .find(|(relativo, _)| es_su_guion(nodo, p, relativo))
                .map(|(r, c)| (r.clone(), *c))
                .or_else(|| gancho(nodo, p).map(|r| (r, Clase::Cliente)))?;
            // Huérfano: su padre es quien adopta huérfanos (proceso 1 u otro con su nombre), no
            // está o no se sabe.
            let padre = padre_de(lista, p).filter(|q| !adopta_huerfanos(q));
            Some(Hallado {
                proceso: p.proceso,
                clase,
                guion: relativo.to_string_lossy().replace('\\', "/"),
                huerfano: padre.is_none(),
                padre: padre.and_then(nombre_del_programa),
                aplicacion: aplicacion_de(lista, p),
            })
        })
        .collect()
}

/// ¿Es `relativo` (un guion del catálogo) uno de los que lanzó `p`? Primero por sus argumentos
/// exactos, como siempre; y solo si ahí no está, por su línea entera (macOS con la 4.x en una ruta
/// con espacios, donde `ps` parte el argumento). Un solo dueño de la regla de ruta: la
/// instalación ([`InstalacionNode`]).
fn es_su_guion(nodo: &InstalacionNode, p: &ProcesoConOrden, relativo: &Path) -> bool {
    p.argumentos.iter().any(|a| nodo.es_su_guion(a, relativo))
        || p.linea
            .as_deref()
            .is_some_and(|l| nodo.es_su_guion_en_linea(l, relativo))
}

/// El hook (`bin/hook-*.js`, salvo el oído, que ya está en el catálogo) de `nodo` que lanzó `p`,
/// relativo a la raíz. Un hook vive segundos, pero que haya uno en marcha delata una
/// sesión de cliente que sigue usando la 4.x: congeló sus hooks al abrirse, lanza más con cada turno
/// y cada uno relanza el demonio de la 4.x (visto en una prueba real). Cuenta como cliente.
fn gancho(nodo: &InstalacionNode, p: &ProcesoConOrden) -> Option<PathBuf> {
    p.argumentos
        .iter()
        .find_map(|a| {
            let nombre = Path::new(a.trim())
                .file_name()?
                .to_string_lossy()
                .into_owned();
            let minusculas = nombre.to_lowercase();
            if !(minusculas.starts_with("hook-") && minusculas.ends_with(".js")) {
                return None;
            }
            let relativo = Path::new("bin").join(&nombre);
            nodo.es_su_guion(a, &relativo).then_some(relativo)
        })
        .or_else(|| p.linea.as_deref().and_then(|l| nodo.hook_en_linea(l)))
}

/// Los procesos de la 4.x `nodo` que hay ahora.
///
/// # Errors
/// Por qué no se pudieron enumerar.
pub fn buscar(procesos: &dyn Procesos, nodo: &InstalacionNode) -> Result<Vec<Hallado>, String> {
    let lista = procesos.listar()?;
    let mut hallados = de_la_instalacion(nodo, &lista);
    // Los ancestros de este proceso solo se piden si hay alguna aplicación que comparar con ellos
    // (en Windows es una consulta más al sistema).
    if hallados.iter().any(|h| h.aplicacion.is_some()) {
        let de_la_terminal: Vec<Editor> = procesos
            .ancestros_propios()
            .iter()
            .filter_map(|pid| lista.iter().find(|q| q.proceso.pid == *pid))
            .filter_map(|q| nombre_del_programa(q).and_then(|n| Editor::de_proceso(&n)))
            .collect();
        for a in hallados.iter_mut().filter_map(|h| h.aplicacion.as_mut()) {
            a.con_esta_terminal = de_la_terminal.contains(&a.editor);
        }
    }
    Ok(hallados)
}

/// Los de clase `clase` de `hallados`.
pub fn de_clase(hallados: &[Hallado], clase: Clase) -> Vec<&Hallado> {
    hallados.iter().filter(|h| h.clase == clase).collect()
}

/// Cuántas pasadas da [`barrer`] como mucho: cada sesión abierta puede lanzar un oído nuevo justo
/// después de cerrar el anterior, pero no indefinidamente; si siguen apareciendo, algo los relanza.
const VUELTAS: usize = 5;

/// Explica que hay clientes abiertos de la 4.x y cómo seguir; `cola` dice qué se ha hecho ya. Una
/// sola redacción para la precondición del relevo y para un cliente que aparece a mitad.
pub fn avisar_de_clientes(clientes: &[&Hallado], cola: &str, consola: &mut Consola) {
    // Todos huérfanos: el usuario ya cerró sus clientes; pedirle que los cierre no le deja salida.
    let todos_huerfanos = clientes.iter().all(|c| c.huerfano);
    let titular = if todos_huerfanos {
        format!(
            "Quedan {} proceso(s) de la 4.x que ya no pertenecen a ningún cliente abierto. Repite con --cerrar-clientes para cerrarlos (no guardan datos). {cola}",
            clientes.len()
        )
    } else {
        format!(
            "Tienes {} cliente(s) abiertos que siguen usando la 4.x: ciérralos (Claude Code, Antigravity, Cursor, VS Code…) y repite este comando. {cola}",
            clientes.len()
        )
    };
    consola.log(Nivel::Error, &titular);
    for c in clientes {
        consola.log(Nivel::Info, &c.describir());
    }
    nombrar_aplicaciones(clientes, consola);
    if !todos_huerfanos {
        consola.log(
            Nivel::Info,
            "Si ya has cerrado tus clientes y siguen ahí (procesos huérfanos), repite con --cerrar-clientes para que el relevo los cierre.",
        );
    }
}

/// Una pasada de limpieza: busca los procesos de la 4.x y cierra los de escucha (y los de clientes,
/// con `cerrar_clientes`), por su identidad y confirmando que mueren, y vuelve a buscar hasta que no
/// queda ninguno (con tope de [`VUELTAS`]). Un cliente abierto sin permiso para cerrarlo detiene el
/// relevo. `cola` es lo que se añade a un error («No se ha copiado nada.»…). Si no se pueden listar
/// los procesos se avisa y se sigue (el plan ya lo dijo).
///
/// # Errors
/// `Err(3)`, ya explicado, si queda un cliente sin permiso, si un proceso no muere o si siguen
/// apareciendo tras las vueltas.
pub fn barrer(
    procesos: &dyn Procesos,
    nodo: &InstalacionNode,
    cerrar_clientes: bool,
    cola: &str,
    consola: &mut Consola,
) -> Result<(), i32> {
    let mut cerrados = 0usize;
    let mut ultimos = String::new();
    for _ in 0..VUELTAS {
        let hallados = match buscar(procesos, nodo) {
            Ok(h) => h,
            Err(causa) => {
                // No se calla: la comprobación final lo vuelve a intentar y, si tampoco puede, el
                // relevo no se da por comprobado.
                consola.log(
                    Nivel::Aviso,
                    &format!("No se han podido volver a buscar los procesos de la 4.x ({causa}): se sigue sin comprobarlo."),
                );
                return Ok(());
            }
        };
        let clientes = de_clase(&hallados, Clase::Cliente);
        if !cerrar_clientes && !clientes.is_empty() {
            avisar_de_clientes(&clientes, cola, consola);
            return Err(3);
        }
        let objetivo: Vec<&Hallado> = hallados
            .iter()
            .filter(|h| h.clase == Clase::Oido || (cerrar_clientes && h.clase == Clase::Cliente))
            .collect();
        if objetivo.is_empty() {
            if cerrados > 0 {
                consola.log(
                    Nivel::Exito,
                    &format!("{cerrados} proceso(s) de la 4.x cerrados (no guardan datos)."),
                );
            }
            return Ok(());
        }
        if cerrados == 0 {
            consola.seccion("Procesos de la 4.x");
        }
        let objetivo = reconfirmar(procesos, nodo, objetivo, consola);
        if objetivo.is_empty() {
            continue;
        }
        let tercos: Vec<String> = objetivo
            .iter()
            .filter(|h| !procesos.terminar(h.proceso))
            .map(|h| h.describir())
            .collect();
        if !tercos.is_empty() {
            consola.log(
                Nivel::Error,
                &format!(
                    "No se han podido cerrar {} de los {} procesos de la 4.x ({}): mientras sigan vivos volverían a arrancar su demonio. {}, y repite este comando. {cola}",
                    tercos.len(),
                    objetivo.len(),
                    tercos.join("; "),
                    super::parada::CIERRA_LAS_SESIONES,
                ),
            );
            return Err(3);
        }
        cerrados += objetivo.len();
        ultimos = objetivo
            .iter()
            .map(|h| h.describir())
            .collect::<Vec<_>>()
            .join("; ");
    }
    consola.log(
        Nivel::Error,
        &format!(
            "Siguen apareciendo procesos de la 4.x después de cerrarlos {VUELTAS} veces (los últimos: {ultimos}): algo los vuelve a lanzar. {}, y repite este comando. {cola}",
            super::parada::CIERRA_LAS_SESIONES
        ),
    );
    Err(3)
}

/// Los de `objetivo` que se pueden terminar con seguridad. Sin instante de arranque (el listado de
/// macOS no lo da) la identidad es solo el PID, y entre listar y terminar ese número puede haber
/// pasado a otro programa: terminarlo mataría a un desconocido. Para esos se vuelve a listar justo
/// antes y solo se terminan si el mismo PID sigue siendo el mismo guion de esta 4.x; los demás se
/// dejan y se dice (la siguiente vuelta de [`barrer`] los vuelve a buscar). Con instante de
/// arranque, el propio terminar ya lo comprueba ([`crate::proceso::terminar`]).
fn reconfirmar<'a>(
    procesos: &dyn Procesos,
    nodo: &InstalacionNode,
    objetivo: Vec<&'a Hallado>,
    consola: &mut Consola,
) -> Vec<&'a Hallado> {
    if objetivo.iter().all(|h| h.proceso.arranque.is_some()) {
        return objetivo;
    }
    let ahora = buscar(procesos, nodo);
    let (seguros, dejados): (Vec<&Hallado>, Vec<&Hallado>) = objetivo.into_iter().partition(|h| {
        h.proceso.arranque.is_some()
            || ahora.as_ref().is_ok_and(|a| {
                a.iter()
                    .any(|x| x.proceso.pid == h.proceso.pid && x.guion == h.guion)
            })
    });
    for h in dejados {
        let por_que = match &ahora {
            Ok(_) => "su número ya es de otro programa".to_string(),
            Err(causa) => format!("no se ha podido volver a comprobar ({causa})"),
        };
        consola.log(
            Nivel::Aviso,
            &format!(
                "No se cierra el proceso {} ({}): {por_que}.",
                h.proceso.pid, h.guion
            ),
        );
    }
    seguros
}

/// El bloque del plan sobre los procesos de la 4.x: qué hay y qué se hará con ellos.
pub fn anunciar(hallados: Result<&[Hallado], &str>, cerrar_clientes: bool, consola: &mut Consola) {
    let hallados = match hallados {
        Ok(h) => h,
        Err(causa) => {
            consola.log(
                Nivel::Aviso,
                &format!(
                    "No se han podido buscar los procesos de la 4.x ({causa}): si queda abierta alguna sesión de un cliente que la usa, puede volver a arrancar su demonio o escribir en su base durante el traslado. {}.",
                    super::parada::CIERRA_LAS_SESIONES
                ),
            );
            return;
        }
    };
    let oidos = de_clase(hallados, Clase::Oido);
    if !oidos.is_empty() {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Se cerrarán {} proceso(s) de escucha de la 4.x (uno por sesión abierta de un cliente que la usa); no guardan datos. Se cierran antes que su demonio porque, si no, lo vuelven a arrancar a los pocos segundos.",
                oidos.len()
            ),
        );
    }
    let clientes = de_clase(hallados, Clase::Cliente);
    if clientes.is_empty() {
        return;
    }
    let que_pasara = if cerrar_clientes {
        "Con --cerrar-clientes, el relevo los cerrará antes de parar su demonio"
    } else {
        "Con --apply el relevo no empezará mientras sigan abiertos: ciérralos (Claude Code, Antigravity, Cursor, VS Code…) antes de aplicarlo"
    };
    consola.log(
        Nivel::Aviso,
        &format!(
            "Hay {} cliente(s) abiertos que siguen usando la 4.x (mientras sigan abiertos pueden volver a arrancar la 4.x y guardar en su base). {que_pasara}:",
            clientes.len()
        ),
    );
    for c in &clientes {
        consola.log(Nivel::Info, &c.describir());
    }
    nombrar_aplicaciones(&clientes, consola);
}

/// Dice qué aplicaciones hay que cerrar para soltar `clientes` y, si la terminal desde la que se
/// lanzó el relevo cuelga de alguna, que cerrarla cerrará también esta terminal (sin avisarlo, el
/// usuario cortaría el relevo sin saber por qué). Nada si ningún cliente corre dentro de un editor
/// conocido: no se inventa una aplicación.
fn nombrar_aplicaciones(clientes: &[&Hallado], consola: &mut Consola) {
    let mut nombres: Vec<&str> = Vec::new();
    let mut con_esta_terminal: Vec<&str> = Vec::new();
    for a in clientes.iter().filter_map(|c| c.aplicacion.as_ref()) {
        if !nombres.contains(&a.editor.nombre) {
            nombres.push(a.editor.nombre);
        }
        if a.con_esta_terminal && !con_esta_terminal.contains(&a.editor.nombre) {
            con_esta_terminal.push(a.editor.nombre);
        }
    }
    if nombres.is_empty() {
        return;
    }
    consola.log(
        Nivel::Info,
        &format!("Para soltarlos hay que cerrar: {}.", nombres.join(", ")),
    );
    if !con_esta_terminal.is_empty() {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Esta terminal está dentro de {}: al cerrarlo se cerrará también y cortará este comando. Lanza el relevo desde una terminal que no cuelgue de él (la del sistema) y repítelo.",
                con_esta_terminal.join(" y de ")
            ),
        );
    }
}

/// ¿Es `p` el proceso que el sistema pone de padre a los huérfanos? El 1, pero en un Linux moderno
/// el que adopta puede ser otro (el gestor de sesión de usuario, un contenedor con su propio
/// `init`) y en macOS es `launchd`: se reconoce también por el nombre. Un cliente colgado de
/// cualquiera de ellos ya no tiene a quien lo lanzó.
fn adopta_huerfanos(p: &ProcesoConOrden) -> bool {
    p.proceso.pid == 1
        || nombre_del_programa(p)
            .is_some_and(|n| ["init", "systemd", "launchd"].contains(&n.to_lowercase().as_str()))
}

/// Nombre del programa de un proceso (el del primer argumento, sin carpeta).
fn nombre_del_programa(p: &ProcesoConOrden) -> Option<String> {
    let programa = p.argumentos.first()?;
    // Las dos barras: una línea de Windows puede llegar a un listado de Unix y al revés en pruebas.
    let nombre = programa.rsplit(['/', '\\']).next()?.trim();
    (!nombre.is_empty()).then(|| nombre.to_string())
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::hallazgo::{buscar, pruebas::fabricar, Pistas};

    /// Un proceso de una lista de juguete.
    pub(crate) fn proceso(pid: u32, argumentos: &[&str]) -> ProcesoConOrden {
        ProcesoConOrden {
            proceso: Proceso {
                pid,
                arranque: None,
            },
            argumentos: argumentos.iter().map(|a| (*a).to_string()).collect(),
            linea: None,
            padre: None,
        }
    }

    /// Ruta absoluta de un guion de `raiz` como texto de una línea de órdenes.
    pub(crate) fn guion(raiz: &Path, relativo: &str) -> String {
        raiz.join(relativo).to_string_lossy().into_owned()
    }

    fn nodo(raiz: &Path) -> InstalacionNode {
        fabricar(raiz, "4.22.0");
        buscar(&Pistas {
            indicada: Some(raiz.to_path_buf()),
            ..Pistas::default()
        })
        .encontradas
        .remove(0)
    }

    #[test]
    fn cada_guion_de_la_instalacion_tiene_su_clase_y_lo_ajeno_no_cuenta() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("nodo");
        let n = nodo(&raiz);
        let otra = c.fichero("otra");
        let mut cliente = proceso(5, &["node", &guion(&raiz, "src/server.js")]);
        cliente.padre = Some(100);
        let lista = vec![
            proceso(100, &["C:\\Programas\\Code\\Code.exe", "--algo"]),
            proceso(2, &["node", &guion(&raiz, "bin/hook-oido.js")]),
            proceso(3, &["node", &guion(&raiz, "bin/engramd.js")]),
            proceso(
                4,
                &[
                    "bash",
                    "-c",
                    &format!("node {}", guion(&raiz, "src/server.js")),
                ],
            ),
            cliente,
            proceso(6, &["node", &guion(&otra, "src/server.js")]),
            proceso(7, &["node", "src/server.js"]),
            proceso(8, &["node", &guion(&raiz, "bin/start-mcp-server.js")]),
            proceso(9, &["node", &guion(&raiz, "src/http-server.js")]),
            proceso(10, &["node", &guion(&raiz, "bin/panel.js"), "--no-open"]),
            proceso(11, &["node", &guion(&raiz, "bin/hive.js"), "listen"]),
            proceso(12, &["node", &guion(&raiz, "bin/hook-user-prompt.js")]),
            proceso(13, &["node", &guion(&otra, "bin/hook-stop.js")]),
            proceso(14, &["node", &guion(&raiz, "src/hook-falso.js")]),
        ];
        let h = de_la_instalacion(&n, &lista);
        let resumen: Vec<(u32, Clase, &str)> = h
            .iter()
            .map(|x| (x.proceso.pid, x.clase, x.guion.as_str()))
            .collect();
        assert_eq!(
            resumen,
            [
                (2, Clase::Oido, "bin/hook-oido.js"),
                (3, Clase::Demonio, "bin/engramd.js"),
                (5, Clase::Cliente, "src/server.js"),
                (8, Clase::Cliente, "bin/start-mcp-server.js"),
                (9, Clase::Cliente, "src/http-server.js"),
                (10, Clase::Cliente, "bin/panel.js"),
                (11, Clase::Cliente, "bin/hive.js"),
                (12, Clase::Cliente, "bin/hook-user-prompt.js"),
            ]
        );
        assert_eq!(
            h[2].describir(),
            "PID 5 (src/server.js, lanzado por Code.exe)"
        );
        assert_eq!(h[0].describir(), "PID 2 (bin/hook-oido.js)");
        // Un cliente cuyo padre ya no está, o es `init` (PID 1), es huérfano y lo dice.
        assert!(h[3].huerfano && !h[2].huerfano);
        assert_eq!(
            h[3].describir(),
            "PID 8 (bin/start-mcp-server.js, sin cliente: se quedó abierto al cerrarse quien lo lanzó)"
        );
        let mut de_init = proceso(9, &["node", &guion(&raiz, "src/server.js")]);
        de_init.padre = Some(1);
        let lista = [proceso(1, &["/sbin/init"]), de_init];
        assert!(de_la_instalacion(&n, &lista)[0].huerfano);
        // Quien adopta huérfanos con otro número (`systemd`, `launchd`, un `init` de contenedor)
        // también cuenta; un programa de nombre parecido, no.
        for (pid, programa, huerfano) in [
            (700, "/usr/lib/systemd/systemd", true),
            (701, "/sbin/launchd", true),
            (702, "init", true),
            (703, "/usr/bin/systemd-run", false),
        ] {
            let mut cliente = proceso(9, &["node", &guion(&raiz, "src/server.js")]);
            cliente.padre = Some(pid);
            let lista = [proceso(pid, &[programa, "--user"]), cliente];
            assert_eq!(
                de_la_instalacion(&n, &lista)[0].huerfano,
                huerfano,
                "{programa}"
            );
        }
    }

    /// Un proceso tal como lo lista `ps` en macOS: la salida de verdad, partida por blancos y con la
    /// línea entera.
    fn de_ps(pid: u32, linea: &str) -> ProcesoConOrden {
        crate::proceso::procesos_de_ps(&format!("  {pid}     1 {linea}\n")).remove(0)
    }

    /// Lo que reconoce `de_la_instalacion` de `lineas` como (pid, guion), con `nodo` en `raiz`.
    fn reconocidos(raiz: &Path, lineas: &[&str]) -> Vec<(u32, String)> {
        let n = nodo(raiz);
        let lista: Vec<ProcesoConOrden> = lineas
            .iter()
            .zip(1u32..)
            .map(|(l, pid)| de_ps(pid, &l.replace("<raiz>", &n.raiz().to_string_lossy())))
            .collect();
        de_la_instalacion(&n, &lista)
            .into_iter()
            .map(|h| (h.proceso.pid, h.guion))
            .collect()
    }

    /// macOS (no probado en un Mac real): `ps` parte por blancos y la 4.x instalada en una ruta con
    /// espacios no se reconocía. Ahora, solo con la raíz con espacios, se reconoce por la línea
    /// entera y de forma estricta: programa `node` y la ruta completa entre blancos.
    #[test]
    fn la_4x_en_una_ruta_con_espacios_se_reconoce_por_la_linea_de_ps() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("Mis Proyectos").join("Engram");
        let visto = reconocidos(
            &raiz,
            &[
                // 1: el servidor MCP de verdad.
                "/usr/local/bin/node <raiz>/src/server.js --stdio",
                // 2: un editor que solo abre ese fichero.
                "vim <raiz>/src/server.js",
                // 3: otra instalación cuyo nombre empieza igual.
                "/usr/local/bin/node <raiz>2/src/server.js",
                // 4: el fichero con otro nombre que lo continúa.
                "/usr/local/bin/node <raiz>/src/server.json",
                // 5: la ruta pegada a otra cosa (no precedida de blanco).
                "/usr/local/bin/node --guion=<raiz>/src/server.js",
                // 6: un oído y 7: un hook.
                "/usr/local/bin/node <raiz>/bin/hook-oido.js",
                "/usr/local/bin/node <raiz>/bin/hook-stop.js",
                // 8: un hook en una subcarpeta no es de `bin/`.
                "/usr/local/bin/node <raiz>/bin/otra/hook-stop.js",
            ],
        );
        assert_eq!(
            visto,
            [
                (1, "src/server.js".to_string()),
                (6, "bin/hook-oido.js".to_string()),
                (7, "bin/hook-stop.js".to_string()),
            ]
        );
    }

    /// Con la raíz SIN espacios manda el camino exacto de siempre y la línea no se consulta: un
    /// proceso sin argumentos exactos pero con una línea que lleva el guion no se reconoce.
    #[test]
    fn con_la_raiz_sin_espacios_la_linea_no_se_consulta() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("Engram");
        let n = nodo(&raiz);
        let exacto = proceso(1, &["node", &guion(n.raiz(), "src/server.js")]);
        let mut solo_linea = proceso(2, &[]);
        solo_linea.linea = Some(format!("node {}", guion(n.raiz(), "src/server.js")));
        let h = de_la_instalacion(&n, &[exacto, solo_linea]);
        assert_eq!(h.iter().map(|x| x.proceso.pid).collect::<Vec<_>>(), [1]);
    }

    /// Listados sucesivos de juguete (el último se repite) y lo que se termina.
    struct Sucesivos {
        listados: std::cell::RefCell<Vec<Vec<ProcesoConOrden>>>,
        terminados: std::cell::RefCell<Vec<u32>>,
    }

    impl Procesos for Sucesivos {
        fn listar(&self) -> Result<Vec<ProcesoConOrden>, String> {
            let mut l = self.listados.borrow_mut();
            Ok(if l.len() > 1 {
                l.remove(0)
            } else {
                l[0].clone()
            })
        }
        fn terminar(&self, p: Proceso) -> bool {
            self.terminados.borrow_mut().push(p.pid);
            true
        }
    }

    /// Sin instante de arranque (macOS), un PID que entre el listado y el cierre ha pasado a otro
    /// programa no se toca: se vuelve a listar justo antes y se dice. Uno que sigue siendo el mismo
    /// guion sí se cierra.
    #[test]
    fn sin_instante_de_arranque_se_reconfirma_el_pid_antes_de_terminarlo() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("nodo");
        let n = nodo(&raiz);
        let oido = |pid| proceso(pid, &["node", &guion(&raiz, "bin/hook-oido.js")]);
        let p = Sucesivos {
            listados: std::cell::RefCell::new(vec![
                // Lo que ve la búsqueda: dos oídos.
                vec![oido(80), oido(81)],
                // Justo antes de cerrar: el 80 ya es otro programa; el 81 sigue.
                vec![proceso(80, &["/usr/bin/vim"]), oido(81)],
                // Después: nada de la 4.x.
                vec![proceso(80, &["/usr/bin/vim"])],
            ]),
            terminados: std::cell::RefCell::default(),
        };
        let (mut consola, memoria) = Consola::en_memoria();
        assert_eq!(barrer(&p, &n, false, "", &mut consola), Ok(()));
        assert_eq!(*p.terminados.borrow(), [81], "el 80 no se toca");
        let texto = memoria.texto();
        assert!(
            texto.contains(
                "No se cierra el proceso 80 (bin/hook-oido.js): su número ya es de otro programa."
            ),
            "{texto}"
        );
    }
}
