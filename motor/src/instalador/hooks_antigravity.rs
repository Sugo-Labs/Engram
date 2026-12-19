//! Hooks globales de Antigravity (`~/.gemini/config/hooks.json`, carril PUSH).
//!
//! UNA config compartida por las TRES superficies del producto (CLI, app de escritorio e
//! IDE/extensión: mismo backend `agy`), así que cablear aquí las cubre todas. Cuatro eventos,
//! gemelos de los de Claude Code: `SessionStart` (arranque persistente), `PreInvocation` (bloque de
//! turno), `PostToolUse` (marca tras una herramienta que consume el `PreInvocation` siguiente) y
//! `Stop` (cierre de turno). `PostInvocation` NO se cablea a propósito: dispararía por CADA
//! llamada al modelo y el recordatorio de cierre se convertiría en un pulso por invocación.
//!
//! IDEMPOTENTE POR CONSTRUCCIÓN: se REEMPLAZA el bloque `engram-bootloader` entero en vez de
//! anexar a sus arrays, así que reinstalar no duplica entradas ni deja un handler apuntando a un
//! binario retirado. Los bloques de OTROS plugins se conservan intactos: el host fusiona los hooks
//! de nombres distintos y los ejecuta en secuencia.
//!
//! La lista de eventos vive aquí porque `src/antigravity.js` (su casa en Node) aún no está
//! portado; cuando lo esté, [`HOOKS_ANTIGRAVITY`] se mueve con él (la comparte `health`).
//!
//! Diferencia deliberada con Node (R-27): un `hooks.json` ilegible se sustituía EN SILENCIO por un
//! objeto nuevo; aquí detiene la acción con un error y queda intacto.
//!
//! Puerta pública: [`HOOKS_ANTIGRAVITY`], [`CLAVE_BLOQUE`], [`bloque_bootloader`],
//! [`estado_de`], [`EstadoHook`], [`ruta_admite_cableado`], [`bin_para_antigravity`],
//! [`BinAntigravity`], [`planificar`],
//! [`aplicar`], [`planificar_retirada`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::ordenes_propias::{
    es_orden_de_la_instalacion, orden_de_script, reconocer_hook_propio, Forma,
};
use super::respaldo::{
    aplicar_retirada_json, calcular_retirada, escribir_json_con_formato, examinar_json,
    leer_objeto_json, Calculo, Examen,
};
use crate::compat_js::es_espacio_js;
use crate::json::{Objeto, Valor};
use crate::tuberia::Plataforma;
use std::path::Path;

/// Un evento cableado en Antigravity.
pub struct HookAntigravity {
    /// Evento del contrato del host.
    pub evento: &'static str,
    /// Guion de Node que ocupaba ese lugar (la tabla decide si hoy lo atiende el ejecutable).
    pub guion: &'static str,
    /// Timeout (s) del host: SIEMPRE mayor que el que se impone el propio adaptador, para que
    /// quien emita la respuesta seamos nosotros y no un proceso muerto a media frase.
    pub timeout: u32,
    /// Los eventos de herramienta exigen la estructura AGRUPADA `[{matcher, hooks: [handler]}]`;
    /// el resto, la plana (lista de handlers). Una forma equivocada no se ejecuta.
    pub matcher: Option<&'static str>,
}

/// Eventos cableados en Antigravity.
pub const HOOKS_ANTIGRAVITY: [HookAntigravity; 4] = [
    HookAntigravity {
        evento: "SessionStart",
        guion: "hook-antigravity-session.js",
        timeout: 8,
        matcher: None,
    },
    HookAntigravity {
        evento: "PreInvocation",
        guion: "hook-antigravity-pre.js",
        timeout: 8,
        matcher: None,
    },
    HookAntigravity {
        evento: "PostToolUse",
        guion: "hook-antigravity-tool.js",
        timeout: 5,
        matcher: Some("*"),
    },
    HookAntigravity {
        evento: "Stop",
        guion: "hook-antigravity-stop.js",
        timeout: 6,
        matcher: None,
    },
];

