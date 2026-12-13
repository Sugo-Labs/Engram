//! La identidad del nodo de la Colmena en disco: clave privada Ed25519, carnet y JWKS del panel
//! (sección 6 de la especificación del relé).
//!
//! Es el ÚNICO dueño de ese fichero: su formato, su lectura acotada y su escritura. El formato es
//! el MISMO JSON de Node (`data/hive-identity.json`, mismas claves y mismo orden, sangría de dos
//! espacios) para que un nodo que pasa de 4.x a 5.0 conserve su alta sin migrar nada.
//!
//! Por qué la escritura es atómica y privada (los dos defectos del fichero de Node):
//!
//! - NO atómica: el carnet se renueva cada media hora y un corte a mitad de una escritura dejaba el
//!   fichero truncado, con la clave privada dentro: había que dar de alta el nodo otra vez. Aquí es
//!   siempre temporal más renombrado ([`crate::escritura_atomica::escribir_privado`]).
//! - Permisos: el `mode` de Node solo se aplicaba al CREAR el fichero y en Windows no existe. El
//!   temporal nace con permisos restringidos desde la creación y el renombrado sustituye también la
//!   ACL, así que un fichero heredado con permisos abiertos queda privado en la primera
//!   reescritura.
//!
//! Todo lo leído del disco es entrada no fiable: tope de [`MAX_BYTES_DE_IDENTIDAD`], forma
//! comprobada campo a campo y coherencia entre la clave privada y la pública guardada. Una
//! identidad incoherente no se usa: el nodo no arranca la Colmena y lo dice, en lugar de firmar con
//! una clave que no es la que el panel registró.
//!
//! La clave privada NUNCA va a un registro ni a un mensaje de error (los errores nombran el campo,
//! no su contenido, y `Debug` no la muestra). Los búferes que la contienen se ponen a cero tras
//! usarse, lo mejor posible sin `unsafe` (mismo criterio que `cifra::secreto`).
//!
//! `carnet_exp` sale SIEMPRE del `exp` del propio carnet, nunca de un campo que devuelva el panel
//! ni del que traiga el fichero: la única fuente fiable de cuándo caduca es el JWT mismo.
//!
//! Puerta pública: [`Identidad`], [`ErrorIdentidad`] y [`MAX_BYTES_DE_IDENTIDAD`].

use std::fmt;
use std::fs;
use std::io::Read;
use std::path::Path;

use crate::cifra::{leer_reclamaciones_sin_verificar, ClavePrivadaEd25519, ClavePublicaEd25519};
use crate::error::{ErrorClave, ErrorJwt};
use crate::escritura_atomica::escribir_privado;
use crate::json::{escribir_sangrado, leer, objeto, Objeto, Valor};

/// Tope de lectura del fichero de identidad: 64 KiB. Un fichero real mide poco más de dos (clave,
/// carnet de hasta 16 KiB y JWKS); lo que pase de ahí no es una identidad y no se carga entero.
pub const MAX_BYTES_DE_IDENTIDAD: usize = 64 * 1024;

const NODE_ID: &str = "node_id";
const PANEL_URL: &str = "panel_url";
const PRIVKEY_PEM: &str = "privkey_pem";
const PUBKEY_PEM: &str = "pubkey_pem";
const CARNET: &str = "carnet";
const CARNET_EXP: &str = "carnet_exp";
const JOINED_AT: &str = "joined_at";
const PANEL_JWKS: &str = "panel_jwks";

/// Por qué no se pudo leer, validar o guardar la identidad. Ninguna variante contiene la clave ni
/// trozos del documento: un error puede acabar en un registro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorIdentidad {
    /// Fallo de E/S del sistema (texto del sistema operativo, sin la ruta ni el contenido).
    Io(String),
    /// El fichero pasa de [`MAX_BYTES_DE_IDENTIDAD`] bytes.
    DemasiadoGrande,
    /// El documento no es JSON en UTF-8 o no se pudo serializar. Sin más detalle a propósito: el
    /// detalle de un error de lectura cita un carácter del texto.
    Documento,
    /// Un campo falta o no tiene el tipo (o la forma) esperado.
    FormaInvalida(&'static str),
    /// Un PEM del fichero no es una clave Ed25519 legible.
    ClaveIlegible(ErrorClave),
    /// La clave pública guardada no es la de la clave privada.
    Incoherente,
    /// El carnet no se puede leer como JWT.
    CarnetIlegible(ErrorJwt),
    /// El carnet no trae un `exp` numérico y finito.
    CarnetSinExp,
    /// Se pidió actualizar una identidad que no existe en disco.
    SinIdentidad,
}

