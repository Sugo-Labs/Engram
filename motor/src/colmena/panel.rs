//! El panel de la Colmena visto desde el nodo: renovación del carnet por prueba de posesión y
//! refetch del JWKS (porte de `getCarnet` y `refreshPanelJwks` de `src/hive-identity.js`, mismas
//! peticiones y mismas respuestas).
//!
//! Es dueño de las PETICIONES al panel y de nada más: cuándo renovar y cuánto esperar tras un
//! fallo es de [`CarnetVigente`](super::carnet::CarnetVigente); cuándo ir a por el JWKS y con qué
//! enfriamiento, de [`VerificadorDePares`](super::pares::VerificadorDePares); el fichero de
//! identidad, de [`Identidad`] (aquí solo se llama a sus `*_en_disco`, que leen antes de escribir).
//! Por eso vive aparte de `identidad.rs`: así ese módulo sigue sin red y este sin ficheros.
//!
//! Todo lo que hace es E/S bloqueante con plazo TOTAL ([`PLAZO_DEL_PANEL`], 5 s): lo llama el hilo
//! de la Colmena y un panel colgado no puede dejarlo sordo más que eso (5.2 de la especificación del
//! relé). El transporte se exige cifrado salvo en el bucle local, con la MISMA regla que el bróker
//! ([`transporte_admitido`](super::transporte_admitido)): la renovación devuelve un carnet al
//! portador.
//!
//! Puerta pública: [`RenovadorDelPanel`] (implementa [`RenovadorDeCarnet`] y [`OrigenDeJwks`]) y
//! [`PLAZO_DEL_PANEL`].

use std::path::PathBuf;
use std::time::Duration;

use super::carnet::{
    CarnetObtenido, CausaDeFallo, ErrorDeRenovacion, RenovadorDeCarnet, VidaExigida,
};
use super::identidad::Identidad;
use super::inyeccion::{Reloj, RelojDelSistema};
use super::pares::OrigenDeJwks;
use crate::cifra::{base64_codificar, Jwks};
use crate::json::{escribir, leer, Objeto, Valor};
use crate::red::http::{pedir, Opciones, Peticion, Respuesta};
use crate::red::{Plazos, Url};

/// Plazo TOTAL de una petición al panel (conexión, TLS, envío y respuesta).
pub const PLAZO_DEL_PANEL: Duration = Duration::from_secs(5);

/// Tope de la respuesta del panel: un carnet (hasta 16 KiB) y un JWKS caben de sobra.
const TOPE_DE_LA_RESPUESTA: usize = 256 * 1024;

/// Quien habla con el panel en nombre del nodo dado de alta en `ruta`.
pub struct RenovadorDelPanel {
    ruta: PathBuf,
    engram_version: Option<String>,
    reloj: Box<dyn Reloj + Send>,
}

impl std::fmt::Debug for RenovadorDelPanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenovadorDelPanel")
            .field("ruta", &self.ruta)
            .finish_non_exhaustive()
    }
}

fn otra(mensaje: impl Into<String>) -> ErrorDeRenovacion {
    ErrorDeRenovacion {
        causa: CausaDeFallo::Otra,
        mensaje: mensaje.into(),
    }
}

/// `encodeURIComponent`: deja tal cual las letras y cifras ASCII y `-_.!~*'()`, y el resto va en
/// `%XX` (mayúsculas) de sus bytes UTF-8. El `node_id` lo asigna el panel; se codifica igual que
/// Node para que un identificador con caracteres raros no cambie la ruta.
fn codificar_componente(texto: &str) -> String {
    let mut fuera = String::with_capacity(texto.len());
    for b in texto.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            fuera.push(char::from(b));
        } else {
            fuera.push_str(&format!("%{b:02X}"));
        }
    }
    fuera
}

/// Las opciones base de una petición al panel (plazo total [`PLAZO_DEL_PANEL`], respuesta
/// acotada, redirecciones por defecto). Un solo dueño para la renovación, el JWKS y el alta: si los
/// plazos cambian, cambian para los tres. Las peticiones SIN secreto (el GET del JWKS) usan estas
/// tal cual; las que llevan un secreto en el cuerpo usan [`opciones_con_secreto`].
pub(super) fn opciones_del_panel() -> Opciones {
    Opciones {
        plazos: Plazos {
            conexion: PLAZO_DEL_PANEL,
            inactividad: PLAZO_DEL_PANEL,
        },
        plazo_total: Some(PLAZO_DEL_PANEL),
        tope_respuesta: TOPE_DE_LA_RESPUESTA,
        ..Opciones::default()
    }
}

