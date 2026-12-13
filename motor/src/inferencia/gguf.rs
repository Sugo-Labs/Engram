//! Lector GGUF (v2/v3) propio: cabecera, metadatos clave/valor y tabla de tensores.
//!
//! Por qué se lee el fichero entero a memoria y no se mapea: `std` no expone `mmap` y
//! mapearlo exigiría FFI al sistema con `unsafe` propio solo para evitar una carga de décimas de
//! segundo. Coste: la
//! memoria residente es del orden del tamaño del GGUF (≈ 640 MB en Q8_0 de 0,6 B) y la
//! carga ronda 0,2-0,3 s con el fichero en la caché del sistema. A cambio los pesos se
//! usan in situ (rebanadas del mismo búfer), sin copias ni dequantización previa.
//!
//! El búfer vive en un `Arc` para que las matrices ([`MatQ8`]) lo compartan sin
//! préstamos: así el modelo es un valor con dueño, sin estructuras autorreferenciadas.
//! Todos los desplazamientos y tamaños que vienen del fichero se comprueban con
//! aritmética con control de desbordamiento: un GGUF corrupto da error tipado, nunca
//! un pánico ni una lectura fuera de límites.

use crate::error::ErrorInferencia;
use crate::inferencia::cuantizacion::{BYTES_BLOQUE, VALORES_BLOQUE};
use crate::inferencia::matriz::{MatF32, MatQ8};
use crate::lectura_acotada::leer_acotado;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Profundidad máxima de listas anidadas en los metadatos (el formato real no pasa de 1).
const PROFUNDIDAD_MAXIMA: usize = 4;
/// Dimensiones máximas de un tensor en GGUF.
const DIMENSIONES_MAXIMAS: usize = 8;
/// Tamaño máximo de un fichero GGUF que se lee entero a memoria. Los modelos de Engram pesan
/// menos de 1 GiB y un modelo propio razonable cabe de sobra: 4 GiB solo corta una ruta mal puesta
/// a un fichero gigante (el modelo mayor admitido pesa una fracción) en vez de intentar reservarlo.
const TAMANO_MAXIMO_FICHERO: u64 = 4 << 30;
/// Elementos máximos de una lista de metadatos. Cada elemento ocupa ≥ 1 byte en el fichero pero
/// 32 como `Valor` en memoria: sin tope, 600 MB de booleanos pedirían ~19 GB. Las listas reales
/// (vocabulario, puntuaciones, fusiones) rondan los 150.000 elementos.
const ELEMENTOS_MAXIMOS_LISTA: usize = 4 << 20;

/// Valor de un metadato GGUF. Los enteros se ensanchan a `u64`/`i64` y los reales a
/// `f64` porque al consumidor le basta el valor, no el ancho de origen.
#[derive(Debug, Clone, PartialEq)]
pub enum Valor {
    /// Entero sin signo.
    Natural(u64),
    /// Entero con signo.
    Entero(i64),
    /// Real.
    Real(f64),
    /// Booleano.
    Logico(bool),
    /// Cadena UTF-8.
    Texto(String),
    /// Lista homogénea.
    Lista(Vec<Valor>),
}

impl Valor {
    /// Valor como entero con signo, aceptando naturales y enteros (los GGUF guardan los
    /// tipos de pieza como `i32` y los ids como `u32` según el conversor). `None` si no es un
    /// entero o no cabe en `i64`.
    pub fn como_entero(&self) -> Option<i64> {
        match self {
            Valor::Natural(n) => i64::try_from(*n).ok(),
            Valor::Entero(n) => Some(*n),
            _ => None,
        }
    }
}

/// Tipo de dato de un tensor. Solo se interpretan los que el motor usa; el resto se
/// conserva con su código para poder listarlo en un diagnóstico sin fallar al abrir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoGgml {
    /// Real de 32 bits.
    F32,
    /// Real de 16 bits.
    F16,
    /// Bloques de 32 enteros de 8 bits con escala f16.
    Q8_0,
    /// Cualquier otro tipo (código numérico de ggml).
    Otro(u32),
}