impl fmt::Display for ErrorIdentidad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorIdentidad::Io(e) => write!(f, "fallo de E/S con la identidad del nodo: {e}"),
            ErrorIdentidad::DemasiadoGrande => write!(
                f,
                "el fichero de identidad pasa de {MAX_BYTES_DE_IDENTIDAD} bytes"
            ),
            ErrorIdentidad::Documento => {
                write!(f, "el fichero de identidad no es un JSON válido")
            }
            ErrorIdentidad::FormaInvalida(c) => {
                write!(f, "identidad con el campo {c} ausente o inválido")
            }
            ErrorIdentidad::ClaveIlegible(e) => write!(f, "clave de la identidad ilegible: {e}"),
            ErrorIdentidad::Incoherente => write!(
                f,
                "identidad incoherente: la clave pública guardada no es la de la clave privada"
            ),
            ErrorIdentidad::CarnetIlegible(e) => write!(f, "carnet ilegible: {e}"),
            ErrorIdentidad::CarnetSinExp => write!(f, "el carnet no trae un exp válido"),
            ErrorIdentidad::SinIdentidad => write!(f, "este nodo no tiene identidad guardada"),
        }
    }
}

impl std::error::Error for ErrorIdentidad {}

/// Identidad de un nodo dado de alta: quién es, con qué clave firma y qué carnet tiene. Los campos
/// son privados porque protegen dos invariantes: la clave pública guardada es la de la privada, y
/// `carnet_exp` es el `exp` del carnet que hay dentro.
pub struct Identidad {
    node_id: String,
    panel_url: String,
    clave: ClavePrivadaEd25519,
    carnet: String,
    carnet_exp: i64,
    joined_at: i64,
    panel_jwks: Option<Valor>,
}

impl fmt::Debug for Identidad {
    /// Sin la clave privada ni el carnet (que es una credencial al portador mientras no caduca).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identidad")
            .field("node_id", &self.node_id)
            .field("panel_url", &self.panel_url)
            .field("carnet_exp", &self.carnet_exp)
            .field("joined_at", &self.joined_at)
            .field("tiene_panel_jwks", &self.panel_jwks.is_some())
            .finish_non_exhaustive()
    }
}

/// El `exp` del carnet, sin verificar la firma: es el carnet propio que acaba de entregar su emisor
/// por un canal de confianza y solo hace falta saber cuándo renovarlo.
fn exp_del_carnet(carnet: &str) -> Result<i64, ErrorIdentidad> {
    let reclamaciones =
        leer_reclamaciones_sin_verificar(carnet).map_err(ErrorIdentidad::CarnetIlegible)?;
    let exp = reclamaciones
        .obtener("exp")
        .and_then(Valor::como_numero)
        .filter(|x| x.is_finite() && x.abs() < 9.0e15)
        .ok_or(ErrorIdentidad::CarnetSinExp)?;
    Ok(exp.floor() as i64)
}

/// El JWKS del panel, si lo hay, ha de ser un objeto; su contenido lo interpreta el verificador de
/// pares, no este fichero.
fn validar_jwks(jwks: &Valor) -> Result<(), ErrorIdentidad> {
    match jwks {
        Valor::Objeto(_) => Ok(()),
        Valor::Nulo | Valor::Booleano(_) | Valor::Numero(_) | Valor::Texto(_) | Valor::Lista(_) => {
            Err(ErrorIdentidad::FormaInvalida(PANEL_JWKS))
        }
    }
}

fn texto_de<'a>(o: &'a Objeto, campo: &'static str) -> Result<&'a str, ErrorIdentidad> {
    o.obtener(campo)
        .and_then(Valor::como_texto)
        .ok_or(ErrorIdentidad::FormaInvalida(campo))
}

fn texto_no_vacio<'a>(o: &'a Objeto, campo: &'static str) -> Result<&'a str, ErrorIdentidad> {
    Some(texto_de(o, campo)?)
        .filter(|t| !t.is_empty())
        .ok_or(ErrorIdentidad::FormaInvalida(campo))
}

/// Número entero y finito del documento.
fn entero_de(o: &Objeto, campo: &'static str) -> Result<i64, ErrorIdentidad> {
    o.obtener(campo)
        .and_then(Valor::como_numero)
        .filter(|x| x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e15)
        .map(|x| x as i64)
        .ok_or(ErrorIdentidad::FormaInvalida(campo))
}

/// Pone a cero la copia de la clave privada que queda dentro del documento. Se hace tras
/// serializar o tras leer: sin `unsafe` no hay borrado garantizado, pero sacar el texto del
/// `String` y rellenarlo evita dejar el PEM entero esperando a que el asignador lo reutilice.
fn borrar_clave(documento: &mut Valor) {
    if let Valor::Objeto(o) = documento {
        if let Some(Valor::Texto(pem)) = o.obtener_mut(PRIVKEY_PEM) {
            std::mem::take(pem).into_bytes().fill(0);
        }
    }
}

/// Lee el fichero entero con tope. `None` si no existe.
fn leer_acotado(ruta: &Path) -> Result<Option<Vec<u8>>, ErrorIdentidad> {
    let fichero = match fs::File::open(ruta) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ErrorIdentidad::Io(e.to_string())),
    };
    // Un byte de más para distinguir «justo el tope» de «pasa del tope» sin leer el resto.
    let limite = u64::try_from(MAX_BYTES_DE_IDENTIDAD).unwrap_or(u64::MAX) + 1;
    let mut bytes = Vec::new();
    fichero
        .take(limite)
        .read_to_end(&mut bytes)
        .map_err(|e| ErrorIdentidad::Io(e.to_string()))?;
    if bytes.len() > MAX_BYTES_DE_IDENTIDAD {
        bytes.fill(0);
        return Err(ErrorIdentidad::DemasiadoGrande);
    }
    Ok(Some(bytes))
}

