//! Semántica de Node que la tubería necesita reproducir al BIT: `path.resolve`,
//! `path.basename` y `path.dirname`.
//!
//! Por qué hay que portarlas y no basta `std::path`: el nombre del extremo de la
//! tubería es un hash de la ruta de la base de datos, y el demonio de Node lo
//! calcula con `path.resolve`. Una sola diferencia (`C:\a\..\b`, separadores
//! mezclados, `C:foo` relativo a la unidad, ceros finales) hace que cliente y
//! demonio se busquen en extremos distintos y el arranque automático levante
//! demonios duplicados sin avisar. Las dos variantes (Windows y POSIX) se compilan
//! SIEMPRE y son funciones puras: así la de Unix se verifica por diferencial contra
//! `path.posix` también desde un Windows.
//!
//! Los algoritmos trabajan sobre unidades UTF-16 porque las longitudes que Node
//! compara (`res.length < 2`, `lastSegmentLength !== 2`) son de UTF-16: un emoji
//! cuenta 2, y operar sobre bytes o `char` cambiaría el resultado.
//!
//! Puerta pública: [`Plataforma`], [`ContextoRutas`]. (`trim` y `toLowerCase` viven
//! en [`crate::compat_js`], compartidos con los hooks.)

/// Variante de las reglas de rutas a aplicar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plataforma {
    /// `path.win32`: unidades, UNC, `\` y `/` como separadores.
    Windows,
    /// `path.posix`: solo `/`.
    Posix,
}

impl Plataforma {
    /// La plataforma del ejecutable en marcha.
    pub fn actual() -> Self {
        if cfg!(windows) {
            Plataforma::Windows
        } else {
            Plataforma::Posix
        }
    }
}

/// Estado del proceso que `path.resolve` consulta cuando la ruta no es absoluta:
/// el directorio actual y, en Windows, el «directorio actual por unidad» que el
/// sistema guarda en variables ocultas de nombre `=C:`.
///
/// Por qué datos y no lecturas dentro de la función: así el resultado es una
/// función pura de sus entradas (pruebas diferenciales reproducibles) y nada lee el
/// entorno global a escondidas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextoRutas {
    /// Variante de reglas.
    pub plataforma: Plataforma,
    /// `process.cwd()`.
    pub cwd: String,
    /// Pares (`=C:`, ruta) del entorno; solo cuenta en Windows.
    pub cwd_por_unidad: Vec<(String, String)>,
}

impl ContextoRutas {
    /// Contexto del proceso en marcha: su `cwd` y las variables `=X:` del entorno.
    ///
    /// Si el `cwd` no se puede leer queda vacío: `resolver` devolverá entonces una
    /// ruta relativa, igual que Node cuando `process.cwd()` falla.
    pub fn del_proceso() -> Self {
        let cwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cwd_por_unidad = std::env::vars_os()
            .filter_map(|(k, v)| {
                let k = k.to_string_lossy().into_owned();
                k.starts_with('=')
                    .then(|| (k, v.to_string_lossy().into_owned()))
            })
            .collect();
        Self {
            plataforma: Plataforma::actual(),
            cwd,
            cwd_por_unidad,
        }
    }

    /// Contexto explícito (pruebas).
    pub fn nuevo(plataforma: Plataforma, cwd: impl Into<String>) -> Self {
        Self {
            plataforma,
            cwd: cwd.into(),
            cwd_por_unidad: Vec::new(),
        }
    }

