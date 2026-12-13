//! Testigo de autenticación del demonio: el secreto de 32 bytes que solo conoce quien puede leer
//! `daemon.token` (junto a la base de datos) y con el que se firma el saludo mutuo.
//!
//! Seguridad (cada punto con su causa):
//!
//! - Aleatorio del sistema (32 bytes, 64 caracteres hexadecimales), nuevo en cada arranque: un
//!   testigo viejo filtrado deja de valer en cuanto el demonio se reinicia.
//! - Creación EXCLUSIVA (`O_CREAT|O_EXCL` / `CREATE_NEW`): si el fichero «reaparece» entre el
//!   borrado del anterior y la creación, o alguien dejó en su sitio un enlace simbólico apuntando a
//!   otro fichero, la creación FALLA en vez de escribir a ciegas en el destino del enlace.
//!   Que falle es una señal de manipulación o carrera y el arranque aborta.
//! - Permisos restringidos desde la creación, sin ventana: en Unix modo 0600 en la propia
//!   llamada; en Windows el fichero nace con un descriptor que solo concede acceso al usuario
//!   actual (el modo de Unix no existe allí y Node lo pasaba «de adorno»).
//! - Nunca se escribe en el registro ni en ningún mensaje de error: ni el valor ni ningún
//!   fragmento. La comparación con las pruebas de los clientes es en tiempo constante
//!   (`tuberia::saludo::pruebas_iguales`).
//! - Al apagar, el fichero solo se borra si su contenido sigue siendo el nuestro. CAUSA RAÍZ (Node,
//!   caso 2026-07-17, reinicio del servicio): el demonio moribundo terminaba su limpieza DESPUÉS
//!   de que el nuevo escribiera su testigo, y borrarlo a ciegas dejaba a todos los clientes sordos
//!   con el demonio nuevo sano.
//!
//! La carpeta del testigo debe existir ya (la crea el arranque del demonio, que es quien decide
//! qué hacer si no existe: ver R-3 en [`super::ciclo`]). Sin ella la creación fallaría con un
//! mensaje engañoso («posible manipulación o carrera»), que es justo lo que pasaba en Node.
//!
//! Puerta pública: [`Testigo`].

use crate::cifra::{bytes_aleatorios, hex_codificar};
use crate::error::ErrorDemonio;
use crate::escritura_atomica::crear_privado;
use crate::lectura_acotada::leer_acotado;
use crate::tuberia::saludo::TOPE_TESTIGO;
use std::io::Write;
use std::path::{Path, PathBuf};

/// El testigo vivo de este arranque y su fichero.
pub struct Testigo {
    ruta: PathBuf,
    valor: String,
}

impl Testigo {
    /// Genera un testigo nuevo y lo escribe en `ruta`, sustituyendo uno anterior.
    ///
    /// # Errors
    ///
    /// [`ErrorDemonio::TestigoInseguro`] si no se puede crear en exclusiva;
    /// [`ErrorDemonio::Arranque`] si no hay aleatorio del sistema.
    pub fn crear(ruta: &Path) -> Result<Self, ErrorDemonio> {
        let bytes = bytes_aleatorios(32).map_err(|e| {
            ErrorDemonio::Arranque(format!("no hay aleatorio del sistema para el testigo: {e}"))
        })?;
        let valor = hex_codificar(&bytes);
        // Un testigo anterior (de un cierre no limpio) se retira: `create_new` fallaría si siguiera.
        let _ = std::fs::remove_file(ruta);
        let inseguro = |e: std::io::Error| {
            ErrorDemonio::TestigoInseguro(format!(
                "no pude escribir el testigo de forma segura (creación exclusiva) en {} — posible manipulación o carrera: {e}",
                ruta.display()
            ))
        };
        let mut fichero = crear_privado(ruta).map_err(inseguro)?;
        // Sin salto de línea final: es el formato del demonio de Node y lo que leen sus clientes.
        if let Err(e) = fichero.write_all(valor.as_bytes()) {
            // Un testigo a medias nunca debe quedar en disco: ni el cliente ni el sondeo lo
            // distinguirían de uno válido y el saludo fallaría de forma inexplicable.
            drop(fichero);
            let _ = std::fs::remove_file(ruta);
            return Err(inseguro(e));
        }
        Ok(Self {
            ruta: ruta.to_path_buf(),
            valor,
        })
    }

    /// Valor del testigo (la clave del HMAC del saludo). Nunca debe ir a un registro.
    pub fn valor(&self) -> &str {
        &self.valor
    }

    /// Ruta del fichero del testigo.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// Borra el fichero SOLO si su contenido sigue siendo el de este arranque (ver la cabecera).
    /// Devuelve si lo borró. Un fichero ausente o ilegible no es un error.
    pub fn retirar(&self) -> bool {
        // Con tope: el valor propio mide 64 bytes; uno mayor ya no es el nuestro.
        match leer_acotado(&self.ruta, TOPE_TESTIGO) {
            Ok(contenido) if contenido == self.valor.as_bytes() => {
                std::fs::remove_file(&self.ruta).is_ok()
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-testigo-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn testigo_de_64_hexadecimales_sin_salto_de_linea() {
        let d = carpeta("forma");
        let t = Testigo::crear(&d.join("daemon.token")).unwrap();
        assert_eq!(t.valor().len(), 64);
        assert!(t.valor().bytes().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(std::fs::read_to_string(t.ruta()).unwrap(), t.valor());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn cada_arranque_cambia_y_sustituye_al_anterior() {
        let d = carpeta("sustituye");
        let a = Testigo::crear(&d.join("daemon.token")).unwrap();
        let b = Testigo::crear(&d.join("daemon.token")).unwrap();
        assert_ne!(a.valor(), b.valor());
        assert_eq!(std::fs::read_to_string(b.ruta()).unwrap(), b.valor());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn retirar_solo_borra_el_propio() {
        let d = carpeta("retirar");
        let ruta = d.join("daemon.token");
        let viejo = Testigo::crear(&ruta).unwrap();
        // Un reinicio solapado: el testigo nuevo ya está en disco cuando el viejo termina.
        let nuevo = Testigo::crear(&ruta).unwrap();
        assert!(
            !viejo.retirar(),
            "no debe borrar el testigo del demonio nuevo"
        );
        assert!(ruta.exists());
        assert!(nuevo.retirar());
        assert!(!ruta.exists());
        assert!(!nuevo.retirar(), "ya no está: no es un error");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn permisos_0600() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("permisos");
        let t = Testigo::crear(&d.join("daemon.token")).unwrap();
        let modo = std::fs::metadata(t.ruta()).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o600);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// El testigo no se puede crear sobre un enlace simbólico que alguien dejó en su sitio: la
    /// creación exclusiva no lo sigue. (Se prueba retirando el enlace antes, como hace `crear`;
    /// lo que importa es que el fichero final es nuestro y no el destino del enlace.)
    #[cfg(unix)]
    #[test]
    fn no_escribe_en_el_destino_de_un_enlace() {
        let d = carpeta("enlace");
        let ajeno = d.join("ajeno.txt");
        std::fs::write(&ajeno, "intacto").unwrap();
        std::os::unix::fs::symlink(&ajeno, d.join("daemon.token")).unwrap();
        let t = Testigo::crear(&d.join("daemon.token")).unwrap();
        assert_eq!(std::fs::read_to_string(&ajeno).unwrap(), "intacto");
        assert_eq!(std::fs::read_to_string(t.ruta()).unwrap(), t.valor());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
