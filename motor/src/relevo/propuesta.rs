//! La puerta de `engram instalar`: detecta una instalación de Node 4.x y, en la primera
//! instalación, PREGUNTA si se trasladan sus memorias. Única entrada de la orden `instalar`.
//!
//! Por qué existe: quien instala la 5.0 teniendo una 4.x se quedaba con una 5.0 vacía y sin aviso.
//! Decisión del dueño del producto: al detectarla se pregunta en el momento; ni se limita a avisar
//! ni traslada sin preguntar. Vive en `relevo` y no en `instalador` porque `relevo` depende de
//! `instalador` y nunca al revés.
//!
//! Reparto de dueños (aquí no se recalcula nada de esto):
//! - qué es una 4.x y cuál es la del usuario: [`super::hallazgo`] (con las pistas de
//!   `instalador::rastro_node`); el traslado entero, [`super::flujo::ejecutar`] (este módulo solo le
//!   pasa el mando); si una carpeta
//!   admite la instalación, `instalador::primera::examinar`; cómo se lee un sí o un no,
//!   `consola::respuesta`.
//! - Este módulo es dueño de CUÁNDO se propone, de la pregunta y de los textos de la propuesta.
//!
//! Cuándo actúa:
//! - Solo en la primera instalación (`--en <carpeta>`) y solo si el destino no tiene memorias (lo
//!   decide `base::examinar_destino`: una base vacía, como la que deja instalar sin trasladar, no
//!   cuenta y se vuelve a proponer) ni es una carpeta que la instalación rechaza (en esos casos se
//!   instala como siempre y la propia orden explica lo que haga falta).
//! - NUNCA con `--desde`: es el relanzado interno (`primera` relanza `instalar … --desde <cwd>`
//!   desde la raíz nueva, y así llega también el `instalar` que lanza el propio relevo). Buscar y
//!   preguntar ahí haría preguntar dos veces o entrar en bucle.
//! - Sin `--en` (instalación normal) no se pregunta: si hay una 4.x se añade una línea con la
//!   orden del relevo y nada más.
//!
//! Sin elección explícita y con `--apply` (ver [`proponer`]): una 4.x y entrada
//! estándar en una terminal, se pregunta (sin valor por defecto: una respuesta vacía o rara repite
//! la pregunta; cualquier 4.x se propone, sin suelo de versión); sin
//! terminal, no se instala nada y se pide repetir con `--trasladar` o `--sin-trasladar`; varias
//! 4.x, no se elige por el usuario. Sin `--apply` solo se cuenta lo hallado.
//!
//! Todo lo que toca el mundo entra por [`Mundo`] para probarlo sin terminal ni sistema real.
//!
//! Puerta pública: [`ejecutar_proceso`], [`proponer`], [`Mundo`], [`Eleccion`].

use super::base::examinar_destino;
use super::config::base_de_la_nueva;
use super::consola::{ejecutar_real, hallar_del_proceso};
use super::flujo::Opciones as OpcionesRelevo;
use super::hallazgo::{Evidencia, Hallazgo, InstalacionNode};
use super::LA_4X_QUEDA;
use crate::argumentos::Leidos;
use crate::consola::respuesta::{interpretar, Respuesta};
use crate::instalador::consola::{Consola, Nivel};
use crate::instalador::opciones::{Opciones, GRAMATICA};
use crate::instalador::orden_en_path::{orden_de_este_ejecutable, orden_del_proceso};
use crate::instalador::primera;
use std::io::{BufRead, IsTerminal};
use std::path::{Path, PathBuf};

/// Cuántas veces se repite la pregunta ante una respuesta que no es ni sí ni no antes de darla por
/// no contestada (todo bucle tiene cota; un guion que escribe basura no debe colgar la orden).
const INTENTOS_DE_PREGUNTA: usize = 10;

/// Qué ha decidido el usuario sobre el traslado con las opciones de la orden.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eleccion {
    /// Nada dicho: se pregunta si procede.
    Preguntar,
    /// `--trasladar`: la 4.x hallada, sin preguntar.
    Trasladar,
    /// `--trasladar-desde <carpeta>`: esa 4.x en concreto, sin preguntar.
    TrasladarDesde(PathBuf),
    /// `--sin-trasladar`: instalar sin trasladar y sin preguntar.
    SinTrasladar,
}

impl Eleccion {
    /// Lee la elección de las opciones ya analizadas (la gramática impide combinarlas).
    pub fn de(l: &Leidos) -> Self {
        if l.hay("trasladar") {
            Self::Trasladar
        } else if let Some(c) = l.valor("trasladar-desde") {
            Self::TrasladarDesde(PathBuf::from(c))
        } else if l.hay("sin-trasladar") {
            Self::SinTrasladar
        } else {
            Self::Preguntar
        }
    }
}

