//! Piezas comunes de los bancos de medida (`examples/`): memoria residente del proceso y su
//! tiempo de procesador.
//!
//! La memoria se lee con `K32GetProcessMemoryInfo` (kernel32) en Windows para que sea
//! comparable entre bancos y con las medidas del prototipo, y de `/proc/self/status` en
//! Linux (sin `unsafe`); en otros sistemas devuelve NaN. El tiempo de procesador, con
//! `QueryProcessCycleTime` y `clock_gettime`. Ese FFI es lo único `unsafe` de los bancos y no
//! forma parte del motor.
//!
//! También viven aquí el lector de lotes de texto que comparten los bancos (`Lote`) y la huella
//! de bits de una salida (`huella`).
#![cfg_attr(
    any(windows, target_os = "linux"),
    expect(
        unsafe_code,
        reason = "FFI de los bancos para medir memoria y tiempo del proceso; cada bloque lleva su `// SAFETY:`"
    )
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

#[repr(C)]
#[expect(
    non_snake_case,
    reason = "nombre de la API de C del sistema operativo, sin traducir"
)]
struct Pmc {
    cb: u32,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
}

#[cfg(windows)]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(h: isize, p: *mut Pmc, cb: u32) -> i32;
}

/// `(residente actual, pico)` en MB.
#[cfg(windows)]
pub fn memoria_mb() -> (f64, f64) {
    let mut p = Pmc {
        cb: std::mem::size_of::<Pmc>() as u32,
        PageFaultCount: 0,
        PeakWorkingSetSize: 0,
        WorkingSetSize: 0,
        QuotaPeakPagedPoolUsage: 0,
        QuotaPagedPoolUsage: 0,
        QuotaPeakNonPagedPoolUsage: 0,
        QuotaNonPagedPoolUsage: 0,
        PagefileUsage: 0,
        PeakPagefileUsage: 0,
    };
    // SAFETY: estructura repr(C) con `cb` correcto; la función solo escribe en ella.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb) };
    if ok == 0 {
        return (f64::NAN, f64::NAN);
    }
    (
        p.WorkingSetSize as f64 / 1048576.0,
        p.PeakWorkingSetSize as f64 / 1048576.0,
    )
}

