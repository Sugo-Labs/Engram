//! Servicio de la configuración del `.env`: leer el estado real de cada variable y escribirla
//! (porte de `src/env-service.js`).
//!
//! Capa de dominio entre el catálogo (fuente única de QUÉ existe) y los TRANSPORTES que enseñan
//! y editan la configuración (REST del panel, IPC de la extensión). Causa raíz de que sea un
//! servicio aparte (2026-08-04): la lógica vivía dentro del servidor REST, que es opt-in, y la
//! extensión se había fabricado su propio «catálogo» parseando `.env.example`: dos catálogos son
//! drift garantizado. Aquí la regla se escribe una vez y las dos superficies rechazan lo mismo.
//!
//! Lo que NO hace, a propósito: no toca el entorno del proceso (el que escribe suele ser el
//! demonio, que cargó su entorno al arrancar; pisárselo daría la ilusión de que el cambio ya
//! está aplicado y borraría la señal de «pendiente de reinicio») y no sabe de HTTP ni de IPC: los
//! fallos de política viajan como [`ErrorServicioEnv::Politica`] con un estado HTTP-like que cada
//! transporte traduce a lo suyo.
//!
//! Puerta pública: [`proyectar_env`], [`listar_env`], [`aplicar_env`], [`fijar_env_del_motor`].

use super::valores::{
    enmascarar, interpretar_bool, interpretar_triestado, validar_valor, validar_valor_del_motor,
    CausaValor,
};
use super::{buscar_entrada, catalogo, Catalogo, Entrada, Reinicio, Tipo};
use crate::compat_js::{a_cadena_js, ahora_ms};
use crate::config::Config;
use crate::error::ErrorServicioEnv;
use crate::escritor_env::{analizar_asignaciones, aplicar_en_fichero, Asignacion};
use crate::json::{Objeto, Valor};
use std::path::Path;

fn politica(mensaje: String, estado: u16) -> ErrorServicioEnv {
    ErrorServicioEnv::Politica { mensaje, estado }
}

fn infra(detalle: impl ToString) -> ErrorServicioEnv {
    ErrorServicioEnv::Infraestructura {
        detalle: detalle.to_string(),
    }
}

/// Texto del `.env` o cadena vacía si no existe (una instalación sin overrides no es un error).
///
/// Solo `NotFound` cuenta como ausente: con `exists()` un `.env` ilegible por permisos daba
/// `false` y se trataba como vacío, de modo que la escritura siguiente lo habría sustituido
/// perdiendo el resto de overrides.
fn leer_env(ruta: &Path) -> Result<String, ErrorServicioEnv> {
    // Con tope (`TOPE_ENV`): un `.env` ajeno gigante no se carga entero. Lossy como Node.
    match crate::lectura_acotada::leer_texto_laxo(ruta, crate::config::TOPE_ENV) {
        Ok(texto) => Ok(texto),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(infra(e)),
    }
}

fn texto_opcional(o: Option<&str>) -> Valor {
    o.map_or(Valor::Nulo, |t| Valor::Texto(t.to_string()))
}