/// Todo lo que la propuesta toma del mundo exterior.
pub struct Mundo<'a> {
    /// Busca 4.x con las señales del proceso; `Some` es la carpeta indicada por el usuario, que
    /// manda (las demás 4.x visibles quedan en `Hallazgo::otras`).
    pub hallar: &'a dyn Fn(Option<PathBuf>) -> Result<Hallazgo, String>,
    /// El traslado: el relevo completo con estas opciones. Devuelve su código de salida.
    pub trasladar: &'a dyn Fn(&OpcionesRelevo, &mut Consola) -> i32,
    /// La instalación de siempre, con los argumentos tal como llegaron. Devuelve su código.
    pub instalar: &'a dyn Fn() -> i32,
    /// Lee una línea de la entrada estándar; `None` al llegar al final. Se pide línea a línea y no
    /// se retiene el cierre de la entrada: la instalación de siempre también lee de ella.
    pub leer_linea: &'a mut dyn FnMut() -> Option<String>,
    /// ¿Es la entrada estándar una terminal? Sin ella no se puede preguntar.
    pub terminal: bool,
    /// Cómo se teclea `engram <resto>` para la instalación de esa raíz (`None`: la de este
    /// ejecutable); la decide `instalador::orden_en_path`.
    pub orden: &'a dyn Fn(Option<&Path>, &str) -> String,
}

/// Línea de la orden con la que trasladar a mano una 4.x que no se ha trasladado.
///
/// La condición es la del relevo (`base::examinar_destino`): una base sin memorias, como la que crea
/// la instalación recién hecha, se sustituye; una con memorias ya no se toca.
fn texto_orden_relevo(
    nodo: &InstalacionNode,
    en: Option<&Path>,
    orden: &dyn Fn(Option<&Path>, &str) -> String,
) -> String {
    let cita = |p: &Path| {
        let t = p.to_string_lossy();
        if t.contains(char::is_whitespace) {
            format!("\"{t}\"")
        } else {
            t.into_owned()
        }
    };
    let destino = en.map_or(String::new(), |c| format!(" --en {}", cita(c)));
    let traslado = orden(
        en,
        &format!("relevo --desde {}{destino} --apply", cita(nodo.raiz())),
    );
    format!(
        "Tu Engram 4.x de {} (versión {}) no se ha trasladado. Puedes traer tus memorias después, mientras la instalación nueva siga sin memorias: `{traslado}` (sin --apply solo enseña el plan).",
        nodo.raiz().display(),
        nodo.version(),
    )
}

/// «ruta (versión x)»: cómo se nombra una 4.x en los textos.
fn nombre(nodo: &InstalacionNode) -> String {
    format!("{} (versión {})", nodo.raiz().display(), nodo.version())
}

/// El texto de la pregunta. Sin valor por defecto: trasladar mueve datos del usuario y un Enter
/// distraído no debe decidirlo.
fn texto_de_la_pregunta(nodo: &InstalacionNode) -> String {
    format!(
        "He encontrado tu Engram 4.x en {} (versión {}). ¿Traslado tus memorias, modelos y configuración a la instalación nueva? {} [s/n] ",
        nodo.raiz().display(),
        nodo.version(),
        LA_4X_QUEDA
    )
}

/// Pregunta hasta obtener un sí o un no. `None` si la entrada se acaba (o tras
/// [`INTENTOS_DE_PREGUNTA`] respuestas que no son ni una cosa ni la otra): se trata como que no hay
/// terminal.
fn preguntar(nodo: &InstalacionNode, mundo: &mut Mundo<'_>, consola: &mut Consola) -> Option<bool> {
    for _ in 0..INTENTOS_DE_PREGUNTA {
        consola.pregunta(&texto_de_la_pregunta(nodo));
        match interpretar(&(mundo.leer_linea)()?) {
            Respuesta::Si => return Some(true),
            Respuesta::No => return Some(false),
            Respuesta::Otra => {}
        }
    }
    None
}

/// Lista las 4.x halladas y dice cómo elegir (varias 4.x: no se elige por el usuario ni se funden
/// sus corpus).
fn listar_varias(encontradas: &[InstalacionNode], consola: &mut Consola) {
    consola.log(
        Nivel::Aviso,
        "Hay varias instalaciones 4.x de Engram y no voy a elegir por ti:",
    );
    for n in encontradas {
        consola.log(Nivel::Info, &nombre(n));
    }
    consola.log(
        Nivel::Info,
        "Indica la que quieres trasladar con --trasladar-desde <carpeta>, o instala sin trasladar con --sin-trasladar.",
    );
}

/// El bloque que acompaña al plan (sin `--apply`): qué 4.x se ha hallado y qué pasará al aplicar.
fn bloque_del_plan(encontradas: &[InstalacionNode], eleccion: &Eleccion, consola: &mut Consola) {
    let [nodo] = encontradas else {
        listar_varias(encontradas, consola);
        consola.log(
            Nivel::Info,
            "Añade --apply (con una de esas opciones) para instalar.",
        );
        return;
    };
    consola.log(
        Nivel::Info,
        &format!("Instalación 4.x hallada: {}.", nombre(nodo)),
    );
    consola.log(
        Nivel::Info,
        if *eleccion == Eleccion::Preguntar {
            "Con --apply se te preguntará si trasladas tus memorias, modelos y configuración a la instalación nueva."
        } else {
            "Con --apply se trasladarán tus memorias, modelos y configuración a la instalación nueva."
        },
    );
}