/// Las opciones de una petición que lleva un secreto en el cuerpo (la clave de alta, la firma de
/// renovación): ninguna redirección. Causa raíz: con las 5 por defecto, una 307/308 del panel (o de
/// una redirección abierta en su dominio) llevaba ese secreto a otro origen. El panel responde
/// directo: ahí cualquier redirección es un fallo, no un salto. Un GET sin cuerpo no arriesga
/// nada, por eso NO se le aplica (un panel tras http→https o dominio canónico sigue funcionando).
pub(super) fn opciones_con_secreto() -> Opciones {
    Opciones {
        max_redirecciones: 0,
        ..opciones_del_panel()
    }
}

/// `{panel}{ruta}` con el panel sin barras finales (`panelBase`) y el transporte comprobado. La
/// credencial (carnet o clave de alta) viaja en esta petición: sin cifrado no sale, salvo contra el
/// bucle local.
pub(super) fn url_del_panel(panel: &str, ruta: &str) -> Result<Url, String> {
    let base = panel.trim_end_matches('/');
    let url =
        Url::leer(&format!("{base}{ruta}")).map_err(|e| format!("URL del panel no válida: {e}"))?;
    if !super::transporte_admitido(&url) {
        return Err(format!(
            "transporte inseguro del panel ({}): la credencial de la colmena viajaría en CLARO. Usa https:// (http:// solo se admite contra el bucle local).",
            url.esquema().nombre()
        ));
    }
    Ok(url)
}

/// Envía la petición y lee la respuesta con su cuerpo JSON, si lo es. Un panel caído puede contestar
/// algo que no es JSON: se trata como cuerpo vacío.
pub(super) fn pedir_json(
    peticion: Result<Peticion, String>,
    opciones: &Opciones,
) -> Result<(Respuesta, Option<Valor>), String> {
    let r = pedir(&peticion?, opciones).map_err(|e| e.to_string())?;
    let cuerpo = std::str::from_utf8(&r.cuerpo)
        .ok()
        .and_then(|t| leer(t).ok());
    Ok((r, cuerpo))
}

/// Lo que diga el panel en `error`, o el estado HTTP (`data.error || res.status` de Node).
pub(super) fn motivo_del_panel(r: &Respuesta, cuerpo: Option<&Valor>) -> String {
    cuerpo
        .and_then(|v| v.campo("error"))
        .and_then(Valor::como_texto)
        .filter(|t| !t.is_empty())
        .map_or_else(|| r.estado.to_string(), str::to_owned)
}

impl RenovadorDelPanel {
    /// El renovador del nodo cuya identidad vive en `ruta`. `engram_version` viaja en la
    /// renovación (el panel la guarda como «última versión vista»; nunca gobierna nada).
    pub fn nuevo(ruta: PathBuf, engram_version: Option<String>) -> RenovadorDelPanel {
        RenovadorDelPanel {
            ruta,
            engram_version,
            reloj: Box::new(RelojDelSistema),
        }
    }

    /// El mismo renovador con otro reloj de pared (pruebas).
    #[must_use]
    pub fn con_reloj(mut self, reloj: Box<dyn Reloj + Send>) -> RenovadorDelPanel {
        self.reloj = reloj;
        self
    }

    fn identidad(&self) -> Result<Identidad, String> {
        match Identidad::cargar(&self.ruta) {
            Ok(Some(i)) => Ok(i),
            Ok(None) => Err(
                "este nodo no está dado de alta en la colmena; ejecuta engram colmena unir <clave>."
                    .to_owned(),
            ),
            Err(e) => Err(format!("la identidad del nodo no se puede leer: {e}")),
        }
    }

    /// La renovación contra el panel: `POST .../carnet/refresh` con `{ts, sig, engram_version}`.
    fn renovar(&mut self, identidad: &Identidad) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        let ts = self.reloj.ahora_ms();
        let firma = identidad
            .clave()
            .firmar(format!("{}.{ts}", identidad.node_id()).as_bytes());
        let mut cuerpo = Objeto::new();
        cuerpo.insertar("ts", Valor::Numero(ts as f64));
        cuerpo.insertar("sig", Valor::Texto(base64_codificar(firma.bytes())));
        if let Some(v) = &self.engram_version {
            cuerpo.insertar("engram_version", Valor::Texto(v.clone()));
        }
        let ruta = format!(
            "/api/v1/nodes/{}/carnet/refresh",
            codificar_componente(identidad.node_id())
        );
        let peticion = url_del_panel(identidad.panel_url(), &ruta).and_then(|url| {
            let texto = escribir(&Valor::Objeto(cuerpo)).map_err(|e| e.to_string())?;
            Peticion::post(url, "application/json", texto.into_bytes()).map_err(|e| e.to_string())
        });
        let (r, datos) = pedir_json(peticion, &opciones_con_secreto()).map_err(otra)?;
        if r.estado == 403 {
            // Revocado no es panel caído: es un veredicto y reintentar no lo arregla (FIX MED-2).
            return Err(ErrorDeRenovacion {
                causa: CausaDeFallo::Revocada,
                mensaje: "el panel revocó este nodo (403): su carnet ya no es válido. Da de alta el nodo otra vez con engram colmena unir <clave>.".to_owned(),
            });
        }
        let carnet = datos
            .as_ref()
            .and_then(|d| d.campo("carnet"))
            .and_then(Valor::como_texto)
            .filter(|c| !c.is_empty());
        let Some(carnet) = carnet.filter(|_| r.es_exito()) else {
            return Err(otra(format!(
                "no se pudo renovar el carnet del nodo ({}). ¿El panel de la colmena está disponible?",
                motivo_del_panel(&r, datos.as_ref())
            )));
        };
        // `panel_jwks ?? anterior`: un panel viejo no lo manda y se conserva el que había.
        let jwks = datos
            .as_ref()
            .and_then(|d| d.campo("panel_jwks"))
            .filter(|j| matches!(j, Valor::Objeto(_)))
            .cloned();
        let nueva = Identidad::renovar_carnet_en_disco(&self.ruta, carnet, jwks)
            .map_err(|e| otra(format!("no se pudo guardar el carnet renovado: {e}")))?;
        Ok(CarnetObtenido {
            texto: nueva.carnet().to_owned(),
            exp_segundos: nueva.carnet_exp() as f64,
        })
    }
}