/// `(residente actual, pico)` en MB. En Linux son `VmRSS` y `VmHWM`, que equivalen al
/// conjunto de trabajo y a su pico de Windows.
#[cfg(target_os = "linux")]
pub fn memoria_mb() -> (f64, f64) {
    let _ = std::mem::size_of::<Pmc>();
    let Ok(estado) = std::fs::read_to_string("/proc/self/status") else {
        return (f64::NAN, f64::NAN);
    };
    let kb = |clave: &str| {
        estado
            .lines()
            .find_map(|l| l.strip_prefix(clave))
            .and_then(|r| r.split_whitespace().next())
            .and_then(|n| n.parse::<f64>().ok())
            .map_or(f64::NAN, |n| n / 1024.0)
    };
    (kb("VmRSS:"), kb("VmHWM:"))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn memoria_mb() -> (f64, f64) {
    let _ = std::mem::size_of::<Pmc>();
    (f64::NAN, f64::NAN)
}

#[cfg(windows)]
extern "system" {
    fn GetCurrentThread() -> isize;
    fn QueryProcessCycleTime(h: isize, ciclos: *mut u64) -> i32;
    fn QueryThreadCycleTime(h: isize, ciclos: *mut u64) -> i32;
}

/// Ciclos de procesador gastados por el proceso o por el hilo actual (`None` si la llamada falla).
#[cfg(windows)]
fn ciclos(del_proceso: bool) -> Option<u64> {
    let mut c = 0u64;
    // SAFETY: `c` es un `u64` local vivo; las funciones solo escriben en él y los manejadores
    // son los seudomanejadores del proceso y del hilo actuales.
    let ok = unsafe {
        if del_proceso {
            QueryProcessCycleTime(GetCurrentProcess(), &mut c)
        } else {
            QueryThreadCycleTime(GetCurrentThread(), &mut c)
        }
    };
    (ok != 0).then_some(c)
}

/// Tiempo de procesador que lleva consumido el proceso (todos sus hilos), en segundos. Sirve para
/// ver cuánto procesador gasta una espera: con la diferencia entre dos lecturas frente al tiempo
/// de pared.
///
/// Por qué ciclos y no `GetProcessTimes`: este reparte el tiempo por interrupciones de reloj
/// (15,6 ms) y con hilos que despiertan unos microsegundos (la cuadrilla) da cifras que bailan
/// del 6 % al 150 % de un núcleo en dos ejecuciones iguales. `QueryProcessCycleTime` cuenta
/// ciclos de verdad; se pasan a segundos con los ciclos por segundo medidos UNA vez girando 100
/// ms en este hilo (el contador avanza a ritmo fijo, no con la frecuencia del momento).
#[cfg(windows)]
pub fn tiempo_cpu_s() -> f64 {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    static POR_SEGUNDO: OnceLock<Option<f64>> = OnceLock::new();
    let por_segundo = *POR_SEGUNDO.get_or_init(|| {
        let (c0, t0) = (ciclos(false)?, Instant::now());
        while t0.elapsed() < Duration::from_millis(100) {
            std::hint::spin_loop();
        }
        let (c1, t) = (ciclos(false)?, t0.elapsed());
        Some((c1 - c0) as f64 / t.as_secs_f64())
    });
    match (ciclos(true), por_segundo) {
        (Some(c), Some(f)) if f > 0.0 => c as f64 / f,
        _ => f64::NAN,
    }
}

#[cfg(target_os = "linux")]
#[repr(C)]
struct Tiempo {
    segundos: i64,
    nanosegundos: i64,
}

#[cfg(target_os = "linux")]
extern "C" {
    fn clock_gettime(reloj: i32, t: *mut Tiempo) -> i32;
}

/// Tiempo de procesador del proceso en segundos (`CLOCK_PROCESS_CPUTIME_ID`, que el planificador
/// cuenta en nanosegundos, no por interrupciones de reloj como `/proc/self/stat`).
#[cfg(target_os = "linux")]
pub fn tiempo_cpu_s() -> f64 {
    const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;
    let mut t = Tiempo {
        segundos: 0,
        nanosegundos: 0,
    };
    // SAFETY: `t` es un `timespec` local vivo (dos enteros de 64 bits en x86_64 y aarch64);
    // la función solo escribe en él.
    if unsafe { clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &mut t) } != 0 {
        return f64::NAN;
    }
    t.segundos as f64 + t.nanosegundos as f64 * 1e-9
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn tiempo_cpu_s() -> f64 {
    f64::NAN
}

/// Huella FNV-1a de los bits de unos reales: dos ejecuciones dan la misma huella si y solo si
/// dan los mismos bits (en el mismo orden). Para comparar versiones, sistemas o vías de cálculo.
pub fn huella(valores: &[f32]) -> u64 {
    valores.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
        v.to_bits().to_le_bytes().iter().fold(h, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    })
}

/// Lote leído del fichero de lotes de los bancos: etiqueta, consulta y documentos.
pub struct Lote {
    pub etiqueta: String,
    pub consulta: String,
    pub documentos: Vec<String>,
}

/// Lee un fichero de lotes: bloques `#LOTE <etiqueta>`, una línea de consulta y una línea
/// por documento (los saltos de línea del documento escritos como `\n` literal).
/// Sirve cualquier texto sintético; no se versiona ningún lote con datos del dueño.
pub fn leer_lotes(fichero: &str) -> Result<Vec<Lote>, String> {
    let texto = std::fs::read_to_string(fichero).map_err(|e| e.to_string())?;
    let mut lotes: Vec<Lote> = Vec::new();
    let mut lineas = texto.lines();
    while let Some(l) = lineas.next() {
        if let Some(et) = l.strip_prefix("#LOTE ") {
            lotes.push(Lote {
                etiqueta: et.to_string(),
                consulta: lineas.next().unwrap_or_default().to_string(),
                documentos: Vec::new(),
            });
        } else if let Some(u) = lotes.last_mut() {
            u.documentos.push(l.replace("\\n", "\n"));
        }
    }
    Ok(lotes)
}
