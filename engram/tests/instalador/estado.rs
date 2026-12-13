//! Estado inicial de una máquina de pruebas del instalador y su (de)serialización a JSON.
//!
//! Un [`Estado`] describe TODO lo que el instalador puede mirar: argumentos y variables de entorno,
//! la versión que diría `claude --version`, el directorio de trabajo, el ejecutable (compilado y/o
//! instalado) y los ficheros, carpetas y enlaces del directorio personal, el workspace y la raíz.
//! Las rutas son LÓGICAS (`home/…`, `ws/…`, `raiz/…`) para que el mismo estado se materialice en
//! cualquier carpeta temporal y se guarde como vector sin rutas de ninguna máquina.

use engram_motor::cifra::hex_codificar;
use engram_motor::json::{Objeto, Valor};

/// Contenido de un fichero del estado.
#[derive(Clone, Debug, PartialEq)]
pub enum Contenido {
    /// Texto UTF-8.
    Texto(String),
    /// Bytes arbitrarios (UTF-8 inválido, por ejemplo).
    Bytes(Vec<u8>),
}

/// Cómo está el ejecutable instalado (`raiz/bin/engram[.exe]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExeBin {
    /// Idéntico al compilado.
    Igual,
    /// El compilado con un byte de más: ejecuta igual pero difiere por contenido.
    Alterado,
}

/// Una máquina de pruebas.
#[derive(Clone, Debug)]
pub struct Estado {
    /// Nombre del caso.
    pub nombre: String,
    /// Argumentos de la orden.
    pub args: Vec<String>,
    /// Variables de entorno añadidas.
    pub env: Vec<(String, String)>,
    /// Salida de `claude --version` (`None`: no hay `claude` en el PATH).
    pub claude: Option<String>,
    /// Directorio de trabajo (ruta lógica); `None` = el workspace por defecto (`ws`).
    pub cwd: Option<String>,
    /// ¿Hay ejecutable compilado en `raiz/target/release/`?
    pub exe_target: bool,
    /// Estado del ejecutable instalado.
    pub exe_bin: Option<ExeBin>,
    /// ¿Falta `raiz/docs/universal-agent-rules.md` (instalación por paquete)? Desde D-603 el
    /// ejecutable lleva las reglas incrustadas: el resultado no debe cambiar.
    pub sin_reglas: bool,
    /// Ficheros (ruta lógica y contenido).
    pub ficheros: Vec<(String, Contenido)>,
    /// Carpetas vacías que deben existir (ruta lógica).
    pub dirs: Vec<String>,
    /// Enlaces a carpetas: (ruta lógica del enlace, ruta lógica del destino).
    pub enlaces: Vec<(String, String)>,
    /// Texto que se escribe en la entrada estándar.
    pub stdin: Option<String>,
}

impl Estado {
    /// Estado vacío: instalar con `--apply`, sin nada instalado.
    pub fn nuevo(nombre: &str) -> Self {
        Self {
            nombre: nombre.to_string(),
            args: vec!["--apply".into()],
            env: Vec::new(),
            claude: None,
            cwd: None,
            exe_target: true,
            exe_bin: None,
            sin_reglas: false,
            ficheros: Vec::new(),
            dirs: Vec::new(),
            enlaces: Vec::new(),
            stdin: None,
        }
    }

    /// Sustituye los argumentos.
    pub fn con_args(mut self, args: &[&str]) -> Self {
        self.args = args.iter().map(|s| s.to_string()).collect();
        self
    }

    /// Añade una variable de entorno.
    pub fn con_env(mut self, k: &str, v: &str) -> Self {
        self.env.push((k.to_string(), v.to_string()));
        self
    }

    /// Fija la versión de Claude Code que dice `claude --version`.
    pub fn con_claude(mut self, version: &str) -> Self {
        self.claude = Some(version.to_string());
        self
    }

    /// Añade un fichero de texto.
    pub fn con_texto(mut self, ruta: &str, texto: &str) -> Self {
        self.ficheros.retain(|(r, _)| r != ruta);
        self.ficheros
            .push((ruta.to_string(), Contenido::Texto(texto.to_string())));
        self
    }

    /// Añade un fichero de bytes.
    pub fn con_bytes(mut self, ruta: &str, bytes: &[u8]) -> Self {
        self.ficheros.retain(|(r, _)| r != ruta);
        self.ficheros
            .push((ruta.to_string(), Contenido::Bytes(bytes.to_vec())));
        self
    }

    /// Añade una carpeta vacía.
    pub fn con_dir(mut self, ruta: &str) -> Self {
        self.dirs.push(ruta.to_string());
        self
    }

    /// Añade un enlace a una carpeta.
    pub fn con_enlace(mut self, enlace: &str, destino: &str) -> Self {
        self.enlaces.push((enlace.to_string(), destino.to_string()));
        self
    }

    /// Ejecutable instalado en `bin/`.
    pub fn con_exe_bin(mut self, e: ExeBin) -> Self {
        self.exe_bin = Some(e);
        self
    }

    /// Fija el directorio de trabajo (ruta lógica).
    pub fn con_cwd(mut self, ruta: &str) -> Self {
        self.cwd = Some(ruta.to_string());
        self
    }
}