/// Timeout (s) que el instalador cablea para un evento de Antigravity; los hooks derivan de él su
/// tope propio (ver `hooks::rele::tope_bajo_el_host`). Un evento fuera de la tabla toma los 8 s
/// de los más lentos: es un fallo de quien llama, no algo que deba cortar antes de tiempo.
pub fn timeout_antigravity(evento: &str) -> u32 {
    HOOKS_ANTIGRAVITY
        .iter()
        .find(|h| h.evento == evento)
        .map_or(8, |h| h.timeout)
}

/// ¿Admite el host de Antigravity esta ruta en un comando? No: tokeniza por espacios y pasa las
/// comillas literales al programa, así que una ruta con espacios parte el ejecutable en dos.
/// Dueño ÚNICO de la regla: el que escribe el bloque (para avisar) y el que lo verifica
/// ([`estado_de`]) se la preguntan aquí.
pub fn ruta_admite_cableado(ruta: &str) -> bool {
    !ruta.chars().any(es_espacio_js)
}

/// La carpeta `bin/` de la instalación TAL COMO se le da a Antigravity en la orden de un hook.
///
/// Dueño ÚNICO de esa decisión: quien escribe el bloque y quien lo reconoce al retirarlo se la
/// piden aquí, nadie recalcula la ruta corta. Causa raíz que resuelve: el host parte la orden por
/// espacios y no admite comillas, y la carpeta por defecto de un usuario de Windows con espacios en
/// su nombre los lleva, así que se quedaba sin avisos en Antigravity. En Windows, con espacios, se
/// pide al sistema el nombre corto 8.3: designa la misma carpeta sin espacios. Si el volumen no
/// genera nombres cortos, la llamada falla o la corta aún lleva espacios, se queda la larga y el
/// llamador avisa como siempre. Fuera de Windows no existe la ruta corta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinAntigravity {
    /// Carpeta `bin/` en el estilo de la plataforma (con `\` en Windows).
    pub carpeta: String,
    /// `true` si es el nombre corto 8.3 y no la ruta de la instalación.
    pub es_corta: bool,
}

/// La carpeta `bin/` para los hooks de Antigravity; ver [`BinAntigravity`].
pub fn bin_para_antigravity(entorno: &Entorno) -> BinAntigravity {
    let larga = entorno.bin();
    if entorno.plataforma == Plataforma::Windows && !ruta_admite_cableado(&larga) {
        // La corta solo vale si de verdad es otra ruta y ya no lleva espacios: el sistema puede
        // devolver la misma (volumen sin nombres 8.3) y entonces no se ha ganado nada.
        if let Some(corta) =
            (entorno.nombre_corto)(&larga).filter(|c| *c != larga && ruta_admite_cableado(c))
        {
            return BinAntigravity {
                carpeta: corta,
                es_corta: true,
            };
        }
    }
    BinAntigravity {
        carpeta: larga,
        es_corta: false,
    }
}

/// Ejecutable de la instalación con las barras que escribe el host (`/`, también en Windows).
fn ejecutable_en(entorno: &Entorno, bin: &BinAntigravity) -> String {
    entorno
        .unir(&[&bin.carpeta, entorno.nombre_ejecutable()])
        .replace('\\', "/")
}

/// La frase llana que dice que se usa la ruta corta y por qué (para el plan y para el aviso al
/// aplicar). Un solo dueño del texto: plan y ejecución no pueden contar cosas distintas.
fn frase_ruta_corta(ejecutable_corto: &str) -> String {
    format!(
        "uso la ruta corta «{ejecutable_corto}» porque Antigravity no admite espacios en la ruta"
    )
}