/// Proyecta una entrada del catálogo a la forma que consumen las interfaces.
///
/// Tres fuentes que hay que distinguir para que la interfaz no mienta: `fileValue` (lo que dice
/// el `.env` en disco), `effectiveValue` (lo que tiene EN MEMORIA el proceso que sirve; en el
/// demonio es lo que de verdad gobierna el motor, porque el `.env` se cargó una vez) y el
/// default del catálogo. De ahí salen `source` (de dónde manda el valor) y `pendingRestart` (el
/// fichero ya cambió pero el proceso sigue con el anterior): sin ese contraste, cambiar algo
/// daría la falsa sensación de estar aplicado.
///
/// Los secretos viajan ENMASCARADOS, y la comparación fichero/proceso se hace ANTES de
/// enmascarar (dos valores distintos enmascarados podrían parecer iguales y apagar el aviso de
/// reinicio pendiente). Se expone porque el PUT devuelve EXACTAMENTE la misma forma de una sola
/// fila, para repintarla sin recargar la pestaña.
///
/// Limitación conocida: si la MISMA clave viene también del entorno del shell, el cargador NO la
/// pisa y fichero distinto de proceso marcaría «pendiente de reinicio» cuando reiniciar no
/// cambiaría nada; no es distinguible desde aquí y el aviso peca de prudente.
pub fn proyectar_env(entrada: &Entrada, en_fichero: &[Asignacion], entorno: &Config) -> Valor {
    let del_fichero = en_fichero
        .iter()
        .find(|a| a.clave == entrada.clave)
        .map(|a| a.valor.as_str());
    let del_proceso = entorno.texto(&entrada.clave);

    let origen = if del_fichero.is_some() {
        "env-file"
    } else if del_proceso.is_some() {
        "process"
    } else {
        "default"
    };
    // Solo tiene sentido avisar de reinicio si el valor se lee al arrancar: lo que corre en un
    // proceso fresco por turno ya está aplicado en cuanto se escribe.
    let reinicio_pendiente = entrada.reinicio != Reinicio::No && del_fichero != del_proceso;

    // Valor que el control debe mostrar: manda el fichero, luego el proceso y, si no hay nada,
    // el default del catálogo.
    let vigente = del_fichero.or(del_proceso);
    let valor_actual: Option<String> = match vigente {
        Some(v) => Some(v.to_string()),
        None if entrada.por_defecto.es_nulo() => None,
        None => Some(a_cadena_js(&entrada.por_defecto)),
    };

    // El estado del interruptor se calcula AQUÍ y no en la interfaz: la semántica de los
    // booleanos depende de su default (fail-safe apagado frente a kill-switch) y duplicarla en el
    // panel y en el webview serían dos copias que se desincronizan a la primera.
    let activo = if entrada.tipo == Tipo::Bool {
        Valor::Booleano(interpretar_bool(
            vigente,
            entrada.por_defecto == Valor::Booleano(true),
        ))
    } else {
        Valor::Nulo
    };

    // Booleanos de tres estados: la opción que marca el desplegable. Se calcula aquí por el
    // mismo motivo que `activo`: con la clave ausente `valorActual` ya trae el default plegado.
    let valor_triestado = if entrada.triestado.is_some() {
        match interpretar_triestado(vigente) {
            Some(true) => Valor::Texto("1".into()),
            Some(false) => Valor::Texto("0".into()),
            None => Valor::Nulo,
        }
    } else {
        Valor::Nulo
    };

    let enmascara = |o: Option<&str>| {
        if entrada.sensible {
            enmascarar(o).map_or(Valor::Nulo, Valor::Texto)
        } else {
            texto_opcional(o)
        }
    };

    let mut fila = match entrada.a_valor() {
        Valor::Objeto(o) => o,
        _ => Objeto::new(),
    };
    for (clave, valor) in [
        ("fileValue", enmascara(del_fichero)),
        ("effectiveValue", enmascara(del_proceso)),
        ("valorActual", enmascara(valor_actual.as_deref())),
        ("activo", activo),
        ("valorTriestado", valor_triestado),
        ("source", Valor::Texto(origen.to_string())),
        ("pendingRestart", Valor::Booleano(reinicio_pendiente)),
    ] {
        fila.insertar(clave, valor);
    }
    Valor::Objeto(fila)
}

/// Estado de TODAS las variables catalogadas: el catálogo proyectado contra el `.env` en disco y
/// contra el entorno del proceso que sirve. Devuelve `{vars, grupos, envPath}`.
///
/// Un `.env` AUSENTE no es error (instalación sin overrides: todo sale con `source: default`);
/// uno que existe y no se puede leer sí.
///
/// # Errors
///
/// [`ErrorServicioEnv::Infraestructura`] si el `.env` existe y no se puede leer, o si el catálogo
/// incrustado es inválido.
pub fn listar_env(ruta_env: &Path, entorno: &Config) -> Result<Valor, ErrorServicioEnv> {
    listar_env_en(catalogo().map_err(infra)?, ruta_env, entorno)
}

