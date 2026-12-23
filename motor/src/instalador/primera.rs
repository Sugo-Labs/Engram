//! Primera instalación desde un ejecutable suelto: `engram instalar --en <carpeta>` (D-548 a).
//!
//! Por qué existe: un ejecutable recién descargado (en descargas, en un USB) no tiene raíz: nada la
//! ha creado, y `instalar` la necesita antes de actuar. Esta orden la crea y le traspasa el relevo
//! al `instalar` de siempre, ya desde `<carpeta>/bin/engram`, que es quien cablea los clientes.
//!
//! Dueños que se USAN, no se repiten: el marcador de raíz ([`instalacion::marcar`] y
//! [`instalacion::es_raiz`]), los nombres y la colocación de `bin/` (`actualizador::intercambio`:
//! [`preparar`] por temporal y [`colocar_desechando`] por renombrado, nunca se escribe encima), el
//! cerrojo de la instalación (`actualizador::cerrojo`), los datos de producto incrustados
//! ([`datos_producto`]) y el lanzador único de procesos ([`crate::proceso`]).
//!
//! Garantías:
//! - Idempotente: repetirla sobre una raíz ya creada no rompe ni duplica (el ejecutable idéntico
//!   no se vuelve a copiar; el marcador y los datos presentes no se reescriben).
//! - Sin retroceso: si `<raíz>/bin/engram` declara una versión MAYOR que este ejecutable, no se
//!   copia nada, se dice y se sale con 0. Una semilla vieja (la de una extensión que no se
//!   actualizó) no debe degradar un motor que `engram actualizar` ya subió. La noción de
//!   «retroceso» es la del diario del actualizador ([`Diario::es_retroceso`]) y la versión
//!   instalada la lee la comprobación de arranque del intercambio ([`arranca`]).
//! - Solo se ejecuta el `bin/engram` ya instalado (para preguntarle la versión) si la carpeta estaba
//!   cerrada a otras cuentas y era de alguien de confianza; si no, se trata como «copiar». La
//!   carpeta se cierra ([`crate::carpeta_privada`]) antes de escribir nada en ella.
//! - Una carpeta con contenido ajeno (no vacía y sin marcador) o que es un clon de desarrollo se
//!   rechaza con un mensaje, sin tocar nada.
//! - Sin `--apply` solo cuenta lo que haría, como el `instalar` normal sin él.
//! - Una instalación completa: tras el `instalar --apply` relanzado con éxito se encadena
//!   `engram preparar` desde la raíz nueva (base creada y modelo calentado), que es lo que
//!   hacía `npm run setup`; `--sin-modelo` lo salta.
//! - Visible: el `instalar` relanzado y `preparar` heredan la terminal ([`lanzar_visible`]). Quien
//!   instala ve el progreso de la descarga en vivo y los avisos de cada paso; capturar su salida los
//!   ocultaría. La pregunta de si se traslada una instalación 4.x NO se hace aquí ni en el
//!   relanzado (que lleva `--desde` y nunca pregunta): la hace antes `relevo::propuesta`, en el
//!   proceso de `instalar --en`, y si procede el traslado lo ejecuta el relevo, que llega aquí por
//!   [`ejecutar`] ya con la decisión tomada.
//! - El marcador se escribe ANTES de copiar: un corte a mitad deja una raíz reconocible que esta
//!   misma orden retoma, y no una carpeta «ajena» que se negaría a seguir.
//!
//! `--ruta-por-defecto` imprime la carpeta que sugiere [`instalacion::carpeta_por_defecto`] (una
//! línea) y sale con 0, sin buscar raíz ni escribir nada: la extensión de VS Code la pide para
//! ofrecérsela al usuario.
//!
//! Códigos de salida de `instalar --en` (este módulo es el dueño de la tabla; el relevo y la
//! extensión la leen, no la repiten):
//! - 0: instalación hecha, con el modelo preparado o sin pedirlo (`--sin-modelo`), o nada que hacer
//!   (simulación, ya instalada una versión mayor).
//! - [`SALIDA_SIN_MODELO`] (4): INSTALADO, pero `engram preparar` no terminó (sin red, disco lleno).
//!   Lo instalado sirve (ejecutable colocado, clientes cableados) y la preparación es reanudable,
//!   así que no es un fallo y repetir la instalación entera no arregla nada; pero tampoco es un 0:
//!   un guion o la extensión que lo tomaran por éxito completo dejarían al usuario con el motor
//!   sin poder responder, sin aviso. Los códigos 1 a 3 ya los usan `relevo` y `actualizar` con otro
//!   sentido, y el 5 `actualizar` de la extensión; el 4 es el primero libre en las tres órdenes.
//! - El del `instalar` relanzado si falla, y 1 si la carpeta no admite la instalación o algo de
//!   lo anterior a ese relevo no se pudo hacer.
//!
//! Puerta pública: [`escribir_ruta_por_defecto`], [`ejecutar`], [`instalar`], [`Instalado`],
//! [`examinar`], [`Destino`] y [`SALIDA_SIN_MODELO`].

