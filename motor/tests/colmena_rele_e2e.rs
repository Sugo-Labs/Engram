// Código de prueba: un pánico ES el fallo de la prueba, también en los ayudantes del banco.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! Pruebas de extremo a extremo del enlace de la Colmena (7.3 y 7.4 de la especificación del relé)
//! contra el bróker de prueba (en el propio proceso, `colmena_e2e/broker`) con su panel falso.
//!
//! Por responsabilidad: `flujo` (la entrega con dos y tres enlaces, el aval y las líneas de
//! registro), `adversos` (cada modo hostil del bróker, la trama de 98 305 bytes y `no_autorizado`),
//! `vida` (caída y reconexión, `reauth`, apagado acotado, pánico, revocación, renovación y rotación
//! de la clave del panel), `cruce_node` (los mismos nodos contra el bróker REAL de Node como proceso
//! hijo; se omite con aviso solo si se declara la renuncia) y `medida` (7.6, ignorada: se lanza a
//! mano). El banco vive en `colmena_e2e/mod.rs`.

mod colmena_e2e;
mod comun;