    /// `process.env['=C:']`: en Windows el entorno no distingue mayúsculas.
    fn cwd_de_unidad(&self, unidad: &str) -> Option<&str> {
        let clave = format!("={unidad}");
        self.cwd_por_unidad
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&clave))
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }

    /// `path.resolve(ruta)` de la plataforma del contexto.
    pub fn resolver(&self, ruta: &str) -> String {
        match self.plataforma {
            Plataforma::Windows => self.resolver_windows(ruta),
            Plataforma::Posix => self.resolver_posix(ruta),
        }
    }

    /// `path.basename(ruta)` de la plataforma del contexto.
    pub fn nombre_base(&self, ruta: &str) -> String {
        match self.plataforma {
            Plataforma::Windows => nombre_base_windows(ruta),
            Plataforma::Posix => nombre_base_posix(ruta),
        }
    }

    /// `path.dirname(ruta)` de la plataforma del contexto.
    pub fn directorio_de(&self, ruta: &str) -> String {
        match self.plataforma {
            Plataforma::Windows => directorio_windows(ruta),
            Plataforma::Posix => directorio_posix(ruta),
        }
    }

    fn resolver_posix(&self, ruta: &str) -> String {
        // `path.resolve(a)` con un único argumento: a lo sumo se antepone el cwd.
        let mut resuelta: Vec<u16> = Vec::new();
        let mut absoluta = false;
        for candidata in [ruta, self.cwd.as_str()] {
            if candidata.is_empty() {
                continue;
            }
            let mut v: Vec<u16> = candidata.encode_utf16().collect();
            v.push(b'/' as u16);
            v.extend_from_slice(&resuelta);
            resuelta = v;
            absoluta = candidata.starts_with('/');
            if absoluta {
                break;
            }
        }
        let normal = normalizar(&resuelta, !absoluta, b'/' as u16, es_sep_posix);
        let texto = String::from_utf16_lossy(&normal);
        if absoluta {
            format!("/{texto}")
        } else if texto.is_empty() {
            ".".to_string()
        } else {
            texto
        }
    }

    fn resolver_windows(&self, ruta: &str) -> String {
        let mut unidad_resuelta: Vec<u16> = Vec::new();
        let mut cola: Vec<u16> = Vec::new();
        let mut absoluta_resuelta = false;

        // Node itera de atrás adelante: primero el argumento, luego (i = -1) el cwd.
        // Con un solo argumento hay como mucho dos rondas: el argumento y el cwd (o el cwd
        // de la unidad, si el argumento fijó ya una unidad).
        let mut turno = 0usize;
        loop {
            let candidata: String = match turno {
                0 => {
                    turno += 1;
                    if ruta.is_empty() {
                        continue;
                    }
                    ruta.to_string()
                }
                1 => {
                    turno += 1;
                    if unidad_resuelta.is_empty() {
                        self.cwd.clone()
                    } else {
                        let unidad = String::from_utf16_lossy(&unidad_resuelta);
                        let p = self
                            .cwd_de_unidad(&unidad)
                            .map(str::to_string)
                            .unwrap_or_else(|| self.cwd.clone());
                        // Si no apunta a nuestra unidad y su tercer carácter es `\`,
                        // se parte de la raíz de la unidad (regla literal de Node).
                        let pu: Vec<u16> = p.encode_utf16().collect();
                        let cabeza = String::from_utf16_lossy(&pu[..pu.len().min(2)]);
                        if cabeza.to_lowercase() != unidad.to_lowercase()
                            && pu.get(2) == Some(&(b'\\' as u16))
                        {
                            format!("{unidad}\\")
                        } else {
                            p
                        }
                    }
                }
                _ => break,
            };

            let p: Vec<u16> = candidata.encode_utf16().collect();
            let (dispositivo, fin_raiz, es_absoluta) = analizar_raiz_windows(&p);

            if !dispositivo.is_empty() {
                if !unidad_resuelta.is_empty() {
                    if String::from_utf16_lossy(&dispositivo).to_lowercase()
                        != String::from_utf16_lossy(&unidad_resuelta).to_lowercase()
                    {
                        // Apunta a otro dispositivo: no aplica.
                        continue;
                    }
                } else {
                    unidad_resuelta = dispositivo;
                }
            }

            if absoluta_resuelta {
                if !unidad_resuelta.is_empty() {
                    break;
                }
            } else {
                let mut nueva: Vec<u16> = p[fin_raiz..].to_vec();
                nueva.push(b'\\' as u16);
                nueva.extend_from_slice(&cola);
                cola = nueva;
                absoluta_resuelta = es_absoluta;
                if es_absoluta && !unidad_resuelta.is_empty() {
                    break;
                }
            }
        }

        let normal = normalizar(&cola, !absoluta_resuelta, b'\\' as u16, es_sep_windows);
        let texto = String::from_utf16_lossy(&normal);
        let unidad = String::from_utf16_lossy(&unidad_resuelta);
        if absoluta_resuelta {
            format!("{unidad}\\{texto}")
        } else {
            let r = format!("{unidad}{texto}");
            if r.is_empty() {
                ".".to_string()
            } else {
                r
            }
        }
    }
}