/// [`listar_env`] sobre el catálogo `cat` (el del producto, o el de Node en las pruebas
/// diferenciales, que así ejercen esta misma lógica sobre los datos que tenía Node).
///
/// # Errors
/// Los de [`listar_env`].
pub fn listar_env_en(
    cat: &Catalogo,
    ruta_env: &Path,
    entorno: &Config,
) -> Result<Valor, ErrorServicioEnv> {
    let asignaciones = analizar_asignaciones(&leer_env(ruta_env)?);
    let vars = cat
        .entradas
        .iter()
        .map(|e| proyectar_env(e, &asignaciones, entorno))
        .collect();
    let mut o = Objeto::new();
    o.insertar("vars", Valor::Lista(vars));
    o.insertar(
        "grupos",
        Valor::Lista(cat.grupos.iter().map(|g| Valor::Texto(g.clone())).collect()),
    );
    o.insertar(
        "envPath",
        Valor::Texto(ruta_env.to_string_lossy().into_owned()),
    );
    Ok(Valor::Objeto(o))
}

/// Cambia una variable en el `.env`. `peticion` es `{key, value}`; `value` ausente o `null`
/// retira el ajuste (la línea se comenta, no se borra: la historia queda visible) y la variable
/// vuelve al default del código. Devuelve `{success: true, var}` con la fila releída del disco.
///
/// Se valida SIEMPRE contra el catálogo antes de tocar el fichero: clave desconocida es un 400
/// (no se escriben claves que el motor no lee), secreto un 403, nivel `motor` un 403 y un valor
/// fuera de tipo o rango un 400 que dice qué se esperaba. Los 403 se deciden AQUÍ, en el
/// servidor, y no solo en la interfaz: esconder el control es cosmética que cualquier petición
/// directa (o una interfaz vieja en caché) se salta; la regla vive donde se escribe el fichero,
/// que es el único sitio que no se puede sortear. Se RELEE el fichero para proyectar la fila: lo
/// que devuelve la escritura es el estado real en disco, no lo que creíamos haber escrito.
///
/// # Errors
///
/// [`ErrorServicioEnv::Politica`] con estado 400 si la clave es desconocida o el valor es de otro
/// tipo o está fuera de rango, y con 403 si la variable es un secreto o de nivel `motor`;
/// [`ErrorServicioEnv::Infraestructura`] si falla la lectura o la escritura del `.env`.
pub fn aplicar_env(
    ruta_env: &Path,
    peticion: &Valor,
    entorno: &Config,
) -> Result<Valor, ErrorServicioEnv> {
    aplicar_env_en(catalogo().map_err(infra)?, ruta_env, peticion, entorno)
}

/// [`aplicar_env`] sobre el catálogo `cat` (ver [`listar_env_en`]).
///
/// # Errors
/// Los de [`aplicar_env`].
pub fn aplicar_env_en(
    cat: &Catalogo,
    ruta_env: &Path,
    peticion: &Valor,
    entorno: &Config,
) -> Result<Valor, ErrorServicioEnv> {
    let clave = peticion
        .campo("key")
        .and_then(Valor::como_texto)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            politica(
                "Falta `key`: indica qué variable quieres cambiar.".into(),
                400,
            )
        })?;
    let entrada = cat.entradas.iter().find(|e| e.clave == clave).ok_or_else(|| {
        politica(
            format!("«{clave}» no es una variable de configuración de SUGO Engram (no está en el catálogo)."),
            400,
        )
    })?;
    let propuesto = peticion.campo("value").cloned().unwrap_or(Valor::Nulo);
    // Las reglas «secreto» y «nivel motor» tienen UN dueño (`validar_valor`); aquí solo se
    // traduce la causa a estado y se redacta el texto propio del panel, que explica más que el
    // genérico del validador (es el mismo que da Node en este endpoint).
    let validado = validar_valor(entrada, &propuesto).map_err(|e| match e.causa {
        CausaValor::Secreto => politica(
            format!("{clave} es un secreto: edítalo a mano en el .env. El panel no escribe credenciales."),
            403,
        ),
        CausaValor::NivelMotor => politica(
            format!(
                "{clave} la gobierna el motor: la calibra el canary o un lazo que aprende del uso, y fijarla a mano puede degradar el recall. Si sabes lo que haces, edítala a mano en el .env."
            ),
            403,
        ),
        CausaValor::Valor => politica(e.mensaje, 400),
    })?;

    aplicar_en_fichero(ruta_env, clave, validado.as_deref(), ahora_ms()).map_err(infra)?;

    let asignaciones = analizar_asignaciones(&leer_env(ruta_env)?);
    let mut o = Objeto::new();
    o.insertar("success", Valor::Booleano(true));
    o.insertar("var", proyectar_env(entrada, &asignaciones, entorno));
    Ok(Valor::Objeto(o))
}

