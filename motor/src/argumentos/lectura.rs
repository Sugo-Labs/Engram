//! Análisis de la línea de órdenes contra una [`Gramatica`]. Es la única gramática de argumentos
//! del ejecutable: ver la cabecera de [`super`] para el contrato.

use std::iter::Peekable;
use std::slice::Iter;

use super::{Gramatica, Lectura, Leidos, Lleva, Opcion};

/// Por qué se corta el análisis antes de acabarlo.
enum Corte {
    /// Se pidió la ayuda: su texto, ya generado con las opciones heredadas del padre.
    Ayuda(String),
    /// Uso erróneo en esta (sub)orden.
    Uso(&'static Gramatica, String),
}

/// Los tres nombres de la petición de ayuda. Valen en toda orden: no hay que declararlos.
fn es_ayuda(a: &str) -> bool {
    matches!(a, "--help" | "-h" | "--ayuda")
}

/// ¿Parece una opción? `-` suelto es un posicional (el convenio de «entrada estándar»).
fn parece_opcion(a: &str) -> bool {
    a.len() > 1 && a.starts_with('-')
}

impl Gramatica {
    /// Analiza `args` (lo que sigue al nombre de la orden). No imprime nada ni toca el sistema:
    /// quien llama decide qué hacer con la [`Lectura`] (lo normal es [`Gramatica::leer`]).
    pub fn analizar(&'static self, args: &[String]) -> Lectura {
        match self.leer_todo(args) {
            Ok(l) => Lectura::Leidos(l),
            Err(Corte::Ayuda(texto)) => Lectura::Ayuda(texto),
            Err(Corte::Uso(g, motivo)) => Lectura::Uso {
                gramatica: g,
                motivo,
            },
        }
    }

    fn leer_todo(&'static self, args: &[String]) -> Result<Leidos, Corte> {
        // `actual` es la (sub)orden en curso y `padre` la orden de la que hereda opciones: las
        // comunes (`--db`, `--json`) valen en cada suborden sin repetirlas en cada una.
        let mut actual: &'static Gramatica = self;
        let mut padre: Option<&'static Gramatica> = None;
        let mut leidos = Leidos::default();
        let mut solo_posicionales = false;
        let mut it = args.iter().peekable();
        while let Some(a) = it.next() {
            if solo_posicionales || !parece_opcion(a) {
                posicional(a, &mut actual, &mut padre, &mut leidos)?;
                continue;
            }
            if a == "--" {
                solo_posicionales = true;
                continue;
            }
            // Antes de mirar nada más: la ayuda no debe depender de lo que venga detrás.
            if es_ayuda(a) {
                return Err(Corte::Ayuda(actual.ayuda_heredando(padre)));
            }
            if let Some(largo) = a.strip_prefix("--") {
                let (nombre, pegado) = match largo.split_once('=') {
                    Some((n, v)) => (n, Some(v)),
                    None => (largo, None),
                };
                let op = buscar(actual, padre, |o| o.responde_a(nombre))
                    .ok_or_else(|| uso(actual, format!("opción desconocida «--{nombre}»")))?;
                tomar(
                    actual,
                    op,
                    &format!("--{nombre}"),
                    pegado,
                    &mut it,
                    &mut leidos,
                )?;
            } else {
                let c = a.chars().nth(1).unwrap_or('-');
                let resto = a.get(1 + c.len_utf8()..).unwrap_or("");
                let op = buscar(actual, padre, |o| o.corto == Some(c))
                    .ok_or_else(|| uso(actual, format!("opción desconocida «-{c}»")))?;
                // `-kvalor` pega el valor; una bandera corta no admite nada pegado (no hay
                // agrupación `-ab`: ninguna orden la usa y aceptarla escondería erratas).
                let pegado = (!resto.is_empty()).then_some(resto);
                if pegado.is_some() && op.lleva == Lleva::Nada {
                    return Err(uso(
                        actual,
                        format!("«-{c}» no lleva valor ni se agrupa: «{a}»"),
                    ));
                }
                tomar(actual, op, &format!("-{c}"), pegado, &mut it, &mut leidos)?;
            }
        }
        cierre(actual, &leidos)?;
        Ok(leidos)
    }
}

fn uso(g: &'static Gramatica, motivo: String) -> Corte {
    Corte::Uso(g, motivo)
}

/// Busca una opción de la (sub)orden en curso o, si no, de su padre.
fn buscar(
    actual: &'static Gramatica,
    padre: Option<&'static Gramatica>,
    coincide: impl Fn(&Opcion) -> bool,
) -> Option<&'static Opcion> {
    actual
        .opciones
        .iter()
        .chain(padre.map_or(&[][..], |p| p.opciones).iter())
        .find(|o| coincide(o))
}

/// Un argumento que no es opción: la suborden (si la orden las tiene y aún no se eligió) o un
/// posicional.
fn posicional(
    a: &str,
    actual: &mut &'static Gramatica,
    padre: &mut Option<&'static Gramatica>,
    leidos: &mut Leidos,
) -> Result<(), Corte> {
    let g: &'static Gramatica = actual;
    if !g.subordenes.is_empty() && leidos.suborden.is_none() {
        // `engram servicio help` y compañía: la palabra de ayuda de las órdenes con subórdenes.
        if matches!(a.to_ascii_lowercase().as_str(), "help" | "ayuda") {
            return Err(Corte::Ayuda(g.ayuda_heredando(*padre)));
        }
        let elegida = g
            .subordenes
            .iter()
            .find(|s| s.nombre_corto().eq_ignore_ascii_case(a))
            .ok_or_else(|| uso(g, format!("suborden desconocida «{a}»")))?;
        *padre = Some(g);
        *actual = elegida;
        leidos.suborden = Some(elegida.nombre_corto());
        return Ok(());
    }
    match g.posicionales {
        None => Err(uso(g, format!("no admite el argumento «{a}»"))),
        Some(p) if p.maximo.is_some_and(|m| leidos.posicionales.len() >= m) => {
            Err(uso(g, format!("sobra el argumento «{a}»")))
        }
        Some(_) => {
            leidos.posicionales.push(a.to_owned());
            Ok(())
        }
    }
}

