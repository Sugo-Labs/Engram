//! `engram almacen proyectos [--unir <viejo> <nuevo> | --separar <viejo>] [--aplicar] [--json]
//! [--db ruta]`: los nombres de proyecto del corpus y cómo unir los que son el mismo. Sin opciones
//! lista; `--unir` y `--separar` solo dicen lo que harían, salvo con `--aplicar`.
//!
//! Cáscara fina: las reglas son de `almacen::nombres_proyecto` y qué es un proyecto, de
//! `mapa::proyectos`; aquí solo se analizan argumentos y se presenta.
//!
//! Códigos de salida: 0 hecho, 2 error de uso, 3 error de ejecución (también una unión imposible).

use std::io::Write;
use std::path::{Path, PathBuf};

use super::presentar::linea_json_sangrada;
use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::nombres_proyecto::{
    leer_nombres, nombres_en_uso, prever_separacion, prever_union, separar, unir,
    NombresDeProyecto, ResumenDeSeparacion, ResumenDeUnion,
};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor};
use crate::mapa::proyectos::agrupar;
use crate::saneado::para_terminal;

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen proyectos",
    "Nombres de proyecto: listado, --unir <viejo> <nuevo> y --separar <viejo>.",
)
.con_detalle(
    "Sin opciones lista los proyectos y las uniones hechas. --unir y --separar solo dicen lo que harían; con --aplicar lo hacen.",
)
.con_opciones(&[
    Opcion::operandos(
        "unir",
        &["viejo", "nuevo"],
        "El proyecto <viejo> pasa a llamarse <nuevo>, también lo que se apunte después.",
    ),
    Opcion::operandos("separar", &["viejo"], "Deshace la unión de <viejo>."),
    Opcion::bandera("aplicar", "Hace el cambio; sin ella solo se simula."),
])
.con_excluyentes(&[&["unir", "separar"]])
.con_requiere(&[("aplicar", &["unir", "separar"])])
.con_pie(
    "Códigos de salida:
  0  OK
  2  Error de argumentos
  3  Error de ejecución",
);

/// Lo que se pide.
enum Accion {
    Listar,
    Unir(String, String),
    Separar(String),
}

struct Argumentos {
    accion: Accion,
    aplicar: bool,
    json: bool,
    db: Option<PathBuf>,
}

/// Los operandos se toman sin mirar su forma: uno que parece una opción es que falta un nombre.
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let operandos = |opcion: &'static str| -> Result<Vec<String>, String> {
        let v: Vec<String> = l.valores(opcion).map(str::to_owned).collect();
        if v.iter().any(|x| x.starts_with("--")) {
            return Err(format!("a --{opcion} le falta un nombre de proyecto"));
        }
        Ok(v)
    };
    let accion = if l.hay("unir") {
        match operandos("unir")?.as_slice() {
            [viejo, nuevo] => Accion::Unir(viejo.clone(), nuevo.clone()),
            _ => return Err("--unir requiere DOS nombres: <viejo> <nuevo>".to_owned()),
        }
    } else if l.hay("separar") {
        match operandos("separar")?.as_slice() {
            [viejo] => Accion::Separar(viejo.clone()),
            _ => return Err("--separar requiere un nombre: <viejo>".to_owned()),
        }
    } else {
        Accion::Listar
    };
    Ok(Argumentos {
        accion,
        aplicar: l.hay("aplicar"),
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    })
}

/// Un proyecto del listado.
struct Fila {
    nombre: String,
    memorias: usize,
    pendientes: usize,
}

fn filas(en_uso: &[(String, bool)]) -> Vec<Fila> {
    let agrupacion = agrupar(en_uso.iter().map(|(n, _)| Some(n.as_str())));
    let mut filas: Vec<Fila> = agrupacion
        .proyectos
        .iter()
        .map(|p| Fila {
            nombre: p.nombre.clone(),
            memorias: p.nodos,
            pendientes: 0,
        })
        .collect();
    for ((_, pendiente), proyecto) in en_uso.iter().zip(&agrupacion.de_nodo) {
        if let Some(f) = proyecto
            .filter(|_| *pendiente)
            .and_then(|i| filas.get_mut(i))
        {
            f.pendientes += 1;
            f.memorias = f.memorias.saturating_sub(1);
        }
    }
    filas
}

fn numero(n: usize) -> Valor {
    Valor::Numero(n as f64)
}

fn json_listado(filas: &[Fila], nombres: &NombresDeProyecto) -> Valor {
    let proyectos = filas.iter().map(|f| {
        objeto([
            ("nombre", Valor::Texto(f.nombre.clone())),
            ("memorias", numero(f.memorias)),
            ("pendientes", numero(f.pendientes)),
        ])
    });
    let uniones = nombres.uniones().map(|u| {
        objeto([
            ("viejo", Valor::Texto(u.viejo.clone())),
            ("nuevo", Valor::Texto(u.nuevo.clone())),
            ("en", Valor::Numero(u.en as f64)),
        ])
    });
    objeto([
        ("proyectos", Valor::Lista(proyectos.collect())),
        ("uniones", Valor::Lista(uniones.collect())),
    ])
}

/// `orden` es cómo se teclea esta suborden en este equipo.
fn texto_listado(filas: &[Fila], nombres: &NombresDeProyecto, orden: &str) -> String {
    let mut o = vec![
        String::new(),
        "Proyectos (memorias y pendientes vivos)".to_owned(),
        "─".repeat(64),
        "  memorias  pendientes  nombre".to_owned(),
    ];
    if filas.is_empty() {
        o.push("  (ninguno)".to_owned());
    }
    o.extend(filas.iter().map(|f| {
        format!(
            "  {:>8}  {:>10}  {}",
            f.memorias,
            f.pendientes,
            para_terminal(&f.nombre)
        )
    }));
    o.extend([String::new(), "Uniones hechas".to_owned(), "─".repeat(64)]);
    let antes = o.len();
    o.extend(nombres.uniones().map(|u| {
        format!(
            "  «{}» → «{}»",
            para_terminal(&u.viejo),
            para_terminal(&u.nuevo)
        )
    }));
    if o.len() == antes {
        o.push("  (ninguna)".to_owned());
    }
    o.extend([
        String::new(),
        format!("Para unir dos nombres: {orden} --unir <viejo> <nuevo>"),
        String::new(),
    ]);
    o.join("\n")
}