impl Identidad {
    /// Identidad de un nodo recién dado de alta (o con el carnet renovado): `carnet_exp` se lee del
    /// carnet.
    ///
    /// # Errors
    /// [`ErrorIdentidad::FormaInvalida`] si `node_id` o `panel_url` están vacíos o el JWKS no es un
    /// objeto, y [`ErrorIdentidad::CarnetIlegible`] o [`ErrorIdentidad::CarnetSinExp`] si el carnet
    /// no se puede leer.
    pub fn nueva(
        node_id: &str,
        panel_url: &str,
        clave: ClavePrivadaEd25519,
        carnet: &str,
        joined_at_ms: i64,
        panel_jwks: Option<Valor>,
    ) -> Result<Identidad, ErrorIdentidad> {
        if node_id.is_empty() {
            return Err(ErrorIdentidad::FormaInvalida(NODE_ID));
        }
        if panel_url.is_empty() {
            return Err(ErrorIdentidad::FormaInvalida(PANEL_URL));
        }
        if let Some(j) = &panel_jwks {
            validar_jwks(j)?;
        }
        Ok(Identidad {
            node_id: node_id.to_owned(),
            panel_url: panel_url.to_owned(),
            clave,
            carnet: carnet.to_owned(),
            carnet_exp: exp_del_carnet(carnet)?,
            joined_at: joined_at_ms,
            panel_jwks,
        })
    }

    /// Identificador del nodo en el panel.
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// URL base del panel.
    pub fn panel_url(&self) -> &str {
        &self.panel_url
    }

    /// La clave privada del nodo: con ella se firma la prueba de posesión y el apretón.
    pub fn clave(&self) -> &ClavePrivadaEd25519 {
        &self.clave
    }

    /// El carnet vigente (JWT compacto). Es una credencial al portador: no va a un registro.
    pub fn carnet(&self) -> &str {
        &self.carnet
    }

    /// Cuándo caduca el carnet, en segundos epoch (el `exp` del propio carnet).
    pub fn carnet_exp(&self) -> i64 {
        self.carnet_exp
    }

    /// Cuándo se dio de alta el nodo, en ms epoch.
    pub fn joined_at(&self) -> i64 {
        self.joined_at
    }

    /// El JWKS del panel guardado, si ya se tiene.
    pub fn panel_jwks(&self) -> Option<&Valor> {
        self.panel_jwks.as_ref()
    }

    /// Lo que de la identidad puede verse fuera del nodo (`whoAmI` de `hive-identity.js`): id,
    /// caducidad del carnet, alta y panel. Sin clave ni carnet, que son credenciales. Es lo que
    /// enseña la ficha del panel web; vive aquí para que quien lo enseñe no decida por su cuenta
    /// qué campos de la identidad son públicos.
    pub fn a_json_publico(&self) -> Valor {
        objeto([
            (NODE_ID, Valor::Texto(self.node_id.clone())),
            (CARNET_EXP, Valor::Numero(self.carnet_exp as f64)),
            (JOINED_AT, Valor::Numero(self.joined_at as f64)),
            (PANEL_URL, Valor::Texto(self.panel_url.clone())),
        ])
    }

    /// El documento con las claves en el orden de Node.
    fn a_valor(&self) -> Result<Valor, ErrorIdentidad> {
        let pem = self.clave.a_pem();
        let pem = pem.como_texto().ok_or(ErrorIdentidad::Documento)?;
        Ok(objeto([
            (NODE_ID, Valor::Texto(self.node_id.clone())),
            (PANEL_URL, Valor::Texto(self.panel_url.clone())),
            (PRIVKEY_PEM, Valor::Texto(pem.to_owned())),
            (PUBKEY_PEM, Valor::Texto(self.clave.publica().a_pem())),
            (CARNET, Valor::Texto(self.carnet.clone())),
            (CARNET_EXP, Valor::Numero(self.carnet_exp as f64)),
            (JOINED_AT, Valor::Numero(self.joined_at as f64)),
            (PANEL_JWKS, self.panel_jwks.clone().unwrap_or(Valor::Nulo)),
        ]))
    }