/// Construye el bloque `engram-bootloader`. Devuelve también los avisos al componerlo (una ruta con
/// espacios no es cableable en Antigravity; sale UN aviso, no uno por hook).
///
/// Las rutas llevan `/` incluso en Windows y SIN comillas (FIX 17-09-2026): el host tokeniza el
/// comando por su cuenta y pasa las comillas literales al programa, así que `node "C:/x/hook.js"`
/// acababa en «Cannot find module» y los hooks morían con código 1 en cada turno. Una instalación
/// en una ruta con espacios se cablea con su nombre corto 8.3 si existe ([`bin_para_antigravity`]);
/// si no, queda avisada y NO cableada. El bloque se escribe igualmente (el instalador de Node lo
/// hace y se compara byte a byte con él); quien lo verifica ([`estado_de`]) lo da por NO cableado
/// y dice por qué.
pub fn bloque_bootloader(entorno: &Entorno) -> (Valor, Vec<String>) {
    bloque_con(entorno, &bin_para_antigravity(entorno))
}

/// [`bloque_bootloader`] con la carpeta ya resuelta: quien además tiene que contarla
/// ([`aplicar`]) la pide una sola vez.
fn bloque_con(entorno: &Entorno, bin: &BinAntigravity) -> (Valor, Vec<String>) {
    let mut bloque = Objeto::new();
    let mut avisos = Vec::new();
    // Los cuatro hooks lanzan el MISMO ejecutable, así que la ruta con espacios es UN problema y se
    // avisa una vez, citando ese ejecutable. Antes se avisaba por hook (cuatro veces) y con el
    // guion de Node de la 4.x, que en la 5.0 ya no existe.
    let ejecutable = ejecutable_en(entorno, bin);
    if !ruta_admite_cableado(&ejecutable) {
        avisos.push(format!(
            "Antigravity: el ejecutable «{ejecutable}» está en una ruta con espacios y el host no acepta comillas en el comando; mueve la instalación a una ruta sin espacios para cablear los hooks."
        ));
    }
    for h in &HOOKS_ANTIGRAVITY {
        let mut handler = Objeto::new();
        handler.insertar("type", Valor::Texto("command".into()));
        handler.insertar(
            "command",
            Valor::Texto(orden_de_script(
                entorno.plataforma,
                &bin.carpeta,
                h.guion,
                true,
            )),
        );
        handler.insertar("timeout", Valor::Numero(f64::from(h.timeout)));
        let handler = Valor::Objeto(handler);
        let entrada = match h.matcher {
            None => Valor::Lista(vec![handler]),
            Some(m) => {
                let mut grupo = Objeto::new();
                grupo.insertar("matcher", Valor::Texto(m.into()));
                grupo.insertar("hooks", Valor::Lista(vec![handler]));
                Valor::Lista(vec![Valor::Objeto(grupo)])
            }
        };
        bloque.insertar(h.evento, entrada);
    }
    (Valor::Objeto(bloque), avisos)
}

/// Clave del bloque de Engram en `hooks.json`.
pub const CLAVE_BLOQUE: &str = "engram-bootloader";

/// Handlers de un evento tal como los lee el host: la lista plana o, en los eventos de
/// herramienta, los `hooks` de cada grupo. Lo que no tiene la forma del evento no cuenta.
fn handlers_de<'a>(bloque: Option<&'a Valor>, hook: &HookAntigravity) -> Vec<&'a Valor> {
    let entradas = bloque
        .and_then(|b| b.campo(hook.evento))
        .and_then(Valor::como_lista)
        .unwrap_or_default();
    match hook.matcher {
        None => entradas.iter().collect(),
        Some(_) => entradas
            .iter()
            .flat_map(|g| {
                g.campo("hooks")
                    .and_then(Valor::como_lista)
                    .unwrap_or_default()
            })
            .collect(),
    }
}

