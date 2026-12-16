//! La cadena de ancestros del proceso actual: padre, abuelo… hasta la raíz del sistema.
//!
//! Para qué: un proceso de larga vida lanzado por otro (el oído de una sesión) debe poder saber que
//! quien lo lanzó ha muerto aunque nadie se lo diga. Esta cadena es lo que vigila [`super::Vigia`].
//!
//! Reglas de la cadena, iguales en todos los sistemas:
//! - Empieza por el padre (el propio proceso no está) y tiene como mucho [`TOPE`] eslabones.
//! - Para en la raíz del sistema (PID 0 o el del núcleo en Windows; PID 0 o 1 en Unix): esos no
//!   mueren y vigilarlos no aporta nada.
//! - Para en el primer ancestro que ya no es el que nos creó: si el PID del padre es más JOVEN que
//!   su hijo, el padre real murió y otro proceso heredó su número. Lo que haya por encima de un
//!   eslabón dudoso no es de fiar, así que la cadena se corta ahí.
//! - Para en el primero que no se puede identificar (otro usuario, consulta fallida): no se puede
//!   vigilar, y lo que haya encima tampoco se conoce con certeza.
//!
//! Cómo se obtiene: en Windows, una instantánea de Toolhelp (PID → padre) y el tiempo de creación de
//! cada eslabón; en Linux, `/proc/<pid>/stat`; en macOS, el padre directo de la biblioteca estándar
//! y `ps -o ppid=` para los siguientes, sin instante de arranque. Si no se puede determinar, la
//! cadena sale vacía y quien la usa sigue como si no hubiera vigilancia.

use super::vida::Proceso;

/// Eslabones como mucho: más que suficiente para cualquier lanzador real (cliente → intérprete de
/// órdenes → proceso) y acota el recorrido.
pub const TOPE: usize = 16;

/// La cadena de ancestros del proceso actual (ver la cabecera del módulo). Vacía si no se pudo
/// determinar.
pub fn ancestros() -> Vec<Proceso> {
    cadena(TOPE)
}

#[cfg(windows)]
fn cadena(tope: usize) -> Vec<Proceso> {
    use super::sistema_windows::{abrir, creacion_propia, padres, Apertura, Uso};
    /// PID del proceso «System» (el núcleo).
    const PID_SISTEMA: u32 = 4;
    let (Some(mapa), Some(mut creacion_hijo)) = (padres(), creacion_propia()) else {
        return Vec::new();
    };
    let mut pid = std::process::id();
    let mut cadena = Vec::new();
    while cadena.len() < tope {
        let Some(&padre) = mapa.get(&pid) else { break };
        if padre == 0 || padre == PID_SISTEMA || padre == pid {
            break;
        }
        let Apertura::Abierto(m) = abrir(padre, Uso::Vigilar) else {
            break;
        };
        // Un padre creado DESPUÉS que su hijo no es su padre: el real murió y su PID se reutilizó.
        let Some(creacion) = m.creacion().filter(|c| *c <= creacion_hijo) else {
            break;
        };
        if m.terminado() != Some(false) {
            break;
        }
        cadena.push(Proceso {
            pid: padre,
            arranque: Some(creacion),
        });
        creacion_hijo = creacion;
        pid = padre;
    }
    cadena
}

#[cfg(target_os = "linux")]
fn cadena(tope: usize) -> Vec<Proceso> {
    use super::vida::leer_stat;
    let Some(mut hijo) = leer_stat(std::process::id()) else {
        return Vec::new();
    };
    let mut cadena = Vec::new();
    while cadena.len() < tope && hijo.padre > 1 {
        let pid = hijo.padre;
        // Un padre que arrancó DESPUÉS que su hijo no es su padre (PID reutilizado); uno zombi ya
        // murió.
        let Some(padre) = leer_stat(pid).filter(|p| p.arranque <= hijo.arranque && !p.muerto())
        else {
            break;
        };
        cadena.push(Proceso {
            pid,
            arranque: Some(padre.arranque),
        });
        hijo = padre;
    }
    cadena
}

