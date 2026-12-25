#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Quien viene de la versión anterior no tiene que hacer nada para oír sus pendientes: basta el
//! `instalar --apply` que lanza el actualizador con el ejecutable nuevo ya puesto. Se parte de una
//! instalación como la que dejaba la anterior (base en el esquema 3 con pendientes, genoma 1.29 y el
//! filtro de `PostToolUse` sin las consolas), se actualiza y se lanza el primer mensaje.

mod demonio_proceso;

use demonio_proceso::comun::cajon::Cajon;
use demonio_proceso::comun::entorno::hogar_de;
use demonio_proceso::comun::proceso::{nombre_exe, texto_de};
use demonio_proceso::{entorno_aislado, Proceso};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use engram_motor::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{escribir, Valor};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EXE: &str = env!("CARGO_BIN_EXE_engram");
const PENDIENTE: &str = "Llamar al proveedor de las cajas de cartón";
const CON_CONSOLAS: &str = "|Bash|PowerShell\"";

/// Una instalación en su cajón, con Claude Code en el hogar.
struct Instalacion {
    base: Cajon,
    exe: PathBuf,
}

impl Instalacion {
    fn nueva(nombre: &str) -> Instalacion {
        let base = Cajon::nuevo(nombre);
        std::fs::create_dir_all(hogar_de(&base.cajon).join(".claude")).unwrap();
        std::fs::create_dir_all(base.cajon.join("web")).unwrap();
        let suelto = base.colocar(EXE, "descargas");
        let raiz = base.raiz();
        let i = Instalacion {
            exe: raiz.join("bin").join(nombre_exe()),
            base,
        };
        i.lanzar(
            &suelto,
            &[
                "instalar",
                "--en",
                &raiz.to_string_lossy(),
                "--apply",
                "--yes",
                "--sin-modelo",
            ],
        );
        i
    }

    fn bd(&self) -> PathBuf {
        self.base.cajon.join("memorias.db")
    }

    fn genoma(&self) -> PathBuf {
        self.base.raiz().join("recursos").join("adn.json")
    }

    fn ajustes(&self) -> PathBuf {
        hogar_de(&self.base.cajon)
            .join(".claude")
            .join("settings.json")
    }

    fn lanzar(&self, exe: &Path, args: &[&str]) {
        let bd = self.bd();
        let o = self
            .base
            .lanzar_con(exe, args, &[("MCP_MEMORY_DB", &bd.to_string_lossy())], None);
        assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    }

    fn esquema(&self) -> i64 {
        let c = Conexion::abrir(
            &self.bd(),
            ModoApertura::SoloLectura,
            Sincronizacion::Completa,
        )
        .unwrap();
        let v = c
            .preparar("PRAGMA user_version")
            .unwrap()
            .una(&[], |f| f.entero(0))
            .unwrap()
            .unwrap();
        v
    }

    /// Deja la instalación como la tenía quien viene de la versión anterior.
    fn envejecer(&self) {
        {
            let (mut a, _) = Almacen::abrir(Opciones::nuevas(self.bd())).unwrap();
            let mut vector = vec![0.0_f32; 1024];
            vector[0] = 1.0;
            let n = NuevaPendiente {
                trigger: PENDIENTE,
                cue_kind: "event",
                project_scope: Some("web"),
                vector: &vector,
                ..NuevaPendiente::default()
            };
            a.escribir(|t| insertar_pendiente(t, &n)).unwrap();
        }
        // Los esquemas 4 y 5 solo añaden tablas: sin ellas y con su número, la base es una del 3.
        Conexion::abrir(
            &self.bd(),
            ModoApertura::LecturaEscritura,
            Sincronizacion::Completa,
        )
        .unwrap()
        .ejecutar(
            "DROP TABLE pendientes_cerradas; DROP TABLE pendientes_estado; DROP TABLE colmena_trafico; PRAGMA user_version = 3",
        )
        .unwrap();
        std::fs::write(
            self.genoma(),
            r#"{"version":"1.29","referencia":[],"reflejos":[]}"#,
        )
        .unwrap();
        let ajustes = std::fs::read_to_string(self.ajustes()).unwrap();
        assert_eq!(ajustes.matches(CON_CONSOLAS).count(), 1, "{ajustes}");
        std::fs::write(self.ajustes(), ajustes.replace(CON_CONSOLAS, "\"")).unwrap();
    }

    fn orden(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.exe);
        c.args(args)
            .env_clear()
            .envs(entorno_aislado(&self.base.cajon, &self.bd(), &[]))
            .current_dir(self.base.ws())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    /// Arranca el demonio INSTALADO y devuelve lo que el primer mensaje le trae al modelo y el esquema
    /// en que ha dejado la base (se mira con él vivo: al soltarse borra el cajón).
    fn primer_mensaje(&self) -> (String, i64) {
        let hijo = self
            .orden(&["demonio"])
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let mut p = Proceso::adoptar(Some(hijo), self.base.cajon.clone(), self.bd());
        p.esperar_listo();
        let carpeta = Valor::Texto(self.base.cajon.join("web").to_string_lossy().into_owned());
        let evento = format!(
            r#"{{"session_id":"11111111-1111-4111-8111-111111111111","cwd":{},"prompt":"Hola"}}"#,
            escribir(&carpeta).unwrap()
        );
        let mut orden = self.orden(&["hook", "user-prompt"]);
        orden
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .stdout(Stdio::piped());
        let salida = self.base.ejecutar(orden, Some(evento.as_bytes()));
        assert_eq!(salida.status.code(), Some(0), "{}", texto_de(&salida));
        (String::from_utf8(salida.stdout).unwrap(), self.esquema())
    }

    fn al_dia(&self) {
        let genoma = std::fs::read_to_string(self.genoma()).unwrap();
        assert!(
            genoma.contains(r#""version": "1.30""#) || genoma.contains(r#""version":"1.30""#),
            "el genoma no es el nuevo"
        );
        let ajustes = std::fs::read_to_string(self.ajustes()).unwrap();
        assert_eq!(ajustes.matches(CON_CONSOLAS).count(), 1, "{ajustes}");
        assert_eq!(ajustes.matches("hook posttooluse\"").count(), 1);
    }
}

#[test]
fn actualizar_desde_la_anterior_hace_aflorar_los_pendientes_que_ya_habia() {
    let i = Instalacion::nueva("pend-actualiza");
    i.envejecer();
    assert_eq!(i.esquema(), 3);

    i.lanzar(&i.exe, &["instalar", "--apply", "--yes"]);

    i.al_dia();
    let (dicho, esquema) = i.primer_mensaje();
    assert_eq!(esquema, i64::from(VERSION_MAXIMA));
    assert!(dicho.contains(PENDIENTE), "{dicho}");
}

#[test]
fn una_instalacion_limpia_queda_cableada_y_sin_nada_que_decir() {
    let i = Instalacion::nueva("pend-limpia");
    i.al_dia();
    let (dicho, _) = i.primer_mensaje();
    assert!(!dicho.contains("pendiente"), "{dicho}");
}