/// Estado de un hook de Antigravity en el bloque `engram-bootloader`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoHook {
    /// El host puede ejecutarlo.
    Cableado,
    /// No hay handler propio con la forma del evento.
    Ausente,
    /// Hay handler propio pero su ejecutable está en una ruta con espacios: el host lo parte en
    /// dos y falla en cada evento. Escrito así por una instalación anterior (o por Node).
    RutaConEspacios,
}

/// Estado de `hook` en el bloque (`hookAntigravityCableado`, ampliado). Se lee con la forma que
/// ESCRIBE [`bloque_bootloader`]: un handler con la forma equivocada no lo ejecuta el host, así
/// que cuenta como no cableado. Vive junto al escritor para que lector y escritor no puedan
/// divergir (el antipatrón que dejó a `health` auditando dos eventos de cuatro hasta 4.19).
///
/// Divergencia D-367: Node daba por cableado un handler cuyo ejecutable no admite el host (ruta
/// con espacios, sin comillas); el comando real no se puede lanzar, así que aquí no cuenta.
pub fn estado_de(bloque: Option<&Valor>, hook: &HookAntigravity) -> EstadoHook {
    let mut estado = EstadoHook::Ausente;
    for h in handlers_de(bloque, hook) {
        let Some(orden) = h.campo("command").and_then(Valor::como_texto) else {
            continue;
        };
        let Some(propio) = reconocer_hook_propio(orden) else {
            continue;
        };
        if propio.guion.as_deref() != Some(hook.guion) {
            continue;
        }
        // El programa es lo anterior a ` hook <evento>`; la forma vieja de Node (`node <guion>`)
        // lleva un espacio de por sí y no se juzga aquí (la migración la sustituye).
        let programa = orden.rfind(" hook ").map(|i| &orden[..i]);
        match (propio.forma, programa) {
            (Forma::Ejecutable, Some(p)) if !ruta_admite_cableado(p) => {
                estado = EstadoHook::RutaConEspacios;
            }
            _ => return EstadoHook::Cableado,
        }
    }
    estado
}

/// Ruta del `hooks.json` de Antigravity: único dueño (plan, retirada y rastro de Node).
pub(super) fn ruta_hooks(entorno: &Entorno) -> String {
    ruta_hooks_en(entorno.plataforma, &entorno.home)
}

/// [`ruta_hooks`] sin entorno (el inventario de rastros de Node trabaja con su alcance).
pub(super) fn ruta_hooks_en(plataforma: crate::tuberia::Plataforma, home: &str) -> String {
    super::estilo_ruta::unir(plataforma, &[home, ".gemini", "config", "hooks.json"])
}

/// Planifica la acción del `hooks.json` de Antigravity.
pub fn planificar(entorno: &Entorno) -> Accion {
    let ruta = ruta_hooks(entorno);
    let mut descripcion = "cablear SessionStart (arranque), PreInvocation (memoria por turno), PostToolUse (marca tras una tool) y Stop (cierre de turno) de Engram".to_string();
    // Solo se sabe en el plan si la carpeta ya existe (reinstalación); en la primera instalación lo
    // dice `aplicar` cuando el ejecutable ya está copiado.
    let bin = bin_para_antigravity(entorno);
    if bin.es_corta {
        descripcion.push_str(&format!(
            "; {}",
            frase_ruta_corta(&ejecutable_en(entorno, &bin))
        ));
    }
    Accion {
        titulo: "Hooks de Antigravity (~/.gemini/config/hooks.json · carril PUSH)".to_string(),
        tipo: if Path::new(&ruta).exists() {
            Tipo::Fusionar
        } else {
            Tipo::Crear
        },
        descripcion,
        efecto: Efecto::HooksAntigravity { ruta: ruta.clone() },
        ruta,
    }
}

