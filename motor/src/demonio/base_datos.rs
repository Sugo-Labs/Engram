//! El almacén DENTRO del demonio: única instancia abierta en escritura y su ciclo de vida.
//!
//! [`crate::almacen::Almacen`] es la ÚNICA puerta al fichero, al esquema, a las transacciones y al
//! índice de vectores; este módulo solo decide quién lo tiene y cuándo se abre y se cierra. El
//! demonio no ejecuta SQL ni conoce tablas: pide las cosas a través de [`BaseDelDemonio::con`].
//!
//! Por qué un `Mutex<Option<Almacen>>` y no varias conexiones (especificación del almacén §7.2): las
//! operaciones duran fracciones de milisegundo y lo caro (embeber, reordenar) va siempre fuera del
//! cerrojo; con varias conexiones un lector en mitad de su instantánea vería el índice en memoria
//! ya actualizado por otro hilo. El `Option` existe porque el cierre necesita la propiedad del
//! almacén para cerrarlo con [`crate::almacen::Almacen::cerrar`]; tras cerrar, una petición tardía
//! recibe un error en vez de tocar una conexión muerta.
//!
//! Instancia única: este módulo NO decide si hay otro demonio. Quien llega aquí ya ganó el enlace
//! del extremo ([`super::instancia`]), que es el cerrojo de instancia única, así que un segundo
//! demonio se niega antes de abrir el fichero (la regla tiene un solo dueño). La consola abre por
//! la misma [`Almacen::abrir`], con su comprobación de fichero propio.
//!
//! Puerta pública: [`BaseDelDemonio`].

use super::opciones::Opciones;
use super::registro::Registro;
use crate::almacen::nombres_proyecto::recoger_rezagadas;
use crate::almacen::{Almacen, ModoAlmacen, Opciones as OpcionesAlmacen};
use crate::error::{ErrorAlmacen, ErrorDemonio};
use crate::herramientas::Base;
use crate::sincro::bloquear;
use crate::tuberia::ContextoRutas;
use std::path::PathBuf;
use std::sync::Mutex;

/// El almacén abierto por el demonio.
pub struct BaseDelDemonio {
    almacen: Mutex<Option<Almacen>>,
}

/// Las herramientas piden el almacén por la misma puerta que el resto del demonio.
impl Base for BaseDelDemonio {
    fn con<T>(
        &self,
        f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        BaseDelDemonio::con(self, f)
    }
}

impl BaseDelDemonio {
    /// Abre (y migra, si hace falta) el fichero de `opciones.ruta_bd` en modo demonio y deja en el
    /// registro cómo quedó: una línea de salud y un aviso por cada cosa que `health` debe contar.
    ///
    /// La ruta se resuelve con el mismo contexto que el extremo, el testigo y el registro, para que
    /// los cuatro hablen de la misma carpeta aunque la ruta configurada sea relativa.
    ///
    /// # Errors
    /// [`ErrorDemonio::Arranque`] si el fichero no se puede abrir: no es de Engram, su esquema es
    /// más nuevo que el de este ejecutable, está corrupto o no se pudo migrar. El demonio no
    /// arranca sin almacén: servir sin él daría errores a cada petición.
    pub(super) fn abrir(opciones: &Opciones, registro: &Registro) -> Result<Self, ErrorDemonio> {
        let ruta = PathBuf::from(
            ContextoRutas::del_proceso().resolver(&opciones.ruta_bd.to_string_lossy()),
        );
        // Perfil activo y severidad desde la configuración DEL DEMONIO (no del entorno suelto).
        let mut o = OpcionesAlmacen::nuevas(ruta.clone()).segun_config(&opciones.config);
        o.modo = ModoAlmacen::Demonio;
        let (mut almacen, apertura) = Almacen::abrir(o).map_err(|e| {
            ErrorDemonio::Arranque(format!(
                "no se pudo abrir el almacén {}: {e}",
                ruta.display()
            ))
        })?;
        // Una migración del corpus (p. ej. el de Node) debe quedar en el registro con la ruta de la
        // copia previa: sin esta línea quien lee el log no sabe que el fichero cambió de esquema.
        if let Some(aviso) = apertura.aviso_de_migracion() {
            registro.escribir(&format!("[engramd] {aviso}"));
        }
        // La salud se pide a la puerta, no se recalcula aquí; si falla solo se pierde la línea
        // informativa: el almacén ya abrió y funciona.
        match almacen.salud() {
            Ok(s) => registro.escribir(&format!(
                "[engramd] almacén abierto · esquema {} · {} memorias ({} activas) · vectores {}/{} (trigger/lesson)",
                s.version_esquema, s.memorias, s.memorias_activas, s.vectores[0], s.vectores[1]
            )),
            Err(e) => registro.escribir(&format!(
                "[engramd] aviso: no se pudo leer la salud del almacén recién abierto: {e}"
            )),
        }
        // El aviso de Node al abrir con otro embebedor que el del corpus; con `STRICT` ni se llega
        // aquí (la apertura falla y el demonio no arranca).
        if let Some(aviso) = apertura.aviso_de_perfil() {
            registro.escribir(&aviso);
        }
        for aviso in &apertura.avisos {
            registro.escribir(&format!("[engramd] aviso del almacén: {aviso}"));
        }
        // Un fallo aquí no impide servir: esas filas siguen en la base y se reintenta al arrancar.
        match recoger_rezagadas(&mut almacen) {
            Ok(0) => {}
            Ok(n) => registro.escribir(&format!(
                "[engramd] {n} filas que seguían con un nombre de proyecto antiguo han pasado al actual"
            )),
            Err(e) => registro.escribir(&format!(
                "[engramd] aviso: no se pudieron recoger las filas con un nombre de proyecto antiguo: {}",
                e.mensaje_cliente()
            )),
        }
        Ok(Self {
            almacen: Mutex::new(Some(almacen)),
        })
    }

