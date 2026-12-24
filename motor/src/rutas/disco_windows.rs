//! ¿Está una ruta en un disco de Windows visto desde Linux (WSL)? Dueño único de la pregunta: la
//! hacen el cerrojo de la base y `salud`.
//!
//! Importa porque los cerrojos de cada sistema no llegan al otro: ni los de SQLite ni los de
//! Engram. Dos procesos, uno en cada lado, escriben la misma base sin verse y se pisan.
//!
//! Puerta pública: [`en_disco_de_windows`].

use std::path::Path;

/// ¿Está `ruta` (exista ya o no) en un disco de Windows montado en este Linux? En los demás
/// sistemas, y si no se puede saber, no.
#[cfg(target_os = "linux")]
pub fn en_disco_de_windows(ruta: &Path) -> bool {
    // Un punto de montaje ajeno puede llevar bytes que no son UTF-8.
    std::fs::read("/proc/self/mounts").is_ok_and(|tabla| {
        segun_montajes(
            &String::from_utf8_lossy(&tabla),
            &super::identidad::canonica(ruta),
        )
    })
}

/// ¿Está `ruta` en un disco de Windows montado en este Linux? Este sistema no es Linux: no.
#[cfg(not(target_os = "linux"))]
pub fn en_disco_de_windows(_ruta: &Path) -> bool {
    false
}

/// Lo que dice la tabla de montajes (`origen punto tipo opciones ...`) de la ruta canónica `ruta`.
/// Manda el montaje más profundo que la contiene y, a igual profundidad, el último, que tapa a los
/// anteriores. WSL pone `drvfs` a sus discos de Windows, según la versión, en el tipo, en el origen
/// o en las opciones.
#[cfg(any(target_os = "linux", test))]
fn segun_montajes(tabla: &str, ruta: &Path) -> bool {
    tabla
        .lines()
        .filter_map(|linea| {
            let mut campos = linea.split(' ');
            let (origen, punto) = (campos.next()?, campos.next()?);
            let (tipo, opciones) = (campos.next()?, campos.next()?);
            let punto = std::path::PathBuf::from(sin_escapes(punto));
            ruta.starts_with(&punto).then(|| {
                (
                    punto.components().count(),
                    [origen, tipo, opciones].iter().any(|c| c.contains("drvfs")),
                )
            })
        })
        .max_by_key(|(profundidad, _)| *profundidad)
        .is_some_and(|(_, de_windows)| de_windows)
}

/// El núcleo escribe en octal los caracteres que separarían los campos de la tabla.
#[cfg(any(target_os = "linux", test))]
fn sin_escapes(campo: &str) -> String {
    campo
        .replace(r"\040", " ")
        .replace(r"\011", "\t")
        .replace(r"\012", "\n")
        .replace(r"\134", r"\")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const TABLA: &str = r"/dev/sdd / ext4 rw,relatime 0 0
C:\134 /mnt/c 9p rw,noatime,aname=drvfs;path=C:\;uid=1000,trans=fd,rfd=6,wfd=6 0 0
drvfsa /mnt/d virtiofs rw,relatime 0 0
E: /mnt/disco\040e drvfs rw,noatime 0 0
none /mnt/wslg tmpfs rw,relatime 0 0
/dev/sde /mnt/c/linux ext4 rw 0 0
otro /mnt/nas 9p rw,trans=virtio 0 0
C:\134 /mnt/tapado 9p rw,aname=drvfs 0 0
/dev/sdf /mnt/tapado ext4 rw 0 0
";

    #[test]
    fn manda_el_montaje_mas_profundo_y_el_ultimo() {
        for ruta in [
            "/mnt/c",
            "/mnt/c/datos/m.db",
            "/mnt/d/m.db",
            "/mnt/disco e/m.db",
        ] {
            assert!(segun_montajes(TABLA, Path::new(ruta)), "{ruta}");
        }
        for ruta in [
            "/home/yo/m.db",
            "/mnt/cosas/m.db",
            "/mnt/wslg/m.db",
            "/mnt/c/linux/m.db",
            "/mnt/nas/m.db",
            "/mnt/tapado/m.db",
        ] {
            assert!(!segun_montajes(TABLA, Path::new(ruta)), "{ruta}");
        }
        assert!(!segun_montajes("", Path::new("/mnt/c/m.db")));
    }
}
