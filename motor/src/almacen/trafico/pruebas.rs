//! Pruebas del tráfico en el almacén, contra el contrato que comparte con el panel
//! (`tests/datos/trafico_para_interfaces.json`).

use super::*;
use crate::almacen::colmena::registrar_entregas;
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, IdMemoria, ModoAlmacen, Opciones};
use crate::json::{escribir, leer};

const DIA_MS: i64 = 86_400_000;
const HORA_MS: i64 = 3_600_000;

fn contrato() -> Valor {
    leer(include_str!(
        "../../../tests/datos/trafico_para_interfaces.json"
    ))
    .unwrap()
}

fn lista<'a>(v: &'a Valor, campo: &str) -> &'a [Valor] {
    v.campo(campo).and_then(Valor::como_lista).unwrap()
}

fn entero(v: &Valor) -> i64 {
    v.como_numero().unwrap() as i64
}

fn abrir(dir: &Carpeta) -> Almacen {
    Almacen::abrir(Opciones::nuevas(dir.fichero("t.db")))
        .unwrap()
        .0
}

fn apunte(cuenta: CuentaDeTrafico, par: &str, n: u64) -> Apunte {
    Apunte {
        cuenta,
        par: (!par.is_empty()).then(|| HuellaDePar(par.to_owned())),
        n,
    }
}

fn anotar(a: &mut Almacen, dia: &str, apuntes: &[Apunte]) {
    a.escribir(|t| apuntar(t, dia, apuntes)).unwrap();
}

fn servir(a: &mut Almacen, a_quien: &str, cuantas: i64, cuando: i64) {
    let ids: Vec<IdMemoria> = (1..=cuantas)
        .map(|i| IdMemoria::nuevo(i).unwrap())
        .collect();
    a.escribir(|t| registrar_entregas(t, &ids, None, Some(a_quien), Some("par"), cuando))
        .unwrap();
}

fn mirar(a: &mut Almacen, periodo: Periodo, ahora: i64, zona: ZonaHoraria) -> Valor {
    a.leer(|l| resumen(l, periodo, ahora, zona).map(|r| r.a_json()))
        .unwrap()
}

/// El almacén del contrato: sus apuntes y sus entregas.
fn sembrado(dir: &Carpeta) -> Almacen {
    let c = contrato();
    let mut a = abrir(dir);
    for fila in lista(&c, "apuntes") {
        let f = fila.como_lista().unwrap();
        let texto = |i: usize| f[i].como_texto().unwrap();
        let cuenta = CuentaDeTrafico::desde_texto(texto(1)).unwrap();
        anotar(
            &mut a,
            texto(0),
            &[apunte(cuenta, texto(2), entero(&f[3]) as u64)],
        );
    }
    for fila in lista(&c, "entregas") {
        let f = fila.como_lista().unwrap();
        servir(
            &mut a,
            f[1].como_texto().unwrap(),
            entero(&f[2]),
            entero(&f[0]),
        );
    }
    a
}

#[test]
fn las_tres_lecturas_son_las_del_contrato() {
    let c = contrato();
    let dir = Carpeta::nueva();
    let mut a = sembrado(&dir);
    let ahora = entero(c.campo("ahora_ms").unwrap());
    let zona = ZonaHoraria::Fija {
        minutos: entero(c.campo("desfase_minutos").unwrap()) as i32,
    };
    let lecturas = c.campo("lecturas").unwrap();
    for periodo in [Periodo::SieteDias, Periodo::TreintaDias, Periodo::Todo] {
        let esperado = lecturas.campo(periodo.como_texto()).unwrap();
        assert_eq!(
            escribir(&mirar(&mut a, periodo, ahora, zona)).unwrap(),
            escribir(esperado).unwrap(),
            "periodo {}",
            periodo.como_texto()
        );
    }
}

#[test]
fn apuntar_suma_sobre_lo_que_habia() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    for _ in 0..3 {
        anotar(
            &mut a,
            "2026-12-25",
            &[apunte(CuentaDeTrafico::Enviadas, "", 2)],
        );
    }
    let n = a
        .leer(|l| {
            Ok(l.conexion()
                .preparar("SELECT SUM(n) FROM colmena_trafico")?
                .una(&[], |f| f.entero(0))?)
        })
        .unwrap();
    assert_eq!(n, Some(6));
}

#[test]
fn todo_con_31_dias_va_por_dias_desde_el_primero_y_con_32_por_meses() {
    let zona = ZonaHoraria::Fija { minutos: 0 };
    let hoy = dia_de_fecha("2026-12-25").unwrap();
    for (dias_atras, tramo, puntos) in [(30, "dia", 31), (31, "mes", 2)] {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        let primero = fecha_de_dia(hoy - dias_atras);
        anotar(
            &mut a,
            &primero,
            &[apunte(CuentaDeTrafico::Enviadas, "", 1)],
        );
        let r = mirar(&mut a, Periodo::Todo, hoy * DIA_MS + HORA_MS, zona);
        assert_eq!(r.campo("tramo").and_then(Valor::como_texto), Some(tramo));
        assert_eq!(lista(&r, "serie").len(), puntos, "{dias_atras} días atrás");
    }
}

