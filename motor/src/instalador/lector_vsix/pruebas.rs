//! Pruebas del lector de VSIX sobre las VSIX mínimas de la fábrica.

use super::fabrica::*;
use super::*;
use std::io::Cursor;

fn leer(bytes: &[u8]) -> Result<Version, ErrorVsix> {
    version_de(&mut Cursor::new(bytes))
}

/// Posición del registro de fin del directorio central (al final, sin comentario).
fn fin(z: &[u8]) -> usize {
    z.len() - LARGO_FIN
}

/// Escribe `valor` en `z` desde `p`.
fn poner(z: &mut [u8], p: usize, valor: &[u8]) {
    z.get_mut(p..p + valor.len())
        .unwrap()
        .copy_from_slice(valor);
}

#[test]
fn almacenada_y_deflate_dan_la_version() {
    let almacenada = vsix_tipica(almacenado("extension/package.json", &package_json("5.1.0")));
    assert_eq!(leer(&almacenada), Ok(Version::nueva(5, 1, 0)));
    assert_eq!(
        leer(&vsix_tipica(deflate_dinamico())),
        Ok(Version::nueva(5, 1, 0))
    );
}

#[test]
fn sin_la_entrada_o_con_otra_parecida() {
    let z = zip(&[
        almacenado("extension.vsixmanifest", b"<PackageManifest/>"),
        almacenado("package.json", &package_json("5.1.0")),
        almacenado("extension/Package.json", &package_json("5.1.0")),
    ]);
    assert_eq!(leer(&z), Err(ErrorVsix::SinPackageJson));
}

#[test]
fn duplicada_es_ambigua() {
    let p = almacenado("extension/package.json", &package_json("5.1.0"));
    let z = zip(&[p.clone(), p]);
    assert_eq!(leer(&z), Err(ErrorVsix::PackageJsonDuplicado));
}

#[test]
fn crc_malo() {
    let mut p = deflate_dinamico();
    p.crc ^= 1;
    assert_eq!(leer(&vsix_tipica(p)), Err(ErrorVsix::Crc));
}

#[test]
fn truncada_no_es_zip() {
    let z = vsix_tipica(deflate_dinamico());
    assert_eq!(leer(z.get(..z.len() - 1).unwrap()), Err(ErrorVsix::NoEsZip));
    assert_eq!(leer(z.get(..10).unwrap()), Err(ErrorVsix::NoEsZip));
    assert_eq!(leer(b""), Err(ErrorVsix::NoEsZip));
}

#[test]
fn tamanos_declarados_absurdos() {
    let mut p = almacenado("extension/package.json", &package_json("5.1.0"));
    p.descomprimido = 0x7FFF_FFFF;
    assert!(matches!(leer(&vsix_tipica(p)), Err(ErrorVsix::Tamano(_))));
    let mut p = deflate_dinamico();
    p.descomprimido = 3;
    assert!(matches!(
        leer(&vsix_tipica(p)),
        Err(ErrorVsix::Inflado(ErrorInflado::ExcedeTope))
    ));
    let mut p = deflate_dinamico();
    p.descomprimido += 10;
    assert_eq!(
        leer(&vsix_tipica(p)),
        Err(ErrorVsix::Corrupta("tamaño descomprimido"))
    );
    let mut p = deflate_dinamico();
    p.descomprimido = 0xFFFF_FFFF;
    assert_eq!(leer(&vsix_tipica(p)), Err(ErrorVsix::Zip64));
    // Comprimido mayor que lo que queda de fichero.
    let mut z = vsix_tipica(deflate_dinamico());
    let inicio = usize::try_from(u32_en(&z, fin(&z) + 16).unwrap()).unwrap();
    let central_pkg =
        inicio + 2 * LARGO_CENTRAL + "[Content_Types].xml".len() + "extension.vsixmanifest".len();
    assert_eq!(u32_en(&z, central_pkg), Some(FIRMA_CENTRAL));
    poner(&mut z, central_pkg + 20, &400_000u32.to_le_bytes());
    assert_eq!(
        leer(&z),
        Err(ErrorVsix::Corrupta("datos de la entrada fuera del fichero"))
    );
}

#[test]
fn directorio_central_corrupto() {
    let base = vsix_tipica(deflate_dinamico());
    let f = fin(&base);
    let inicio = usize::try_from(u32_en(&base, f + 16).unwrap()).unwrap();
    // Firma de la primera entrada rota.
    let mut z = base.clone();
    poner(&mut z, inicio, b"XXXX");
    assert_eq!(leer(&z), Err(ErrorVsix::Corrupta("directorio central")));
    // Una entrada de más en el recuento.
    let mut z = base.clone();
    poner(&mut z, f + 8, &5u16.to_le_bytes());
    poner(&mut z, f + 10, &5u16.to_le_bytes());
    assert_eq!(leer(&z), Err(ErrorVsix::Corrupta("directorio central")));
    // Una de menos: sobra directorio.
    let mut z = base.clone();
    poner(&mut z, f + 8, &3u16.to_le_bytes());
    poner(&mut z, f + 10, &3u16.to_le_bytes());
    assert_eq!(leer(&z), Err(ErrorVsix::Corrupta("directorio central")));
    // Inicio del directorio fuera del fichero.
    let mut z = base.clone();
    poner(&mut z, f + 16, &0x00FF_FFFFu32.to_le_bytes());
    assert_eq!(
        leer(&z),
        Err(ErrorVsix::Corrupta("directorio central fuera del fichero"))
    );
    // Desplazamiento de la cabecera local que apunta a otra entrada.
    let mut z = base.clone();
    let central_pkg =
        inicio + 2 * LARGO_CENTRAL + "[Content_Types].xml".len() + "extension.vsixmanifest".len();
    poner(&mut z, central_pkg + 42, &0u32.to_le_bytes());
    assert!(matches!(leer(&z), Err(ErrorVsix::Corrupta(_))));
    // Nombre declarado más largo que el tope.
    let mut z = base;
    poner(&mut z, inicio + 28, &4000u16.to_le_bytes());
    assert_eq!(
        leer(&z),
        Err(ErrorVsix::Corrupta("nombre de entrada demasiado largo"))
    );
}