#[cfg(all(unix, not(target_os = "linux")))]
fn cadena(tope: usize) -> Vec<Proceso> {
    use std::time::Duration;
    /// Tope de cada consulta a `ps`.
    const TOPE_PS: Duration = Duration::from_secs(5);
    let mut pid = std::os::unix::process::parent_id();
    let mut cadena = Vec::new();
    while cadena.len() < tope && pid > 1 {
        if super::vida::identificar(pid).is_none() {
            break;
        }
        cadena.push(Proceso {
            pid,
            arranque: None,
        });
        let texto = pid.to_string();
        let r = super::lanzar("ps", ["-o", "ppid=", "-p", texto.as_str()], None, TOPE_PS);
        let Some(padre) = r
            .exito()
            .then(|| r.stdout.trim().parse::<u32>().ok())
            .flatten()
        else {
            break;
        };
        if padre == pid {
            break;
        }
        pid = padre;
    }
    cadena
}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas_hijos::{es_hijo, esperar_fichero, orden_de_hijo};
    use super::super::vigia::Vigia;
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::time::Duration;

    /// Ruta de la prueba-hijo dentro del binario de pruebas.
    fn prueba(nombre: &str) -> String {
        format!("proceso::ancestros::pruebas::{nombre}")
    }

    /// Hijo: lanza al nieto y se queda vivo hasta que la prueba lo mate (o 60 s, por si la prueba
    /// muere antes: no queda colgado).
    #[test]
    #[ignore = "hijo de las pruebas de ancestros"]
    fn hijo_padre() {
        if es_hijo() {
            let mut nieto = orden_de_hijo(&prueba("hijo_nieto"), std::path::Path::new("."))
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_secs(60));
            let _ = nieto.kill();
            std::process::exit(0);
        }
    }

    /// Nieto: escribe su cadena, vigila a sus ancestros y, si salta la vigilancia, escribe quién
    /// murió. Se corta solo a los 60 s.
    #[test]
    #[ignore = "hijo de las pruebas de ancestros"]
    fn hijo_nieto() {
        if es_hijo() {
            let cadena = ancestros();
            let texto: Vec<String> = cadena.iter().map(|p| p.pid.to_string()).collect();
            std::fs::write("cadena.tmp", texto.join(" ")).unwrap();
            std::fs::rename("cadena.tmp", "cadena").unwrap();
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let _vigia = Vigia::lanzar(&cadena, move |p| {
                let _ = tx.send(p.pid);
            })
            .unwrap();
            if let Ok(pid) = rx.recv_timeout(Duration::from_secs(60)) {
                std::fs::write("salto.tmp", pid.to_string()).unwrap();
                std::fs::rename("salto.tmp", "salto").unwrap();
            }
            std::process::exit(0);
        }
    }

    /// La cadena del nieto empieza por su padre (el hijo) y su abuelo (esta prueba); al matar al
    /// hijo, la vigilancia del nieto salta y dice que fue él.
    #[test]
    fn la_cadena_de_un_nieto_lleva_a_su_padre_y_a_su_abuelo_y_salta_al_morir_el_padre() {
        let c = Carpeta::nueva();
        let mut hijo = orden_de_hijo(&prueba("hijo_padre"), c.ruta())
            .spawn()
            .unwrap();
        let cadena = esperar_fichero(&c.fichero("cadena"), Duration::from_secs(60));
        let pids: Vec<u32> = cadena
            .split_whitespace()
            .map(|t| t.parse().unwrap())
            .collect();
        assert!(pids.len() >= 2, "cadena corta: {pids:?}");
        assert_eq!(pids[0], hijo.id(), "{pids:?}");
        assert_eq!(pids[1], std::process::id(), "{pids:?}");
        assert!(pids.len() <= TOPE);
        // El nieto ya vigila (escribió la cadena justo antes de lanzar la vigilancia: se le deja
        // un instante para que la vigilancia esté armada antes de matar a su padre).
        std::thread::sleep(Duration::from_millis(300));
        hijo.kill().unwrap();
        hijo.wait().unwrap();
        let salto = esperar_fichero(&c.fichero("salto"), Duration::from_secs(30));
        assert_eq!(salto.trim(), hijo.id().to_string());
    }

    #[test]
    fn la_cadena_del_proceso_actual_no_se_incluye_a_si_mismo_ni_se_repite() {
        let cadena = ancestros();
        assert!(!cadena.iter().any(|p| p.pid == std::process::id()));
        let mut pids: Vec<u32> = cadena.iter().map(|p| p.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(pids.len(), cadena.len());
        assert!(cadena.len() <= TOPE);
    }
}