impl TipoGgml {
    fn desde(codigo: u32) -> Self {
        match codigo {
            0 => TipoGgml::F32,
            1 => TipoGgml::F16,
            8 => TipoGgml::Q8_0,
            otro => TipoGgml::Otro(otro),
        }
    }

    /// Bytes de `n` elementos; `None` si el tipo no está soportado o `n` no cuadra con
    /// el tamaño de bloque (Q8_0 = bloques de 32 elementos).
    fn bytes(self, n: u64) -> Option<u64> {
        match self {
            TipoGgml::F32 => n.checked_mul(4),
            TipoGgml::F16 => n.checked_mul(2),
            TipoGgml::Q8_0 if n.is_multiple_of(VALORES_BLOQUE as u64) => {
                (n / VALORES_BLOQUE as u64).checked_mul(BYTES_BLOQUE as u64)
            }
            _ => None,
        }
    }
}

/// Descriptor de un tensor: `dims[0]` es la dimensión contigua (convenio ggml `ne0`).
#[derive(Debug, Clone)]
pub struct Tensor {
    /// Tipo de dato.
    pub tipo: TipoGgml,
    /// Dimensiones, la contigua primero.
    pub dims: Vec<u64>,
    /// Desplazamiento absoluto en el búfer del fichero.
    pub inicio: usize,
    /// Bytes que ocupa (0 si el tipo no está soportado).
    pub bytes: usize,
}

/// Fichero GGUF cargado: búfer completo, metadatos e índice de tensores por nombre.
pub struct Gguf {
    /// Versión del formato (2 o 3).
    pub version: u32,
    datos: Arc<Vec<u8>>,
    meta: HashMap<String, Valor>,
    tensores: HashMap<String, Tensor>,
}

/// Cursor de lectura little-endian con comprobación de límites.
struct Cursor<'a> {
    b: &'a [u8],
    p: usize,
}

fn formato<T>(detalle: impl Into<String>) -> Result<T, ErrorInferencia> {
    super::gguf_no_valido(detalle)
}

impl<'a> Cursor<'a> {
    fn tomar(&mut self, n: usize) -> Result<&'a [u8], ErrorInferencia> {
        let fin = self.p.checked_add(n).filter(|f| *f <= self.b.len());
        match fin.and_then(|f| self.b.get(self.p..f).map(|s| (s, f))) {
            Some((s, f)) => {
                self.p = f;
                Ok(s)
            }
            None => formato(format!("fichero truncado en el byte {}", self.p)),
        }
    }

    fn arr<const N: usize>(&mut self) -> Result<[u8; N], ErrorInferencia> {
        let s = self.tomar(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }

    fn u32(&mut self) -> Result<u32, ErrorInferencia> {
        Ok(u32::from_le_bytes(self.arr()?))
    }

    fn u64(&mut self) -> Result<u64, ErrorInferencia> {
        Ok(u64::from_le_bytes(self.arr()?))
    }

    /// Longitud que viene del fichero convertida a `usize` sin truncar en 32 bits.
    fn longitud(&mut self) -> Result<usize, ErrorInferencia> {
        match usize::try_from(self.u64()?) {
            Ok(n) => Ok(n),
            Err(_) => formato("longitud fuera de rango"),
        }
    }

    fn cadena(&mut self) -> Result<String, ErrorInferencia> {
        let n = self.longitud()?;
        let s = self.tomar(n)?;
        // Los tokens BPE de byte-level son siempre UTF-8 válido; si no lo fueran el GGUF
        // está corrupto y es mejor fallar que inventar texto con pérdida.
        match String::from_utf8(s.to_vec()) {
            Ok(t) => Ok(t),
            Err(_) => formato("cadena que no es UTF-8"),
        }
    }

    fn valor(&mut self, tipo: u32, profundidad: usize) -> Result<Valor, ErrorInferencia> {
        Ok(match tipo {
            0 => Valor::Natural(self.arr::<1>()?[0] as u64),
            1 => Valor::Entero(self.arr::<1>()?[0] as i8 as i64),
            2 => Valor::Natural(u16::from_le_bytes(self.arr()?) as u64),
            3 => Valor::Entero(i16::from_le_bytes(self.arr()?) as i64),
            4 => Valor::Natural(self.u32()? as u64),
            5 => Valor::Entero(i32::from_le_bytes(self.arr()?) as i64),
            6 => Valor::Real(f32::from_le_bytes(self.arr()?) as f64),
            7 => Valor::Logico(self.arr::<1>()?[0] != 0),
            8 => Valor::Texto(self.cadena()?),
            9 => {
                if profundidad >= PROFUNDIDAD_MAXIMA {
                    return formato("listas de metadatos anidadas en exceso");
                }
                let t = self.u32()?;
                let n = self.longitud()?;
                if n > ELEMENTOS_MAXIMOS_LISTA {
                    return formato(format!("lista de metadatos con {n} elementos"));
                }
                // La capacidad inicial se acota: `n` viene del fichero y un valor
                // absurdo no debe reservar memoria antes de comprobar que hay datos.
                let mut v = Vec::with_capacity(n.min(1 << 20));
                for _ in 0..n {
                    v.push(self.valor(t, profundidad + 1)?);
                }
                Valor::Lista(v)
            }
            10 => Valor::Natural(self.u64()?),
            11 => Valor::Entero(i64::from_le_bytes(self.arr()?)),
            12 => Valor::Real(f64::from_le_bytes(self.arr()?)),
            t => return formato(format!("tipo de metadato {t} desconocido")),
        })
    }
}