fn es_sep_windows(c: u16) -> bool {
    c == b'/' as u16 || c == b'\\' as u16
}

fn es_sep_posix(c: u16) -> bool {
    c == b'/' as u16
}

fn es_letra_unidad(c: u16) -> bool {
    (b'A' as u16..=b'Z' as u16).contains(&c) || (b'a' as u16..=b'z' as u16).contains(&c)
}

/// Reconoce la raíz al inicio de `p` (bloque «Try to match a root» de Node):
/// devuelve (dispositivo, longitud de la raíz, es absoluta).
fn analizar_raiz_windows(p: &[u16]) -> (Vec<u16>, usize, bool) {
    let len = p.len();
    let mut fin_raiz = 0usize;
    let mut dispositivo: Vec<u16> = Vec::new();
    let mut absoluta = false;
    let c0 = p.first().copied().unwrap_or(0);

    if len == 1 {
        if es_sep_windows(c0) {
            fin_raiz = 1;
            absoluta = true;
        }
    } else if es_sep_windows(c0) {
        // Con separador inicial ya sabemos que es absoluta (UNC o no).
        absoluta = true;
        if es_sep_windows(p[1]) {
            // Posible raíz UNC: `\\servidor\recurso`.
            let mut j = 2usize;
            let mut ultimo = j;
            while j < len && !es_sep_windows(p[j]) {
                j += 1;
            }
            if j < len && j != ultimo {
                let primera = p[ultimo..j].to_vec();
                ultimo = j;
                while j < len && es_sep_windows(p[j]) {
                    j += 1;
                }
                if j < len && j != ultimo {
                    ultimo = j;
                    while j < len && !es_sep_windows(p[j]) {
                        j += 1;
                    }
                    if j == len || j != ultimo {
                        let mut d: Vec<u16> = vec![b'\\' as u16, b'\\' as u16];
                        d.extend_from_slice(&primera);
                        if primera != [b'.' as u16] && primera != [b'?' as u16] {
                            // Raíz UNC: `\\servidor\recurso`.
                            d.push(b'\\' as u16);
                            d.extend_from_slice(&p[ultimo..j]);
                            fin_raiz = j;
                        } else {
                            // Raíz de dispositivo (`\\.\PHYSICALDRIVE0`, `\\?\C:`): solo `\\.` o
                            // `\\?` es el dispositivo y la raíz mide 4. Node ≥ 20 lo distingue de UNC.
                            fin_raiz = 4;
                        }
                        dispositivo = d;
                    }
                }
            }
        } else {
            fin_raiz = 1;
        }
    } else if es_letra_unidad(c0) && p[1] == b':' as u16 {
        dispositivo = p[..2].to_vec();
        fin_raiz = 2;
        if len > 2 && es_sep_windows(p[2]) {
            // El separador tras la unidad marca ruta absoluta.
            absoluta = true;
            fin_raiz = 3;
        }
    }
    (dispositivo, fin_raiz, absoluta)
}