impl RenovadorDeCarnet for RenovadorDelPanel {
    /// El carnet guardado si tiene la vida exigida (sin red); si no, o si se fuerza, el panel.
    fn obtener(&mut self, vida: VidaExigida) -> Result<CarnetObtenido, ErrorDeRenovacion> {
        let identidad = self.identidad().map_err(otra)?;
        if let VidaExigida::AlMenos(minima) = vida {
            let exp_ms = identidad.carnet_exp().saturating_mul(1000);
            let minima_ms = i64::try_from(minima.as_millis()).unwrap_or(i64::MAX);
            if exp_ms > self.reloj.ahora_ms().saturating_add(minima_ms) {
                return Ok(CarnetObtenido {
                    texto: identidad.carnet().to_owned(),
                    exp_segundos: identidad.carnet_exp() as f64,
                });
            }
        }
        self.renovar(&identidad)
    }

    /// Sin registro propio: el renovador no es dueño de ningún diario. Quien lo aloja intercepta
    /// las líneas de `CarnetVigente` antes de que lleguen aquí (el enlace las vuelca al anfitrión);
    /// usado sin anfitrión, van a la salida de errores para que un fallo nunca sea silencioso.
    fn registrar(&mut self, linea: &str) {
        eprintln!("{linea}");
    }
}

impl OrigenDeJwks for RenovadorDelPanel {
    /// `GET {panel}/api/v1/jwks`; exige `keys` como lista y lo guarda en la identidad.
    fn traer(&mut self) -> Result<Jwks, String> {
        let identidad = self.identidad()?;
        let peticion = url_del_panel(identidad.panel_url(), "/api/v1/jwks")
            .and_then(|url| Peticion::get(url).map_err(|e| e.to_string()));
        let (r, datos) = pedir_json(peticion, &opciones_del_panel())?;
        let valor = datos
            .filter(|d| r.es_exito() && d.campo("keys").and_then(Valor::como_lista).is_some())
            .ok_or_else(|| {
                format!(
                    "no se pudo obtener la clave pública del panel ({}). ¿El panel de la colmena está disponible?",
                    r.estado
                )
            })?;
        let jwks = Jwks::desde_valor(&valor).map_err(|e| e.to_string())?;
        Identidad::guardar_jwks_en_disco(&self.ruta, valor)
            .map_err(|e| format!("no se pudo guardar el JWKS del panel: {e}"))?;
        Ok(jwks)
    }
}

#[cfg(test)]
mod pruebas {
    use super::{codificar_componente, opciones_con_secreto, opciones_del_panel};
    use crate::red::http::Opciones;

    /// Una redirección no se sigue SOLO si la petición lleva un secreto en el cuerpo (alta y
    /// renovación); el GET del JWKS sigue las de siempre y el resto de opciones es común.
    #[test]
    fn el_panel_solo_corta_las_redirecciones_de_lo_que_lleva_secreto() {
        assert_eq!(opciones_con_secreto().max_redirecciones, 0);
        assert_eq!(
            opciones_del_panel().max_redirecciones,
            Opciones::default().max_redirecciones
        );
        assert_eq!(
            Opciones {
                max_redirecciones: 0,
                ..opciones_del_panel()
            },
            opciones_con_secreto()
        );
    }

    #[test]
    fn codifica_como_encode_uri_component() {
        assert_eq!(codificar_componente("nodo-1_a.b~c"), "nodo-1_a.b~c");
        assert_eq!(codificar_componente("a/b c?d"), "a%2Fb%20c%3Fd");
        assert_eq!(codificar_componente("ñ"), "%C3%B1");
        assert_eq!(codificar_componente("!*'()"), "!*'()");
    }
}
