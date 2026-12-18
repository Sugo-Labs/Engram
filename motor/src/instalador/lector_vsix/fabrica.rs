//! Fábrica de VSIX mínimas para las pruebas (de este lector y de quien decide con él): zips
//! escritos a mano con los campos a la vista para poder falsearlos. Nada de disco ajeno ni de red.

use super::crc32::crc32;
use super::{ALMACENADO, DEFLATE, FIRMA_CENTRAL, FIRMA_FIN, FIRMA_LOCAL, NOMBRE_PACKAGE_JSON};

/// `package.json` de muestra y el mismo comprimido con un bloque deflate DINÁMICO por zlib (con
/// referencias hacia atrás): lo que sale de un empaquetador real.
pub(crate) const DINAMICO: (&[u8], &str) = (
    &[
        0x75, 0x90, 0x41, 0x4e, 0xc3, 0x30, 0x10, 0x45, 0xaf, 0x62, 0x79, 0x1d, 0xdc, 0x76, 0xc1,
        0x82, 0x6e, 0x51, 0x61, 0xd7, 0x2e, 0x2a, 0x56, 0xa8, 0x48, 0x13, 0x7b, 0x54, 0x06, 0x39,
        0x76, 0x64, 0x4f, 0x22, 0x4a, 0x95, 0x53, 0x71, 0x04, 0x2e, 0x86, 0x27, 0xa1, 0x55, 0x85,
        0x94, 0x9d, 0xed, 0x3f, 0xff, 0xcf, 0xf3, 0x3f, 0xeb, 0x00, 0x0d, 0xea, 0xb5, 0xce, 0xdd,
        0x31, 0xde, 0x61, 0x38, 0x26, 0x68, 0x74, 0xa5, 0x1d, 0xe5, 0xd6, 0xc3, 0x69, 0x3b, 0x69,
        0xfb, 0x97, 0xe7, 0x9d, 0xda, 0x5c, 0x35, 0xcc, 0x36, 0x51, 0xcb, 0x14, 0x43, 0xd1, 0x1e,
        0x31, 0x70, 0x8a, 0xca, 0xa1, 0xb2, 0x51, 0x4e, 0x5e, 0x8e, 0x37, 0x86, 0xb5, 0xc2, 0xcc,
        0xe0, 0x62, 0xa5, 0x32, 0xf8, 0xce, 0xa9, 0x93, 0x6a, 0x21, 0x31, 0xca, 0x94, 0x07, 0x05,
        0xad, 0x27, 0x0b, 0x96, 0x7e, 0xbe, 0x83, 0x29, 0xd1, 0x3d, 0xa6, 0x3c, 0xc5, 0xde, 0x9b,
        0x95, 0x59, 0x96, 0x97, 0xb6, 0xab, 0x3d, 0xe5, 0x77, 0x4c, 0x17, 0x44, 0x0f, 0x75, 0x2e,
        0xef, 0x85, 0x94, 0x02, 0x66, 0xbd, 0x3e, 0xeb, 0x3e, 0xdb, 0xe8, 0x04, 0xf3, 0x6d, 0x65,
        0x1e, 0x96, 0xc5, 0x35, 0x54, 0xda, 0x02, 0xe3, 0x31, 0x26, 0x92, 0x89, 0x57, 0xbd, 0x63,
        0x09, 0x38, 0x54, 0x1a, 0x2c, 0x53, 0x0f, 0x42, 0xbe, 0xe9, 0x0b, 0xf7, 0x28, 0xc6, 0xb0,
        0xe7, 0x42, 0xd4, 0xb5, 0x4f, 0x14, 0x64, 0x93, 0x93, 0xc1, 0x06, 0x48, 0x28, 0xcc, 0xa2,
        0x14, 0xc1, 0x0b, 0xfc, 0x64, 0x0c, 0x02, 0x66, 0x3e, 0x64, 0xf7, 0xf8, 0x51, 0xaa, 0x3b,
        0x9e, 0xf6, 0xdb, 0xd8, 0x34, 0x10, 0x9c, 0x84, 0x5d, 0x2f, 0x7f, 0xb4, 0x53, 0x05, 0x66,
        0x6a, 0xa0, 0x38, 0x99, 0xd8, 0xff, 0x2b, 0xf4, 0xd2, 0x4f, 0xa1, 0x9e, 0x71, 0x8f, 0xbd,
        0xcd, 0x99, 0x27, 0x71, 0xd6, 0x9b, 0xb0, 0xb4, 0x0d, 0x69, 0xce, 0x7d, 0x91, 0x67, 0xfd,
        0xa5, 0xb0, 0x0e, 0x3c, 0x7d, 0xcd, 0x47, 0xdc, 0x4c, 0x0c, 0x87, 0x61, 0xf8, 0x05,
    ],
    r#"{"name":"sugo-engram","displayName":"SUGO Engram","description":"Centro de control de SUGO Engram: estado, salud y parte de la aplicación.","version":"5.1.0","publisher":"sugo-labs","engines":{"vscode":"^1.90.0"},"categories":["Other"],"activationEvents":["onStartupFinished"],"main":"./dist/extension.js","contributes":{"commands":[{"command":"sugoEngram.estado","title":"SUGO Engram: estado"},{"command":"sugoEngram.salud","title":"SUGO Engram: salud"},{"command":"sugoEngram.reparar","title":"SUGO Engram: reparar"},{"command":"sugoEngram.actualizar","title":"SUGO Engram: actualizar"}]}}"#,
);

