//! Acción del ejecutable: asegurar que `<raíz>/bin/engram[.exe]` es ESTE mismo binario.
//!
//! Cambio respecto a Node (decisiones D-7 a D-9): allí el instalador era un guion
//! que copiaba el ejecutable compilado y lo comparaba con la versión de `package.json`. Ahora el
//! instalador ES el ejecutable, así que la versión esperada es la propia y no hay nada que
//! descargar ni compilar: si se lanzó desde otra ruta (`target/release/`, una carpeta de
//! descargas) se copia a `bin/`; si ya es el instalado, o es idéntico por contenido, no se toca.
//! Los hooks y el servidor MCP se cablean hacia ese fichero, por eso esta acción va PRIMERA.
//!
//! La sustitución en `bin/` NO vive aquí: es de [`crate::actualizador::intercambio`] (único dueño
//! de los nombres y de los renombrados en `bin/`). Esta acción solo decide si hay que copiar y
//! llama a `preparar` + `colocar_desechando` (el instalador no conserva versiones: el anterior es
//! basura) y, AL FINAL, a `limpiar`. Causa raíz de ese orden: antes se limpiaba lo apartado al
//! EMPEZAR, y tras un corte entre apartar y colocar (Windows) lo apartado era el único
//! ejecutable; ahora la limpieza va detrás y bajo la regla de oro del intercambio.
//!
//! Exclusión: antes de tocar nada toma el cerrojo de la instalación
//! ([`crate::actualizador::cerrojo`]), el mismo que el actualizador; si otra pasada lo tiene, falla
//! con un error claro y no toca nada (la acción del ejecutable es la primera del plan y su fallo
//! detiene el resto).
//!
//! Se compara por CONTENIDO y no por fecha: `cargo` puede reescribir un binario idéntico y una
//! copia conserva o no la fecha según la herramienta.
//!
//! El inverso (la desinstalación) borra lo que este módulo y los datos de producto pusieron en la
//! raíz: [`planificar_retirada`], [`aplicar_retirada`], [`restos_del_motor`].
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`planificar_retirada`], [`aplicar_retirada`],
//! [`restos_del_motor`].

use super::accion::{Accion, Efecto, Tipo};
use super::borrado::borrar_arbol;
use super::consola::Nivel;
use super::contexto::Contexto;
use super::datos_producto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{directorio_de, nombre_base, norm_path};
use crate::actualizador::cerrojo;
use crate::actualizador::diario::{self, Diario};
use crate::actualizador::intercambio::{
    arranca, colocar_desechando, limpiar, preparar, version_del_ejecutable, Bin, Politica,
};
use crate::actualizador::version::Version;
use crate::carpeta_privada;
use crate::cifra::Huella;
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

fn huella(ruta: &str) -> Result<Huella, ErrorInstalador> {
    Huella::de_fichero(Path::new(ruta)).map_err(|e| ErrorInstalador::io(ruta, e))
}

/// Planifica la acción: copiar este ejecutable a `bin/` o dejarlo como está.
///
/// # Errors
///
/// [`ErrorInstalador`] si no se puede calcular la huella de este ejecutable o del instalado.
pub fn planificar(entorno: &Entorno) -> Result<Accion, ErrorInstalador> {
    let destino = entorno.ejecutable_instalado();
    let actual = &entorno.exe_actual;
    let ya_instalado = norm_path(actual) == norm_path(&destino)
        || (Path::new(&destino).exists() && huella(actual)? == huella(&destino)?);
    let origen = (!ya_instalado).then(|| actual.clone());
    let descripcion = match &origen {
        Some(o) => format!(
            "copiar {o} (versión {}) a bin/ de forma atómica",
            entorno.version
        ),
        None => format!(
            "ya instalado y de la versión {}; sin cambios",
            entorno.version
        ),
    };
    Ok(Accion {
        titulo: format!(
            "Ejecutable de Engram (bin/{})",
            nombre_base(entorno.plataforma, &destino)
        ),
        efecto: Efecto::Ejecutable {
            origen,
            destino: destino.clone(),
        },
        ruta: destino,
        tipo: Tipo::Ejecutable,
        descripcion,
    })
}

