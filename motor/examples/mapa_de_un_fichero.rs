//! Calcula el mapa del corpus sobre UN fichero `memories.db` sin demonio y mide cuánto tarda.
//! Herramienta interna para ajustar el aspecto del mapa con datos de verdad (extensión 5.1.0).
//!
//! Uso: `mapa_de_un_fichero [--tibio] <base.db> <carpeta de salida> [carpeta de trabajo...]`
//!
//! - Pide el mapa EN FRÍO (la copia no trae posiciones guardadas), después 20 veces SIN cambios
//!   (debe reutilizar lo guardado) y por último los pares por entidad con la revisión vigente.
//! - Después imprime el DESGLOSE por tramo (mediana y máximo de [`REPETICIONES_DESGLOSE`]
//!   peticiones sin cambios): lectura (nodos y pares fuertes, entidad, valor guardado y su
//!   validación), preparación, decisión, respuesta y su escritura a texto; y lo propio de los pares
//!   por entidad.
//! - Escribe en la carpeta de salida `grafo.json`, `entidad.json` y `datos.js` (este deja los dos
//!   en `self.DATOS_MAPA`, para cargarlo desde `file://` con `<script src>`, donde `fetch` no vale).
//! - `--tibio`: además, quita de lo guardado la posición de los tres nodos de id más alto y vuelve
//!   a pedir el mapa: la puerta los ve como nuevos y recoloca EN TIBIO. Mide el tiempo y cuánto se
//!   mueven los demás respecto a la diagonal de la caja.
//! - `--diagnostico`: no pide el mapa por la puerta ni escribe nada. Lee el grafo tal como lo
//!   recibe la colocación y mide, con la colocación pública: el frío; el tibio sin ningún cambio;
//!   el tibio tras olvidar tres posiciones; y la DERIVA de veinte recolocaciones en tibio seguidas
//!   (cada una olvida tres posiciones distintas y parte de lo guardado por la anterior). Cada
//!   movimiento se descompone en traslación, escala, giro y residuo. `--ajuste=campo=valor`
//!   cambia un ajuste de colocación para comparar.
//!
//! SEGURIDAD: la base se abre con permiso de escritura (el mapa guarda sus posiciones en ella),
//! así que se usa SIEMPRE sobre una copia. Por eso SE NIEGA si junto al fichero existe
//! `<fichero>.engram-lock`, la marca de una base con demonio vivo. Solo imprime agregados: nunca
//! disparadores ni contenido de memorias (aunque `grafo.json` los lleve, vive fuera del repo).

use engram_motor::almacen::grafo::{
    guardar_posiciones, leer_grafo_fuerte, leer_pares_entidad, leer_posiciones,
    redondear_milesimas, Posicion, PosicionesGuardadas,
};
use engram_motor::almacen::meta;
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::config::Config;
use engram_motor::json::{self, Valor};
use engram_motor::mapa::colocacion::{
    caja, colocar_en_frio, colocar_en_tibio, Ajustes, GrafoAcotado, PosicionPrevia, Punto,
};
use engram_motor::mapa::{
    grafo_colocable, obtener_mapa, obtener_mapa_medido, pares_entidad_medido, Tramos,
};
use engram_motor::rutas::Rutas;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Instant;

/// Peticiones repetidas sin cambios.
const REPETICIONES: usize = 20;

/// Peticiones repetidas para el desglose por tramo.
const REPETICIONES_DESGLOSE: usize = 30;

fn main() -> ExitCode {
    match ejecutar() {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("error: {m}");
            ExitCode::from(1)
        }
    }
}

/// Milisegundos desde `t`, con decimales.
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Percentil `p` (0..1) de `v` por posición ordenada; `v` no puede estar vacío.
fn percentil(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)]
}