    /// Valida un documento ya leído. Un campo desconocido se ignora: el fichero es compartido con
    /// Node, que podría añadir uno.
    fn desde_valor(documento: &Valor) -> Result<Identidad, ErrorIdentidad> {
        let Valor::Objeto(o) = documento else {
            return Err(ErrorIdentidad::Documento);
        };
        let node_id = texto_no_vacio(o, NODE_ID)?;
        let panel_url = texto_no_vacio(o, PANEL_URL)?;
        let clave = ClavePrivadaEd25519::desde_pem(texto_de(o, PRIVKEY_PEM)?)
            .map_err(ErrorIdentidad::ClaveIlegible)?;
        let publica = ClavePublicaEd25519::desde_pem(texto_de(o, PUBKEY_PEM)?)
            .map_err(ErrorIdentidad::ClaveIlegible)?;
        if clave.publica() != &publica {
            return Err(ErrorIdentidad::Incoherente);
        }
        let carnet = texto_de(o, CARNET)?;
        // El campo `carnet_exp` del fichero debe ser un número (forma), pero su valor no se usa:
        // manda el `exp` del carnet.
        entero_de(o, CARNET_EXP)?;
        let joined_at = entero_de(o, JOINED_AT)?;
        let panel_jwks = match o.obtener(PANEL_JWKS) {
            None | Some(Valor::Nulo) => None,
            Some(j) => {
                validar_jwks(j)?;
                Some(j.clone())
            }
        };
        Identidad::nueva(node_id, panel_url, clave, carnet, joined_at, panel_jwks)
    }

    /// Lee la identidad guardada en `ruta`. `None` si el fichero no existe (el nodo no está dado de
    /// alta).
    ///
    /// # Errors
    /// [`ErrorIdentidad::DemasiadoGrande`], [`ErrorIdentidad::Documento`],
    /// [`ErrorIdentidad::FormaInvalida`], [`ErrorIdentidad::ClaveIlegible`],
    /// [`ErrorIdentidad::Incoherente`], los del carnet y [`ErrorIdentidad::Io`].
    pub fn cargar(ruta: &Path) -> Result<Option<Identidad>, ErrorIdentidad> {
        let Some(mut bytes) = leer_acotado(ruta)? else {
            return Ok(None);
        };
        let resultado = match std::str::from_utf8(&bytes) {
            Ok(texto) => leer(texto).map_err(|_| ErrorIdentidad::Documento),
            Err(_) => Err(ErrorIdentidad::Documento),
        };
        bytes.fill(0);
        let mut documento = resultado?;
        let identidad = Identidad::desde_valor(&documento);
        borrar_clave(&mut documento);
        identidad.map(Some)
    }