#[test]
fn todo_enseña_como_mucho_doce_meses_pero_suma_todo() {
    let zona = ZonaHoraria::Fija { minutos: 0 };
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    anotar(
        &mut a,
        "2025-01-10",
        &[apunte(CuentaDeTrafico::Enviadas, "", 7)],
    );
    let ahora = dia_de_fecha("2026-12-25").unwrap() * DIA_MS;
    let r = mirar(&mut a, Periodo::Todo, ahora, zona);
    let serie = lista(&r, "serie");
    assert_eq!(serie.len(), 12);
    assert_eq!(
        serie[0].campo("desde").and_then(Valor::como_texto),
        Some("2026-01-01")
    );
    let enviadas = r.campo("pides").unwrap().campo("enviadas").unwrap();
    assert_eq!(enviadas.como_numero(), Some(7.0));
    assert_eq!(entero(serie[0].campo("enviadas").unwrap()), 0);
}

#[test]
fn sin_ningun_dato_no_hay_primer_dia_y_todo_es_solo_hoy_a_cero() {
    let dir = Carpeta::nueva();
    let mut a = abrir(&dir);
    let ahora = dia_de_fecha("2026-12-25").unwrap() * DIA_MS + HORA_MS;
    let r = mirar(
        &mut a,
        Periodo::Todo,
        ahora,
        ZonaHoraria::Fija { minutos: 0 },
    );
    assert_eq!(r.campo("primer_dia"), Some(&Valor::Nulo));
    assert_eq!(
        escribir(r.campo("serie").unwrap()).unwrap(),
        r#"[{"desde":"2026-12-25","enviadas":0,"recibidas":0}]"#
    );
}

/// Con el cambio de hora dentro del periodo, el corte de las entregas es la medianoche local de
/// verdad del primer día, no «la de hoy menos N por 24 horas».
#[test]
fn un_cambio_de_hora_dentro_del_periodo_no_corre_el_corte() {
    let utc = |fecha: &str, horas: i64, minutos: i64| {
        dia_de_fecha(fecha).unwrap() * DIA_MS + horas * HORA_MS + minutos * 60_000
    };
    // Primavera: de UTC+1 a UTC+2. El primer día (24/03) empieza a las 23:00 UTC del 23.
    let primavera = ZonaHoraria::ConCambio {
        antes: 60,
        despues: 120,
        desde_utc_ms: utc("2027-03-28", 1, 0),
    };
    // Otoño: de UTC+2 a UTC+1. El primer día (27/10) empieza a las 22:00 UTC del 26.
    let otono = ZonaHoraria::ConCambio {
        antes: 120,
        despues: 60,
        desde_utc_ms: utc("2027-10-31", 1, 0),
    };
    for (zona, ahora, medianoche) in [
        (
            primavera,
            utc("2027-03-30", 12, 0),
            utc("2027-03-23", 23, 0),
        ),
        (otono, utc("2027-11-02", 12, 0), utc("2027-10-26", 22, 0)),
    ] {
        let dir = Carpeta::nueva();
        let mut a = abrir(&dir);
        servir(&mut a, "dentro", 2, medianoche);
        servir(&mut a, "fuera", 5, medianoche - 1);
        let r = mirar(&mut a, Periodo::SieteDias, ahora, zona);
        let das = r.campo("das").unwrap();
        assert_eq!(entero(das.campo("memorias").unwrap()), 2);
        assert_eq!(entero(das.campo("companeros").unwrap()), 1);
    }
}

#[test]
fn sin_migrar_y_en_solo_lectura_las_sumas_son_cero_y_las_entregas_se_leen() {
    use crate::almacen::esquema::{preparar_hasta, PERFIL_POR_DEFECTO};
    let dir = Carpeta::nueva();
    let ruta = dir.fichero("t.db");
    {
        let c = crate::almacen::pruebas_comunes::abrir(&ruta);
        preparar_hasta(&c, &PERFIL_POR_DEFECTO, 4, true).unwrap();
        c.ejecutar("INSERT INTO hive_serves (spark_id, to_owner, served_at) VALUES (1, 'o', 1)")
            .unwrap();
    }
    let mut o = Opciones::nuevas(&ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (mut a, _) = Almacen::abrir(o).unwrap();
    let r = mirar(
        &mut a,
        Periodo::Todo,
        DIA_MS,
        ZonaHoraria::Fija { minutos: 0 },
    );
    assert_eq!(r.campo("primer_dia"), Some(&Valor::Nulo));
    assert_eq!(
        entero(r.campo("das").unwrap().campo("memorias").unwrap()),
        1
    );
}

#[test]
fn la_huella_es_estable_y_no_lleva_el_dueño() {
    let h = HuellaDePar::de_dueno("persona@ejemplo.test");
    assert_eq!(h, HuellaDePar::de_dueno("persona@ejemplo.test"));
    assert_ne!(h, HuellaDePar::de_dueno("otra@ejemplo.test"));
    assert_eq!(h.como_texto().len(), 16);
    assert!(h.como_texto().bytes().all(|b| b.is_ascii_hexdigit()));
    // Fija el prefijo y el recorte: cambiarlos partiría en dos al mismo compañero.
    let entero_ = sha256(b"engram-colmena-par:persona@ejemplo.test");
    assert_eq!(h.como_texto(), hex_codificar(&entero_[..8]));
}