/// El traslado: el relevo con la 4.x `nodo` hacia `carpeta`. El código de salida es el del relevo.
/// Con `aplicar` en `false` es el relevo sin `--apply`: enseña su plan y no toca nada; es el mismo
/// plan que `engram relevo` (un solo dueño del plan: el relevo), no una descripción propia.
fn trasladar(
    nodo: &InstalacionNode,
    carpeta: &Path,
    l: &Leidos,
    aplicar: bool,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> i32 {
    let opciones = OpcionesRelevo {
        desde: Some(nodo.raiz().to_path_buf()),
        en: Some(carpeta.to_path_buf()),
        aplicar,
        sin_modelo: l.hay("sin-modelo"),
        sin_arranque: false,
        cerrar_clientes: l.hay("cerrar-clientes"),
        dejar_atras: false,
    };
    (mundo.trasladar)(&opciones, consola)
}

/// Instala como siempre y, si salió bien, dice cómo trasladar a mano cada 4.x hallada.
fn instalar_sin_trasladar(
    encontradas: &[InstalacionNode],
    carpeta: Option<&Path>,
    mundo: &Mundo<'_>,
    consola: &mut Consola,
) -> i32 {
    let codigo = (mundo.instalar)();
    if codigo == 0 {
        for n in encontradas {
            consola.log(Nivel::Info, &texto_orden_relevo(n, carpeta, mundo.orden));
        }
    }
    codigo
}

/// La decisión sobre UNA 4.x con `--apply` y sin elección explícita (la pregunta).
fn decidir_una(
    nodo: &InstalacionNode,
    carpeta: &Path,
    l: &Leidos,
    mundo: &mut Mundo<'_>,
    consola: &mut Consola,
) -> i32 {
    let respuesta = if mundo.terminal {
        preguntar(nodo, mundo, consola)
    } else {
        None
    };
    match respuesta {
        Some(true) => trasladar(nodo, carpeta, l, true, mundo, consola),
        Some(false) => {
            instalar_sin_trasladar(std::slice::from_ref(nodo), Some(carpeta), mundo, consola)
        }
        None => {
            consola.log(
                Nivel::Error,
                &format!(
                    "He encontrado tu Engram 4.x en {} y no puedo preguntarte sin una terminal: no se ha instalado nada. Repite con --trasladar para trasladar tus memorias, o con --sin-trasladar para instalar sin trasladar.",
                    nombre(nodo)
                ),
            );
            2
        }
    }
}

/// `--trasladar-desde` con una carpeta que no es una 4.x válida: el motivo del descarte y salida 2.
fn rechazar_carpeta_indicada(carpeta: &Path, h: &Hallazgo, consola: &mut Consola) -> i32 {
    let motivo = h.descartadas.first().map_or(
        "no se reconoce como una instalación 4.x de Engram".to_string(),
        |(_, m)| m.clone(),
    );
    consola.log(
        Nivel::Error,
        &format!("{} descartada: {motivo}.", carpeta.display()),
    );
    2
}

/// La primera instalación (`--en`) con el destino ya comprobado como admisible y sin corpus.
fn proponer_en(
    carpeta: &Path,
    l: &Leidos,
    aplica: bool,
    mundo: &mut Mundo<'_>,
    consola: &mut Consola,
) -> i32 {
    let eleccion = Eleccion::de(l);
    // Sin `--apply`, `--sin-trasladar` no tiene nada que anunciar: es el plan de siempre.
    if eleccion == Eleccion::SinTrasladar && !aplica {
        return (mundo.instalar)();
    }
    let indicada = match &eleccion {
        Eleccion::TrasladarDesde(c) => Some(c.clone()),
        _ => None,
    };
    let hallazgo = (mundo.hallar)(indicada.clone()).unwrap_or_else(|motivo| {
        consola.log(Nivel::Aviso, &motivo);
        Hallazgo::default()
    });
    if let Some(c) = &indicada {
        if hallazgo.encontradas.is_empty() {
            return rechazar_carpeta_indicada(c, &hallazgo, consola);
        }
    }
    let encontradas = &hallazgo.encontradas;
    if encontradas.is_empty() {
        if eleccion == Eleccion::Trasladar {
            consola.log(
                Nivel::Info,
                "No se ha encontrado ninguna instalación 4.x: nada que trasladar.",
            );
        }
        return (mundo.instalar)();
    }
    if eleccion == Eleccion::SinTrasladar {
        return instalar_sin_trasladar(encontradas, Some(carpeta), mundo, consola);
    }
    if !aplica {
        let codigo = (mundo.instalar)();
        if codigo != 0 {
            return codigo;
        }
        bloque_del_plan(encontradas, &eleccion, consola);
        // Quien pide trasladar en simulación quiere ver QUÉ haría el traslado: se le enseña el plan
        // del relevo (antes se fijaba `aplicar: true` al pedir el traslado y la simulación solo
        // contaba que existía). Sin elección explícita no hay traslado decidido; con varias 4.x no
        // se elige por el usuario.
        return match (&eleccion, encontradas.as_slice()) {
            (Eleccion::Trasladar | Eleccion::TrasladarDesde(_), [nodo]) => {
                trasladar(nodo, carpeta, l, false, mundo, consola)
            }
            _ => 0,
        };
    }
    let [nodo] = encontradas.as_slice() else {
        listar_varias(encontradas, consola);
        return 2;
    };
    match eleccion {
        Eleccion::Preguntar => decidir_una(nodo, carpeta, l, mundo, consola),
        // `--trasladar-desde` y `--trasladar`: sin preguntar.
        Eleccion::Trasladar | Eleccion::TrasladarDesde(_) => {
            trasladar(nodo, carpeta, l, true, mundo, consola)
        }
        Eleccion::SinTrasladar => (mundo.instalar)(),
    }
}

/// Propone el traslado si procede y instala. `l` son las opciones de `instalar` ya leídas y
/// `opciones` las banderas del instalador; devuelve el código de salida.
///
/// Sin `--en` o con `--desde`/`--detectar`/`--ruta-por-defecto` no hay propuesta (ver la cabecera
/// del módulo): [`ejecutar_proceso`] ya los despacha, y esta función lo repite con la misma regla
/// para quien la llame directamente.
pub fn proponer(
    l: &Leidos,
    opciones: &Opciones,
    mundo: &mut Mundo<'_>,
    consola: &mut Consola,
) -> i32 {
    if l.hay("detectar") || l.hay("ruta-por-defecto") || l.valor("desde").is_some() {
        return (mundo.instalar)();
    }
    let Some(en) = l.valor("en").filter(|c| !c.is_empty()) else {
        // Instalación normal: nunca se pregunta; si hay una 4.x, una línea con la orden.
        let codigo = (mundo.instalar)();
        if codigo == 0 {
            if let Ok(h) = (mundo.hallar)(None) {
                // La 4.x que solo sale por el sello de la instalación ya tiene su relevo hecho:
                // decir que «no se ha trasladado» sería mentira.
                let sin_trasladar = h
                    .encontradas
                    .iter()
                    .filter(|n| !n.evidencias().contains(&Evidencia::SelloDelTraslado));
                for n in sin_trasladar {
                    consola.log(Nivel::Info, &texto_orden_relevo(n, None, mundo.orden));
                }
            }
        }
        return codigo;
    };
    // Absoluta como en `primera`: el relevo se lanza con otro directorio de trabajo.
    let carpeta = std::path::absolute(en).unwrap_or_else(|_| PathBuf::from(en));
    let explicita = Eleccion::de(l) != Eleccion::Preguntar;
    // La misma base y la misma regla que el relevo. Un `.env` del destino ilegible es duda, y ante
    // la duda se trata como corpus: no se propone tocarlo.
    let con_memorias =
        base_de_la_nueva(&carpeta).map_or(true, |b| examinar_destino(&b).es_corpus());
    if con_memorias {
        if explicita {
            consola.log(
                Nivel::Aviso,
                "El destino ya tiene memorias: no se traslada nada (el traslado no toca un corpus con memorias).",
            );
        }
        return (mundo.instalar)();
    }
    // Un destino que la instalación rechaza (ajeno, un clon): que lo diga ella con su mensaje de
    // siempre, antes de proponer un traslado que no podría completarse.
    if primera::examinar(&carpeta).is_err() {
        return (mundo.instalar)();
    }
    proponer_en(&carpeta, l, opciones.aplica(), mundo, consola)
}

/// Ejecuta `engram instalar` sobre el proceso en marcha: propone el traslado si procede y, si no,
/// es exactamente [`crate::instalador::ejecutar_proceso`].
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    // La ayuda y el uso erróneo salen aquí, con la misma gramática y el mismo texto que de siempre:
    // `instalador::ejecutar_proceso` los repetiría idénticos, pero no llega a ejecutarse.
    let l = match GRAMATICA.leer_en_proceso(args) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let opciones = Opciones::de(&l, std::env::var("ENGRAM_AGENTS_MD").ok().as_deref());
    let mut consola = Consola::estandar();
    let hallar = |desde: Option<PathBuf>| hallar_del_proceso(desde);
    let trasladar = |o: &OpcionesRelevo, c: &mut Consola| ejecutar_real(o, c);
    let instalar = || crate::instalador::ejecutar_proceso(args);
    let mut leer_linea = || {
        // El cierre de la entrada se toma solo durante la lectura: la instalación de siempre
        // también lee de ella y retenerlo aquí la bloquearía.
        let mut linea = String::new();
        match std::io::stdin().lock().read_line(&mut linea) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(linea),
        }
    };
    let orden = |raiz: Option<&Path>, resto: &str| match raiz {
        Some(raiz) => orden_del_proceso(raiz, resto),
        None => orden_de_este_ejecutable(resto),
    };
    let mut mundo = Mundo {
        hallar: &hallar,
        trasladar: &trasladar,
        instalar: &instalar,
        leer_linea: &mut leer_linea,
        terminal: std::io::stdin().is_terminal(),
        orden: &orden,
    };
    proponer(&l, &opciones, &mut mundo, &mut consola)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::argumentos::Lectura;
    use crate::relevo::base::pruebas::base_de_node;
    use crate::relevo::hallazgo::{buscar, pruebas::fabricar, Pistas};
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    /// Mundo de juguete: la búsqueda devuelve lo que se le prepare, la instalación y el traslado
    /// anotan que se les llamó y devuelven un código configurable.
    struct Doble {
        c: Carpeta,
        nodos: Vec<(&'static str, &'static str)>,
        instalaciones: Cell<u32>,
        traslados: RefCell<Vec<OpcionesRelevo>>,
        busquedas: RefCell<Vec<Option<PathBuf>>>,
        respuestas: RefCell<VecDeque<String>>,
        codigo_instalar: i32,
        codigo_trasladar: i32,
        /// La búsqueda solo ve la 4.x por el sello de un relevo ya hecho (los clientes ya no apuntan a
        /// ella).
        por_sello: Cell<bool>,
    }

    impl Doble {
        fn nuevo(nodos: &[(&'static str, &'static str)]) -> Self {
            Self {
                c: Carpeta::nueva(),
                nodos: nodos.to_vec(),
                instalaciones: Cell::new(0),
                traslados: RefCell::new(Vec::new()),
                busquedas: RefCell::new(Vec::new()),
                respuestas: RefCell::new(VecDeque::new()),
                codigo_instalar: 0,
                codigo_trasladar: 0,
                por_sello: Cell::new(false),
            }
        }

        fn destino(&self) -> PathBuf {
            self.c.fichero("nueva")
        }

        fn hallazgo(&self, indicada: Option<&Path>) -> Hallazgo {
            let mut candidatas = Vec::new();
            for (nombre, version) in &self.nodos {
                let d = self.c.fichero(nombre);
                if !d.exists() {
                    fabricar(&d, version);
                }
                candidatas.push(d);
            }
            buscar(&match indicada {
                Some(i) => Pistas {
                    indicada: Some(i.to_path_buf()),
                    ..Pistas::default()
                },
                None => Pistas {
                    sello: self.por_sello.get().then(|| candidatas[0].clone()),
                    entradas_de_cliente: if self.por_sello.get() {
                        Vec::new()
                    } else {
                        candidatas
                    },
                    ..Pistas::default()
                },
            })
        }

        /// Ejecuta `instalar <args>` con terminal `terminal`; devuelve código y salida.
        fn correr(&self, args: &[&str], terminal: bool) -> (i32, String) {
            let args: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
            let l = match GRAMATICA.analizar(&args) {
                Lectura::Leidos(l) => l,
                otra => panic!("{otra:?}"),
            };
            let opciones = Opciones::de(&l, None);
            let hallar = |d: Option<PathBuf>| {
                self.busquedas.borrow_mut().push(d.clone());
                Ok(self.hallazgo(d.as_deref()))
            };
            let trasladar = |o: &OpcionesRelevo, _: &mut Consola| {
                self.traslados.borrow_mut().push(o.clone());
                self.codigo_trasladar
            };
            let instalar = || {
                self.instalaciones.set(self.instalaciones.get() + 1);
                self.codigo_instalar
            };
            let mut leer = || self.respuestas.borrow_mut().pop_front();
            let mut mundo = Mundo {
                hallar: &hallar,
                trasladar: &trasladar,
                instalar: &instalar,
                leer_linea: &mut leer,
                terminal,
                orden: &|_, resto| format!("engram {resto}"),
            };
            let (mut consola, memoria) = Consola::en_memoria();
            let codigo = proponer(&l, &opciones, &mut mundo, &mut consola);
            (codigo, memoria.texto())
        }

        fn con_respuestas(self, r: &[&str]) -> Self {
            *self.respuestas.borrow_mut() = r.iter().map(|s| (*s).to_string()).collect();
            self
        }

        /// Como [`Doble::correr`] con `--en <destino>` delante: la primera instalación.
        fn en(&self, extra: &[&str], terminal: bool) -> (i32, String) {
            let destino = self.destino().to_string_lossy().into_owned();
            let mut v = vec!["--en", destino.as_str()];
            v.extend_from_slice(extra);
            self.correr(&v, terminal)
        }
    }

    const UNA: [(&str, &str); 1] = [("nodo", "4.23.0")];

    #[test]
    fn la_eleccion_sale_de_las_opciones() {
        let de = |v: &[&str]| {
            let a: Vec<String> = v.iter().map(|s| (*s).to_string()).collect();
            match GRAMATICA.analizar(&a) {
                Lectura::Leidos(l) => Eleccion::de(&l),
                otra => panic!("{otra:?}"),
            }
        };
        assert_eq!(de(&["--en", "x"]), Eleccion::Preguntar);
        assert_eq!(de(&["--en", "x", "--trasladar"]), Eleccion::Trasladar);
        assert_eq!(
            de(&["--en", "x", "--trasladar-desde", "n"]),
            Eleccion::TrasladarDesde(PathBuf::from("n"))
        );
        assert_eq!(
            de(&["--en", "x", "--sin-trasladar"]),
            Eleccion::SinTrasladar
        );
    }

    #[test]
    fn sin_ninguna_4x_se_instala_como_siempre_y_no_se_dice_nada() {
        let d = Doble::nuevo(&[]);
        for extra in [&["--apply"][..], &[]] {
            let (codigo, salida) = d.en(extra, true);
            assert_eq!((codigo, salida.as_str()), (0, ""));
        }
        assert_eq!(d.instalaciones.get(), 2);
        assert!(d.traslados.borrow().is_empty());
    }

    #[test]
    fn con_trasladar_y_sin_4x_lo_dice_e_instala() {
        let d = Doble::nuevo(&[]);
        let (codigo, salida) = d.en(&["--apply", "--trasladar"], false);
        assert_eq!(codigo, 0);
        assert!(salida.contains("nada que trasladar"), "{salida}");
        assert_eq!(d.instalaciones.get(), 1);
    }

    #[test]
    fn trasladar_desde_una_carpeta_que_no_vale_sale_con_2_sin_instalar() {
        let d = Doble::nuevo(&[]);
        let mala = d.c.fichero("mala");
        fabricar(&mala, "5.0.0");
        let ajena = d.c.fichero("ajena");
        for (carpeta, esperado) in [(&mala, "5.0.0"), (&ajena, "no se reconoce")] {
            let c = carpeta.to_string_lossy().into_owned();
            let (codigo, salida) = d.en(&["--apply", "--trasladar-desde", &c], false);
            assert_eq!(codigo, 2, "{salida}");
            assert!(salida.contains(esperado), "{salida}");
        }
        assert_eq!(d.instalaciones.get(), 0);
    }

    #[test]
    fn el_plan_cuenta_lo_hallado_sin_preguntar_ni_trasladar() {
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&[], true);
        assert_eq!(codigo, 0);
        assert!(salida.contains("Instalación 4.x hallada"), "{salida}");
        assert!(salida.contains("4.23.0"), "{salida}");
        assert!(salida.contains("se te preguntará"), "{salida}");
        assert_eq!(d.instalaciones.get(), 1, "el plan de siempre");
        assert!(d.traslados.borrow().is_empty());
        // Con una elección explícita el bloque lo dice en afirmativo.
        let (_, salida) = d.en(&["--trasladar"], false);
        assert!(salida.contains("se trasladarán"), "{salida}");
    }

    /// Con una elección explícita de trasladar, la simulación enseña el plan del relevo (el mismo
    /// que `engram relevo` sin `--apply`: el relevo sin aplicar), y no lo aplica. Sin elección o con
    /// `--sin-trasladar` no hay nada que enseñar del relevo.
    #[test]
    fn la_simulacion_de_trasladar_enseña_el_plan_del_relevo_sin_aplicarlo() {
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&["--trasladar", "--sin-modelo"], false);
        assert_eq!(codigo, 0, "{salida}");
        let t = d.traslados.borrow();
        assert_eq!(t.len(), 1, "se pide el plan del relevo: {salida}");
        assert!(!t[0].aplicar && t[0].sin_modelo, "{:?}", t[0]);
        assert!(t[0].desde.as_deref().is_some_and(|r| r.ends_with("nodo")));
        drop(t);

        let d = Doble::nuevo(&UNA);
        d.en(&[], false);
        d.en(&["--sin-trasladar"], false);
        assert!(d.traslados.borrow().is_empty());
    }

    #[test]
    fn el_plan_de_una_4x_antigua_promete_la_pregunta_como_el_de_cualquier_otra() {
        let d = Doble::nuevo(&[("vieja", "4.22.1")]);
        let (codigo, salida) = d.en(&[], true);
        assert_eq!(codigo, 0);
        assert!(salida.contains("4.22.1"), "{salida}");
        assert!(salida.contains("se te preguntará"), "{salida}");
        assert!(!salida.contains("no se instalará nada"), "{salida}");
    }

    #[test]
    fn con_terminal_pregunta_y_un_si_traslada_con_las_opciones_del_relevo() {
        let d = Doble::nuevo(&UNA).con_respuestas(&["s\n"]);
        let (codigo, salida) = d.en(&["--apply", "--sin-modelo"], true);
        assert_eq!(codigo, 0, "{salida}");
        assert!(
            salida.contains("He encontrado tu Engram 4.x en"),
            "{salida}"
        );
        assert!(
            !salida.to_lowercase().contains("no se modifica") && salida.contains(LA_4X_QUEDA),
            "{salida}"
        );
        assert!(salida.trim_end().ends_with("[s/n]"), "{salida}");
        assert_eq!(d.instalaciones.get(), 0, "instala el relevo, no esta orden");
        let t = d.traslados.borrow();
        assert_eq!(t.len(), 1);
        assert!(t[0].aplicar && t[0].sin_modelo && !t[0].sin_arranque);
        assert_eq!(t[0].en.as_deref(), Some(d.destino().as_path()));
        assert!(t[0].desde.as_deref().is_some_and(|r| r.ends_with("nodo")));
    }

    /// Una instalación normal (sin `--en`) no dice «no se ha trasladado» de una 4.x que solo se ve
    /// por el sello: su relevo ya está hecho. Una que ve un cliente, sí.
    #[test]
    fn la_4x_vista_solo_por_el_sello_no_se_anuncia_como_sin_trasladar() {
        let d = Doble::nuevo(&UNA);
        d.por_sello.set(true);
        let (codigo, salida) = d.correr(&[], false);
        assert_eq!(codigo, 0);
        assert!(!salida.contains("no se ha trasladado"), "{salida}");
        d.por_sello.set(false);
        let (_, salida) = d.correr(&[], false);
        assert!(salida.contains("no se ha trasladado"), "{salida}");
    }

    #[test]
    fn un_no_instala_sin_trasladar_y_da_la_orden_del_relevo() {
        let d = Doble::nuevo(&UNA).con_respuestas(&["N\n"]);
        let (codigo, salida) = d.en(&["--apply"], true);
        assert_eq!(codigo, 0);
        assert_eq!(d.instalaciones.get(), 1);
        assert!(d.traslados.borrow().is_empty());
        assert!(salida.contains("engram relevo --desde"), "{salida}");
        assert!(salida.contains("--en"), "{salida}");
    }

    #[test]
    fn una_respuesta_vacia_o_rara_repite_la_pregunta_sin_valor_por_defecto() {
        let d = Doble::nuevo(&UNA).con_respuestas(&["\n", "quizá\n", "  \n", "yes\n"]);
        let (codigo, salida) = d.en(&["--apply"], true);
        assert_eq!(codigo, 0);
        assert_eq!(salida.matches("He encontrado tu Engram 4.x").count(), 4);
        assert_eq!(d.traslados.borrow().len(), 1);
    }

    #[test]
    fn el_fin_de_la_entrada_o_la_basura_sin_fin_cuentan_como_sin_terminal() {
        // EOF antes de contestar.
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&["--apply"], true);
        assert_eq!(codigo, 2, "{salida}");
        assert!(salida.contains("sin una terminal"), "{salida}");
        // Basura indefinida: la cota corta el bucle.
        let basura = vec!["?\n"; INTENTOS_DE_PREGUNTA + 5];
        let d = Doble::nuevo(&UNA).con_respuestas(&basura);
        let (codigo, salida) = d.en(&["--apply"], true);
        assert_eq!(codigo, 2);
        assert_eq!(
            salida.matches("He encontrado tu Engram 4.x").count(),
            INTENTOS_DE_PREGUNTA + 1
        );
        assert_eq!((d.instalaciones.get(), d.traslados.borrow().len()), (0, 0));
    }

    #[test]
    fn sin_terminal_no_se_instala_nada_y_se_piden_las_opciones() {
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&["--apply"], false);
        assert_eq!(codigo, 2);
        assert!(
            salida.contains("--trasladar") && salida.contains("--sin-trasladar"),
            "{salida}"
        );
        assert!(!salida.contains("[s/n]"), "no se pregunta: {salida}");
        assert_eq!((d.instalaciones.get(), d.traslados.borrow().len()), (0, 0));
    }

    #[test]
    fn una_4x_antigua_se_pregunta_y_se_traslada_como_cualquier_otra() {
        for version in ["4.0.0", "4.22.1"] {
            let d = Doble::nuevo(&[("vieja", version)]).con_respuestas(&["s\n"]);
            let (codigo, salida) = d.en(&["--apply", "--sin-modelo"], true);
            assert_eq!(codigo, 0, "{version}: {salida}");
            assert!(salida.contains("[s/n]"), "{version}: {salida}");
            assert_eq!(d.instalaciones.get(), 0, "instala el relevo, no esta orden");
            assert_eq!(d.traslados.borrow().len(), 1, "{version}");
        }
    }

    #[test]
    fn varias_4x_no_se_eligen_y_no_se_instala_nada() {
        let d = Doble::nuevo(&[("a", "4.23.0"), ("b", "4.24.0")]);
        for extra in [&["--apply"][..], &["--apply", "--trasladar"]] {
            let (codigo, salida) = d.en(extra, true);
            assert_eq!(codigo, 2, "{salida}");
            assert!(salida.contains("--trasladar-desde <carpeta>"), "{salida}");
            assert!(salida.contains("4.24.0"), "{salida}");
        }
        assert_eq!((d.instalaciones.get(), d.traslados.borrow().len()), (0, 0));
        // El plan las lista y sale bien.
        let (codigo, salida) = d.en(&[], true);
        assert_eq!(codigo, 0);
        assert!(salida.contains("--sin-trasladar"), "{salida}");
        assert_eq!(d.instalaciones.get(), 1);
    }

    #[test]
    fn sin_trasladar_instala_con_la_linea_informativa_y_no_pregunta() {
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&["--apply", "--sin-trasladar"], false);
        assert_eq!(codigo, 0);
        assert_eq!(d.instalaciones.get(), 1);
        assert!(salida.contains("engram relevo --desde"), "{salida}");
        assert!(!salida.contains("[s/n]"));
        // Sin --apply es el plan de siempre, sin ni siquiera buscar.
        let d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.en(&["--sin-trasladar"], false);
        assert_eq!((codigo, salida.as_str()), (0, ""));
        assert!(d.busquedas.borrow().is_empty());
    }

    #[test]
    fn trasladar_y_trasladar_desde_pasan_el_mando_al_relevo_con_su_codigo() {
        let mut d = Doble::nuevo(&UNA);
        d.codigo_trasladar = 4;
        let (codigo, _) = d.en(&["--apply", "--trasladar"], false);
        assert_eq!(codigo, 4, "el código es el del relevo");
        let nodo = d.c.fichero("nodo").to_string_lossy().into_owned();
        let (codigo, _) = d.en(&["--apply", "--trasladar-desde", &nodo], false);
        assert_eq!(codigo, 4);
        assert_eq!(d.instalaciones.get(), 0);
        assert_eq!(d.traslados.borrow().len(), 2);
        // `--trasladar-desde` busca SOLO esa carpeta.
        assert_eq!(
            d.busquedas.borrow().last().unwrap().as_deref(),
            Some(Path::new(&nodo))
        );
    }

    /// `--cerrar-clientes` llega al relevo (que la propone cuando se detiene por clientes abiertos);
    /// sin ella, el relevo se detiene como siempre.
    #[test]
    fn cerrar_clientes_llega_al_relevo_solo_si_se_pide() {
        let d = Doble::nuevo(&UNA);
        d.en(&["--apply", "--trasladar"], false);
        d.en(&["--apply", "--trasladar", "--cerrar-clientes"], false);
        let t = d.traslados.borrow();
        assert_eq!(t.len(), 2);
        assert!(!t[0].cerrar_clientes && t[1].cerrar_clientes);
    }

    #[test]
    fn un_destino_con_memorias_dudoso_o_rechazado_se_instala_como_hoy_sin_buscar() {
        // Con memorias (o con una base que no se puede examinar): ni busca ni propone; con
        // elección explícita, avisa.
        for con_memorias in [true, false] {
            let d = Doble::nuevo(&UNA);
            let datos = d.destino().join("data");
            std::fs::create_dir_all(&datos).unwrap();
            if con_memorias {
                base_de_node(&datos.join("memories.db"), 1);
            } else {
                std::fs::write(datos.join("memories.db"), b"algo").unwrap();
            }
            let (codigo, salida) = d.en(&["--apply"], true);
            assert_eq!((codigo, salida.as_str()), (0, ""));
            let (_, salida) = d.en(&["--apply", "--trasladar"], true);
            assert!(salida.contains("ya tiene memorias"), "{salida}");
            assert!(d.busquedas.borrow().is_empty());
        }
        // Rechazado (carpeta con cosas ajenas): lo dirá la instalación de siempre.
        let d2 = Doble::nuevo(&UNA);
        std::fs::create_dir_all(d2.destino()).unwrap();
        std::fs::write(d2.destino().join("mio.txt"), b"x").unwrap();
        let (codigo, salida) = d2.en(&["--apply"], true);
        assert_eq!((codigo, salida.as_str()), (0, ""));
        assert!(d2.busquedas.borrow().is_empty());
        assert_eq!(d2.instalaciones.get(), 1);
    }

    /// Una base SIN memorias (la que deja instalar sin trasladar) no cuenta como corpus: decir «no»
    /// no cierra la puerta y repetir la instalación vuelve a proponer el traslado.
    #[test]
    fn un_destino_con_la_base_vacia_vuelve_a_proponer_el_traslado() {
        let d = Doble::nuevo(&UNA).con_respuestas(&["s\n"]);
        // Una instalación 5.0 ya hecha (con su marcador), como la deja instalar sin trasladar.
        crate::rutas::instalacion::marcar(&d.destino()).unwrap();
        let datos = d.destino().join("data");
        std::fs::create_dir_all(&datos).unwrap();
        base_de_node(&datos.join("memories.db"), 0);
        let (codigo, salida) = d.en(&["--apply"], true);
        assert_eq!(codigo, 0, "{salida}");
        assert!(salida.contains("[s/n]"), "{salida}");
        assert_eq!(d.traslados.borrow().len(), 1);
    }

    #[test]
    fn el_relanzado_interno_y_los_otros_modos_no_buscan_ni_preguntan() {
        let d = Doble::nuevo(&UNA);
        let carpeta = d.c.fichero("cwd").to_string_lossy().into_owned();
        for args in [
            vec!["--apply", "--desde", carpeta.as_str()],
            vec!["--detectar"],
            vec!["--ruta-por-defecto"],
        ] {
            let (codigo, salida) = d.correr(&args, true);
            assert_eq!((codigo, salida.as_str()), (0, ""), "{args:?}");
        }
        assert_eq!(d.instalaciones.get(), 3);
        assert!(d.busquedas.borrow().is_empty());
    }

    #[test]
    fn la_instalacion_normal_solo_anade_una_linea_y_solo_si_salio_bien() {
        let mut d = Doble::nuevo(&UNA);
        let (codigo, salida) = d.correr(&["--apply"], true);
        assert_eq!(codigo, 0);
        assert!(salida.contains("engram relevo --desde"), "{salida}");
        assert!(!salida.contains("--en"), "{salida}");
        assert!(!salida.contains("[s/n]"));
        d.codigo_instalar = 1;
        let (codigo, salida) = d.correr(&["--apply"], true);
        assert_eq!((codigo, salida.as_str()), (1, ""));
        let vacio = Doble::nuevo(&[]);
        assert_eq!(vacio.correr(&["--apply"], true), (0, String::new()));
    }
}