fn ejecutar() -> Result<(), String> {
    let mut tibio = false;
    let mut diagnostico = false;
    let mut ajustes = Ajustes::default();
    let mut posicionales: Vec<String> = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--tibio" {
            tibio = true;
        } else if a == "--diagnostico" {
            diagnostico = true;
        } else if let Some(par) = a.strip_prefix("--ajuste=") {
            fijar_ajuste(&mut ajustes, par)?;
        } else {
            posicionales.push(a);
        }
    }
    if posicionales.len() < 2 {
        return Err("uso: mapa_de_un_fichero [--tibio | --diagnostico [--ajuste=campo=valor...]] <base.db> <carpeta de salida> [carpeta de trabajo...]".into());
    }
    let ruta = PathBuf::from(&posicionales[0]);
    let salida = PathBuf::from(&posicionales[1]);
    let carpetas: Vec<String> = posicionales[2..].to_vec();

    // Una base con demonio tiene su cerrojo al lado: abrirla para escribir la dañaría.
    let cerrojo = Rutas::cerrojo_de_base(&ruta);
    if cerrojo.exists() {
        return Err(format!(
            "existe {}: la base tiene demonio; trabaja sobre una copia",
            cerrojo.display()
        ));
    }
    if !ruta.is_file() {
        return Err(format!("no existe el fichero {}", ruta.display()));
    }
    std::fs::create_dir_all(&salida).map_err(|e| format!("carpeta de salida: {e}"))?;

    let config = Config::desde_proceso();
    let (almacen, _) = Almacen::abrir(Opciones::nuevas(&ruta).segun_config(&config))
        .map_err(|e| format!("abrir la base: {e}"))?;
    let base = Mutex::new(almacen);

    if diagnostico {
        let grafo = grafo_colocable(&base).map_err(|e| format!("grafo: {e}"))?;
        return diagnosticar(&grafo, &ajustes);
    }

    // Frío.
    let t = Instant::now();
    let mapa = obtener_mapa(&base, &config, &carpetas).map_err(|e| format!("mapa en frío: {e}"))?;
    let frio = ms(t);
    let bytes_mapa = json::escribir(&mapa).map_err(|e| e.to_string())?.len();

    // Sin cambios: debe reutilizar lo guardado.
    let mut reps = Vec::with_capacity(REPETICIONES);
    for _ in 0..REPETICIONES {
        let t = Instant::now();
        obtener_mapa(&base, &config, &carpetas).map_err(|e| format!("mapa repetido: {e}"))?;
        reps.push(ms(t));
    }
    let maximo = reps.iter().copied().fold(0.0, f64::max);
    let mediana = percentil(&mut reps, 0.5);

    // Pares por entidad con la revisión vigente.
    let revision = mapa
        .campo("revision")
        .and_then(Valor::como_texto)
        .ok_or("el mapa no trae revision")?
        .to_owned();
    let t = Instant::now();
    let (entidad, _) =
        pares_entidad_medido(&base, &revision).map_err(|e| format!("entidad: {e}"))?;
    let t_entidad = ms(t);
    let bytes_entidad = json::escribir(&entidad).map_err(|e| e.to_string())?.len();

    // Ficheros de salida. `datos.js` deja el envoltorio {grafo, entidad} que el banco entiende.
    let texto_grafo = json::escribir(&mapa).map_err(|e| e.to_string())?;
    let texto_entidad = json::escribir(&entidad).map_err(|e| e.to_string())?;
    let escribir = |nombre: &str, contenido: String| {
        std::fs::write(salida.join(nombre), contenido).map_err(|e| format!("{nombre}: {e}"))
    };
    escribir(
        "datos.js",
        format!("self.DATOS_MAPA = {{\"grafo\": {texto_grafo}, \"entidad\": {texto_entidad}}};\n"),
    )?;
    escribir("grafo.json", texto_grafo)?;
    escribir("entidad.json", texto_entidad)?;

    informar(&mapa, &entidad);
    println!("bytes: mapa {bytes_mapa}, entidad {bytes_entidad}");
    println!(
        "tiempos ms: frio {frio:.1}, sin cambios mediana {mediana:.2} maximo {maximo:.2}, entidad {t_entidad:.1}"
    );

    desglosar(&base, &config, &carpetas, &revision)?;

    if tibio {
        medir_tibio(&base, &config, &carpetas, &mapa)?;
    }
    Ok(())
}