    /// Ejecuta `f` con el almacén a solas: nadie más lo usa mientras dura. `f` debe ser corta; lo
    /// caro (embeber, reordenar) se hace antes, fuera de aquí.
    ///
    /// # Errors
    /// Lo que devuelva `f`, o [`ErrorAlmacen::Regla`] si el demonio ya cerró el almacén (apagado en
    /// curso).
    pub fn con<T>(
        &self,
        f: impl FnOnce(&mut Almacen) -> Result<T, ErrorAlmacen>,
    ) -> Result<T, ErrorAlmacen> {
        match bloquear(&self.almacen).as_mut() {
            Some(a) => f(a),
            None => Err(ErrorAlmacen::regla(
                "el almacén está cerrado: el demonio se está apagando",
            )),
        }
    }

    /// Cierra el almacén (idempotente): SQLite consolida y borra el WAL al cerrar la última
    /// conexión. Un fallo se registra y no impide el resto del apagado.
    pub(super) fn cerrar(&self, registro: &Registro) {
        let almacen = bloquear(&self.almacen).take();
        if let Some(a) = almacen {
            match a.cerrar() {
                Ok(()) => registro.escribir("[engramd] almacén cerrado"),
                Err(e) => registro.escribir(&format!(
                    "[engramd] error cerrando el almacén (el apagado sigue): {e}"
                )),
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::config::Config;

    fn opciones(c: &Carpeta, pares: &[(&str, &str)]) -> Opciones {
        Opciones::nuevas(
            c.fichero("m.db"),
            c.ruta(),
            Config::desde_pares(pares.iter().copied()),
        )
    }

    fn registro(c: &Carpeta) -> Registro {
        Registro::nuevo(c.fichero("daemon.log"), false)
    }

    fn log(c: &Carpeta) -> String {
        std::fs::read_to_string(c.fichero("daemon.log")).unwrap_or_default()
    }

    /// Deja el corpus sellado con un embebedor que no es el activo.
    fn sellar_otro(c: &Carpeta) {
        drop(BaseDelDemonio::abrir(&opciones(c, &[]), &registro(c)).unwrap());
        let a = crate::almacen::pruebas_comunes::abrir(&c.fichero("m.db"));
        crate::almacen::meta::fijar_en(&a, "embed_backend", "e5").unwrap();
    }

    #[test]
    fn el_demonio_avisa_en_su_registro_si_el_perfil_no_coincide() {
        let c = Carpeta::nueva();
        sellar_otro(&c);
        BaseDelDemonio::abrir(&opciones(&c, &[]), &registro(&c)).unwrap();
        assert!(
            log(&c).contains("PERFIL DE EMBEBEDOR INCOMPATIBLE"),
            "{}",
            log(&c)
        );
    }

    /// Caza: un programa anterior a las uniones deja filas con el nombre viejo, que no saldrían con
    /// ninguno de los dos nombres.
    #[test]
    fn al_arrancar_recoge_lo_que_sigue_con_un_nombre_de_proyecto_antiguo() {
        use crate::almacen::memorias::{alta, NuevaMemoria};
        use crate::almacen::nombres_proyecto::unir;
        let c = Carpeta::nueva();
        let base = BaseDelDemonio::abrir(&opciones(&c, &[]), &registro(&c)).unwrap();
        base.con(|a| {
            a.escribir(|t| {
                alta(
                    t,
                    &NuevaMemoria {
                        trigger: "una".to_owned(),
                        lesson: "lección".to_owned(),
                        project_scope: Some("Viejo".to_owned()),
                        vector: crate::almacen::pruebas_comunes::vector_de_semilla(
                            1,
                            crate::almacen::PERFIL_POR_DEFECTO.dimension,
                        ),
                        ..Default::default()
                    },
                )?;
                unir(t, "Viejo", "Nuevo")?;
                t.conexion()
                    .preparar("UPDATE memories SET project_scope = 'Viejo'")?
                    .ejecutar(&[])?;
                Ok(())
            })
        })
        .unwrap();
        drop(base);
        let aviso = "1 filas que seguían con un nombre de proyecto antiguo";
        drop(BaseDelDemonio::abrir(&opciones(&c, &[]), &registro(&c)).unwrap());
        assert_eq!(log(&c).matches(aviso).count(), 1, "{}", log(&c));
        drop(BaseDelDemonio::abrir(&opciones(&c, &[]), &registro(&c)).unwrap());
        assert_eq!(log(&c).matches(aviso).count(), 1, "{}", log(&c));
    }

    #[test]
    fn con_strict_el_demonio_no_arranca() {
        let c = Carpeta::nueva();
        sellar_otro(&c);
        let e = BaseDelDemonio::abrir(
            &opciones(&c, &[("ENGRAM_EMBEDDER_STRICT", "1")]),
            &registro(&c),
        )
        .err()
        .expect("STRICT impide abrir");
        assert!(
            e.to_string().contains("PERFIL DE EMBEBEDOR INCOMPATIBLE"),
            "{e}"
        );
    }
}