/// Lo que de la carpeta del motor hay en disco y la desinstalación borra: `bin/` (el ejecutable y
/// sus apartados; vacío en un clon de desarrollo, que no se toca), las carpetas de producto fuera de `data/`
/// ([`datos_producto::carpetas_del_motor`]) y los modelos descargados
/// ([`Rutas::carpeta_de_modelos`]). Nada de `data/` más allá de los modelos ni el `.env`. Tras
/// desinstalar es, tal cual, lo que el usuario debe borrar a mano.
pub fn restos_del_motor(entorno: &Entorno) -> Vec<PathBuf> {
    let raiz = Path::new(&entorno.raiz);
    if Rutas::desde_raiz(raiz).es_repositorio() {
        return Vec::new();
    }
    let mut v = vec![PathBuf::from(entorno.bin())];
    v.extend(datos_producto::carpetas_del_motor(raiz));
    v.push(Rutas::desde_raiz(raiz).carpeta_de_modelos());
    // Las skills materializadas por `instalar` son del motor, no del usuario: se van con él (sus
    // enlaces de `~/.claude/skills` los retira antes `skills::planificar_retirada_incrustadas`).
    v.push(Rutas::desde_raiz(raiz).carpeta_de_skills());
    v.retain(|p| std::fs::symlink_metadata(p).is_ok());
    v
}

/// Planifica el borrado de la carpeta del motor (inverso de [`planificar`]). En un clon de
/// desarrollo (lleva el `package.json` de Engram) NO se borra nada: es un repositorio y se
/// gestiona con git, así que la acción es solo informativa.
pub fn planificar_retirada(entorno: &Entorno) -> Option<Accion> {
    if Rutas::desde_raiz(&entorno.raiz).es_repositorio() {
        return Some(Accion {
            titulo: "Carpeta del motor".to_string(),
            ruta: entorno.raiz.clone(),
            tipo: Tipo::Omitir,
            descripcion: "es un clon de desarrollo (lleva el package.json de Engram): no se borra nada de su carpeta".to_string(),
            efecto: Efecto::Ninguno,
        });
    }
    let objetivos = restos_del_motor(entorno);
    if objetivos.is_empty() {
        return None;
    }
    let lista: Vec<String> = objetivos
        .iter()
        .map(|o| {
            o.strip_prefix(&entorno.raiz)
                .unwrap_or(o)
                .display()
                .to_string()
        })
        .collect();
    Some(Accion {
        titulo: "Carpeta del motor (ejecutable, genoma de serie y modelos)".to_string(),
        ruta: entorno.raiz.clone(),
        tipo: Tipo::Borrar,
        descripcion: format!(
            "borrar {} (en Windows un ejecutable en marcha no puede borrarse a sí mismo: si queda, el mensaje final dice qué carpeta borrar a mano)",
            lista.join(", ")
        ),
        efecto: Efecto::RetirarMotor,
    })
}

/// Toma el cerrojo de la instalación (el del actualizador y el relevo, el que los clientes respetan
/// antes de lanzar el demonio) cuya carpeta de datos es `datos`. Único dueño del mensaje para quien
/// desinstala.
///
/// # Errors
///
/// [`ErrorInstalador::Externo`] si otra pasada lo tiene o no se puede tomar.
pub fn tomar_cerrojo_para_desinstalar(datos: &Path) -> Result<cerrojo::Testigo, ErrorInstalador> {
    cerrojo::tomar(datos).map_err(|e| {
        ErrorInstalador::Externo(format!(
            "No se pudo tomar el cerrojo de la instalación ({e}): otra pasada (¿una actualización?) la está usando. Espera a que termine y repite la desinstalación."
        ))
    })
}