/// Aplica la acción: sustituye el bloque `engram-bootloader` y deja el resto del fichero tal cual.
/// Si el bloque ya existía conserva su posición; si no, queda al final.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let (mut config, formato) = leer_objeto_json(cx, ruta)?;
    let bin = bin_para_antigravity(cx.entorno);
    if bin.es_corta {
        cx.consola.log(
            Nivel::Info,
            &format!(
                "Antigravity: {}",
                frase_ruta_corta(&ejecutable_en(cx.entorno, &bin))
            ),
        );
    }
    let (bloque, avisos) = bloque_con(cx.entorno, &bin);
    for a in &avisos {
        cx.consola.log(Nivel::Aviso, a);
    }
    config.insertar(CLAVE_BLOQUE, bloque);
    escribir_json_con_formato(cx.entorno, ruta, &Valor::Objeto(config), formato)
}

/// Recoge todas las órdenes (`command`) de un valor, a cualquier profundidad.
pub(super) fn recoger_ordenes<'a>(valor: &'a Valor, salida: &mut Vec<&'a str>) {
    match valor {
        Valor::Objeto(o) => {
            for (clave, v) in o.iter() {
                match (clave, v.como_texto()) {
                    ("command", Some(orden)) => salida.push(orden),
                    _ => recoger_ordenes(v, salida),
                }
            }
        }
        Valor::Lista(l) => l.iter().for_each(|v| recoger_ordenes(v, salida)),
        _ => {}
    }
}

/// Qué hay bajo `engram-bootloader`, respecto a ESTA instalación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bloque {
    /// No hay bloque.
    Ausente,
    /// Todas sus órdenes son nuestras y apuntan a esta instalación: el instalador lo reemplaza
    /// entero en cada pasada, así que es suyo por completo y se retira entero.
    Nuestro,
    /// Lleva nuestro nombre pero alguna orden no es de esta instalación (otra carpeta, una
    /// edición): no se puede atribuir y no se toca.
    Otro,
}

/// Las carpetas `bin/` con las que esta instalación pudo escribir su bloque: la suya y, si Antigravity
/// recibió el nombre corto ([`bin_para_antigravity`]), esa. Sin la segunda, un bloque escrito con la
/// ruta corta se tomaba por ajeno y ni se retiraba al desinstalar ni se reconocía como propio.
fn carpetas_propias(entorno: &Entorno) -> Vec<String> {
    let mut carpetas = vec![entorno.bin()];
    let bin = bin_para_antigravity(entorno);
    if bin.es_corta {
        carpetas.push(bin.carpeta);
    }
    carpetas
}

/// Clasifica el bloque `engram-bootloader` de un `hooks.json` ya leído; `carpetas` son las `bin/`
/// que valen como «de esta instalación» ([`carpetas_propias`]).
fn clasificar_bloque(config: &Objeto, carpetas: &[String]) -> Bloque {
    let Some(bloque) = config.obtener(CLAVE_BLOQUE).filter(|b| !b.es_nulo()) else {
        return Bloque::Ausente;
    };
    let mut ordenes = Vec::new();
    recoger_ordenes(bloque, &mut ordenes);
    if !ordenes.is_empty()
        && ordenes
            .iter()
            .all(|o| carpetas.iter().any(|c| es_orden_de_la_instalacion(o, c)))
    {
        Bloque::Nuestro
    } else {
        Bloque::Otro
    }
}

/// Quita el bloque `engram-bootloader` si es de esta instalación. `true` si lo quitó.
fn retirar_bloque_bootloader(config: &mut Objeto, carpetas: &[String]) -> bool {
    let es_nuestro = clasificar_bloque(config, carpetas) == Bloque::Nuestro;
    if es_nuestro {
        config.eliminar(CLAVE_BLOQUE);
    }
    es_nuestro
}

const TITULO_RETIRADA: &str = "Hooks de Antigravity (~/.gemini/config/hooks.json)";