fn cuentas(memorias: usize, pendientes: usize, cerrados: usize) -> String {
    format!("memorias: {memorias} · pendientes: {pendientes} · cerrados: {cerrados}")
}

const SIMULADO: &str = "No se ha cambiado nada: repite con --aplicar para hacerlo.";

fn texto_union(r: &ResumenDeUnion, aplicado: bool) -> String {
    let (viejo, nuevo) = (para_terminal(&r.viejo), para_terminal(&r.nuevo));
    let titular = if aplicado {
        format!("✅ «{viejo}» ahora es «{nuevo}».")
    } else {
        format!("Simulación: «{viejo}» pasaría a ser «{nuevo}».")
    };
    let mut o = vec![
        String::new(),
        titular,
        format!("  {}", cuentas(r.memorias, r.pendientes, r.cerrados)),
    ];
    if r.nuevo_sin_usar {
        o.push(format!(
            "  Aviso: nada se llama todavía «{nuevo}», así que se crea. Revisa que no sea una errata."
        ));
    }
    if !aplicado {
        o.push(SIMULADO.to_owned());
    }
    o.push(String::new());
    o.join("\n")
}

fn texto_separacion(r: &ResumenDeSeparacion, aplicado: bool) -> String {
    let (viejo, nuevo) = (para_terminal(&r.viejo), para_terminal(&r.nuevo));
    let titular = if aplicado {
        format!("✅ «{viejo}» vuelve a estar separado de «{nuevo}».")
    } else {
        format!("Simulación: «{viejo}» se separaría de «{nuevo}».")
    };
    let mut o = vec![
        String::new(),
        titular,
        format!("  {}", cuentas(r.memorias, r.pendientes, r.cerrados)),
    ];
    if !aplicado {
        o.push(SIMULADO.to_owned());
    }
    o.push(String::new());
    o.join("\n")
}

/// El JSON de una unión o una separación.
fn json_cambio(
    viejo: &str,
    nuevo: &str,
    [memorias, pendientes, cerrados]: [usize; 3],
    nuevo_sin_usar: Option<bool>,
    aplicado: bool,
) -> Valor {
    let mut v = objeto([
        ("viejo", Valor::Texto(viejo.to_owned())),
        ("nuevo", Valor::Texto(nuevo.to_owned())),
        ("memorias", numero(memorias)),
        ("pendientes", numero(pendientes)),
        ("cerrados", numero(cerrados)),
        ("aplicado", Valor::Booleano(aplicado)),
    ]);
    if let (Valor::Objeto(o), Some(sin_usar)) = (&mut v, nuevo_sin_usar) {
        o.insertar("nuevo_sin_usar", Valor::Booleano(sin_usar));
    }
    v
}

/// Ejecuta la orden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match argumentos(l) {
        Ok(a) => a,
        Err(m) => return GRAMATICA.rechazar(err, &m),
    };
    let Ok(ruta) = resolver_ruta(a.db.as_deref(), entorno, err) else {
        return 3;
    };
    match trabajar(&a, &ruta, entorno, out) {
        Ok(()) => 0,
        Err(e) => {
            let _ = writeln!(
                err,
                "{}✗{} {}",
                p.red,
                p.reset,
                para_terminal(&e.mensaje_cliente())
            );
            3
        }
    }
}

fn trabajar(
    a: &Argumentos,
    ruta: &Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
) -> Result<(), ErrorAlmacen> {
    let modo = if a.aplicar {
        ModoAlmacen::Mantenimiento
    } else {
        ModoAlmacen::SoloLectura
    };
    let (mut almacen, _) = abrir_en(ruta, modo, entorno)?;
    let (json, texto) = match &a.accion {
        Accion::Listar => {
            let (en_uso, nombres) = almacen.leer(|l| Ok((nombres_en_uso(l)?, leer_nombres(l)?)))?;
            let filas = filas(&en_uso);
            let orden = entorno.orden("almacen proyectos");
            (
                json_listado(&filas, &nombres),
                texto_listado(&filas, &nombres, &orden),
            )
        }
        Accion::Unir(viejo, nuevo) => {
            let r = if a.aplicar {
                almacen.escribir(|t| unir(t, viejo, nuevo))?
            } else {
                almacen.leer(|l| prever_union(l, viejo, nuevo))?
            };
            let n = [r.memorias, r.pendientes, r.cerrados];
            (
                json_cambio(&r.viejo, &r.nuevo, n, Some(r.nuevo_sin_usar), a.aplicar),
                texto_union(&r, a.aplicar),
            )
        }
        Accion::Separar(viejo) => {
            let r = if a.aplicar {
                almacen.escribir(|t| separar(t, viejo))?
            } else {
                almacen.leer(|l| prever_separacion(l, viejo))?
            };
            let n = [r.memorias, r.pendientes, r.cerrados];
            (
                json_cambio(&r.viejo, &r.nuevo, n, None, a.aplicar),
                texto_separacion(&r, a.aplicar),
            )
        }
    };
    let _ = if a.json {
        writeln!(out, "{}", linea_json_sangrada(&json))
    } else {
        write!(out, "{texto}")
    };
    Ok(())
}