use super::consola::{Consola, Nivel};
use super::datos_producto;
use super::entorno::nombre_ejecutable;
use super::opciones::Opciones;
use super::resultado::{self, Veredicto};
use crate::actualizador::cerrojo;
use crate::actualizador::intercambio::{arranca, colocar_desechando, preparar, Bin, Comprobacion};
use crate::actualizador::version::Version;
use crate::actualizador::Diario;
use crate::carpeta_privada::{self, Ambito, Esfuerzo, Que};
use crate::cifra::Huella;
use crate::preparacion::opciones::BANDERA_DESDE_INSTALADOR;
use crate::proceso::{lanzar_visible, Desenlace, Resultado};
use crate::rutas::{instalacion, Rutas};
use crate::tuberia::Plataforma;
use std::path::Path;
use std::time::Duration;

/// Tope del `instalar --apply` relanzado (cablea clientes y puede esperar a la red).
const TOPE_INSTALAR: Duration = Duration::from_secs(600);

/// Tope de `engram preparar`: descarga el modelo (cientos de MB) y lo calienta. Vencido, se corta
/// y se avisa; la descarga conserva el parcial y se reanuda al repetir la orden.
const TOPE_PREPARAR: Duration = Duration::from_secs(1800);

/// Escribe en `consola` la carpeta por defecto (una línea, nada más: la lee una máquina) y
/// devuelve el código de salida: 0, o 1 si no hay carpeta que sugerir (sistema no soportado o sin
/// directorio personal).
pub fn escribir_ruta_por_defecto(consola: &mut Consola) -> i32 {
    match instalacion::carpeta_por_defecto() {
        Some(ruta) => {
            consola.linea(&ruta.to_string_lossy());
            0
        }
        None => {
            eprintln!("No se pudo determinar la carpeta por defecto: falta el directorio personal del usuario.");
            1
        }
    }
}

/// Opción interna con la que `instalar --en` traspasa al `instalar` relanzado el directorio desde el
/// que se lanzó (la declara `opciones::GRAMATICA`, su dueño).
const OPCION_DESDE: &str = "--desde";

/// Opción interna con la que `instalar --en` dice al `instalar` relanzado que el ejecutable de `bin/`
/// es nuevo: el hijo ya lo ve colocado y no podría saberlo (la declara `opciones::GRAMATICA`).
pub(super) const OPCION_RECIEN_COLOCADO: &str = "--recien-colocado";

/// Qué hay en la carpeta destino.
#[derive(Debug, PartialEq, Eq)]
pub enum Destino {
    /// No existe: se creará.
    Nueva,
    /// Existe y está vacía.
    Vacia,
    /// Ya es una raíz creada por esta orden (marcador válido, sin repositorio).
    Creada,
}