fn contenido_a_valor(c: &Contenido) -> Valor {
    let mut o = Objeto::new();
    match c {
        Contenido::Texto(t) => o.insertar("t", Valor::Texto(t.clone())),
        Contenido::Bytes(b) => o.insertar("hex", Valor::Texto(hex_codificar(b))),
    }
    Valor::Objeto(o)
}

fn contenido_de_valor(v: &Valor) -> Contenido {
    if let Some(t) = v.campo("t").and_then(Valor::como_texto) {
        return Contenido::Texto(t.to_string());
    }
    // Un vector alterado (campo ausente, hex roto) debe romper la carga: con un valor por defecto
    // cambiaría lo que se ejecuta sin avisar y la comparación final podría seguir en verde.
    let hex = v
        .campo("hex")
        .and_then(Valor::como_texto)
        .expect("contenido de vector sin `t` ni `hex`");
    Contenido::Bytes(engram_motor::cifra::hex_decodificar(hex).expect("hex inválido en un vector"))
}

impl Estado {
    /// Serializa el estado (para guardarlo como vector).
    pub fn a_valor(&self) -> Valor {
        let texto = |s: &str| Valor::Texto(s.to_string());
        let mut o = Objeto::new();
        o.insertar("nombre", texto(&self.nombre));
        o.insertar(
            "args",
            Valor::Lista(self.args.iter().map(|a| texto(a)).collect()),
        );
        let mut env = Objeto::new();
        for (k, v) in &self.env {
            env.insertar(k.clone(), texto(v));
        }
        o.insertar("env", Valor::Objeto(env));
        o.insertar("claude", self.claude.as_deref().map_or(Valor::Nulo, texto));
        o.insertar("cwd", self.cwd.as_deref().map_or(Valor::Nulo, texto));
        o.insertar("exe_target", Valor::Booleano(self.exe_target));
        o.insertar(
            "exe_bin",
            match self.exe_bin {
                None => Valor::Nulo,
                Some(ExeBin::Igual) => texto("igual"),
                Some(ExeBin::Alterado) => texto("alterado"),
            },
        );
        o.insertar("sin_reglas", Valor::Booleano(self.sin_reglas));
        let mut f = Objeto::new();
        for (r, c) in &self.ficheros {
            f.insertar(r.clone(), contenido_a_valor(c));
        }
        o.insertar("ficheros", Valor::Objeto(f));
        o.insertar(
            "dirs",
            Valor::Lista(self.dirs.iter().map(|d| texto(d)).collect()),
        );
        let mut e = Objeto::new();
        for (l, d) in &self.enlaces {
            e.insertar(l.clone(), texto(d));
        }
        o.insertar("enlaces", Valor::Objeto(e));
        o.insertar("stdin", self.stdin.as_deref().map_or(Valor::Nulo, texto));
        Valor::Objeto(o)
    }

    /// Reconstruye un estado guardado.
    pub fn de_valor(v: &Valor) -> Self {
        let texto = |c: &str| v.campo(c).and_then(Valor::como_texto).map(str::to_string);
        // Entrada no fiable aunque sea de pruebas: los campos que `a_valor` escribe SIEMPRE no
        // admiten valor por defecto (un `args` vacío cambiaría lo que se ejecuta en silencio).
        let mut e = Estado::nuevo(&texto("nombre").expect("vector sin `nombre`"));
        e.args = v
            .campo("args")
            .and_then(Valor::como_lista)
            .expect("vector sin `args`")
            .iter()
            .filter_map(|a| a.como_texto().map(str::to_string))
            .collect();
        if let Some(o) = v.campo("env").and_then(Valor::como_objeto) {
            e.env = o
                .iter()
                .filter_map(|(k, x)| x.como_texto().map(|t| (k.to_string(), t.to_string())))
                .collect();
        }
        e.claude = texto("claude");
        e.cwd = texto("cwd");
        e.exe_target = v.campo("exe_target").and_then(Valor::como_booleano) == Some(true);
        e.exe_bin = match texto("exe_bin").as_deref() {
            Some("igual") => Some(ExeBin::Igual),
            Some("alterado") => Some(ExeBin::Alterado),
            _ => None,
        };
        e.sin_reglas = v.campo("sin_reglas").and_then(Valor::como_booleano) == Some(true);
        if let Some(o) = v.campo("ficheros").and_then(Valor::como_objeto) {
            e.ficheros = o
                .iter()
                .map(|(r, c)| (r.to_string(), contenido_de_valor(c)))
                .collect();
        }
        e.dirs = v
            .campo("dirs")
            .and_then(Valor::como_lista)
            .expect("vector sin `dirs`")
            .iter()
            .filter_map(|a| a.como_texto().map(str::to_string))
            .collect();
        if let Some(o) = v.campo("enlaces").and_then(Valor::como_objeto) {
            e.enlaces = o
                .iter()
                .filter_map(|(l, d)| d.como_texto().map(|t| (l.to_string(), t.to_string())))
                .collect();
        }
        e.stdin = texto("stdin");
        e
    }
}
