//! Las definiciones del servicio (Windows, systemd de usuario, launchd) en una instalación 5.0 sin
//! repositorio: salen por el mismo camino de siempre y se diferencian de las de Node SOLO en las
//! líneas que nombran la orden (programa y argumentos). NADA toca el sistema: son textos generados.

mod comun;

use comun::dir_temporal;
use engram_motor::rutas::instalacion;
use engram_motor::servicio::entorno::orden_del_producto;
use engram_motor::servicio::{linux, macos, windows, Definicion, OrdenLanzada};

fn definicion(raiz: &str, orden: OrdenLanzada) -> Definicion {
    Definicion {
        raiz: raiz.to_string(),
        orden,
        home: Some(
            if cfg!(windows) {
                r"C:\Users\x"
            } else {
                "/home/x"
            }
            .to_string(),
        ),
        xdg_config: None,
        log_demonio: format!("{raiz}/data/daemon.log"),
    }
}

/// Los tres textos generados de una definición, en el orden windows, linux, mac.
fn textos(d: &Definicion) -> [String; 3] {
    [
        windows::artefactos(d, "wscript.exe").contenido_vbs,
        linux::artefactos(d).contenido_unidad,
        macos::artefactos(d).contenido_plist,
    ]
}

/// Las líneas que NO nombran ninguna de las `huellas` (lo que no es la orden).
fn sin_la_orden(texto: &str, huellas: &[&str]) -> Vec<String> {
    texto
        .lines()
        .filter(|l| !huellas.iter().any(|h| l.contains(h)))
        .map(str::to_string)
        .collect()
}

#[test]
fn las_tres_definiciones_solo_cambian_en_la_orden() {
    let cajon = dir_temporal("servicio-raiz-5");
    let _l = comun::Limpieza(cajon.clone());
    instalacion::marcar(&cajon).unwrap();
    let raiz = cajon.to_string_lossy().into_owned();
    // La orden de una raíz 5.0 viene del dueño (no mira el PATH).
    let rust = orden_del_producto(&raiz).unwrap();
    let exe = rust.elementos().next().unwrap().to_string();
    assert!(exe.ends_with(&comun::proceso::nombre_exe()));
    assert_eq!(rust.elementos().last(), Some("demonio"));

    // Otra orden cualquiera (otro programa y otro argumento): solo deben cambiar sus líneas.
    let otra = OrdenLanzada::nueva("/opt/otro/lanzador", vec!["--sirve".to_string()]);
    let a = textos(&definicion(&raiz, rust));
    let b = textos(&definicion(&raiz, otra));
    // En el plist cada elemento de la orden va en su línea: también cuenta el programa.
    let huellas = ["demonio", "--sirve", exe.as_str(), "/opt/otro/lanzador"];
    for (i, (ra, rn)) in a.iter().zip(b.iter()).enumerate() {
        // Las líneas con la orden existen y son distintas; todo lo demás es idéntico.
        assert_ne!(ra, rn, "plataforma {i}: la orden debe cambiar");
        assert!(ra.contains("demonio"), "plataforma {i}: {ra}");
        assert!(rn.contains("--sirve"), "plataforma {i}: {rn}");
        assert_eq!(
            sin_la_orden(ra, &huellas),
            sin_la_orden(rn, &huellas),
            "plataforma {i}: difieren fuera de la orden"
        );
    }
}