/// Decide si `carpeta` admite la instalación. Es también la puerta del relevo desde Node, que
/// comprueba el destino ANTES de copiar nada en él (una carpeta ajena no debe recibir datos). No
/// cambia nada.
///
/// # Errors
/// El motivo, en texto, por el que la carpeta no admite la instalación.
pub fn examinar(carpeta: &Path) -> Result<Destino, String> {
    if !carpeta.exists() {
        return Ok(Destino::Nueva);
    }
    if !carpeta.is_dir() {
        return Err(format!("{} existe y no es una carpeta", carpeta.display()));
    }
    if Rutas::desde_raiz(carpeta).es_repositorio() {
        return Err(format!(
            "{} es un clon de desarrollo de Engram: se actualiza con git, no se instala encima",
            carpeta.display()
        ));
    }
    if let Some(motivo) = Ambito::de_la_carpeta(carpeta).examinar(false).negativa() {
        return Err(motivo);
    }
    if instalacion::es_raiz(carpeta) {
        return Ok(Destino::Creada);
    }
    let vacia = std::fs::read_dir(carpeta)
        .map_err(|e| format!("no se pudo leer {}: {e}", carpeta.display()))?
        .next()
        .is_none();
    if vacia {
        Ok(Destino::Vacia)
    } else {
        Err(format!(
            "{} no está vacía y no es una instalación de Engram: elige una carpeta nueva o vacía",
            carpeta.display()
        ))
    }
}

/// Deja `carpeta` (exista o no) solo para el usuario y cuenta lo que ha cambiado. Va ANTES de la
/// primera escritura: lo que se copie dentro de una carpeta abierta lo puede cambiar otra cuenta.
///
/// # Errors
/// El motivo, en texto, si es de otra cuenta, si no se puede crear o si aún no es una instalación y
/// no se puede cerrar. Una instalación ya hecha que no se deja cerrar solo se avisa: pararse la
/// dejaría sin actualizar.
pub(crate) fn cerrar_carpeta(carpeta: &Path, consola: &mut Consola) -> Result<(), String> {
    carpeta_privada::crear(carpeta)
        .map_err(|e| format!("no se pudo crear {}: {e}", carpeta.display()))?;
    let informe = Ambito::de_la_carpeta(carpeta).asegurar(Esfuerzo::Completo);
    if let Some(motivo) = informe.negativa() {
        return Err(motivo);
    }
    if !instalacion::es_raiz(carpeta) {
        if let Some(h) = informe
            .hallazgos
            .iter()
            .find(|h| matches!(h.que, Que::NoSePudoCerrar(_)))
        {
            return Err(h.texto());
        }
    }
    for linea in informe.lineas() {
        consola.log(Nivel::Aviso, &linea);
    }
    Ok(())
}

/// ¿Es `destino` ya el mismo contenido (o el mismo fichero) que `origen`? Evita copiar un
/// ejecutable sobre sí mismo (truncaría) y reescribir uno idéntico.
fn ya_esta(origen: &Path, destino: &Path) -> bool {
    if !destino.is_file() {
        return false;
    }
    if let (Ok(a), Ok(b)) = (origen.canonicalize(), destino.canonicalize()) {
        if a == b {
            return true;
        }
    }
    matches!(
        (Huella::de_fichero(origen), Huella::de_fichero(destino)),
        (Ok(a), Ok(b)) if a == b
    )
}

/// Qué hacer con el ejecutable de `bin/`.
#[derive(Debug, PartialEq, Eq)]
enum Colocacion {
    /// Copiar este ejecutable (no hay uno, no arranca o es más viejo).
    Copiar,
    /// Ya es este mismo: no se toca.
    YaEsta,
    /// El instalado declara una versión mayor: no se copia nada.
    Retroceso(Version),
}

/// Decide la [`Colocacion`]. `comprobar` es la comprobación de arranque del intercambio
/// (inyectada: las pruebas no lanzan procesos). Un instalado que no arranca o no declara versión
/// no bloquea: es justo el caso en que hay que sustituirlo.
fn decidir_colocacion(
    origen: &Path,
    destino: &Path,
    semilla: Version,
    comprobar: Comprobacion<'_>,
) -> Colocacion {
    if ya_esta(origen, destino) {
        return Colocacion::YaEsta;
    }
    match comprobar(destino) {
        Some(instalada) if es_retroceso(semilla, instalada) => Colocacion::Retroceso(instalada),
        _ => Colocacion::Copiar,
    }
}