/// Aplica el borrado de la carpeta del motor. Toma el cerrojo de la instalación (el mismo del
/// actualizador) para no borrar a media actualización; lo que no se pueda borrar queda y se avisa.
///
/// # Errors
///
/// [`ErrorInstalador::Externo`] si no se puede tomar el cerrojo de la instalación. Lo que no se
/// pueda borrar no es error: se avisa.
pub fn aplicar_retirada(cx: &mut Contexto) -> Result<(), ErrorInstalador> {
    let datos = Rutas::desde_raiz(&cx.entorno.raiz).datos();
    // Se conserva hasta el final de la acción. Sin carpeta de datos no hay cerrojo que tomar (ni
    // actualizador que pueda estar corriendo).
    let _testigo = if datos.is_dir() {
        Some(tomar_cerrojo_para_desinstalar(&datos)?)
    } else {
        None
    };
    aplicar_retirada_bajo_cerrojo(cx);
    Ok(())
}

/// El borrado de [`aplicar_retirada`] para quien YA tiene el cerrojo de la instalación (la
/// desinstalación lo toma antes de parar el demonio y lo conserva hasta el final): tomarlo otra vez
/// chocaría consigo mismo. Lo que no se pueda borrar no es error: se avisa.
pub fn aplicar_retirada_bajo_cerrojo(cx: &mut Contexto) {
    for objetivo in restos_del_motor(cx.entorno) {
        for resto in borrar_arbol(&objetivo) {
            cx.consola.log(
                Nivel::Aviso,
                &format!("No se pudo borrar {}: bórralo a mano.", resto.display()),
            );
        }
    }
}

/// Aplica la acción: toma el cerrojo, copia si procede (preparar en `bin/` y colocar desechando el
/// anterior), comprueba que el resultado ejecuta y es de la versión esperada y, solo después,
/// limpia lo apartado de esta pasada o de otras (ver la cabecera).
///
/// # Errors
///
/// [`ErrorInstalador::Ejecutable`] si no se puede tomar el cerrojo, la versión de este ejecutable
/// no es válida, falla la copia o el resultado no ejecuta o no es de la versión esperada;
/// [`ErrorInstalador`] de E/S si no se puede crear la carpeta destino.
pub fn aplicar(
    cx: &mut Contexto,
    origen: Option<&str>,
    destino: &str,
) -> Result<(), ErrorInstalador> {
    let bin = Bin::de_ejecutable(Path::new(destino))
        .map_err(|e| ErrorInstalador::Ejecutable(e.to_string()))?;
    let datos = Rutas::desde_raiz(&cx.entorno.raiz).datos();
    // Se conserva hasta el final de la acción: el cerrojo se suelta al soltar el testigo.
    let testigo = cerrojo::tomar(&datos).map_err(|e| ErrorInstalador::Ejecutable(e.to_string()))?;
    if let Some(origen) = origen {
        let carpeta = directorio_de(cx.entorno.plataforma, destino);
        carpeta_privada::crear(Path::new(&carpeta))
            .map_err(|e| ErrorInstalador::io(&carpeta, e))?;
        let version = Version::leer(&cx.entorno.version).map_err(|e| {
            ErrorInstalador::Ejecutable(format!("Versión de este ejecutable no válida: {e}"))
        })?;
        preparar(&testigo, &bin, Path::new(origen), version)
            .and_then(|_| colocar_desechando(&testigo, &bin, version))
            .map_err(|e| {
                ErrorInstalador::Ejecutable(format!("No se pudo copiar {origen} a {destino}: {e}"))
            })?;
        let declarada = version_del_ejecutable(Path::new(destino));
        if declarada.as_deref() != Some(cx.entorno.version.as_str()) {
            return Err(ErrorInstalador::Ejecutable(format!(
                "Tras copiar {origen} a {destino}, `engram --version` da {} y se esperaba {}.",
                declarada.as_deref().unwrap_or("error"),
                cx.entorno.version
            )));
        }
    }
    // El resultado no se informa: lo que no se pudo borrar queda para otra pasada (como antes) y
    // la salida del instalador se compara con la de Node, que no lo decía.
    let ruta_diario = diario::ruta_en(&datos);
    let mut lectura = Diario::abrir(&ruta_diario);
    limpiar(
        &testigo,
        &bin,
        &mut lectura,
        &ruta_diario,
        Politica::SoloBasura,
        &arranca,
    );
    Ok(())
}