impl Gguf {
    /// Lee y valida el fichero: tamaño, magia, versión, metadatos y tensores (límites incluidos).
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si el fichero no se puede leer, supera el tamaño admitido, o no es un
    /// GGUF válido (magia, versión, metadatos o tensores fuera de los límites).
    pub fn abrir(ruta: &Path) -> Result<Gguf, ErrorInferencia> {
        let lectura = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => ErrorInferencia::ModeloAusente {
                ruta: ruta.to_path_buf(),
            },
            _ => ErrorInferencia::Lectura {
                ruta: ruta.to_path_buf(),
                detalle: e.to_string(),
            },
        };
        // Lector acotado compartido: rechaza por la longitud declarada, reserva con `try_reserve`
        // (una reserva fallida es un error, no el aborto de `std::fs::read`) y cuenta los bytes
        // realmente leídos, así que un fichero que crece tras la comprobación (carrera) tampoco
        // se cuela por encima del tope.
        let datos = match leer_acotado(ruta, TAMANO_MAXIMO_FICHERO) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
                return formato(format!(
                    "fichero por encima del tope de {TAMANO_MAXIMO_FICHERO} bytes"
                ));
            }
            Err(e) => return Err(lectura(e)),
        };
        Gguf::desde_bytes(datos)
    }

    /// Interpreta un GGUF ya en memoria (también lo usan las pruebas con modelos sintéticos).
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si los bytes no son un GGUF válido (magia, versión, metadatos o tensores
    /// fuera de los límites).
    pub fn desde_bytes(datos: Vec<u8>) -> Result<Gguf, ErrorInferencia> {
        let mut c = Cursor { b: &datos, p: 0 };
        if c.tomar(4)? != b"GGUF" {
            return formato("no es un fichero GGUF (magia incorrecta)");
        }
        let version = c.u32()?;
        if !(2..=3).contains(&version) {
            return formato(format!("versión {version} no soportada"));
        }
        let n_tensores = c.longitud()?;
        let n_kv = c.longitud()?;
        let mut meta = HashMap::with_capacity(n_kv.min(1 << 16));
        for _ in 0..n_kv {
            let k = c.cadena()?;
            let t = c.u32()?;
            let v = c.valor(t, 0)?;
            meta.insert(k, v);
        }
        let mut crudos = Vec::with_capacity(n_tensores.min(1 << 16));
        for _ in 0..n_tensores {
            let nombre = c.cadena()?;
            let nd = c.u32()? as usize;
            if nd > DIMENSIONES_MAXIMAS {
                return formato(format!("tensor {nombre} con {nd} dimensiones"));
            }
            let mut dims = Vec::with_capacity(nd);
            for _ in 0..nd {
                dims.push(c.u64()?);
            }
            let tipo = TipoGgml::desde(c.u32()?);
            let desplazamiento = c.u64()?;
            crudos.push((nombre, dims, tipo, desplazamiento));
        }
        let alineacion = match meta.get("general.alignment") {
            Some(Valor::Natural(a)) if *a > 0 => {
                usize::try_from(*a).map_err(|_| ErrorInferencia::Formato {
                    detalle: "general.alignment no cabe en memoria".to_string(),
                })?
            }
            _ => 32,
        };
        let base = c.p.div_ceil(alineacion) * alineacion;
        let mut tensores = HashMap::with_capacity(crudos.len());
        for (nombre, dims, tipo, desplazamiento) in crudos {
            let elementos = dims
                .iter()
                .try_fold(1u64, |a, d| a.checked_mul(*d))
                .ok_or_else(|| ErrorInferencia::Formato {
                    detalle: format!("tensor {nombre} con tamaño desbordado"),
                })?;
            let bytes = tipo.bytes(elementos).unwrap_or(0);
            let limites = usize::try_from(desplazamiento)
                .ok()
                .and_then(|d| base.checked_add(d))
                .and_then(|i| usize::try_from(bytes).ok().map(|b| (i, b)))
                .filter(|(i, b)| i.checked_add(*b).is_some_and(|f| f <= datos.len()));
            let Some((inicio, bytes)) = limites else {
                return formato(format!("el tensor {nombre} cae fuera del fichero"));
            };
            tensores.insert(
                nombre,
                Tensor {
                    tipo,
                    dims,
                    inicio,
                    bytes,
                },
            );
        }
        Ok(Gguf {
            version,
            datos: Arc::new(datos),
            meta,
            tensores,
        })
    }

    /// Metadato crudo por clave.
    pub fn metadato(&self, k: &str) -> Option<&Valor> {
        self.meta.get(k)
    }

    fn clave(&self, k: &str) -> Result<&Valor, ErrorInferencia> {
        match self.meta.get(k) {
            Some(v) => Ok(v),
            None => formato(format!("falta el metadato {k}")),
        }
    }

    /// Metadato entero sin signo (acepta también enteros con signo no negativos).
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::Formato`] si falta el metadato o no es un entero no negativo.
    pub fn natural(&self, k: &str) -> Result<u64, ErrorInferencia> {
        match self.clave(k)? {
            Valor::Natural(v) => Ok(*v),
            Valor::Entero(v) if *v >= 0 => Ok(*v as u64),
            _ => formato(format!("{k} no es un entero")),
        }
    }

    /// Metadato entero con valor por defecto SOLO si falta: uno presente con otro tipo es un GGUF
    /// mal formado y falla, en vez de leerse como «sin dato» (que en un tope significaría «sin tope»).
    ///
    /// # Errors
    /// [`ErrorInferencia::Formato`] si existe y no es un entero sin signo.
    pub fn natural_o(&self, k: &str, defecto: u64) -> Result<u64, ErrorInferencia> {
        if self.meta.contains_key(k) {
            self.natural(k)
        } else {
            Ok(defecto)
        }
    }

    /// Metadato real que se usará como `f32` (epsilon de normalización, base de RoPE): finito y
    /// estrictamente positivo también DESPUÉS de estrechar. Con cero, NaN o infinito, o un valor
    /// que desborda `f32` (1e-50 estrecha a 0), la normalización y la rotación producirían NaN
    /// en cada vector sin avisar.
    ///
    /// # Errors
    /// [`ErrorInferencia::Formato`] si falta, no es real o no cumple lo anterior.
    pub fn real_f32_positivo(&self, k: &str) -> Result<f32, ErrorInferencia> {
        let v = self.real(k)? as f32;
        if v.is_finite() && v > 0.0 {
            Ok(v)
        } else {
            formato(format!("{k} debe ser un real finito y positivo"))
        }
    }

    /// Id de token de un metadato obligatorio (`tokenizer.ggml.bos_token_id`...): un natural
    /// que cabe en `u32`. Falla con [`ErrorInferencia::Formato`] si falta, no es un entero o
    /// no cabe: un id fuera de rango solo lo produce un GGUF corrupto, y truncarlo en silencio
    /// (`as u32`) apuntaría a otro token.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::Formato`] si falta, no es un entero o no cabe en `u32`.
    pub fn id_token(&self, k: &str) -> Result<u32, ErrorInferencia> {
        match u32::try_from(self.natural(k)?) {
            Ok(id) => Ok(id),
            Err(_) => formato(format!("{k} fuera del rango de un id de token")),
        }
    }

    /// Metadato real.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::Formato`] si falta el metadato o no es un número real.
    pub fn real(&self, k: &str) -> Result<f64, ErrorInferencia> {
        match self.clave(k)? {
            Valor::Real(v) => Ok(*v),
            _ => formato(format!("{k} no es un real")),
        }
    }

    /// Metadato booleano con valor por defecto si falta (claves opcionales de llama.cpp).
    pub fn logico_o(&self, k: &str, defecto: bool) -> bool {
        match self.meta.get(k) {
            Some(Valor::Logico(v)) => *v,
            _ => defecto,
        }
    }

    /// Metadato cadena.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::Formato`] si falta el metadato o no es una cadena.
    pub fn texto(&self, k: &str) -> Result<&str, ErrorInferencia> {
        match self.clave(k)? {
            Valor::Texto(v) => Ok(v),
            _ => formato(format!("{k} no es una cadena")),
        }
    }

    /// Metadato lista.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia::Formato`] si falta el metadato o no es una lista.
    pub fn lista(&self, k: &str) -> Result<&[Valor], ErrorInferencia> {
        match self.clave(k)? {
            Valor::Lista(v) => Ok(v),
            _ => formato(format!("{k} no es una lista")),
        }
    }

    /// Descriptor de un tensor comprobando tipo y forma esperados.
    fn tensor(
        &self,
        nombre: &str,
        tipo: TipoGgml,
        dims: &[u64],
    ) -> Result<&Tensor, ErrorInferencia> {
        let Some(t) = self.tensores.get(nombre) else {
            return Err(ErrorInferencia::TensorAusente {
                nombre: nombre.to_string(),
            });
        };
        if t.tipo != tipo || t.dims != dims {
            return Err(ErrorInferencia::TensorInesperado {
                nombre: nombre.to_string(),
                detalle: format!(
                    "es {:?} {:?} y se esperaba {:?} {:?}",
                    t.tipo, t.dims, tipo, dims
                ),
            });
        }
        Ok(t)
    }

    /// Vector F32 de `n` elementos copiado a memoria propia (normas: son diminutas y se
    /// leen muchas veces, no compensa dejarlas como bytes sin interpretar).
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si el tensor no existe, no es F32 o no tiene `n` elementos.
    pub fn vector_f32(&self, nombre: &str, n: usize) -> Result<Vec<f32>, ErrorInferencia> {
        let t = self.tensor(nombre, TipoGgml::F32, &[n as u64])?;
        let bytes = self.datos.get(t.inicio..t.inicio + t.bytes).unwrap_or(&[]);
        Ok(bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect())
    }

    /// Matriz F32 de `filas` × `cols` (`cols` contigua) como vista sobre el búfer, sin copiarla.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si el tensor no existe, no es F32 o su forma no es `cols` × `filas`.
    pub fn matriz_f32(
        &self,
        nombre: &str,
        cols: usize,
        filas: usize,
    ) -> Result<MatF32, ErrorInferencia> {
        let t = self.tensor(nombre, TipoGgml::F32, &[cols as u64, filas as u64])?;
        MatF32::nueva(Arc::clone(&self.datos), t.inicio, filas, cols)
    }

    /// Matriz Q8_0 de `filas` × `cols` (`cols` contigua) como vista sobre el búfer.
    ///
    /// # Errors
    ///
    /// [`ErrorInferencia`] si el tensor no existe, no es Q8_0 o su forma no es `cols` × `filas`.
    pub fn matriz_q8(
        &self,
        nombre: &str,
        cols: usize,
        filas: usize,
    ) -> Result<MatQ8, ErrorInferencia> {
        let t = self.tensor(nombre, TipoGgml::Q8_0, &[cols as u64, filas as u64])?;
        MatQ8::nueva(Arc::clone(&self.datos), t.inicio, filas, cols)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Escribe un GGUF v3 mínimo: un metadato de cada clase y un tensor F32 de 4 elementos.
    fn gguf_sintetico() -> Vec<u8> {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(1u64.to_le_bytes()); // tensores
        b.extend(3u64.to_le_bytes()); // metadatos
        let cad = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u64).to_le_bytes());
            b.extend(s.as_bytes());
        };
        cad(&mut b, "general.architecture");
        b.extend(8u32.to_le_bytes());
        cad(&mut b, "qwen3");
        cad(&mut b, "qwen3.block_count");
        b.extend(4u32.to_le_bytes());
        b.extend(28u32.to_le_bytes());
        cad(&mut b, "lista");
        b.extend(9u32.to_le_bytes());
        b.extend(5u32.to_le_bytes()); // de i32
        b.extend(2u64.to_le_bytes());
        b.extend((-3i32).to_le_bytes());
        b.extend(7i32.to_le_bytes());
        cad(&mut b, "blk.0.norma.weight");
        b.extend(1u32.to_le_bytes()); // una dimensión
        b.extend(4u64.to_le_bytes());
        b.extend(0u32.to_le_bytes()); // F32
        b.extend(0u64.to_le_bytes()); // desplazamiento
        while !b.len().is_multiple_of(32) {
            b.push(0);
        }
        for v in [1.0f32, 2.0, 3.0, 4.0] {
            b.extend(v.to_le_bytes());
        }
        b
    }

    #[test]
    fn lee_metadatos_y_tensores() {
        let g = Gguf::desde_bytes(gguf_sintetico()).unwrap();
        assert_eq!(g.texto("general.architecture").unwrap(), "qwen3");
        assert_eq!(g.natural("qwen3.block_count").unwrap(), 28);
        assert_eq!(
            g.lista("lista").unwrap(),
            &[Valor::Entero(-3), Valor::Entero(7)]
        );
        assert_eq!(
            g.vector_f32("blk.0.norma.weight", 4).unwrap(),
            vec![1.0, 2.0, 3.0, 4.0]
        );
        assert!(g.logico_o("no.existe", true));
    }

    #[test]
    fn errores_tipados() {
        let g = Gguf::desde_bytes(gguf_sintetico()).unwrap();
        assert!(matches!(
            g.vector_f32("no.existe", 4),
            Err(ErrorInferencia::TensorAusente { .. })
        ));
        assert!(matches!(
            g.vector_f32("blk.0.norma.weight", 5),
            Err(ErrorInferencia::TensorInesperado { .. })
        ));
        assert!(g.natural("general.architecture").is_err());
        assert!(g.texto("falta").is_err());
    }

    #[test]
    fn rechaza_basura_y_truncados_sin_panico() {
        assert!(Gguf::desde_bytes(b"NOGG".to_vec()).is_err());
        let ok = gguf_sintetico();
        // Cualquier prefijo estricto debe dar error, jamás pánico.
        for corte in 0..ok.len() - 1 {
            assert!(Gguf::desde_bytes(ok[..corte].to_vec()).is_err(), "{corte}");
        }
        // Versión desconocida.
        let mut v9 = b"GGUF".to_vec();
        v9.extend(9u32.to_le_bytes());
        assert!(Gguf::desde_bytes(v9).is_err());
        // Datos del tensor recortados: el tensor cae fuera del fichero.
        let mut corto = ok.clone();
        corto.truncate(corto.len() - 4);
        assert!(Gguf::desde_bytes(corto).is_err());
    }

    #[test]
    fn una_lista_de_metadatos_por_encima_del_tope_se_rechaza() {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes()); // tensores
        b.extend(1u64.to_le_bytes()); // metadatos
        b.extend(1u64.to_le_bytes());
        b.push(b'k');
        b.extend(9u32.to_le_bytes()); // lista
        b.extend(0u32.to_le_bytes()); // de u8
        b.extend(((ELEMENTOS_MAXIMOS_LISTA as u64) + 1).to_le_bytes());
        let Err(e) = Gguf::desde_bytes(b) else {
            panic!("debía rechazarse");
        };
        assert!(format!("{e}").contains("lista de metadatos"), "{e}");
    }
}