/// `normalizeString` de Node: resuelve `.` y `..` y colapsa separadores.
fn normalizar(
    ruta: &[u16],
    permitir_sobre_raiz: bool,
    sep: u16,
    es_sep: fn(u16) -> bool,
) -> Vec<u16> {
    let punto = b'.' as u16;
    let mut res: Vec<u16> = Vec::new();
    let mut long_ultimo_segmento: isize = 0;
    let mut ultima_barra: isize = -1;
    let mut puntos: i32 = 0;
    let mut codigo: u16 = 0;
    let n = ruta.len();

    let mut i: usize = 0;
    while i <= n {
        if i < n {
            codigo = ruta[i];
        } else if es_sep(codigo) {
            break;
        } else {
            codigo = b'/' as u16;
        }

        if es_sep(codigo) {
            if ultima_barra == i as isize - 1 || puntos == 1 {
                // Nada que hacer.
            } else if puntos == 2 {
                let acaba_en_dospuntos =
                    res.len() >= 2 && res[res.len() - 1] == punto && res[res.len() - 2] == punto;
                if res.len() < 2 || long_ultimo_segmento != 2 || !acaba_en_dospuntos {
                    if res.len() > 2 {
                        match res.iter().rposition(|&c| c == sep) {
                            None => {
                                res.clear();
                                long_ultimo_segmento = 0;
                            }
                            Some(p) => {
                                res.truncate(p);
                                let previa = res.iter().rposition(|&c| c == sep);
                                long_ultimo_segmento = res.len() as isize
                                    - 1
                                    - previa.map(|x| x as isize).unwrap_or(-1);
                            }
                        }
                        ultima_barra = i as isize;
                        puntos = 0;
                        i += 1;
                        continue;
                    } else if !res.is_empty() {
                        res.clear();
                        long_ultimo_segmento = 0;
                        ultima_barra = i as isize;
                        puntos = 0;
                        i += 1;
                        continue;
                    }
                }
                if permitir_sobre_raiz {
                    if !res.is_empty() {
                        res.push(sep);
                    }
                    res.push(punto);
                    res.push(punto);
                    long_ultimo_segmento = 2;
                }
            } else {
                let desde = (ultima_barra + 1) as usize;
                if !res.is_empty() {
                    res.push(sep);
                }
                res.extend_from_slice(&ruta[desde..i]);
                long_ultimo_segmento = i as isize - ultima_barra - 1;
            }
            ultima_barra = i as isize;
            puntos = 0;
        } else if codigo == punto && puntos != -1 {
            puntos += 1;
        } else {
            puntos = -1;
        }
        i += 1;
    }
    res
}

fn nombre_base_windows(p: &str) -> String {
    let u: Vec<u16> = p.encode_utf16().collect();
    let mut inicio = 0usize;
    let mut fin: isize = -1;
    let mut barra_vista = true;
    // Con prefijo de unidad, el separador que sigue no es un separador «final».
    if u.len() >= 2 && es_letra_unidad(u[0]) && u[1] == b':' as u16 {
        inicio = 2;
    }
    let mut i = u.len() as isize - 1;
    while i >= inicio as isize {
        let c = u[i as usize];
        if es_sep_windows(c) {
            if !barra_vista {
                inicio = i as usize + 1;
                break;
            }
        } else if fin == -1 {
            barra_vista = false;
            fin = i + 1;
        }
        i -= 1;
    }
    if fin == -1 {
        return String::new();
    }
    String::from_utf16_lossy(&u[inicio..fin as usize])
}

fn nombre_base_posix(p: &str) -> String {
    let u: Vec<u16> = p.encode_utf16().collect();
    let mut inicio = 0usize;
    let mut fin: isize = -1;
    let mut barra_vista = true;
    let mut i = u.len() as isize - 1;
    while i >= 0 {
        let c = u[i as usize];
        if es_sep_posix(c) {
            if !barra_vista {
                inicio = i as usize + 1;
                break;
            }
        } else if fin == -1 {
            barra_vista = false;
            fin = i + 1;
        }
        i -= 1;
    }
    if fin == -1 {
        return String::new();
    }
    String::from_utf16_lossy(&u[inicio..fin as usize])
}

fn directorio_windows(p: &str) -> String {
    let u: Vec<u16> = p.encode_utf16().collect();
    let len = u.len();
    if len == 0 {
        return ".".to_string();
    }
    let mut fin_raiz: isize = -1;
    let mut desplazamiento = 0usize;
    let c0 = u[0];
    if len == 1 {
        return if es_sep_windows(c0) {
            p.to_string()
        } else {
            ".".to_string()
        };
    }
    if es_sep_windows(c0) {
        fin_raiz = 1;
        desplazamiento = 1;
        if es_sep_windows(u[1]) {
            let mut j = 2usize;
            let mut ultimo = j;
            while j < len && !es_sep_windows(u[j]) {
                j += 1;
            }
            if j < len && j != ultimo {
                ultimo = j;
                while j < len && es_sep_windows(u[j]) {
                    j += 1;
                }
                if j < len && j != ultimo {
                    ultimo = j;
                    while j < len && !es_sep_windows(u[j]) {
                        j += 1;
                    }
                    if j == len {
                        // Solo la raíz UNC.
                        return p.to_string();
                    }
                    if j != ultimo {
                        fin_raiz = j as isize + 1;
                        desplazamiento = j + 1;
                    }
                }
            }
        }
    } else if es_letra_unidad(c0) && u[1] == b':' as u16 {
        fin_raiz = if len > 2 && es_sep_windows(u[2]) {
            3
        } else {
            2
        };
        desplazamiento = fin_raiz as usize;
    }

    let mut fin: isize = -1;
    let mut barra_vista = true;
    let mut i = len as isize - 1;
    while i >= desplazamiento as isize {
        if es_sep_windows(u[i as usize]) {
            if !barra_vista {
                fin = i;
                break;
            }
        } else {
            barra_vista = false;
        }
        i -= 1;
    }
    if fin == -1 {
        if fin_raiz == -1 {
            return ".".to_string();
        }
        fin = fin_raiz;
    }
    String::from_utf16_lossy(&u[..fin as usize])
}