#[test]
fn cifrada_otro_metodo_multivolumen_y_zip64_no_se_leen() {
    let mut p = deflate_dinamico();
    p.marcas = MARCA_CIFRADO;
    assert_eq!(leer(&vsix_tipica(p)), Err(ErrorVsix::Cifrada));
    let mut p = deflate_dinamico();
    p.metodo = 12;
    assert_eq!(leer(&vsix_tipica(p)), Err(ErrorVsix::Metodo(12)));
    let base = vsix_tipica(deflate_dinamico());
    let f = fin(&base);
    let mut z = base.clone();
    poner(&mut z, f + 4, &1u16.to_le_bytes());
    assert_eq!(leer(&z), Err(ErrorVsix::Multivolumen));
    let mut z = base.clone();
    poner(&mut z, f + 10, &0xFFFFu16.to_le_bytes());
    assert_eq!(leer(&z), Err(ErrorVsix::Zip64));
    // Un localizador zip64 justo antes del fin.
    let mut z = base;
    poner(
        &mut z,
        f - LARGO_LOCALIZADOR_ZIP64,
        &FIRMA_LOCALIZADOR_ZIP64.to_le_bytes(),
    );
    assert_eq!(leer(&z), Err(ErrorVsix::Zip64));
}

#[test]
fn package_json_sin_version_valida() {
    for (contenido, esperado) in [
        (
            &b"no es json"[..],
            ErrorVsix::PackageJson("no es JSON válido"),
        ),
        (
            &br#"{"name":"x"}"#[..],
            ErrorVsix::PackageJson("no tiene «version»"),
        ),
        (
            &br#"{"version":5}"#[..],
            ErrorVsix::PackageJson("no tiene «version»"),
        ),
        (&b"\xff\xfe"[..], ErrorVsix::PackageJson("no es UTF-8")),
    ] {
        let z = vsix_tipica(almacenado("extension/package.json", contenido));
        assert_eq!(leer(&z), Err(esperado));
    }
    let z = vsix_tipica(almacenado(
        "extension/package.json",
        &package_json("5.1.0-beta"),
    ));
    assert!(matches!(leer(&z), Err(ErrorVsix::Version(_))));
}

/// Una firma de fin falsa dentro del comentario no engaña: manda la que cuadra con el final.
#[test]
fn comentario_con_firma_falsa() {
    let mut comentario = FIRMA_FIN.to_le_bytes().to_vec();
    comentario.extend([0u8; 30]);
    let z = zip_con(
        &[almacenado("extension/package.json", &package_json("5.0.2"))],
        &comentario,
    );
    assert_eq!(leer(&z), Ok(Version::nueva(5, 0, 2)));
}

#[test]
fn el_mensaje_dice_que_no_se_puede_leer_la_version() {
    let e = leer(b"").unwrap_err().to_string();
    assert!(
        e.starts_with("no se puede leer la versión de esta VSIX: "),
        "{e}"
    );
}

#[test]
fn desde_disco_y_fichero_ausente() {
    let dir = std::env::temp_dir().join(format!("engram-lector-vsix-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ruta = dir.join("prueba.vsix");
    std::fs::write(&ruta, vsix_tipica(deflate_dinamico())).unwrap();
    assert_eq!(version_de_vsix(&ruta), Ok(Version::nueva(5, 1, 0)));
    assert!(matches!(
        version_de_vsix(&dir.join("no-existe.vsix")),
        Err(ErrorVsix::Lectura(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Robustez: cualquier recorte y cualquier byte alterado de una VSIX válida termina en `Ok` o en
/// un error tipado, nunca en pánico.
#[test]
fn recortes_y_bytes_alterados_nunca_rompen() {
    for z in [
        vsix_tipica(deflate_dinamico()),
        vsix_tipica(almacenado("extension/package.json", &package_json("5.1.0"))),
    ] {
        for n in 0..z.len() {
            let _ = leer(z.get(..n).unwrap());
        }
        for i in 0..z.len() {
            for x in [0x01u8, 0x02, 0x10, 0x80, 0xff] {
                let mut m = z.clone();
                if let Some(b) = m.get_mut(i) {
                    *b ^= x;
                }
                let _ = leer(&m);
            }
        }
    }
}