/// Mediana y máximo de una serie de milisegundos.
fn resumen(v: &mut [f64]) -> (f64, f64) {
    let maximo = v.iter().copied().fold(0.0, f64::max);
    (percentil(v, 0.5), maximo)
}

/// Una fila del desglose.
fn fila(nombre: &str, v: &mut [f64]) {
    let (mediana, maximo) = resumen(v);
    println!("  {nombre:<34} mediana {mediana:>7.2}  maximo {maximo:>7.2}");
}

/// Desglose por tramo de la petición sin cambios y de los pares por entidad. La lectura se mide
/// con las funciones públicas del almacén (cada una en su propio tramo del cerrojo, solo aquí);
/// lo demás con los tiempos que anota la propia puerta, que es el camino real.
fn desglosar(
    base: &Mutex<Almacen>,
    config: &Config,
    carpetas: &[String],
    revision: &str,
) -> Result<(), String> {
    use engram_motor::herramientas::Base;
    let n = REPETICIONES_DESGLOSE;
    let mut fuerte = Vec::with_capacity(n);
    let mut entidad_l = Vec::with_capacity(n);
    let mut guardado = Vec::with_capacity(n);
    let mut crudo = Vec::with_capacity(n);
    let mut total = Vec::with_capacity(n);
    let mut texto = Vec::with_capacity(n);
    let mut por: Vec<Vec<f64>> = vec![Vec::new(); 9];
    let mut total_e = Vec::with_capacity(n);
    let mut por_e: Vec<Vec<f64>> = vec![Vec::new(); 3];
    for _ in 0..n {
        let t = Instant::now();
        base.con(|a| a.leer(leer_grafo_fuerte))
            .map_err(|x| x.to_string())?;
        fuerte.push(ms(t));
        let t = Instant::now();
        base.con(|a| a.leer(leer_pares_entidad))
            .map_err(|x| x.to_string())?;
        entidad_l.push(ms(t));
        let t = Instant::now();
        base.con(|a| a.leer(leer_posiciones))
            .map_err(|x| x.to_string())?;
        guardado.push(ms(t));
        let t = Instant::now();
        base.con(|a| a.leer(|l| meta::leer(l, "mapa_posiciones")))
            .map_err(|x| x.to_string())?;
        crudo.push(ms(t));

        let t = Instant::now();
        let (mapa, tr) = obtener_mapa_medido(base, config, carpetas).map_err(|x| x.to_string())?;
        total.push(ms(t));
        for (k, d) in tramos_de(&tr).into_iter().enumerate() {
            por[k].push(d);
        }
        let t = Instant::now();
        json::escribir(&mapa).map_err(|x| x.to_string())?;
        texto.push(ms(t));

        let t = Instant::now();
        let (_, tr) = pares_entidad_medido(base, revision).map_err(|x| x.to_string())?;
        total_e.push(ms(t));
        let d = tramos_de(&tr);
        por_e[0].push(d[0]);
        por_e[1].push(d[1]);
        por_e[2].push(d[8]);
    }
    println!("desglose, {n} peticiones sin cambios (ms):");
    println!(" lectura bajo cerrojo");
    fila("   nodos+parecido+hermanas+juntas", &mut fuerte);
    fila("   entidad (frecuencias y filas)", &mut entidad_l);
    fila("   valor guardado + validar", &mut guardado);
    fila("     de ello, solo leer la clave", &mut crudo);
    fila("   lectura total (en la puerta)", &mut por[0]);
    println!(" preparacion");
    fila("   agrupar proyectos", &mut por[2]);
    fila("   pesos y fusion", &mut por[3]);
    fila("   acotado del grafo", &mut por[4]);
    fila("   huella", &mut por[5]);
    fila("   preparacion total", &mut por[1]);
    fila(" decision", &mut por[6]);
    fila(" encendido", &mut por[7]);
    fila(" respuesta (construir el valor)", &mut por[8]);
    fila(" respuesta (escribir a texto)", &mut texto);
    fila(" TOTAL obtener_mapa (sin texto)", &mut total);
    println!("desglose de pares_entidad (ms):");
    fila("   lectura", &mut por_e[0]);
    fila("   preparacion", &mut por_e[1]);
    fila("   respuesta (construir el valor)", &mut por_e[2]);
    fila(" TOTAL pares_entidad (sin texto)", &mut total_e);
    Ok(())
}