/// Una entrada del zip de prueba, con sus campos tal cual se escriben (para poder falsearlos).
#[derive(Clone)]
pub(crate) struct Miembro {
    pub nombre: Vec<u8>,
    pub metodo: u16,
    pub marcas: u16,
    pub crudos: Vec<u8>,
    pub crc: u32,
    pub descomprimido: u32,
}

/// Entrada almacenada (sin comprimir) con su CRC correcto.
pub(crate) fn almacenado(nombre: &str, datos: &[u8]) -> Miembro {
    Miembro {
        nombre: nombre.as_bytes().to_vec(),
        metodo: ALMACENADO,
        marcas: 0,
        crudos: datos.to_vec(),
        crc: crc32(datos),
        descomprimido: u32::try_from(datos.len()).unwrap(),
    }
}

/// `extension/package.json` comprimido con deflate dinámico ([`DINAMICO`]).
pub(crate) fn deflate_dinamico() -> Miembro {
    let (crudos, claro) = DINAMICO;
    Miembro {
        nombre: NOMBRE_PACKAGE_JSON.to_vec(),
        metodo: DEFLATE,
        marcas: 0,
        crudos: crudos.to_vec(),
        crc: crc32(claro.as_bytes()),
        descomprimido: u32::try_from(claro.len()).unwrap(),
    }
}

/// `package.json` mínimo con la versión dada.
pub(crate) fn package_json(version: &str) -> Vec<u8> {
    format!(r#"{{"name":"sugo-engram","version":"{version}"}}"#).into_bytes()
}

/// Zip con las entradas dadas: cabeceras locales y datos, directorio central y su fin, con el
/// `comentario` dado.
pub(crate) fn zip_con(miembros: &[Miembro], comentario: &[u8]) -> Vec<u8> {
    let mut z = Vec::new();
    let mut central = Vec::new();
    let u16b = |v: usize| u16::try_from(v).unwrap().to_le_bytes();
    let u32b = |v: usize| u32::try_from(v).unwrap().to_le_bytes();
    for m in miembros {
        let local = z.len();
        z.extend(FIRMA_LOCAL.to_le_bytes());
        z.extend(20u16.to_le_bytes()); // versión necesaria
        z.extend(m.marcas.to_le_bytes());
        z.extend(m.metodo.to_le_bytes());
        z.extend([0u8; 4]); // hora y fecha
        z.extend(m.crc.to_le_bytes());
        z.extend(u32b(m.crudos.len()));
        z.extend(m.descomprimido.to_le_bytes());
        z.extend(u16b(m.nombre.len()));
        z.extend(0u16.to_le_bytes()); // extra
        z.extend(&m.nombre);
        z.extend(&m.crudos);

        central.extend(FIRMA_CENTRAL.to_le_bytes());
        central.extend(20u16.to_le_bytes()); // versión que lo hizo
        central.extend(20u16.to_le_bytes()); // versión necesaria
        central.extend(m.marcas.to_le_bytes());
        central.extend(m.metodo.to_le_bytes());
        central.extend([0u8; 4]);
        central.extend(m.crc.to_le_bytes());
        central.extend(u32b(m.crudos.len()));
        central.extend(m.descomprimido.to_le_bytes());
        central.extend(u16b(m.nombre.len()));
        central.extend([0u8; 2 + 2 + 2 + 2 + 4]); // extra, comentario, disco, atributos
        central.extend(u32b(local));
        central.extend(&m.nombre);
    }
    let inicio = z.len();
    z.extend(&central);
    z.extend(FIRMA_FIN.to_le_bytes());
    z.extend([0u8; 4]); // discos
    z.extend(u16b(miembros.len()));
    z.extend(u16b(miembros.len()));
    z.extend(u32b(central.len()));
    z.extend(u32b(inicio));
    z.extend(u16b(comentario.len()));
    z.extend(comentario);
    z
}

/// Zip sin comentario.
pub(crate) fn zip(miembros: &[Miembro]) -> Vec<u8> {
    zip_con(miembros, b"")
}

/// VSIX típica: otras entradas alrededor del `package.json`.
pub(crate) fn vsix_tipica(package: Miembro) -> Vec<u8> {
    zip(&[
        almacenado("[Content_Types].xml", b"<Types/>"),
        almacenado("extension.vsixmanifest", b"<PackageManifest/>"),
        package,
        almacenado("extension/dist/extension.js", b"exports.activate=()=>{};"),
    ])
}

/// VSIX válida cuyo `extension/package.json` declara `version`.
pub(crate) fn vsix_de_version(version: &str) -> Vec<u8> {
    vsix_tipica(almacenado("extension/package.json", &package_json(version)))
}
