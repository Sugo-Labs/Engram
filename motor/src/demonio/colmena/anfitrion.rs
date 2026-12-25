//! El anfitrión del enlace: lo que el hilo de la Colmena le pide al demonio (almacén y registro),
//! resuelto SOBRE los dueños que ya existen. No calcula nada: `emparejar_local` es de
//! `colmena::emparejar`, el SQL de `almacen::colmena`, `almacen::recuperacion` y
//! `almacen::trafico`, y la línea de
//! registro es del [`Registro`](crate::demonio::registro::Registro) del demonio.
//!
//! Por qué `Weak<Estado>` y no `Arc`: el estado del demonio es dueño del puente y el puente del
//! enlace, que mueve este anfitrión a su hilo. Con un `Arc` el estado se sostendría a sí mismo y
//! no se soltaría nunca. Con el apagado en curso (o el estado ya soltado) el anfitrión contesta
//! «demonio apagándose»: el núcleo lo trata como un fallo del almacén (`tengo:false`), nunca
//! como un pánico.
//!
//! Puerta pública (solo para el puente [`super`]): [`AnfitrionDelDemonio`] y
//! [`DEMONIO_APAGANDOSE`].

use std::sync::Weak;

use crate::almacen::trafico::{apuntar, Apunte};
use crate::colmena::emparejar::{emparejar_local, ConfigEmparejado, SparkCompartido};
use crate::colmena::enlace::AnfitrionDelEnlace;
use crate::colmena::nodo::OrdenDeRegistro;
use crate::compat_js::{ahora_ms, dia_local, fecha_de_dia};
use crate::demonio::estado::Estado;
use crate::demonio::eventos::zona::zona_del_usuario;

/// Texto cuando el demonio ya no está para atender al enlace.
pub(super) const DEMONIO_APAGANDOSE: &str = "el demonio se está apagando";

/// El anfitrión que el demonio entrega al enlace.
pub(super) struct AnfitrionDelDemonio {
    estado: Weak<Estado>,
    /// Tope y umbral de lo que se ofrece a una pregunta ajena: se leen una vez al crear el nodo,
    /// como hacía Node en su constructor.
    emparejado: ConfigEmparejado,
}

impl AnfitrionDelDemonio {
    /// Anfitrión sobre `estado` con la configuración de emparejado ya leída.
    pub(super) fn nuevo(estado: Weak<Estado>, emparejado: ConfigEmparejado) -> Self {
        Self { estado, emparejado }
    }
}

impl AnfitrionDelEnlace for AnfitrionDelDemonio {
    fn emparejar(&mut self, vector: &[f32]) -> Result<Vec<SparkCompartido>, String> {
        let estado = self
            .estado
            .upgrade()
            .ok_or_else(|| DEMONIO_APAGANDOSE.to_owned())?;
        estado
            .base
            .con(|a| a.leer(|l| emparejar_local(l, vector, &self.emparejado)))
            .map_err(|e| e.mensaje_cliente())
    }

    fn registrar_entregas(&mut self, orden: &OrdenDeRegistro) -> Result<(), String> {
        let estado = self
            .estado
            .upgrade()
            .ok_or_else(|| DEMONIO_APAGANDOSE.to_owned())?;
        estado
            .base
            .con(|a| {
                a.escribir(|t| {
                    crate::almacen::colmena::registrar_entregas(
                        t,
                        &orden.spark_ids,
                        Some(&orden.ask_id),
                        Some(&orden.to_owner),
                        Some(&orden.to_peer),
                        orden.servido_en_ms,
                    )
                    .map(|_| ())
                })
            })
            .map_err(|e| e.mensaje_cliente())
    }

    /// El día es el del VOLCADO, en la zona con la que luego se lee: lo contado en los 30 s
    /// anteriores a medianoche cae en el día siguiente, y ese desfase se asume.
    fn apuntar_trafico(&mut self, apuntes: &[Apunte]) -> Result<(), String> {
        let estado = self
            .estado
            .upgrade()
            .ok_or_else(|| DEMONIO_APAGANDOSE.to_owned())?;
        let ahora = ahora_ms();
        let zona = zona_del_usuario(&estado.opciones.config, ahora).zona;
        let dia = dia_local(ahora, zona)
            .map(fecha_de_dia)
            .ok_or_else(|| "el reloj del sistema no da una fecha".to_owned())?;
        estado
            .base
            .con(|a| a.escribir(|t| apuntar(t, &dia, apuntes)))
            .map_err(|e| e.mensaje_cliente())
    }

    fn registrar(&mut self, linea: &str) {
        if let Some(estado) = self.estado.upgrade() {
            estado.log(linea);
        }
    }
}