/// Tramos en milisegundos y en el orden que usa [`desglosar`]: lectura, preparación, agrupar,
/// pesos, acotado, huella, decisión, encendido y respuesta (la colocación no se recorre).
fn tramos_de(t: &Tramos) -> [f64; 9] {
    let m = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    [
        m(t.lectura),
        m(t.preparacion),
        m(t.agrupar),
        m(t.pesos),
        m(t.acotado),
        m(t.huella),
        m(t.decision),
        m(t.encendido),
        m(t.respuesta),
    ]
}

/// Imprime los recuentos del mapa (solo cifras y nombres de proyecto).
fn informar(mapa: &Valor, entidad: &Valor) {
    let lista = |v: &Valor, c: &str| {
        v.campo(c)
            .and_then(Valor::como_lista)
            .map_or(0, <[Valor]>::len)
    };
    println!("nodos: {}", lista(mapa, "nodos"));
    if let Some(r) = mapa.campo("relaciones") {
        for clase in ["parecido", "hermanas", "juntas"] {
            println!("pares {clase}: {}", lista(r, clase));
        }
    }
    println!("pares entidad: {}", lista(entidad, "entidad"));
    let proyectos = mapa
        .campo("proyectos")
        .and_then(Valor::como_lista)
        .unwrap_or(&[]);
    println!("proyectos: {}", proyectos.len());
    for p in proyectos {
        println!(
            "  {} | nodos {} | encendido {}",
            p.campo("nombre").and_then(Valor::como_texto).unwrap_or("?"),
            p.campo("n").and_then(Valor::como_numero).unwrap_or(0.0),
            p.campo("encendido")
                .and_then(Valor::como_booleano)
                .unwrap_or(false)
        );
    }
    println!(
        "caja: {:?}",
        mapa.campo("caja")
            .and_then(Valor::como_lista)
            .map(|c| { c.iter().filter_map(Valor::como_numero).collect::<Vec<_>>() })
    );
    println!(
        "recortado: {:?}",
        mapa.campo("recortado").and_then(Valor::como_booleano)
    );
    if let Some(i) = mapa.campo("incidencias") {
        println!("incidencias: {}", json::escribir(i).unwrap_or_default());
    }
}

/// `(id, x, y)` de cada nodo de la respuesta del mapa.
fn posiciones_de(mapa: &Valor) -> Vec<(f64, f64, f64)> {
    mapa.campo("nodos")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
        .iter()
        .filter_map(|n| {
            let f = n.como_lista()?;
            Some((
                f.first()?.como_numero()?,
                f.get(1)?.como_numero()?,
                f.get(2)?.como_numero()?,
            ))
        })
        .collect()
}