/// Planifica la retirada del bloque de hooks de Antigravity (inverso de [`planificar`]): lo de
/// otros plugins del mismo fichero se conserva.
pub fn planificar_retirada(entorno: &Entorno) -> Vec<Accion> {
    let ruta = ruta_hooks(entorno);
    let bin = entorno.bin();
    let carpetas = carpetas_propias(entorno);
    let calculo = calcular_retirada(&ruta, &bin, |o| Ok(retirar_bloque_bootloader(o, &carpetas)));
    let mut acciones = Vec::new();
    if calculo == Calculo::Nada {
        let otro = matches!(examinar_json(&ruta), Ok(Examen::Objeto(o, _))
            if clasificar_bloque(&o, &carpetas) == Bloque::Otro);
        if otro {
            acciones.push(Accion::manual(
                TITULO_RETIRADA,
                &ruta,
                "el bloque «engram-bootloader» no es solo de esta instalación (otra carpeta o editado): no se toca",
            ));
        }
    }
    acciones.extend(Accion::de_retirada(
        TITULO_RETIRADA,
        &ruta,
        "quitar el bloque «engram-bootloader»; los bloques de otros plugins no se tocan (copia previa a .bak-<fecha>)",
        calculo,
        Efecto::RetirarHooksAntigravity { ruta: ruta.clone() },
    ));
    acciones
}

