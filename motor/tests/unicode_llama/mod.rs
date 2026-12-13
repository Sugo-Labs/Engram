//! Lector de la tabla Unicode de llama.cpp (`src/unicode-data.cpp`), compartido por el
//! generador de tablas (`examples/gen_unicode.rs`) y por la prueba que las valida
//! (`tests/unicode_fuente.rs`): una sola lectura, cero código repetido.
//!
//! Por qué esa fuente y no la UCD de otro sitio: la tabla de `unicode-data.cpp` ES lo
//! que usa el pre-tokenizador de llama.cpp (y por tanto `node-llama-cpp`) para decidir
//! qué es una letra o un número; la paridad que se busca es con ella, no con la
//! versión de Unicode que cada lenguaje traiga de serie.
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

/// Bit de `\p{N}` en las banderas de llama.cpp.
pub const NUMERO: u16 = 0x0002;
/// Bit de `\p{L}` en las banderas de llama.cpp.
pub const LETRA: u16 = 0x0004;

/// Contenido relevante de `unicode-data.cpp`.
pub struct TablaLlama {
    /// `(inicio, banderas)` ordenado; cada tramo llega hasta el inicio del siguiente.
    pub rangos: Vec<(u32, u16)>,
    /// Los 25 blancos de `unicode_set_whitespace`.
    pub blancos: Vec<u32>,
}

fn hex(s: &str) -> Result<u32, String> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).map_err(|e| format!("{s:?}: {e}"))
}

/// Lee el fichero y extrae `unicode_ranges_flags` y `unicode_set_whitespace`.
pub fn leer(ruta: &str) -> Result<TablaLlama, String> {
    let fuente =
        std::fs::read_to_string(ruta).map_err(|e| format!("no se pudo leer {ruta}: {e}"))?;
    let (mut rangos, mut blancos) = (Vec::new(), Vec::new());
    let mut zona = 0u8;
    for linea in fuente.lines().map(str::trim) {
        if linea.starts_with("const ") {
            zona = if linea.contains("unicode_ranges_flags") {
                1
            } else if linea.contains("unicode_set_whitespace") {
                2
            } else {
                0
            };
            continue;
        }
        let cuerpo = linea
            .trim_start_matches('{')
            .trim_end_matches(',')
            .trim_end_matches('}');
        match zona {
            1 if linea.starts_with('{') => {
                let (a, b) = cuerpo
                    .split_once(',')
                    .ok_or_else(|| format!("línea de rangos ilegible: {linea:?}"))?;
                rangos.push((hex(a)?, hex(b)? as u16));
            }
            2 if linea.starts_with("0x") => blancos.push(hex(cuerpo)?),
            _ => {}
        }
    }
    if rangos.is_empty() || blancos.is_empty() {
        return Err(format!(
            "{ruta} no contiene las tablas esperadas de llama.cpp"
        ));
    }
    Ok(TablaLlama { rangos, blancos })
}

impl TablaLlama {
    /// Banderas del punto de código `cp`.
    pub fn banderas(&self, cp: u32) -> u16 {
        let i = self.rangos.partition_point(|(inicio, _)| *inicio <= cp);
        i.checked_sub(1).map_or(0, |i| self.rangos[i].1)
    }

    /// Rangos cerrados `[ini, fin]` de los puntos con la bandera `bit`, fusionando contiguos.
    pub fn rangos_con(&self, bit: u16) -> Vec<(u32, u32)> {
        let mut sal: Vec<(u32, u32)> = Vec::new();
        for (i, (inicio, banderas)) in self.rangos.iter().enumerate() {
            if banderas & bit == 0 {
                continue;
            }
            let fin = self.rangos.get(i + 1).map_or(0x10FFFF, |(s, _)| s - 1);
            match sal.last_mut() {
                Some(ultimo) if ultimo.1 + 1 == *inicio => ultimo.1 = fin,
                _ => sal.push((*inicio, fin)),
            }
        }
        sal
    }
}