/// Recolocación en tibio: olvida las posiciones de los tres ids más altos, vuelve a pedir el mapa y
/// mide lo que se mueven los demás (respecto a la diagonal de la caja anterior).
fn medir_tibio(
    base: &Mutex<Almacen>,
    config: &Config,
    carpetas: &[String],
    antes: &Valor,
) -> Result<(), String> {
    use engram_motor::herramientas::Base;
    let guardado = base
        .con(|a| a.leer(leer_posiciones))
        .map_err(|e| format!("leer posiciones: {e}"))?;
    let PosicionesGuardadas::Valida {
        huella,
        mut posiciones,
    } = guardado
    else {
        return Err("no hay posiciones guardadas válidas para el modo tibio".into());
    };
    let quitadas: Vec<Posicion> = posiciones.split_off(posiciones.len().saturating_sub(3));
    base.con(|a| a.escribir(|t| guardar_posiciones(t, &huella, &posiciones)))
        .map_err(|e| format!("guardar posiciones: {e}"))?;

    let t = Instant::now();
    let despues =
        obtener_mapa(base, config, carpetas).map_err(|e| format!("mapa en tibio: {e}"))?;
    let t_tibio = ms(t);

    let caja: Vec<f64> = antes
        .campo("caja")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
        .iter()
        .filter_map(Valor::como_numero)
        .collect();
    let [x0, y0, x1, y1] = caja[..] else {
        return Err("caja inesperada".into());
    };
    let diagonal = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    let previas = posiciones_de(antes);
    let nuevas = posiciones_de(&despues);
    let mut movimientos: Vec<f64> = Vec::new();
    for (id, x, y) in &nuevas {
        if quitadas
            .iter()
            .any(|q| q.id.a_json().como_numero() == Some(*id))
        {
            continue;
        }
        if let Some((_, px, py)) = previas.iter().find(|(pid, _, _)| pid == id) {
            movimientos.push(((x - px).powi(2) + (y - py).powi(2)).sqrt() / diagonal * 100.0);
        }
    }
    if movimientos.is_empty() {
        return Err("no hay nodos comparables".into());
    }
    let mediana = percentil(&mut movimientos, 0.5);
    let p90 = percentil(&mut movimientos, 0.9);
    println!(
        "tibio: {t_tibio:.1} ms con {} nodos nuevos; el resto se mueve (% de la diagonal) mediana {mediana:.3}, p90 {p90:.3}, max {:.3}, sobre {} nodos",
        quitadas.len(),
        movimientos.iter().copied().fold(0.0, f64::max),
        movimientos.len()
    );
    Ok(())
}

/// Aplica `campo=valor` a los ajustes de colocación (solo para comparar variantes).
fn fijar_ajuste(a: &mut Ajustes, par: &str) -> Result<(), String> {
    let (campo, valor) = par
        .split_once('=')
        .ok_or("se espera --ajuste=campo=valor")?;
    let v: f64 = valor
        .parse()
        .map_err(|_| format!("valor no numérico: {valor}"))?;
    match campo {
        "pasos_frio" => a.pasos_frio = v as u32,
        "pasos_tibio" => a.pasos_tibio = v as u32,
        "repulsion" => a.repulsion = v,
        "gravedad" => a.gravedad = v,
        "cohesion" => a.cohesion = v,
        "apertura" => a.apertura = v,
        "temperatura_frio" => a.temperatura_frio = v,
        "temperatura_tibio" => a.temperatura_tibio = v,
        "radio_inicial" => a.radio_inicial = v,
        "anclaje" => a.anclaje = v,
        "inercia" => a.inercia = v,
        _ => return Err(format!("ajuste desconocido: {campo}")),
    }
    Ok(())
}

/// Las posiciones como se guardan: redondeadas a milésimas.
fn redondear(puntos: &[Punto]) -> Vec<Punto> {
    puntos
        .iter()
        .map(|p| Punto {
            x: redondear_milesimas(p.x),
            y: redondear_milesimas(p.y),
        })
        .collect()
}

/// Posiciones previas de todos los nodos salvo los de `olvidar` (índices).
fn previas_sin(grafo: &GrafoAcotado, puntos: &[Punto], olvidar: &[usize]) -> Vec<PosicionPrevia> {
    grafo
        .nodos()
        .iter()
        .zip(puntos)
        .enumerate()
        .filter(|(k, _)| !olvidar.contains(k))
        .map(|(_, (n, &punto))| PosicionPrevia { id: n.id, punto })
        .collect()
}

fn diagonal_de(puntos: &[Punto]) -> f64 {
    let [x0, y0, x1, y1] = caja(puntos);
    ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt()
}