fn directorio_posix(p: &str) -> String {
    let u: Vec<u16> = p.encode_utf16().collect();
    if u.is_empty() {
        return ".".to_string();
    }
    let con_raiz = u[0] == b'/' as u16;
    let mut fin: isize = -1;
    let mut barra_vista = true;
    let mut i = u.len() as isize - 1;
    while i >= 1 {
        if es_sep_posix(u[i as usize]) {
            if !barra_vista {
                fin = i;
                break;
            }
        } else {
            barra_vista = false;
        }
        i -= 1;
    }
    if fin == -1 {
        return if con_raiz { "/" } else { "." }.to_string();
    }
    if con_raiz && fin == 1 {
        return "//".to_string();
    }
    String::from_utf16_lossy(&u[..fin as usize])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn win(cwd: &str) -> ContextoRutas {
        ContextoRutas::nuevo(Plataforma::Windows, cwd)
    }
    fn pos(cwd: &str) -> ContextoRutas {
        ContextoRutas::nuevo(Plataforma::Posix, cwd)
    }

    #[test]
    fn resolver_windows_casos_conocidos() {
        let c = win(r"C:\Trabajo\Proyecto");
        assert_eq!(
            c.resolver(r"data\memories.db"),
            r"C:\Trabajo\Proyecto\data\memories.db"
        );
        assert_eq!(c.resolver(r"D:\a\..\b"), r"D:\b");
        assert_eq!(c.resolver("D:/a//b/./c"), r"D:\a\b\c");
        assert_eq!(c.resolver(r"\\srv\share\x\..\y"), r"\\srv\share\y");
        assert_eq!(c.resolver(r"..\..\..\..\x"), r"C:\x");
        assert_eq!(c.resolver(""), r"C:\Trabajo\Proyecto");
        assert_eq!(c.resolver(r"C:foo"), r"C:\Trabajo\Proyecto\foo");
        assert_eq!(c.resolver(r"D:foo"), r"D:\foo");
    }

    #[test]
    fn resolver_posix_casos_conocidos() {
        let c = pos("/home/u/p");
        assert_eq!(c.resolver("data/m.db"), "/home/u/p/data/m.db");
        assert_eq!(c.resolver("/a/../b//c/."), "/b/c");
        assert_eq!(c.resolver("../../../../x"), "/x");
        assert_eq!(c.resolver(""), "/home/u/p");
    }

    #[test]
    fn nombre_base_y_directorio() {
        let w = win("C:\\");
        assert_eq!(w.nombre_base(r"C:\a\b\"), "b");
        assert_eq!(w.nombre_base(r"C:\"), "");
        assert_eq!(w.nombre_base("C:"), "");
        assert_eq!(w.directorio_de(r"C:\a\b"), r"C:\a");
        assert_eq!(w.directorio_de(r"C:\a"), r"C:\");
        assert_eq!(w.directorio_de(r"\\s\r"), r"\\s\r");
        let p = pos("/");
        assert_eq!(p.nombre_base("/a/b/"), "b");
        assert_eq!(p.directorio_de("/a/b"), "/a");
        assert_eq!(p.directorio_de("/a"), "/");
        assert_eq!(p.directorio_de("a"), ".");
    }
}