/// ¿Copiar `semilla` sobre `instalada` sería un retroceso? Se lo pregunta al diario del
/// actualizador, dueño de la noción, tomando la instalada como la mayor vista.
fn es_retroceso(semilla: Version, instalada: Version) -> bool {
    let mut diario = Diario::vacio();
    diario.registrar_vista(instalada);
    diario.es_retroceso(semilla)
}

/// Dice por `stderr` por qué no llegó a lanzarse un hijo (la única salida que [`lanzar_visible`]
/// devuelve: lo demás ya lo escribió el hijo en la terminal).
fn decir_causa(r: &Resultado) {
    if !r.stderr.trim().is_empty() {
        eprintln!("{}", r.stderr.trim_end());
    }
}

/// Código de salida de «instalado, falta el modelo» (ver la cabecera del módulo).
pub const SALIDA_SIN_MODELO: i32 = 4;

/// Encadena `engram preparar` desde la raíz nueva. `false` si no terminó: se avisa con la orden de
/// reintento y el llamador lo traduce a [`SALIDA_SIN_MODELO`], no a un fallo de lo instalado.
fn preparar_modelo(bin: &Bin, carpeta: &Path, consola: &mut Consola) -> bool {
    consola.log(
        Nivel::Paso,
        "Preparando la base y el modelo (la primera vez descarga cientos de MB)",
    );
    let exe = bin.ejecutable().to_string_lossy();
    // Con la bandera, `preparar` no repite el bloque «pega estos bloques» ni la validación: el
    // instalador ya cableó el cliente y valida él, una vez, al final de su flujo.
    let r = lanzar_visible(
        &exe,
        ["preparar", BANDERA_DESDE_INSTALADOR],
        Some(carpeta),
        TOPE_PREPARAR,
    );
    decir_causa(&r);
    if !r.exito() {
        consola.log(
            Nivel::Aviso,
            &format!(
                "Engram queda instalado, pero la preparación del modelo no terminó: el motor no \
                 podrá responder hasta entonces. Con red, reanúdala con: \"{exe}\" preparar"
            ),
        );
    }
    r.exito()
}

/// Cómo terminó `instalar --en`, con su tipo: lo que el relevo necesita distinguir y el código de
/// salida no separa (ver [`super::resultado`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instalado {
    /// Hecha (o nada que hacer: simulación, versión mayor ya instalada).
    Hecha,
    /// Instalada, pero falta el modelo ([`SALIDA_SIN_MODELO`]).
    SinModelo,
    /// Instalada, pero quedan `sitios` que siguen arrancando la 4.x trasladada. `sin_modelo`: además
    /// falta el modelo.
    QuedaNode {
        /// Cuántos sitios.
        sitios: u64,
        /// ¿Falta además el modelo?
        sin_modelo: bool,
    },
    /// No terminó: el código del `instalar` relanzado, o 1.
    Fallo(i32),
}

impl Instalado {
    /// El código de salida de `instalar --en` (la tabla de la cabecera): «quedan clientes en la
    /// 4.x» sale con 1, como un paso fallido, porque así lo ve el usuario de `instalar`.
    pub fn codigo(self) -> i32 {
        match self {
            Self::Hecha => 0,
            Self::SinModelo => SALIDA_SIN_MODELO,
            Self::QuedaNode { .. } => 1,
            Self::Fallo(c) => c,
        }
    }
}

/// El desenlace del `instalar` relanzado: su código y el resultado que dejó (si lo dejó). Un 0 es
/// hecha; un no-0 con «quedan clientes en la 4.x» (y sin errores, que el resultado ya descuenta)
/// es [`Instalado::QuedaNode`]; cualquier otro, un fallo con su código.
fn del_hijo(codigo: i32, dejado: Option<Veredicto>) -> Instalado {
    match (codigo, dejado) {
        (0, _) => Instalado::Hecha,
        (_, Some(Veredicto::QuedaNode { sitios })) => Instalado::QuedaNode {
            sitios,
            sin_modelo: false,
        },
        (c, _) => Instalado::Fallo(c),
    }
}