/// Descompone el movimiento de `antes` a `despues` (solo los índices que no están en `excluir`):
/// cuánto se mueve cada nodo, la traslación común (desplazamiento medio), el cambio de escala
/// (radio cuadrático medio respecto al centroide), el giro de mejor ajuste y el residuo que queda
/// tras quitar traslación, escala y giro. Todo en % de `diagonal` salvo escala (%) y giro (grados).
fn descomponer(antes: &[Punto], despues: &[Punto], excluir: &[usize], diagonal: f64) -> String {
    let pares: Vec<(Punto, Punto)> = antes
        .iter()
        .zip(despues)
        .enumerate()
        .filter(|(k, _)| !excluir.contains(k))
        .map(|(_, (&a, &b))| (a, b))
        .collect();
    let n = pares.len() as f64;
    let pct = |d: f64| d / diagonal * 100.0;
    let mut mov: Vec<f64> = pares
        .iter()
        .map(|(a, b)| pct(((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt()))
        .collect();
    let (ca_x, ca_y) = (
        pares.iter().map(|(a, _)| a.x).sum::<f64>() / n,
        pares.iter().map(|(a, _)| a.y).sum::<f64>() / n,
    );
    let (cb_x, cb_y) = (
        pares.iter().map(|(_, b)| b.x).sum::<f64>() / n,
        pares.iter().map(|(_, b)| b.y).sum::<f64>() / n,
    );
    // Radio cuadrático medio respecto a su centroide, de los puntos de antes y de los de después.
    let rms = |puntos: &mut dyn Iterator<Item = Punto>, cx: f64, cy: f64| {
        (puntos
            .map(|p| (p.x - cx).powi(2) + (p.y - cy).powi(2))
            .sum::<f64>()
            / n)
            .sqrt()
    };
    let ra = rms(&mut pares.iter().map(|(a, _)| *a), ca_x, ca_y);
    let rb = rms(&mut pares.iter().map(|(_, b)| *b), cb_x, cb_y);
    let escala = rb / ra;
    let (mut cruz, mut punto) = (0.0, 0.0);
    for (a, b) in &pares {
        let (ax, ay, bx, by) = (a.x - ca_x, a.y - ca_y, b.x - cb_x, b.y - cb_y);
        cruz += ax * by - ay * bx;
        punto += ax * bx + ay * by;
    }
    let giro = cruz.atan2(punto);
    let (s, c) = giro.sin_cos();
    let mut residuo: Vec<f64> = pares
        .iter()
        .map(|(a, b)| {
            let (ax, ay) = (a.x - ca_x, a.y - ca_y);
            let px = cb_x + escala * (c * ax - s * ay);
            let py = cb_y + escala * (s * ax + c * ay);
            pct(((b.x - px).powi(2) + (b.y - py).powi(2)).sqrt())
        })
        .collect();
    let maximo = mov.iter().copied().fold(0.0, f64::max);
    format!(
        "mov mediana {:.3} p90 {:.3} max {:.3} | traslacion {:.3} | escala {:+.3} % | giro {:+.4} grados | residuo mediana {:.3} p90 {:.3}",
        percentil(&mut mov, 0.5),
        percentil(&mut mov, 0.9),
        maximo,
        pct(((cb_x - ca_x).powi(2) + (cb_y - ca_y).powi(2)).sqrt()),
        (escala - 1.0) * 100.0,
        giro.to_degrees(),
        percentil(&mut residuo, 0.5),
        percentil(&mut residuo, 0.9),
    )
}

/// Tres índices distintos para la recolocación `k` de la deriva, repartidos por el grafo.
fn tres_de(k: usize, n: usize) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::with_capacity(3);
    let mut m = 0;
    while v.len() < 3 && n >= 3 {
        let i = (k * 7_919 + m * 104_729 + 13) % n;
        if !v.contains(&i) {
            v.push(i);
        }
        m += 1;
    }
    v
}

/// Diagnóstico del tibio sobre el grafo real (ver la cabecera, `--diagnostico`).
fn diagnosticar(grafo: &GrafoAcotado, ajustes: &Ajustes) -> Result<(), String> {
    let n = grafo.nodos().len();
    println!(
        "grafo: {n} nodos, {} pares; ajustes {ajustes:?}",
        grafo.pares().len()
    );
    let t = Instant::now();
    let frio = colocar_en_frio(grafo, ajustes).map_err(|e| e.to_string())?;
    println!("frio: {:.1} ms, {:?}", ms(t), frio.contadores);
    let p0 = redondear(&frio.posiciones);
    let diag = diagonal_de(&p0);
    println!("frio: diagonal {diag:.1}");

    // Tibio sin ningún cambio, desde lo redondeado y desde lo exacto.
    let t = Instant::now();
    let sin = colocar_en_tibio(grafo, &previas_sin(grafo, &p0, &[]), ajustes)
        .map_err(|e| e.to_string())?;
    println!(
        "tibio sin cambios ({:.1} ms): {}",
        ms(t),
        descomponer(&p0, &sin.posiciones, &[], diag)
    );
    mayores_movimientos(grafo, &p0, &sin.posiciones, diag);
    let exacto = colocar_en_tibio(grafo, &previas_sin(grafo, &frio.posiciones, &[]), ajustes)
        .map_err(|e| e.to_string())?;
    println!(
        "tibio sin cambios, sin redondear: {}",
        descomponer(&frio.posiciones, &exacto.posiciones, &[], diag)
    );
    // Cinco seguidas sin cambios: ¿se para o sigue andando?
    let mut p = p0.clone();
    for k in 1..=5 {
        let c = colocar_en_tibio(grafo, &previas_sin(grafo, &p, &[]), ajustes)
            .map_err(|e| e.to_string())?;
        p = redondear(&c.posiciones);
        println!("  sin cambios x{k}: {}", descomponer(&p0, &p, &[], diag));
    }

    // Tibio tras olvidar los tres de id más alto.
    let ultimos: Vec<usize> = (n.saturating_sub(3)..n).collect();
    let t = Instant::now();
    let tres = colocar_en_tibio(grafo, &previas_sin(grafo, &p0, &ultimos), ajustes)
        .map_err(|e| e.to_string())?;
    println!(
        "tibio tres nuevos ({:.1} ms, {} nuevos): {}",
        ms(t),
        tres.contadores.nuevos,
        descomponer(&p0, &tres.posiciones, &ultimos, diag)
    );

    // Deriva: recolocaciones seguidas, cada una olvidando tres distintas. Se sigue hasta 200 para
    // ver si se estabiliza (lo que vería el usuario tras meses de cambios pequeños).
    let mut p = p0.clone();
    let mut peor = 0.0f64;
    for k in 1..=200 {
        let olvidar = tres_de(k, n);
        let t = Instant::now();
        let c = colocar_en_tibio(grafo, &previas_sin(grafo, &p, &olvidar), ajustes)
            .map_err(|e| e.to_string())?;
        peor = peor.max(ms(t));
        p = redondear(&c.posiciones);
        if matches!(k, 1 | 2 | 5 | 10 | 15 | 20 | 50 | 100 | 200) {
            println!(
                "  deriva tras {k:>3}: {}",
                descomponer(&p0, &p, &olvidar, diag)
            );
        }
    }
    println!("deriva: tibio más lento {peor:.1} ms");
    crecer(grafo, ajustes, 60)
}

/// El subgrafo de los `m` primeros nodos (los de id menor) con sus pares.
fn prefijo(grafo: &GrafoAcotado, m: usize) -> Result<GrafoAcotado, String> {
    GrafoAcotado::nuevo(
        grafo.nodos()[..m].to_vec(),
        grafo.pares().iter().filter(|p| p.j < m).copied().collect(),
    )
    .map_err(|e| e.to_string())
}

/// Calidad de un mapa: distancia media de los pares fuertes (peso >= 0,5) y de los débiles,
/// relativas a la de parejas al azar (más bajo, mejor agrupado).
fn calidad(grafo: &GrafoAcotado, puntos: &[Punto]) -> (f64, f64) {
    let d = |i: usize, j: usize| {
        ((puntos[i].x - puntos[j].x).powi(2) + (puntos[i].y - puntos[j].y).powi(2)).sqrt()
    };
    let media = |v: Vec<f64>| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let fuertes = media(
        grafo
            .pares()
            .iter()
            .filter(|p| p.peso >= 0.5)
            .map(|p| d(p.i, p.j))
            .collect(),
    );
    let debiles = media(
        grafo
            .pares()
            .iter()
            .filter(|p| p.peso < 0.5)
            .map(|p| d(p.i, p.j))
            .collect(),
    );
    let n = puntos.len();
    let azar = media(
        (0..20_000)
            .map(|k| d((k * 7_919) % n, (k * 104_729 + 1) % n))
            .collect(),
    );
    (fuertes / azar, debiles / azar)
}

/// Crecimiento: coloca en frío el grafo sin sus `3 · rondas` nodos más nuevos y los va añadiendo de
/// tres en tres en tibio, como llegan los Sparks. Compara la calidad del mapa crecido con la de
/// una colocación en frío del grafo completo, y mide cuánto se han movido los nodos originales.
fn crecer(grafo: &GrafoAcotado, ajustes: &Ajustes, rondas: usize) -> Result<(), String> {
    let n = grafo.nodos().len();
    let base = n.saturating_sub(3 * rondas);
    let g0 = prefijo(grafo, base)?;
    let c0 = colocar_en_frio(&g0, ajustes).map_err(|e| e.to_string())?;
    let p0 = redondear(&c0.posiciones);
    let diag = diagonal_de(&p0);
    let mut p = p0.clone();
    for r in 1..=rondas {
        let m = base + 3 * r;
        let g = prefijo(grafo, m)?;
        let previas = previas_sin(&g, &p, &[]);
        let c = colocar_en_tibio(&g, &previas, ajustes).map_err(|e| e.to_string())?;
        p = redondear(&c.posiciones);
        if matches!(r, 1 | 10 | 30 | 60) {
            println!(
                "  crecimiento tras {r:>2} rondas ({m} nodos): originales {}",
                descomponer(&p0, &p[..base], &[], diag)
            );
        }
    }
    let frio = colocar_en_frio(grafo, ajustes).map_err(|e| e.to_string())?;
    let (cf, cd) = calidad(grafo, &p);
    let (ff, fd) = calidad(grafo, &frio.posiciones);
    println!(
        "crecimiento: calidad del mapa crecido fuertes {cf:.3} debiles {cd:.3}; en frio fuertes {ff:.3} debiles {fd:.3} (distancia media / parejas al azar)"
    );
    Ok(())
}

/// Los cinco nodos que más se mueven de `antes` a `despues`: cuánto (% de la diagonal), su grado,
/// la suma de pesos de sus pares, si tiene proyecto, su radio y la distancia a su vecino más
/// cercano en el plano (solo cifras, ningún id ni texto).
fn mayores_movimientos(grafo: &GrafoAcotado, antes: &[Punto], despues: &[Punto], diagonal: f64) {
    let n = antes.len();
    let mut grado = vec![0usize; n];
    let mut suma = vec![0.0f64; n];
    for p in grafo.pares() {
        grado[p.i] += 1;
        grado[p.j] += 1;
        suma[p.i] += p.peso;
        suma[p.j] += p.peso;
    }
    let d = |a: Punto, b: Punto| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
    let mut orden: Vec<usize> = (0..n).collect();
    orden.sort_by(|&a, &b| d(antes[b], despues[b]).total_cmp(&d(antes[a], despues[a])));
    for &k in orden.iter().take(5) {
        let cercano = (0..n)
            .filter(|&j| j != k)
            .map(|j| d(antes[k], antes[j]))
            .fold(f64::INFINITY, f64::min);
        println!(
            "    se mueve {:.3} %: grado {}, suma de pesos {:.2}, proyecto {}, radio {:.1}, vecino en el plano a {:.2}",
            d(antes[k], despues[k]) / diagonal * 100.0,
            grado[k],
            suma[k],
            grafo.nodos()[k].proyecto.is_some(),
            (antes[k].x.powi(2) + antes[k].y.powi(2)).sqrt(),
            cercano
        );
    }
}