/// Aplica la retirada del bloque de hooks de Antigravity.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar_retirada(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let carpetas = carpetas_propias(cx.entorno);
    aplicar_retirada_json(cx, ruta, |o| Ok(retirar_bloque_bootloader(o, &carpetas)))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma;

    fn entorno_de_prueba() -> Entorno {
        Entorno {
            plataforma: Plataforma::Windows,
            home: "C:\\h".into(),
            cwd: "C:\\w".into(),
            cwd_origen: "C:\\w".into(),
            raiz: "C:\\Engram".into(),
            variables: Default::default(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "1".into(),
        }
    }

    /// Un ejecutable en ruta con espacios queda escrito pero NO cableado: el host lo partiría en dos.
    #[test]
    fn la_ruta_con_espacios_no_cuenta_como_cableada() {
        let mut e = entorno_de_prueba();
        e.raiz = "C:\\Engram con espacios".into();
        let (bloque, avisos) = bloque_bootloader(&e);
        // Causa raíz: el aviso salía una vez por hook (cuatro) y citaba el guion de Node de la 4.x,
        // que en la 5.0 no existe. Es UN problema (el ejecutable) y se dice una vez, con su ruta.
        assert_eq!(avisos.len(), 1, "{avisos:?}");
        assert!(
            avisos[0].contains("C:/Engram con espacios/bin/engram.exe"),
            "{avisos:?}"
        );
        assert!(!avisos[0].contains(".js"), "{avisos:?}");
        for h in &HOOKS_ANTIGRAVITY {
            assert_eq!(estado_de(Some(&bloque), h), EstadoHook::RutaConEspacios);
            assert_eq!(estado_de(None, h), EstadoHook::Ausente);
        }
        // La ruta sin espacios sigue cableada.
        let (bueno, avisos) = bloque_bootloader(&entorno_de_prueba());
        assert!(avisos.is_empty());
        assert!(HOOKS_ANTIGRAVITY
            .iter()
            .all(|h| estado_de(Some(&bueno), h) == EstadoHook::Cableado));
    }

    const BIN_CON_ESPACIOS: &str = r"C:\Engram con espacios\bin";

    /// Entorno de Windows con la instalación bajo una carpeta con espacios y un sistema de nombres
    /// cortos de mentira: `corta` es lo que devuelve para su carpeta `bin/` (`None` = el volumen no
    /// genera nombres 8.3).
    fn entorno_con_espacios(corta: Option<&'static str>) -> Entorno {
        let mut e = entorno_de_prueba();
        e.raiz = r"C:\Engram con espacios".into();
        e.nombre_corto = Box::new(move |ruta| {
            (ruta == BIN_CON_ESPACIOS)
                .then_some(corta)
                .flatten()
                .map(str::to_string)
        });
        e
    }

    fn orden_del_evento(bloque: &Valor, hook: &HookAntigravity) -> String {
        handlers_de(Some(bloque), hook)
            .first()
            .and_then(|h| h.campo("command"))
            .and_then(Valor::como_texto)
            .unwrap_or_default()
            .to_string()
    }

    /// Causa raíz: el host de Antigravity parte la orden por espacios, así que con la carpeta por
    /// defecto de un usuario de Windows con espacios en el nombre no se cableaba nada. Con el nombre
    /// corto 8.3 la orden no lleva espacios y designa el mismo ejecutable: se cablea con él, sin
    /// aviso de «no cableable», y la segunda pasada escribe exactamente lo mismo.
    #[test]
    fn la_ruta_con_espacios_se_cablea_con_su_nombre_corto_si_existe() {
        let e = entorno_con_espacios(Some(r"C:\ENGRAM~1\bin"));
        let (bloque, avisos) = bloque_bootloader(&e);
        assert!(avisos.is_empty(), "{avisos:?}");
        for h in &HOOKS_ANTIGRAVITY {
            assert_eq!(
                estado_de(Some(&bloque), h),
                EstadoHook::Cableado,
                "{}",
                h.evento
            );
            let orden = orden_del_evento(&bloque, h);
            assert!(
                orden.starts_with("C:/ENGRAM~1/bin/engram.exe hook antigravity-"),
                "{orden}"
            );
        }
        let (segunda, _) = bloque_bootloader(&e);
        assert_eq!(format!("{bloque:?}"), format!("{segunda:?}"));
    }

    /// Sin nombre corto (volumen sin 8.3, fallo de la llamada) o con una «corta» que aún lleva
    /// espacios, se queda el comportamiento de siempre: UN aviso y la ruta larga sin cablear.
    #[test]
    fn sin_nombre_corto_utilizable_queda_el_aviso_de_siempre() {
        for corta in [None, Some(r"C:\ENGRAM X\bin")] {
            let (bloque, avisos) = bloque_bootloader(&entorno_con_espacios(corta));
            assert_eq!(avisos.len(), 1, "{corta:?} {avisos:?}");
            assert!(
                avisos[0].contains("C:/Engram con espacios/bin/engram.exe"),
                "{avisos:?}"
            );
            assert!(HOOKS_ANTIGRAVITY
                .iter()
                .all(|h| estado_de(Some(&bloque), h) == EstadoHook::RutaConEspacios));
        }
    }

    /// El bloque escrito con la ruta corta es nuestro para quien retira (desinstalar, relevo): la
    /// orden no nombra la carpeta larga de la instalación, y sin reconocer la corta se tomaba por
    /// ajeno y quedaba cableado a un ejecutable ya retirado.
    #[test]
    fn el_bloque_con_ruta_corta_se_reconoce_y_se_retira() {
        let e = entorno_con_espacios(Some(r"C:\ENGRAM~1\bin"));
        let (Valor::Objeto(bloque), _) = bloque_bootloader(&e) else {
            panic!("el bloque siempre es un objeto");
        };
        let mut config = Objeto::new();
        config.insertar(CLAVE_BLOQUE, Valor::Objeto(bloque));
        let carpetas = carpetas_propias(&e);
        assert_eq!(clasificar_bloque(&config, &carpetas), Bloque::Nuestro);
        // Con solo la carpeta larga (sin la corta) no se reconocería: es lo que arregla la lista.
        assert_eq!(clasificar_bloque(&config, &[e.bin()]), Bloque::Otro);
        assert!(retirar_bloque_bootloader(&mut config, &carpetas));
        assert!(config.obtener(CLAVE_BLOQUE).is_none());
    }

    /// Una ruta sin espacios no consulta ni usa el nombre corto, aunque el sistema tuviera uno.
    #[test]
    fn una_ruta_sin_espacios_no_cambia() {
        let mut e = entorno_de_prueba();
        e.nombre_corto = Box::new(|_| Some(r"C:\OTRA\bin".to_string()));
        let (bloque, avisos) = bloque_bootloader(&e);
        assert!(avisos.is_empty());
        for h in &HOOKS_ANTIGRAVITY {
            assert!(
                orden_del_evento(&bloque, h).starts_with("C:/Engram/bin/engram.exe hook "),
                "{}",
                h.evento
            );
        }
    }

    /// Los cuatro adaptadores se cablean con la orden del ejecutable (barras y sin comillas) y el
    /// lector los reconoce; la forma Node de cada uno cuenta como pendiente de migrar. El bloque se
    /// sustituye entero al reinstalar, así que no puede quedar una orden vieja al lado de la nueva.
    #[test]
    fn los_cuatro_adaptadores_van_al_ejecutable_y_la_forma_node_se_sustituye() {
        let e = entorno_de_prueba();
        let (bloque, _) = bloque_bootloader(&e);
        for h in &HOOKS_ANTIGRAVITY {
            assert_eq!(
                estado_de(Some(&bloque), h),
                EstadoHook::Cableado,
                "{}",
                h.evento
            );
            let orden = orden_de_script(e.plataforma, &e.bin(), h.guion, true);
            assert!(orden.contains("engram.exe hook antigravity-"), "{orden}");
            assert!(!orden.starts_with("node "), "{orden}");
            let vieja = format!("node C:/Engram/bin/{}", h.guion);
            assert!(crate::instalador::ordenes_propias::es_orden_pendiente(
                &vieja
            ));
        }
    }
}

