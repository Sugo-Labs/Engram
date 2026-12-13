//! Cortes durante la restauración, con la base en estado de corte (`-wal` con datos y `-shm`
//! presentes): tras CADA paso del plan, y a mitad de los pasos que mueven varios ficheros o
//! escriben el temporal. En todos, [`recuperar`] deja una base completa y abrible (la de antes,
//! byte a byte con sus laterales, o la copia, sin laterales viejos), no borra nada apartado y es
//! idempotente (una segunda recuperación no hace nada y no cambia ni un byte).

use super::pruebas::{lado, op, Banco, EN_LA_COPIA, TRAS_LA_PRUEBA};
use super::*;
use crate::almacen::esquema::pruebas_copia_previa::memorias;
use crate::almacen::esquema::restauracion::{apartada, temporal};
use crate::almacen::esquema::{esquema_de_fichero, VERSION_MAXIMA};
use std::collections::BTreeMap;

/// Nombre → huella de todo lo que hay en `data/` (incluido el diario).
fn foto(ban: &Banco) -> BTreeMap<String, Option<Huella>> {
    let mut foto = BTreeMap::new();
    let mut pendientes = vec![ban.b.carpeta.fichero("data")];
    while let Some(dir) = pendientes.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                pendientes.push(e.path());
            } else {
                foto.insert(
                    e.path().display().to_string(),
                    Huella::de_fichero(&e.path()).ok(),
                );
            }
        }
    }
    foto
}

/// Un corte: lo que se hizo antes de cortar, sobre el banco y la restauración.
type Corte = fn(&mut Banco, Restauracion);

/// Ejecuta las `n` primeras acciones del plan de restaurar.
fn prefijo(ban: &mut Banco, r: Restauracion, n: usize) {
    let copia = ban.copia.clone();
    ejecutar(
        &ban.b.testigo,
        &mut ban.diario,
        &ban.ruta_diario,
        &copia,
        r.apartado,
        &acciones_de(r)[..n],
    )
    .unwrap();
}

/// Tras anotar `apartar` (tres primeras acciones), mueve a mano solo los laterales indicados.
fn apartar_a_medias(ban: &mut Banco, r: Restauracion, sufijos: &[&str]) {
    prefijo(ban, r, 3);
    let base = ban.base();
    for s in sufijos {
        std::fs::rename(lado(&base, s), lado(&apartada(&base, r.apartado), s)).unwrap();
    }
}

fn cortes() -> Vec<(String, Corte, Desenlace)> {
    use Desenlace::{Completada, Deshecha};
    let mut v: Vec<(String, Corte, Desenlace)> = vec![
        ("tras 0 acciones".into(), |b, r| prefijo(b, r, 0), Deshecha),
        ("tras 1".into(), |b, r| prefijo(b, r, 1), Deshecha),
        ("tras 2".into(), |b, r| prefijo(b, r, 2), Deshecha),
        ("tras 3".into(), |b, r| prefijo(b, r, 3), Deshecha),
        ("tras 4".into(), |b, r| prefijo(b, r, 4), Deshecha),
        ("tras 5".into(), |b, r| prefijo(b, r, 5), Completada),
        ("tras 6".into(), |b, r| prefijo(b, r, 6), Completada),
        ("tras 7".into(), |b, r| prefijo(b, r, 7), Completada),
    ];
    v.push((
        "copiando: temporal a medias".into(),
        |b, r| {
            prefijo(b, r, 1);
            let datos = std::fs::read(b.copia.copia()).unwrap();
            std::fs::write(temporal(&b.base()), &datos[..datos.len() / 3]).unwrap();
        },
        Deshecha,
    ));
    v.push((
        "apartando: solo el -wal".into(),
        |b, r| apartar_a_medias(b, r, &["-wal"]),
        Deshecha,
    ));
    v.push((
        "apartando: -wal y -shm".into(),
        |b, r| apartar_a_medias(b, r, &["-wal", "-shm"]),
        Deshecha,
    ));
    v.push((
        "colocando: temporal dañado".into(),
        |b, r| {
            prefijo(b, r, 5);
            std::fs::write(temporal(&b.base()), b"basura").unwrap();
        },
        Deshecha,
    ));
    v.push((
        "colocando: temporal perdido".into(),
        |b, r| {
            prefijo(b, r, 5);
            std::fs::remove_file(temporal(&b.base())).unwrap();
        },
        Deshecha,
    ));
    v
}

#[test]
fn corte_tras_cada_paso_deja_una_base_completa() {
    for (que, cortar, esperado) in cortes() {
        let mut ban = Banco::colocado(true);
        let base = ban.base();
        let antes = ban.huellas(&base);
        let r = Restauracion {
            op: op(),
            origen: Origen::Colocada,
            paso: PasoRestauracion::Copiar,
            apartado: ficheros::apartado_libre(&base).unwrap(),
        };
        cortar(&mut ban, r);

        let mut lectura = Diario::abrir(&ban.ruta_diario);
        let plan = recuperar(&ban.b.testigo, &mut lectura, &ban.ruta_diario)
            .unwrap_or_else(|e| panic!("{que}: {e}"));
        let Lectura::Valido(d) = &lectura else {
            panic!("{que}: {lectura:?}");
        };
        match esperado {
            Desenlace::Deshecha => {
                assert_eq!(*d.fase(), Fase::Colocado(op()), "{que}: {plan:?}");
                assert_eq!(
                    ban.huellas(&base),
                    antes,
                    "{que}: la base de antes, byte a byte"
                );
                assert_eq!(
                    ban.huellas(&apartada(&base, r.apartado)),
                    [None, None, None],
                    "{que}"
                );
            }
            Desenlace::Completada => {
                assert_eq!(
                    d.fase().restauracion().map(|r| r.paso),
                    Some(PasoRestauracion::Hecha),
                    "{que}: {plan:?}"
                );
                assert_eq!(
                    ban.huellas(&base),
                    [Some(ban.copia.huella()), None, None],
                    "{que}: la copia y sin laterales viejos"
                );
                assert_eq!(
                    ban.huellas(&apartada(&base, r.apartado)),
                    antes,
                    "{que}: lo apartado, intacto"
                );
            }
        }
        assert!(!temporal(&base).exists(), "{que}");
        assert_eq!(Diario::abrir(&ban.ruta_diario), lectura, "{que}");

        // Idempotente: otra recuperación no hace nada ni cambia un byte.
        let antes_de_repetir = foto(&ban);
        let mut otra = Diario::abrir(&ban.ruta_diario);
        let segunda = recuperar(&ban.b.testigo, &mut otra, &ban.ruta_diario).unwrap();
        assert_eq!(segunda, Plan::Nada, "{que}");
        assert_eq!(foto(&ban), antes_de_repetir, "{que}");

        // Abrible y completa: una u otra, nunca mezcla.
        let (n, esquema) = match esperado {
            Desenlace::Deshecha => (TRAS_LA_PRUEBA, VERSION_MAXIMA + 1),
            Desenlace::Completada => (EN_LA_COPIA, VERSION_MAXIMA),
        };
        assert_eq!(memorias(&base), n, "{que}");
        assert_eq!(esquema_de_fichero(&base).unwrap(), Some(esquema), "{que}");
    }
}