/// Fija una variable en el `.env` EN NOMBRE DEL MOTOR: la escritura de una orden de consola que
/// gobierna esa variable (el cambio de embebedor fija `ENGRAM_EMBEDDING_BACKEND` y
/// `ENGRAM_QWEN_GGUF`), no la petición de un usuario del panel. Por eso admite las de nivel
/// `motor`, que [`aplicar_env`] niega con un 403, y NO relee ni proyecta la fila: nadie la
/// muestra.
///
/// Misma garantía que el panel en lo demás: la clave debe estar en el catálogo (no se escriben
/// claves que el motor no lee), el valor se valida y normaliza por tipo y rango, los secretos
/// siguen negados y la escritura sobre el fichero es la quirúrgica y atómica de
/// [`aplicar_en_fichero`] (reemplaza la línea en su sitio y conserva el resto). `ahora_ms` fecha
/// el banner de una clave nueva (el reloj de quien llama, para fijarlo en las pruebas).
///
/// # Errors
/// [`ErrorServicioEnv::Politica`] con la clave desconocida, un secreto o un valor inválido;
/// [`ErrorServicioEnv::Infraestructura`] si el fichero no se puede leer o escribir.
pub fn fijar_env_del_motor(
    ruta_env: &Path,
    clave: &str,
    valor: &str,
    ahora_ms: i64,
) -> Result<(), ErrorServicioEnv> {
    let entrada = buscar_entrada(clave).ok_or_else(|| {
        politica(
            format!("«{clave}» no es una variable de configuración de SUGO Engram (no está en el catálogo)."),
            400,
        )
    })?;
    let validado = validar_valor_del_motor(entrada, &Valor::Texto(valor.to_owned()))
        .map_err(|e| politica(e.mensaje, 400))?;
    aplicar_en_fichero(ruta_env, clave, validado.as_deref(), ahora_ms).map_err(infra)?;
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const AHORA: i64 = 1_790_000_000_000;

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-svcenv-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn el_motor_escribe_lo_que_el_panel_niega() {
        let d = carpeta("motor");
        let env = d.join(".env");
        std::fs::write(&env, "# nota\nENGRAM_EMBEDDING_BACKEND=otro\nZ=1\n").unwrap();
        let config = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
        // El panel la rechaza por ser de nivel motor...
        let peticion = crate::json::objeto([
            ("key", Valor::Texto("ENGRAM_EMBEDDING_BACKEND".into())),
            ("value", Valor::Texto("qwen-gguf".into())),
        ]);
        assert!(matches!(
            aplicar_env(&env, &peticion, &config),
            Err(ErrorServicioEnv::Politica { estado: 403, .. })
        ));
        // ...y el motor la fija en su sitio, sin tocar el resto del fichero.
        fijar_env_del_motor(&env, "ENGRAM_EMBEDDING_BACKEND", "qwen-gguf", AHORA).unwrap();
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            "# nota\nENGRAM_EMBEDDING_BACKEND=qwen-gguf\nZ=1\n"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn una_clave_ajena_al_catalogo_se_rechaza_y_el_fichero_no_se_crea() {
        let d = carpeta("ajena");
        let env = d.join(".env");
        let e = fijar_env_del_motor(&env, "NO_EXISTE_X", "1", AHORA).unwrap_err();
        assert!(matches!(e, ErrorServicioEnv::Politica { estado: 400, .. }));
        assert!(!env.exists());
        // Una clave nueva crea el fichero con el banner fechado por el reloj recibido.
        fijar_env_del_motor(&env, "ENGRAM_QWEN_GGUF", "/m/modelo.gguf", AHORA).unwrap();
        let t = std::fs::read_to_string(&env).unwrap();
        assert!(t.contains("ENGRAM_QWEN_GGUF=/m/modelo.gguf\n"), "{t}");
        assert!(t.contains("2026-"), "{t}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