/// Recoge el valor de `op` según cómo lo lleve y anota que se puso. `escrito` es el nombre tal
/// como lo tecleó quien llama (con su alias), para que el mensaje señale lo que vio.
fn tomar(
    g: &'static Gramatica,
    op: &'static Opcion,
    escrito: &str,
    pegado: Option<&str>,
    it: &mut Peekable<Iter<'_, String>>,
    leidos: &mut Leidos,
) -> Result<(), Corte> {
    match op.lleva {
        Lleva::Nada => {
            if pegado.is_some() {
                return Err(uso(g, format!("«{escrito}» no lleva valor")));
            }
        }
        Lleva::Uno(nombre) => {
            let valor = match pegado {
                Some(v) => v.to_owned(),
                None => match it.next() {
                    None => return Err(uso(g, format!("«{escrito}» necesita un valor <{nombre}>"))),
                    // `parseArgs` rechaza un valor suelto que empieza por `-`: no se sabe si es
                    // el valor o la opción siguiente que se olvidó de dar valor a esta.
                    Some(v) if parece_opcion(v) => {
                        return Err(uso(
                            g,
                            format!(
                                "el valor de «{escrito}» es ambiguo: «{v}» empieza por «-»; para un valor así usa {escrito}={v}"
                            ),
                        ))
                    }
                    Some(v) => v.clone(),
                },
            };
            leidos.valores.push((op.largo, valor));
        }
        Lleva::Opcional(_) => {
            let valor = match pegado {
                Some(v) => Some(v.to_owned()),
                None => it.next_if(|v| !parece_opcion(v)).cloned(),
            };
            if let Some(v) = valor {
                leidos.valores.push((op.largo, v));
            }
        }
        Lleva::Fijos(nombres) => tomar_fijos(g, op, nombres, escrito, pegado, it, leidos)?,
        Lleva::Lista(nombre) => {
            let antes = leidos.valores.len();
            match pegado {
                Some(v) => leidos.valores.push((op.largo, v.to_owned())),
                None => {
                    while let Some(v) = it.next_if(|v| !parece_opcion(v)) {
                        leidos.valores.push((op.largo, v.clone()));
                    }
                }
            }
            if leidos.valores.len() == antes {
                return Err(uso(
                    g,
                    format!("«{escrito}» necesita al menos un valor <{nombre}>"),
                ));
            }
        }
    }
    leidos.puestas.push(op.largo);
    Ok(())
}

/// Los operandos de una opción [`Lleva::Fijos`]: exactamente `nombres.len()`, sin mirar si
/// parecen opciones.
fn tomar_fijos(
    g: &'static Gramatica,
    op: &'static Opcion,
    nombres: &[&str],
    escrito: &str,
    pegado: Option<&str>,
    it: &mut Peekable<Iter<'_, String>>,
    leidos: &mut Leidos,
) -> Result<(), Corte> {
    let esperados: String = nombres.iter().map(|n| format!(" <{n}>")).collect();
    if pegado.is_some() {
        return Err(uso(
            g,
            format!("«{escrito}» lleva operandos sueltos:{esperados}"),
        ));
    }
    for _ in nombres {
        match it.next() {
            Some(v) => leidos.valores.push((op.largo, v.clone())),
            None => return Err(uso(g, format!("«{escrito}» necesita{esperados}"))),
        }
    }
    Ok(())
}

/// Lo que solo se sabe con la línea entera: suborden elegida, posicionales mínimos y las
/// combinaciones declaradas.
fn cierre(g: &'static Gramatica, leidos: &Leidos) -> Result<(), Corte> {
    if !g.subordenes.is_empty() && leidos.suborden.is_none() {
        let nombres: Vec<&str> = g.subordenes.iter().map(|s| s.nombre_corto()).collect();
        return Err(uso(
            g,
            format!("falta la suborden ({})", nombres.join(", ")),
        ));
    }
    if let Some(p) = g.posicionales {
        if leidos.posicionales.len() < p.minimo {
            return Err(uso(g, format!("falta el argumento <{}>", p.nombre)));
        }
    }
    for grupo in g.excluyentes {
        let dadas: Vec<&str> = grupo.iter().copied().filter(|o| leidos.hay(o)).collect();
        if dadas.len() > 1 {
            let nombres: Vec<String> = dadas.iter().map(|o| format!("--{o}")).collect();
            return Err(uso(g, format!("{} no se combinan", nombres.join(" y "))));
        }
    }
    for (opcion, con) in g.requiere {
        if leidos.hay(opcion) && !con.iter().any(|o| leidos.hay(o)) {
            let nombres: Vec<String> = con.iter().map(|o| format!("--{o}")).collect();
            return Err(uso(
                g,
                format!("--{opcion} solo vale con {}", nombres.join(" o ")),
            ));
        }
    }
    Ok(())
}