    /// Guarda la identidad en `ruta` (alta o cambio), de forma atómica y privada. Crea la carpeta
    /// si falta, como Node.
    ///
    /// # Errors
    /// [`ErrorIdentidad::Io`] y [`ErrorIdentidad::Documento`].
    pub fn guardar(&self, ruta: &Path) -> Result<(), ErrorIdentidad> {
        let mut documento = self.a_valor()?;
        let texto = escribir_sangrado(&documento).map_err(|_| ErrorIdentidad::Documento);
        borrar_clave(&mut documento);
        // El texto serializado lleva la clave: se rellena con ceros tras escribirlo.
        let mut bytes = texto?.into_bytes();
        let resultado = match ruta.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(carpeta) => fs::create_dir_all(carpeta),
            None => Ok(()),
        }
        .and_then(|()| escribir_privado(ruta, &bytes));
        bytes.fill(0);
        resultado.map_err(|e| ErrorIdentidad::Io(e.to_string()))
    }

    /// Da de baja el nodo EN ESTA MÁQUINA: borra el fichero de identidad (clave privada incluida).
    /// `true` si había fichero. No revoca nada en el panel (eso lo hace su dueño). Borra también un
    /// fichero ilegible o incoherente: quien da de baja un nodo roto quiere quitarlo de en medio,
    /// no que la orden se niegue a ello.
    ///
    /// # Errors
    /// [`ErrorIdentidad::Io`] si el sistema no deja borrarlo.
    pub fn borrar(ruta: &Path) -> Result<bool, ErrorIdentidad> {
        match fs::remove_file(ruta) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(ErrorIdentidad::Io(e.to_string())),
        }
    }

    /// Cambia el carnet y su `exp`, y el JWKS si se da uno (si no, se conserva el que había). Todo
    /// lo demás queda igual.
    ///
    /// # Errors
    /// Los de [`Identidad::nueva`] para el carnet y el JWKS.
    pub fn con_carnet(
        self,
        carnet: &str,
        panel_jwks: Option<Valor>,
    ) -> Result<Identidad, ErrorIdentidad> {
        Identidad::nueva(
            &self.node_id,
            &self.panel_url,
            self.clave,
            carnet,
            self.joined_at,
            panel_jwks.or(self.panel_jwks),
        )
    }

    /// Renueva el carnet EN DISCO: lee el fichero actual y cambia solo `carnet`, `carnet_exp` y, si
    /// se da, `panel_jwks`. Leer antes de escribir evita pisar con una copia vieja en memoria lo
    /// que haya cambiado otro proceso (la consola `hive` y el demonio comparten el fichero).
    ///
    /// # Errors
    /// [`ErrorIdentidad::SinIdentidad`] si no hay fichero, y los de [`Identidad::cargar`],
    /// [`Identidad::con_carnet`] y [`Identidad::guardar`].
    pub fn renovar_carnet_en_disco(
        ruta: &Path,
        carnet: &str,
        panel_jwks: Option<Valor>,
    ) -> Result<Identidad, ErrorIdentidad> {
        let actual = Identidad::cargar(ruta)?.ok_or(ErrorIdentidad::SinIdentidad)?;
        let nueva = actual.con_carnet(carnet, panel_jwks)?;
        nueva.guardar(ruta)?;
        Ok(nueva)
    }

    /// Cambia solo el JWKS del panel EN DISCO (el refetch del JWKS): mismo criterio de lectura
    /// previa que [`Identidad::renovar_carnet_en_disco`].
    ///
    /// # Errors
    /// [`ErrorIdentidad::SinIdentidad`], [`ErrorIdentidad::FormaInvalida`] si `panel_jwks` no es un
    /// objeto, y los de [`Identidad::cargar`] y [`Identidad::guardar`].
    pub fn guardar_jwks_en_disco(
        ruta: &Path,
        panel_jwks: Valor,
    ) -> Result<Identidad, ErrorIdentidad> {
        validar_jwks(&panel_jwks)?;
        let mut actual = Identidad::cargar(ruta)?.ok_or(ErrorIdentidad::SinIdentidad)?;
        actual.panel_jwks = Some(panel_jwks);
        actual.guardar(ruta)?;
        Ok(actual)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::base64url_codificar;
    use crate::json::escribir;
    use std::path::PathBuf;

    /// Carpeta propia de cada llamada: las pruebas corren en paralelo y varias comparten nombre.
    fn carpeta(nombre: &str) -> PathBuf {
        static CONTADOR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = CONTADOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!(
            "engram-identidad-{nombre}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Un JWT con las reclamaciones dadas; la firma no se verifica aquí.
    fn carnet(reclamaciones: &str) -> String {
        format!(
            "{}.{}.{}",
            base64url_codificar(br#"{"alg":"EdDSA","kid":"k"}"#),
            base64url_codificar(reclamaciones.as_bytes()),
            base64url_codificar(&[7u8; 64])
        )
    }

    fn clave(n: u8) -> ClavePrivadaEd25519 {
        ClavePrivadaEd25519::desde_semilla([n; 32])
    }

    fn jwks() -> Valor {
        leer(r#"{"keys":[{"kty":"OKP","crv":"Ed25519","kid":"k","x":"AAAA"}]}"#).unwrap()
    }

    fn identidad() -> Identidad {
        Identidad::nueva(
            "nodo-a",
            "https://panel.ejemplo.test",
            clave(0xa1),
            &carnet(r#"{"sub":"nodo-a","exp":1780001800}"#),
            1_780_000_000_123,
            Some(jwks()),
        )
        .unwrap()
    }

    #[cfg(windows)]
    use crate::escritura_atomica::apoyo_pruebas::hereda_acl;

    #[test]
    fn ida_y_vuelta_conserva_cada_campo() {
        let d = carpeta("ida-vuelta");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        let leida = Identidad::cargar(&ruta).unwrap().unwrap();
        assert_eq!(leida.node_id(), "nodo-a");
        assert_eq!(leida.panel_url(), "https://panel.ejemplo.test");
        assert_eq!(leida.clave().publica(), clave(0xa1).publica());
        assert_eq!(leida.carnet(), identidad().carnet());
        assert_eq!(leida.carnet_exp(), 1_780_001_800);
        assert_eq!(leida.joined_at(), 1_780_000_000_123);
        assert_eq!(leida.panel_jwks(), Some(&jwks()));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1, "sin temporales");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn borrar_distingue_ausente_presente_e_ilegible() {
        let d = carpeta("borrar");
        let ruta = d.join("hive-identity.json");
        assert_eq!(
            Identidad::borrar(&ruta),
            Ok(false),
            "sin fichero no hay nada que borrar"
        );
        identidad().guardar(&ruta).unwrap();
        assert_eq!(Identidad::borrar(&ruta), Ok(true));
        assert!(!ruta.exists());
        // Una identidad rota también se puede dar de baja: no hay que repararla para quitarla.
        fs::write(&ruta, "{truncada").unwrap();
        assert_eq!(Identidad::borrar(&ruta), Ok(true));
        assert!(!ruta.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// El formato es el de Node: mismas claves, mismo orden, sangría de dos espacios.
    #[test]
    fn el_fichero_tiene_el_formato_de_node() {
        let d = carpeta("formato");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        let texto = fs::read_to_string(&ruta).unwrap();
        let doc = leer(&texto).unwrap();
        let claves: Vec<&str> = doc.como_objeto().unwrap().iter().map(|(k, _)| k).collect();
        assert_eq!(
            claves,
            [
                "node_id",
                "panel_url",
                "privkey_pem",
                "pubkey_pem",
                "carnet",
                "carnet_exp",
                "joined_at",
                "panel_jwks"
            ]
        );
        assert!(texto.starts_with("{\n  \"node_id\": \"nodo-a\",\n"));
        assert!(!texto.ends_with('\n'), "Node no escribe salto final");
        assert_eq!(
            doc.campo("privkey_pem")
                .and_then(Valor::como_texto)
                .unwrap(),
            clave(0xa1).a_pem().como_texto().unwrap()
        );
        assert_eq!(
            doc.campo("pubkey_pem").and_then(Valor::como_texto).unwrap(),
            clave(0xa1).publica().a_pem()
        );
        assert_eq!(
            doc.campo("carnet_exp").and_then(Valor::como_numero),
            Some(1_780_001_800.0)
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sin_fichero_no_hay_identidad_y_crea_la_carpeta_al_guardar() {
        let d = carpeta("ausente");
        assert!(Identidad::cargar(&d.join("no-existe.json"))
            .unwrap()
            .is_none());
        let ruta = d.join("data").join("sub").join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        assert!(Identidad::cargar(&ruta).unwrap().is_some());
        let _ = fs::remove_dir_all(&d);
    }

    /// Causa raíz de Node: el fichero hereda los permisos de la carpeta y la clave privada queda al
    /// alcance de otros usuarios. Un fichero heredado con permisos abiertos debe quedar privado
    /// tras la primera escritura.
    #[test]
    fn el_fichero_nuevo_y_el_heredado_quedan_privados() {
        let d = carpeta("privado");
        #[cfg(windows)]
        crate::escritura_atomica::apoyo_pruebas::hacer_heredable(&d);
        let nuevo = d.join("nuevo.json");
        identidad().guardar(&nuevo).unwrap();
        let heredado = d.join("heredado.json");
        fs::write(&heredado, "{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&heredado, fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(windows)]
        assert!(hereda_acl(&heredado), "el control debería heredar la ACL");
        identidad().guardar(&heredado).unwrap();
        for f in [&nuevo, &heredado] {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
            }
            #[cfg(windows)]
            assert!(
                !hereda_acl(f),
                "{} hereda la ACL de la carpeta",
                f.display()
            );
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// La ficha del panel enseña id, caducidad, alta y panel; jamás la clave ni el carnet.
    #[test]
    fn la_forma_publica_no_lleva_credenciales() {
        let i = identidad();
        let v = i.a_json_publico();
        let o = v.como_objeto().unwrap();
        let claves: Vec<&str> = o.iter().map(|(k, _)| k).collect();
        assert_eq!(
            claves,
            vec!["node_id", "carnet_exp", "joined_at", "panel_url"]
        );
        assert_eq!(
            v.campo("carnet_exp"),
            Some(&Valor::Numero(i.carnet_exp() as f64))
        );
    }

    #[test]
    fn el_carnet_exp_sale_del_carnet_y_no_del_fichero() {
        let d = carpeta("exp");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        // Un `carnet_exp` falso en el fichero (o el que devolviera el panel) no se usa.
        let texto = fs::read_to_string(&ruta)
            .unwrap()
            .replace("1780001800", "9999999999");
        fs::write(&ruta, texto).unwrap();
        assert_eq!(
            Identidad::cargar(&ruta).unwrap().unwrap().carnet_exp(),
            1_780_001_800
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn el_carnet_ha_de_ser_legible_y_traer_exp() {
        let nueva = |c: &str| Identidad::nueva("n", "u", clave(1), c, 0, None);
        assert!(matches!(
            nueva("no-es-un-jwt"),
            Err(ErrorIdentidad::CarnetIlegible(_))
        ));
        assert!(matches!(nueva(""), Err(ErrorIdentidad::CarnetIlegible(_))));
        assert_eq!(
            nueva(&carnet(r#"{"sub":"x"}"#)).unwrap_err(),
            ErrorIdentidad::CarnetSinExp
        );
        assert_eq!(
            nueva(&carnet(r#"{"exp":"5"}"#)).unwrap_err(),
            ErrorIdentidad::CarnetSinExp
        );
        assert_eq!(
            nueva(&carnet(r#"{"exp":1e999}"#)).unwrap_err(),
            ErrorIdentidad::CarnetSinExp
        );
        assert_eq!(
            nueva(&carnet(r#"{"exp":1780001800.9}"#))
                .unwrap()
                .carnet_exp(),
            1_780_001_800
        );
        assert_eq!(
            Identidad::nueva("", "u", clave(1), &carnet(r#"{"exp":1}"#), 0, None).unwrap_err(),
            ErrorIdentidad::FormaInvalida("node_id")
        );
        assert_eq!(
            Identidad::nueva("n", "", clave(1), &carnet(r#"{"exp":1}"#), 0, None).unwrap_err(),
            ErrorIdentidad::FormaInvalida("panel_url")
        );
        assert_eq!(
            Identidad::nueva(
                "n",
                "u",
                clave(1),
                &carnet(r#"{"exp":1}"#),
                0,
                Some(Valor::Nulo)
            )
            .unwrap_err(),
            ErrorIdentidad::FormaInvalida("panel_jwks")
        );
    }

    /// Un documento válido con una pieza cambiada: forma de cada campo.
    fn documento_con(campo: &str, valor: Valor) -> String {
        let d = carpeta("doc");
        let ruta = d.join("i.json");
        identidad().guardar(&ruta).unwrap();
        let mut doc = leer(&fs::read_to_string(&ruta).unwrap()).unwrap();
        let _ = fs::remove_dir_all(&d);
        let Valor::Objeto(o) = &mut doc else {
            panic!("no es objeto")
        };
        if matches!(valor, Valor::Lista(ref l) if l.is_empty()) {
            o.eliminar(campo);
        } else {
            o.insertar(campo, valor);
        }
        escribir(&doc).unwrap()
    }

    fn cargar_texto(nombre: &str, texto: &str) -> Result<Option<Identidad>, ErrorIdentidad> {
        let d = carpeta(nombre);
        let ruta = d.join("i.json");
        fs::write(&ruta, texto).unwrap();
        let r = Identidad::cargar(&ruta);
        let _ = fs::remove_dir_all(&d);
        r
    }

    #[test]
    fn cada_campo_ausente_o_de_otro_tipo_se_rechaza_por_su_nombre() {
        const CAMPOS: [&str; 7] = [
            "node_id",
            "panel_url",
            "privkey_pem",
            "pubkey_pem",
            "carnet",
            "carnet_exp",
            "joined_at",
        ];
        // `Lista` vacía = «quita el campo» en `documento_con`.
        for campo in CAMPOS {
            let t = documento_con(campo, Valor::Lista(vec![]));
            assert_eq!(
                cargar_texto("campo-ausente", &t).unwrap_err(),
                ErrorIdentidad::FormaInvalida(campo),
                "sin {campo}"
            );
            for raro in [
                Valor::Nulo,
                Valor::Booleano(true),
                Valor::Lista(vec![Valor::Nulo]),
                Valor::Objeto(Objeto::new()),
            ] {
                let t = documento_con(campo, raro.clone());
                assert_eq!(
                    cargar_texto("campo-raro", &t).unwrap_err(),
                    ErrorIdentidad::FormaInvalida(campo),
                    "{campo} = {raro:?}"
                );
            }
        }
        // Un número donde va texto y un texto donde va un número.
        for campo in &CAMPOS[..5] {
            let t = documento_con(campo, Valor::Numero(5.0));
            assert_eq!(
                cargar_texto("texto-numero", &t).unwrap_err(),
                ErrorIdentidad::FormaInvalida(campo)
            );
        }
        for campo in &CAMPOS[5..] {
            let t = documento_con(campo, Valor::Texto("5".into()));
            assert_eq!(
                cargar_texto("numero-texto", &t).unwrap_err(),
                ErrorIdentidad::FormaInvalida(campo)
            );
        }
        // Los textos obligatorios no pueden estar vacíos.
        for campo in ["node_id", "panel_url"] {
            let t = documento_con(campo, Valor::Texto(String::new()));
            assert_eq!(
                cargar_texto("texto-vacio", &t).unwrap_err(),
                ErrorIdentidad::FormaInvalida(campo)
            );
        }
        // El JWKS: ausente o nulo vale (alta anterior a F2); un texto o una lista no.
        let ausente = Valor::Lista(vec![]);
        assert!(
            cargar_texto("jwks-ausente", &documento_con("panel_jwks", ausente))
                .unwrap()
                .is_some()
        );
        assert!(
            cargar_texto("jwks-nulo", &documento_con("panel_jwks", Valor::Nulo))
                .unwrap()
                .is_some()
        );
        assert_eq!(
            cargar_texto(
                "jwks-texto",
                &documento_con("panel_jwks", Valor::Texto("x".into()))
            )
            .unwrap_err(),
            ErrorIdentidad::FormaInvalida("panel_jwks")
        );
        // Los números han de ser enteros y finitos.
        assert_eq!(
            cargar_texto(
                "joined-fraccion",
                &documento_con("joined_at", Valor::Numero(1.5))
            )
            .unwrap_err(),
            ErrorIdentidad::FormaInvalida("joined_at")
        );
    }

    #[test]
    fn claves_ilegibles_o_incoherentes_no_se_cargan() {
        assert!(matches!(
            cargar_texto(
                "pem-malo",
                &documento_con("privkey_pem", Valor::Texto("no es un pem".into()))
            )
            .unwrap_err(),
            ErrorIdentidad::ClaveIlegible(_)
        ));
        assert!(matches!(
            cargar_texto(
                "pub-mala",
                &documento_con("pubkey_pem", Valor::Texto("no es un pem".into()))
            )
            .unwrap_err(),
            ErrorIdentidad::ClaveIlegible(_)
        ));
        // La pública de OTRA clave: identidad incoherente, el nodo no firma con ella.
        assert_eq!(
            cargar_texto(
                "incoherente",
                &documento_con("pubkey_pem", Valor::Texto(clave(0xb2).publica().a_pem()))
            )
            .unwrap_err(),
            ErrorIdentidad::Incoherente
        );
    }

    #[test]
    fn el_fichero_se_lee_con_tope_en_su_borde_exacto() {
        let d = carpeta("tope");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        let base = fs::read_to_string(&ruta).unwrap();
        // Relleno de blancos tras el JSON: sigue siendo un documento válido de N bytes exactos.
        let mut justo = base.clone();
        justo.push_str(&" ".repeat(MAX_BYTES_DE_IDENTIDAD - base.len()));
        assert_eq!(justo.len(), MAX_BYTES_DE_IDENTIDAD);
        fs::write(&ruta, &justo).unwrap();
        assert!(Identidad::cargar(&ruta).unwrap().is_some());
        justo.push(' ');
        fs::write(&ruta, &justo).unwrap();
        assert_eq!(
            Identidad::cargar(&ruta).unwrap_err(),
            ErrorIdentidad::DemasiadoGrande
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn basura_no_es_un_documento_y_no_filtra_su_contenido() {
        for (n, texto) in [
            ("vacio", ""),
            ("lista", "[]"),
            ("nulo", "null"),
            ("texto", "\"x\""),
        ] {
            assert_eq!(
                cargar_texto(n, texto).unwrap_err(),
                ErrorIdentidad::Documento,
                "{texto:?}"
            );
        }
        let d = carpeta("no-utf8");
        let ruta = d.join("i.json");
        fs::write(&ruta, [0xff, 0xfe, b'{']).unwrap();
        assert_eq!(
            Identidad::cargar(&ruta).unwrap_err(),
            ErrorIdentidad::Documento
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn renovar_cambia_solo_carnet_exp_y_jwks() {
        let d = carpeta("renovar");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        let nuevo = carnet(r#"{"sub":"nodo-a","exp":1780003600}"#);
        // Sin JWKS nuevo se conserva el que había.
        let r = Identidad::renovar_carnet_en_disco(&ruta, &nuevo, None).unwrap();
        assert_eq!(r.carnet(), nuevo);
        assert_eq!(r.carnet_exp(), 1_780_003_600);
        let leida = Identidad::cargar(&ruta).unwrap().unwrap();
        assert_eq!(leida.carnet(), nuevo);
        assert_eq!(leida.carnet_exp(), 1_780_003_600);
        assert_eq!(leida.panel_jwks(), Some(&jwks()));
        assert_eq!(leida.node_id(), "nodo-a");
        assert_eq!(leida.panel_url(), "https://panel.ejemplo.test");
        assert_eq!(leida.joined_at(), 1_780_000_000_123);
        assert_eq!(leida.clave().publica(), clave(0xa1).publica());
        // Con JWKS nuevo se sustituye.
        let otro = leer(r#"{"keys":[]}"#).unwrap();
        Identidad::renovar_carnet_en_disco(&ruta, &nuevo, Some(otro.clone())).unwrap();
        assert_eq!(
            Identidad::cargar(&ruta).unwrap().unwrap().panel_jwks(),
            Some(&otro)
        );
        // Un carnet ilegible no toca el fichero.
        let antes = fs::read(&ruta).unwrap();
        assert!(Identidad::renovar_carnet_en_disco(&ruta, "basura", None).is_err());
        assert_eq!(fs::read(&ruta).unwrap(), antes);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn refrescar_el_jwks_cambia_solo_el_jwks() {
        let d = carpeta("jwks");
        let ruta = d.join("hive-identity.json");
        identidad().guardar(&ruta).unwrap();
        let otro = leer(r#"{"keys":[{"kid":"nuevo"}]}"#).unwrap();
        Identidad::guardar_jwks_en_disco(&ruta, otro.clone()).unwrap();
        let leida = Identidad::cargar(&ruta).unwrap().unwrap();
        assert_eq!(leida.panel_jwks(), Some(&otro));
        assert_eq!(leida.carnet(), identidad().carnet());
        assert_eq!(
            Identidad::guardar_jwks_en_disco(&ruta, Valor::Lista(vec![])).unwrap_err(),
            ErrorIdentidad::FormaInvalida("panel_jwks")
        );
        assert_eq!(
            Identidad::guardar_jwks_en_disco(&d.join("no-existe.json"), otro).unwrap_err(),
            ErrorIdentidad::SinIdentidad
        );
        assert_eq!(
            Identidad::renovar_carnet_en_disco(&d.join("no-existe.json"), "x", None).unwrap_err(),
            ErrorIdentidad::SinIdentidad
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn la_clave_no_aparece_en_debug_ni_en_los_errores() {
        let i = identidad();
        let pem = i.clave().a_pem();
        let pem = pem.como_texto().unwrap();
        let cuerpo = pem.lines().nth(1).unwrap();
        let visto = format!("{i:?}");
        assert!(
            !visto.contains(cuerpo) && !visto.contains("PRIVATE"),
            "{visto}"
        );
        assert!(!visto.contains(i.carnet()), "el carnet es una credencial");
        for e in [
            ErrorIdentidad::Incoherente,
            ErrorIdentidad::Documento,
            ErrorIdentidad::FormaInvalida("privkey_pem"),
            ErrorIdentidad::SinIdentidad,
        ] {
            assert!(!e.to_string().contains(cuerpo));
        }
    }
}