#[cfg(test)]
mod pruebas_retirada {
    use super::*;
    use crate::json::leer;

    fn carpetas(bin: &str) -> Vec<String> {
        vec![bin.to_string()]
    }

    fn config(bloque: &str) -> Objeto {
        match leer(&format!(
            r#"{{"otro":{{"Stop":[]}},"engram-bootloader":{bloque}}}"#
        ))
        .unwrap()
        {
            Valor::Objeto(o) => o,
            otro => panic!("no es un objeto: {otro:?}"),
        }
    }

    /// El bloque entero es nuestro solo si TODAS sus órdenes son de esta instalación; uno mezclado
    /// o apuntando a otra carpeta no se atribuye y no se toca.
    #[test]
    fn el_bloque_se_retira_solo_si_es_enteramente_de_esta_instalacion() {
        let nuestro = r#"{"Stop":[{"type":"command","command":"/r/bin/engram.exe hook antigravity-stop"}],
            "PostToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"/r/bin/engram.exe hook antigravity-tool"}]}]}"#;
        let mut c = config(nuestro);
        assert_eq!(clasificar_bloque(&c, &carpetas("/r/bin")), Bloque::Nuestro);
        assert!(retirar_bloque_bootloader(&mut c, &carpetas("/r/bin")));
        assert!(c.obtener(CLAVE_BLOQUE).is_none() && c.obtener("otro").is_some());
        for otro in [
            r#"{"Stop":[{"type":"command","command":"/otra/bin/engram.exe hook antigravity-stop"}]}"#,
            r#"{"Stop":[{"type":"command","command":"/r/bin/engram.exe hook antigravity-stop"},{"type":"command","command":"mio.sh"}]}"#,
            r#"{}"#,
        ] {
            let mut c = config(otro);
            assert_eq!(
                clasificar_bloque(&c, &carpetas("/r/bin")),
                Bloque::Otro,
                "{otro}"
            );
            assert!(!retirar_bloque_bootloader(&mut c, &carpetas("/r/bin")));
        }
        assert_eq!(
            clasificar_bloque(
                &match leer(r#"{"otro":1}"#).unwrap() {
                    Valor::Objeto(o) => o,
                    _ => Objeto::new(),
                },
                &carpetas("/r/bin")
            ),
            Bloque::Ausente
        );
    }
}