/// Orden `instalar --en <carpeta>` con las banderas del instalador (`opciones`) y `con_modelo` (falso con
/// `--sin-modelo`). Devuelve el código de salida (el del `instalar` relanzado si se aplicó).
pub fn ejecutar(
    carpeta: &Path,
    opciones: &Opciones,
    con_modelo: bool,
    consola: &mut Consola,
) -> i32 {
    instalar(carpeta, opciones, con_modelo, consola).codigo()
}

/// Como [`ejecutar`], con el desenlace tipado (lo usa el relevo).
pub fn instalar(
    carpeta: &Path,
    opciones: &Opciones,
    con_modelo: bool,
    consola: &mut Consola,
) -> Instalado {
    match recorrer(carpeta, opciones, con_modelo, consola) {
        Ok(instalado) => instalado,
        Err(motivo) => {
            eprintln!("\n\u{274C} Error durante la instalación:\n{motivo}");
            Instalado::Fallo(1)
        }
    }
}

fn recorrer(
    carpeta: &Path,
    opciones: &Opciones,
    con_modelo: bool,
    consola: &mut Consola,
) -> Result<Instalado, String> {
    let apply = opciones.aplica();
    // Absoluta antes de nada: el relevo se lanza con otro directorio de trabajo.
    let carpeta = std::path::absolute(carpeta)
        .map_err(|e| format!("ruta no válida {}: {e}", carpeta.display()))?;
    let origen = std::env::current_exe()
        .map_err(|e| format!("no se sabe dónde está este ejecutable: {e}"))?;
    let semilla = Version::del_ejecutable().map_err(|e| e.to_string())?;
    let destino = examinar(&carpeta)?;
    let bin = Bin::de_ejecutable(
        &carpeta
            .join("bin")
            .join(nombre_ejecutable(Plataforma::actual())),
    )
    .map_err(|e| e.to_string())?;
    // Preguntarle la versión es ejecutarlo: si otra cuenta pudo cambiarlo, no se le pregunta.
    let permisos = Ambito::de_la_carpeta(&carpeta).examinar(true);
    let de_fiar = permisos.de_fiar();
    let comprobar: Comprobacion<'_> = if de_fiar { &arranca } else { &|_| None };
    let colocacion = decidir_colocacion(&origen, bin.ejecutable(), semilla, comprobar);
    let faltan = datos_producto::faltantes(&carpeta).len();

    consola.linea(&format!(
        "\n  SUGO Engram — primera instalación{}",
        if apply {
            ""
        } else {
            "  [no se escribe nada sin --apply]"
        }
    ));
    consola.log(Nivel::Info, &format!("Carpeta: {}", carpeta.display()));
    if let Colocacion::Retroceso(instalada) = colocacion {
        // Antes de cualquier escritura: ni marcador, ni datos, ni relevo.
        consola.log(
            Nivel::Aviso,
            &format!(
                "Ya hay instalada una versión más nueva ({instalada}) que este ejecutable \
                 ({semilla}): no se copia nada ni se cambia nada."
            ),
        );
        return Ok(Instalado::Hecha);
    }
    let copiar = colocacion == Colocacion::Copiar;
    if !apply {
        for hallazgo in &permisos.hallazgos {
            consola.log(Nivel::Aviso, &hallazgo.texto());
        }
    }
    if !de_fiar && bin.ejecutable().exists() {
        consola.log(
            Nivel::Aviso,
            "Otra cuenta ha podido cambiar el ejecutable de bin/: no se ejecuta para preguntarle la versión y se sustituye por este.",
        );
    }
    consola.log(
        Nivel::Plan,
        &format!(
            "{} la raíz (bin/, data/ y su marcador)",
            if destino == Destino::Creada {
                "Reutilizar"
            } else {
                "Crear"
            }
        ),
    );
    consola.log(
        Nivel::Plan,
        &if copiar {
            format!("Copiar este ejecutable a {}", bin.ejecutable().display())
        } else {
            "El ejecutable de bin/ ya es este: no se copia".to_string()
        },
    );
    consola.log(
        Nivel::Plan,
        &format!("Escribir {faltan} dato(s) de producto que faltan"),
    );
    if let Some(s) = datos_producto::sustitucion(&carpeta) {
        consola.log(Nivel::Plan, &s.aviso());
    }
    consola.log(
        Nivel::Plan,
        "Continuar con `engram instalar --apply` desde la raíz nueva",
    );
    consola.log(
        Nivel::Plan,
        if con_modelo {
            "Preparar la base y el modelo con `engram preparar`"
        } else {
            "No se prepara el modelo (--sin-modelo)"
        },
    );
    if !apply {
        consola.log(Nivel::Info, "Añade --apply para hacerlo.");
        return Ok(Instalado::Hecha);
    }

    cerrar_carpeta(&carpeta, consola)?;
    // Con la carpeta abierta, el ejecutable de bin/ pudo cambiar entre la comparación y el cierre.
    let copiar = copiar || !de_fiar && !ya_esta(&origen, bin.ejecutable());
    // El marcador va PRIMERO (ver la cabecera): `marcar` crea la raíz y `data/`, y crear antes
    // `bin/` dejaba una carpeta con contenido pero sin marca, que un corte a mitad convertía en
    // «ajena» para la propia orden que debía retomarla (M8b-12).
    instalacion::marcar(&carpeta)
        .map_err(|e| format!("no se pudo marcar la raíz {}: {e}", carpeta.display()))?;
    carpeta_privada::crear(bin.carpeta())
        .map_err(|e| format!("no se pudo crear {}: {e}", bin.carpeta().display()))?;
    {
        // El cerrojo es el de la actualización: una `engram actualizar` concurrente sobre esta
        // misma raíz no debe pisar la colocación.
        let testigo =
            cerrojo::tomar(&crate::rutas::datos_de(&carpeta)).map_err(|e| e.to_string())?;
        if copiar {
            preparar(&testigo, &bin, &origen, semilla).map_err(|e| e.to_string())?;
            colocar_desechando(&testigo, &bin, semilla).map_err(|e| e.to_string())?;
            consola.log(Nivel::Exito, "Ejecutable colocado");
        }
        let creadas = datos_producto::materializar(&carpeta).map_err(|e| e.to_string())?;
        consola.log(
            Nivel::Exito,
            &format!(
                "{} dato(s) de producto escritos",
                creadas.creados.len() + usize::from(creadas.sustituido.is_some())
            ),
        );
    }

    // El relevo: el `instalar` normal, con el ejecutable colocado y sin el lanzador intermedio.
    // Corre con `cwd` en la carpeta de datos (ahí escribe); el directorio desde el que se lanzó
    // viaja aparte para que la detección de cliente siga viendo el proyecto del usuario.
    let origen = std::env::current_dir().map(|d| d.to_string_lossy().into_owned());
    let con_origen = origen
        .into_iter()
        .flat_map(|o| [OPCION_DESDE.to_string(), o]);
    // Uno de otra pasada no puede hacerse pasar por el de esta.
    resultado::borrar(&carpeta);
    let r = lanzar_visible(
        &bin.ejecutable().to_string_lossy(),
        std::iter::once("instalar".to_string())
            .chain(opciones.para_el_relevo())
            .chain(copiar.then(|| OPCION_RECIEN_COLOCADO.to_string()))
            .chain(con_origen),
        Some(&carpeta),
        TOPE_INSTALAR,
    );
    decir_causa(&r);
    let codigo = match r.desenlace {
        Desenlace::Termino(Some(c)) => c,
        Desenlace::Termino(None)
        | Desenlace::NoEncontrado
        | Desenlace::Vencio
        | Desenlace::Fallo => 1,
    };
    // «Quedan clientes en la 4.x» comparte el 1 con un paso fallido: lo separa el resultado que deja
    // el hijo, con su tipo. Lo instalado sirve en los dos primeros casos, así que se prepara el modelo.
    let dejado = resultado::leer(&carpeta).map(|r| r.veredicto);
    resultado::borrar(&carpeta);
    let instalado = del_hijo(codigo, dejado);
    if matches!(instalado, Instalado::Fallo(_)) {
        return Ok(instalado);
    }
    if con_modelo && !preparar_modelo(&bin, &carpeta, consola) {
        return Ok(match instalado {
            Instalado::QuedaNode { sitios, .. } => Instalado::QuedaNode {
                sitios,
                sin_modelo: true,
            },
            _ => Instalado::SinModelo,
        });
    }
    Ok(instalado)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::path::PathBuf;

    /// «Quedan clientes en la 4.x» se separa de un fallo por el resultado del hijo, no por el
    /// código (los dos salen con 1); y el código de `instalar --en` no cambia por ello.
    #[test]
    fn el_desenlace_del_hijo_separa_quedan_clientes_de_un_fallo() {
        let queda = Some(Veredicto::QuedaNode { sitios: 2 });
        assert_eq!(del_hijo(0, None), Instalado::Hecha);
        assert_eq!(
            del_hijo(1, queda),
            Instalado::QuedaNode {
                sitios: 2,
                sin_modelo: false
            }
        );
        assert_eq!(
            del_hijo(1, Some(Veredicto::ConErrores)),
            Instalado::Fallo(1)
        );
        assert_eq!(del_hijo(1, None), Instalado::Fallo(1));
        assert_eq!(del_hijo(7, Some(Veredicto::Hecha)), Instalado::Fallo(7));
        assert_eq!(del_hijo(1, queda).codigo(), 1);
        assert_eq!(Instalado::SinModelo.codigo(), SALIDA_SIN_MODELO);
    }

    #[test]
    fn el_retroceso_es_el_del_diario() {
        let (vieja, nueva) = (Version::nueva(4, 22, 0), Version::nueva(4, 22, 1));
        assert!(es_retroceso(vieja, nueva));
        assert!(
            !es_retroceso(nueva, nueva),
            "igual es reintento, no retroceso"
        );
        assert!(!es_retroceso(nueva, vieja));
    }

    #[test]
    fn la_colocacion_solo_se_niega_ante_una_instalada_mayor() {
        let d = carpeta("colocacion");
        std::fs::create_dir_all(&d).unwrap();
        let (origen, destino) = (d.join("origen"), d.join("destino"));
        std::fs::write(&origen, b"semilla").unwrap();
        let semilla = Version::nueva(5, 0, 0);
        let con = |instalada: Option<Version>| {
            decidir_colocacion(&origen, &destino, semilla, &move |_: &Path| instalada)
        };
        // Sin nada instalado, o instalado que no arranca: se copia.
        assert_eq!(con(None), Colocacion::Copiar);
        std::fs::write(&destino, b"otra cosa").unwrap();
        assert_eq!(con(None), Colocacion::Copiar);
        // Más vieja o igual en versión (pero distinto contenido): se copia.
        assert_eq!(con(Some(Version::nueva(4, 9, 9))), Colocacion::Copiar);
        assert_eq!(con(Some(semilla)), Colocacion::Copiar);
        // Más nueva: retroceso.
        let mayor = Version::nueva(5, 0, 1);
        assert_eq!(con(Some(mayor)), Colocacion::Retroceso(mayor));
        // Idéntico: nada que hacer, aunque la comprobación dijera otra cosa.
        std::fs::write(&destino, b"semilla").unwrap();
        assert_eq!(con(Some(mayor)), Colocacion::YaEsta);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-primera-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn examinar_acepta_nueva_vacia_y_creada_y_rechaza_lo_ajeno() {
        let d = carpeta("examinar");
        assert_eq!(examinar(&d), Ok(Destino::Nueva));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(examinar(&d), Ok(Destino::Vacia));
        std::fs::write(d.join("ajeno.txt"), b"x").unwrap();
        assert!(examinar(&d).unwrap_err().contains("no está vacía"));
        instalacion::marcar(&d).unwrap();
        assert_eq!(examinar(&d), Ok(Destino::Creada));
        std::fs::write(
            d.join("package.json"),
            format!("{{\"name\":\"{}\"}}", crate::rutas::NOMBRE_PAQUETE),
        )
        .unwrap();
        assert!(examinar(&d).unwrap_err().contains("clon"));
        let fichero = d.join("ajeno.txt");
        assert!(examinar(&fichero)
            .unwrap_err()
            .contains("no es una carpeta"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
