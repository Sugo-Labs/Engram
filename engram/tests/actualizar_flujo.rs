// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! `engram actualizar` de punta a punta como PROCESO: una instalación fabricada en un cajón
//! temporal (`<raíz>/bin/engram` = copia del ejecutable de la prueba, con su marcador), un canal
//! de releases servido por un servidor HTTP LOCAL de esta prueba y una release FIRMADA de verdad
//! con una clave de pruebas que el proceso acepta por la característica `canal-de-pruebas`
//! (`ENGRAM_LLAVERO_PRUEBAS`; el producto no la activa y su llavero no cambia).
//!
//! La «versión nueva» es el mismo ejecutable con el texto de su versión parcheado
//! (`comun::version`): arranca, migra y levanta el demonio como el de verdad y dice otra versión.
//!
//! También el otro camino por el que cambia el ejecutable con un demonio en marcha: `instalar --en`
//! desde uno recién descargado, que tiene que dejar funcionando el nuevo.
//!
//! Aislamiento: entorno desde vacío (`demonio_proceso::entorno_aislado`: hogar, temporal y base
//! del cajón, sin Colmena ni panel ni modelos); el demonio que el flujo arranca es SIEMPRE el de
//! Rust de la propia instalación por `ENGRAM_DEMONIO_PRUEBAS` (jamás el servicio del usuario ni su
//! supervisor), su tubería sale de la base del cajón y se apaga al soltar el banco, también si la
//! prueba falla, esperando a que su proceso termine. El `PATH` del hijo es solo el del sistema: el
//! `instalar --apply` del final no encuentra ningún `claude` real (su aviso no es fatal).

mod demonio_proceso;

use comun::cajon::Cajon;
use comun::canal_local::Servidor;
use comun::proceso::texto_de as texto;
use demonio_proceso::comun;
use engram_motor::actualizador::diario::{self, Diario, Fase, Lectura, Operacion};
use engram_motor::actualizador::emision::{emitir, DatosDeRelease};
use engram_motor::actualizador::intercambio::{arranca, colocar_conservando, preparar, Bin};
use engram_motor::actualizador::manifiesto::{Activo, Manifiesto, NOMBRE_FIRMA, NOMBRE_MANIFIESTO};
use engram_motor::actualizador::publicacion::firmar_manifiesto;
use engram_motor::actualizador::{cerrojo, FirmaPublicada, Llavero, Objetivo, Version};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::almacen::{Almacen, Opciones as OpcionesAlmacen};
use engram_motor::cifra::{hex_codificar, ClavePrivadaEd25519, Huella};
use engram_motor::config::Config;
use engram_motor::json::{leer, Valor};
use engram_motor::servicio::mando::version_declarada;
use engram_motor::servicio::{Sistema, SistemaReal};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

const EXE: &str = env!("CARGO_BIN_EXE_engram");
/// Semilla de la clave de pruebas que el proceso acepta.
const SEMILLA: [u8; 32] = [7; 32];
/// Semilla de una clave que el proceso NO conoce (firma mala).
const SEMILLA_AJENA: [u8; 32] = [9; 32];
/// Cuánto se espera a que el demonio arrancado por el flujo termine al soltar el banco.
const TOPE_APAGADO: Duration = Duration::from_secs(30);

/// Cómo se publica una release.
#[derive(Clone, Copy)]
struct Release<'a> {
    version: &'a str,
    /// Bytes del ejecutable publicado.
    activo: &'a [u8],
    esquema: u32,
    /// Semilla de la clave con la que se firma.
    semilla: [u8; 32],
    /// La huella del manifiesto no es la del activo servido.
    huella_mala: bool,
}

impl Release<'_> {
    fn buena<'a>(version: &'a str, activo: &'a [u8]) -> Release<'a> {
        Release {
            version,
            activo,
            esquema: VERSION_MAXIMA,
            semilla: SEMILLA,
            huella_mala: false,
        }
    }

    /// Las rutas del canal: como «la última» y en la carpeta de su versión.
    fn rutas(&self) -> HashMap<String, Vec<u8>> {
        let v = Version::leer(self.version).unwrap();
        let objetivo = Objetivo::actual().unwrap();
        let nombre = objetivo.artefacto(&v);
        let declarado = if self.huella_mala {
            [self.activo, b"otra cosa"].concat()
        } else {
            self.activo.to_vec()
        };
        let activo = Activo {
            objetivo,
            nombre: nombre.clone(),
            bytes: self.activo.len() as u64,
            sha256: Huella::de_contenido(&declarado),
        };
        let emitido = engram_motor::compat_js::ahora_ms();
        let manifiesto = Manifiesto::nuevo(
            v,
            self.esquema,
            u32::try_from(engram_motor::demonio::PROTO).unwrap(),
            emitido,
            vec![activo],
        )
        .unwrap()
        .a_texto()
        .unwrap();
        let clave = ClavePrivadaEd25519::desde_semilla(self.semilla);
        let firma = FirmaPublicada::firmar(manifiesto.as_bytes(), &clave).a_texto();
        let mut rutas = HashMap::new();
        for carpeta in ["/latest/download".to_string(), format!("/download/v{v}")] {
            rutas.insert(
                format!("{carpeta}/{NOMBRE_MANIFIESTO}"),
                manifiesto.clone().into_bytes(),
            );
            rutas.insert(
                format!("{carpeta}/{NOMBRE_FIRMA}"),
                firma.clone().into_bytes(),
            );
        }
        rutas.insert(format!("/download/v{v}/{nombre}"), self.activo.to_vec());
        rutas
    }
}

/// Una instalación en un cajón temporal, su canal local y el entorno aislado de sus procesos.
struct Banco {
    cajon: PathBuf,
    raiz: PathBuf,
    bin: Bin,
    base: PathBuf,
    servidor: Servidor,
    actual: String,
    /// Último campo: lo borra al soltarse, ya apagado el demonio por `Drop for Banco`.
    _dueno: Cajon,
}

impl Banco {
    /// Instalación de la versión de la prueba con su base ya creada (por la puerta del almacén).
    fn nuevo(nombre: &str) -> Banco {
        let dueno = Cajon::nuevo(nombre);
        let exe = dueno.instalar(EXE);
        let raiz = dueno.raiz();
        let b = Banco {
            base: raiz.join("data").join("memories.db"),
            bin: Bin::de_ejecutable(&exe).unwrap(),
            servidor: Servidor::nuevo(),
            actual: Version::del_ejecutable().unwrap().to_string(),
            cajon: dueno.cajon.clone(),
            raiz,
            _dueno: dueno,
        };
        std::fs::create_dir_all(b.datos()).unwrap();
        drop(Almacen::abrir(OpcionesAlmacen::nuevas(b.base.clone())).unwrap());
        assert!(b.base.exists());
        b
    }

    /// El `data/` de la instalación.
    fn datos(&self) -> PathBuf {
        self.raiz.join("data")
    }

    /// El entorno de los procesos de la instalación (y de la consulta al demonio desde aquí).
    fn entorno(&self, extra: &[(&str, &str)]) -> Vec<(String, String)> {
        let path = if cfg!(windows) {
            let sistema = std::env::var_os("SystemRoot").unwrap_or_default();
            Path::new(&sistema)
                .join("System32")
                .to_string_lossy()
                .into_owned()
        } else {
            "/usr/bin:/bin".to_string()
        };
        let base = self.servidor.base();
        let clave = ClavePrivadaEd25519::desde_semilla(SEMILLA);
        let llavero = hex_codificar(clave.publica().bytes());
        let mut todas: Vec<(&str, &str)> = vec![
            ("PATH", path.as_str()),
            ("ENGRAM_CANAL_PRUEBAS", base.as_str()),
            ("ENGRAM_LLAVERO_PRUEBAS", llavero.as_str()),
            ("ENGRAM_DEMONIO_PRUEBAS", "rust"),
        ];
        todas.extend_from_slice(extra);
        demonio_proceso::entorno_aislado(&self.cajon, &self.base, &todas)
    }

    fn lanzar(&self, exe: &Path, args: &[&str], extra: &[(&str, &str)]) -> Output {
        let mut orden = std::process::Command::new(exe);
        orden
            .env_clear()
            .envs(self.entorno(extra))
            .args(args)
            .current_dir(self.cajon.join("ws"));
        comun::entorno::comprobar_confinado(&orden, &self.cajon);
        comun::proceso::ejecutar_con_plazo(&mut orden, None, comun::proceso::PLAZO_ORDEN)
    }

    /// `bin/engram actualizar <args> --si`.
    fn actualizar(&self, args: &[&str], extra: &[(&str, &str)]) -> Output {
        let mut todos = vec!["actualizar"];
        todos.extend_from_slice(args);
        todos.push("--si");
        self.lanzar(self.bin.ejecutable(), &todos, extra)
    }

    fn publicar(&self, r: Release<'_>) {
        self.servidor.publicar(r.rutas());
    }

    /// Publica una release EMITIDA Y FIRMADA con las piezas del publicador (no con el manifiesto
    /// armado a mano como [`Release::rutas`]): los ficheros van a una carpeta con su nombre
    /// canónico, `emitir` mide la carpeta y escribe el manifiesto, `firmar_manifiesto` lo firma
    /// verificándolo contra el llavero que aceptará el proceso, y el canal sirve la carpeta tal
    /// cual. Lleva ejecutable Y VSIX, como una release de verdad. Se queda en la biblioteca y no en
    /// los ejemplos porque `firmar_release` firma solo contra el llavero de producción, que no
    /// acepta la clave de pruebas.
    fn publicar_emitida(&self, version: &str, ejecutable: &[u8], vsix: &[u8]) {
        let v = Version::leer(version).unwrap();
        let objetivo = Objetivo::actual().unwrap();
        let carpeta = self.cajon.join("release");
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(
            carpeta.join(objetivo.artefacto(&v).como_texto()),
            ejecutable,
        )
        .unwrap();
        std::fs::write(carpeta.join(objetivo.vsix(&v).como_texto()), vsix).unwrap();
        let manifiesto = emitir(
            &carpeta,
            &DatosDeRelease {
                version: v,
                esquema: VERSION_MAXIMA,
                proto: u32::try_from(engram_motor::demonio::PROTO).unwrap(),
                emitido_ms: engram_motor::compat_js::ahora_ms(),
            },
        )
        .unwrap()
        .a_texto()
        .unwrap();
        let clave = ClavePrivadaEd25519::desde_semilla(SEMILLA);
        let llavero = Llavero::del_proceso(&Config::desde_pares([(
            "ENGRAM_LLAVERO_PRUEBAS",
            hex_codificar(clave.publica().bytes()).as_str(),
        )]))
        .unwrap();
        let firma = firmar_manifiesto(manifiesto.as_bytes(), &clave, &llavero).unwrap();
        let mut rutas = HashMap::new();
        for carpeta_url in ["/latest/download".to_string(), format!("/download/v{v}")] {
            rutas.insert(
                format!("{carpeta_url}/{NOMBRE_MANIFIESTO}"),
                manifiesto.clone().into_bytes(),
            );
            rutas.insert(
                format!("{carpeta_url}/{NOMBRE_FIRMA}"),
                firma.clone().into_bytes(),
            );
        }
        for e in std::fs::read_dir(&carpeta).unwrap().flatten() {
            let nombre = e.file_name().to_string_lossy().into_owned();
            if nombre != NOMBRE_MANIFIESTO && nombre != NOMBRE_FIRMA {
                rutas.insert(
                    format!("/download/v{v}/{nombre}"),
                    std::fs::read(e.path()).unwrap(),
                );
            }
        }
        self.servidor.publicar(rutas);
    }

    /// La versión vecina de la de la prueba, como ejecutable.
    fn nueva(&self) -> (String, Vec<u8>) {
        let nueva = comun::version::vecina(&self.actual);
        let bytes = comun::version::con_version(Path::new(EXE), &self.actual, &nueva);
        (nueva, bytes)
    }

    /// Lo que dice `bin/engram --version`.
    fn instalada(&self) -> String {
        arranca(self.bin.ejecutable())
            .map(|v| v.to_string())
            .unwrap_or_default()
    }

    fn diario(&self) -> Diario {
        match Diario::abrir(&diario::ruta_en(&self.datos())) {
            Lectura::Valido(d) => d,
            otra => panic!("diario ilegible: {otra:?}"),
        }
    }

    /// Ni descargas a medias ni sondas en `bin/`.
    fn sin_restos_en_bin(&self) {
        for e in std::fs::read_dir(self.bin.carpeta()).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            assert!(!n.starts_with(".engram-nuevo"), "resto en bin: {n}");
        }
    }

    /// El demonio de la instalación, sin arrancarlo.
    fn sistema(&self) -> SistemaReal {
        let config = Config::desde_pares(self.entorno(&[]));
        SistemaReal::nuevo(self.raiz.clone(), self.base.clone(), config)
    }

    /// La versión con la que saluda el demonio en marcha (`None` si no hay).
    fn version_del_demonio(&self) -> Option<String> {
        version_declarada(&self.sistema().consultar_demonio()?)
    }

    /// El proceso del demonio en marcha: cambia solo si se reinicia.
    fn pid_del_demonio(&self) -> Option<u32> {
        self.sistema().pid_del_demonio()
    }

    /// `engram instalar --en <raíz> <args>` desde un ejecutable suelto con esos bytes.
    fn instalar_encima(&self, bytes: &[u8], args: &[&str]) -> Output {
        let suelto = self
            .cajon
            .join("descargas")
            .join(comun::proceso::nombre_exe());
        std::fs::create_dir_all(suelto.parent().unwrap()).unwrap();
        std::fs::write(&suelto, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&suelto, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let raiz = self.raiz.to_string_lossy();
        let mut todos = vec!["instalar", "--en", &raiz, "--sin-modelo"];
        todos.extend_from_slice(args);
        self.lanzar(&suelto, &todos, &[])
    }

    /// Arranca el demonio de la instalación `raiz` con su propia orden y devuelve su proceso. Lanzado
    /// desde el proceso de la prueba heredaría el entorno de la máquina y no el aislado: fuera de
    /// Windows escucharía en una carpeta distinta de la que se consulta.
    fn arrancar_demonio(&self, raiz: &Path) -> u32 {
        let exe = raiz.join("bin").join(comun::proceso::nombre_exe());
        let o = self.lanzar(&exe, &["servicio", "start"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
        self.pid_del_demonio().unwrap()
    }

    /// Apaga el demonio que haya arrancado el flujo y espera a que su proceso termine.
    fn apagar_demonio(&self) {
        let sistema = self.sistema();
        let Some(estado) = sistema.consultar_demonio() else {
            return;
        };
        let pid = estado
            .campo("pid")
            .and_then(Valor::como_numero)
            .map(|n| n as u32);
        sistema.apagar_demonio("fin de la prueba");
        let apagado = comun::proceso::esperar_hasta(TOPE_APAGADO, || {
            let vivo = pid.is_some_and(|p| engram_motor::proceso::sigue_vivo(p) == Some(true));
            sistema.consultar_demonio().is_none() && !vivo
        });
        if apagado {
            return;
        }
        // No se mata nada por nombre: si no obedece, la prueba lo dice.
        if !std::thread::panicking() {
            panic!("el demonio de la prueba no terminó en {TOPE_APAGADO:?}");
        }
    }
}

impl Drop for Banco {
    fn drop(&mut self) {
        // El borrado de la carpeta lo hace `_dueno` al soltarse el último campo.
        self.apagar_demonio();
    }
}

/// Camino feliz y lo que viene después: actualiza (el nuevo queda puesto, su demonio en marcha y
/// el anterior conservado), una segunda pasada dice «al día» y `--volver` devuelve el anterior.
/// Caza: no colocar, no arrancar el demonio nuevo, no conservar, no confirmar el diario, un
/// «al día» que vuelve a instalar, o una vuelta que no deja el anterior funcionando.
#[test]
fn actualiza_luego_esta_al_dia_y_vuelve_a_mano() {
    let b = Banco::nuevo("flujo-feliz");
    let (nueva, bytes) = b.nueva();
    b.publicar(Release::buena(&nueva, &bytes));

    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    let t = texto(&o);
    assert!(t.contains(&format!("de v{} a v{nueva}", b.actual)), "{t}");
    assert!(t.contains("einicia tu cliente MCP"), "{t}");
    assert_eq!(b.instalada(), nueva);
    assert_eq!(b.version_del_demonio().as_deref(), Some(nueva.as_str()));
    let actual = Version::leer(&b.actual).unwrap();
    assert_eq!(arranca(&b.bin.conservado(actual)), Some(actual));
    let d = b.diario();
    assert_eq!(*d.fase(), Fase::Reposo);
    assert_eq!(d.conservados().len(), 1);
    b.sin_restos_en_bin();

    // Ya al día: el que corre ahora es el nuevo.
    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert!(texto(&o).contains("al día"), "{}", texto(&o));
    assert_eq!(b.instalada(), nueva);

    // Vuelta a mano al conservado.
    let o = b.actualizar(&["--volver"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert!(
        texto(&o).contains(&format!("de v{nueva} a v{}", b.actual)),
        "{}",
        texto(&o)
    );
    assert_eq!(b.instalada(), b.actual);
    assert_eq!(b.version_del_demonio().as_deref(), Some(b.actual.as_str()));
    assert_eq!(*b.diario().fase(), Fase::Reposo);
}

/// Lo que se rechaza ANTES de tocar nada (código 3, `bin/` intacto): una firma de otra clave, un
/// activo cuya huella no es la del manifiesto (después de anotar la versión vista) y, con esa
/// vista ya anotada, una «última» más vieja (retroceso).
#[test]
fn firma_mala_huella_mala_y_retroceso_no_tocan_nada() {
    let b = Banco::nuevo("flujo-rechazos");
    let (nueva, bytes) = b.nueva();
    let huella = Huella::de_fichero(b.bin.ejecutable()).unwrap();
    let intacta = || {
        assert_eq!(Huella::de_fichero(b.bin.ejecutable()).unwrap(), huella);
        b.sin_restos_en_bin();
    };

    b.publicar(Release {
        semilla: SEMILLA_AJENA,
        ..Release::buena(&nueva, &bytes)
    });
    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(3), "{}", texto(&o));
    assert!(texto(&o).contains("no se pudo comprobar"), "{}", texto(&o));
    intacta();

    b.publicar(Release {
        huella_mala: true,
        ..Release::buena(&nueva, &bytes)
    });
    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(3), "{}", texto(&o));
    assert!(texto(&o).contains("No se ha tocado nada"), "{}", texto(&o));
    intacta();
    assert_eq!(*b.diario().fase(), Fase::Reposo);

    // La vista anotada es la vecina; una «última» intermedia es un retroceso.
    let vieja = format!("{}5", &nueva[..nueva.len() - 1]);
    assert!(Version::leer(&vieja).unwrap() < Version::leer(&nueva).unwrap());
    b.publicar(Release::buena(&vieja, b"no se llega a bajar"));
    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(3), "{}", texto(&o));
    assert!(
        texto(&o).contains("anterior a otra ya vista"),
        "{}",
        texto(&o)
    );
    intacta();
}

/// El nuevo se coloca pero su demonio no arranca: se vuelve solo al anterior (código 1), con la
/// copia previa hecha porque la release declara que sube el esquema.
#[test]
fn si_el_nuevo_no_arranca_se_vuelve_al_anterior() {
    let b = Banco::nuevo("flujo-vuelta");
    let (nueva, bytes) = b.nueva();
    b.publicar(Release {
        esquema: VERSION_MAXIMA + 1,
        ..Release::buena(&nueva, &bytes)
    });
    let o = b.actualizar(&[], &[("ENGRAM_DEMONIO_PRUEBAS", "ninguno")]);
    assert_eq!(o.status.code(), Some(1), "{}", texto(&o));
    assert!(
        texto(&o).contains("ha vuelto a la versión anterior"),
        "{}",
        texto(&o)
    );
    assert_eq!(b.instalada(), b.actual);
    assert_eq!(*b.diario().fase(), Fase::Reposo);
    // La base sigue abriéndose con el anterior (el esquema de esta prueba es el suyo).
    drop(Almacen::abrir(OpcionesAlmacen::nuevas(b.base.clone())).unwrap());
}

/// Un corte tras colocar (diario en `colocado`, el nuevo puesto sin probar): `--recuperar`
/// lanzado desde el ANTERIOR conservado termina la actualización (prueba y confirma).
#[test]
fn recuperar_tras_un_corte_desde_el_conservado() {
    let b = Banco::nuevo("flujo-recuperar");
    let (nueva, bytes) = b.nueva();
    b.publicar(Release::buena(&nueva, &bytes));
    let actual = Version::leer(&b.actual).unwrap();
    let v_nueva = Version::leer(&nueva).unwrap();
    {
        // La pasada cortada: preparar, anotar y colocar, sin probar ni confirmar.
        let testigo = cerrojo::tomar(&b.datos()).unwrap();
        let origen = b.cajon.join("tmp").join("descargado");
        std::fs::write(&origen, &bytes).unwrap();
        preparar(&testigo, &b.bin, &origen, v_nueva).unwrap();
        let op = Operacion::nueva(
            actual,
            Huella::de_fichero(b.bin.ejecutable()).unwrap(),
            v_nueva,
            Huella::de_fichero(&b.bin.nuevo(v_nueva)).unwrap(),
        )
        .unwrap();
        let ruta = diario::ruta_en(&b.datos());
        let mut d = Diario::vacio();
        d.anotar(&ruta, Fase::Preparando(op)).unwrap();
        d.anotar_base(&ruta, VERSION_MAXIMA, VERSION_MAXIMA, None)
            .unwrap();
        colocar_conservando(&testigo, &b.bin, &mut d, &ruta, &arranca).unwrap();
        assert!(matches!(d.fase(), Fase::Colocado(_)));
    }
    let o = b.lanzar(
        &b.bin.conservado(actual),
        &["actualizar", "--recuperar", "--si"],
        &[],
    );
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.instalada(), nueva);
    assert_eq!(b.version_del_demonio().as_deref(), Some(nueva.as_str()));
    assert_eq!(*b.diario().fase(), Fase::Reposo);
}

/// Con el cerrojo de la instalación tomado (otra pasada en curso), `actualizar` no toca nada.
#[test]
fn una_segunda_pasada_la_rechaza_el_cerrojo() {
    let b = Banco::nuevo("flujo-cerrojo");
    let (nueva, bytes) = b.nueva();
    b.publicar(Release::buena(&nueva, &bytes));
    let _testigo = cerrojo::tomar(&b.datos()).unwrap();
    let o = b.actualizar(&[], &[]);
    assert_eq!(o.status.code(), Some(3), "{}", texto(&o));
    assert!(texto(&o).contains("en curso"), "{}", texto(&o));
    assert_eq!(b.instalada(), b.actual);
}

/// E13 c): una release emitida y firmada con las piezas del publicador, con ejecutable Y VSIX,
/// encadena `actualizar --si --json` (el motor nuevo queda puesto) y `actualizar --extension
/// --json` (la VSIX bajada es byte a byte la servida, con la huella del manifiesto). Caza: una
/// release emitida que el cliente no acepta, una VSIX que no se descarga tras actualizar el motor o
/// que llega distinta de la publicada.
#[test]
fn release_emitida_actualiza_el_motor_y_baja_la_vsix_identica() {
    let b = Banco::nuevo("flujo-emitida");
    let (nueva, bytes) = b.nueva();
    let vsix: Vec<u8> = (0..6000u32).map(|i| (i % 253) as u8).collect();
    b.publicar_emitida(&nueva, &bytes, &vsix);

    let o = b.actualizar(&["--json"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.instalada(), nueva);
    assert_eq!(*b.diario().fase(), Fase::Reposo);

    let o = b.lanzar(
        b.bin.ejecutable(),
        &["actualizar", "--extension", "--json"],
        &[],
    );
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    let salida = String::from_utf8_lossy(&o.stdout).into_owned();
    assert_eq!(salida.lines().count(), 1, "una sola línea: {salida:?}");
    let j = leer(salida.trim_end()).unwrap();
    let campo = |c: &str| {
        j.como_objeto()
            .and_then(|o| o.obtener(c))
            .and_then(Valor::como_texto)
            .map(str::to_string)
            .unwrap_or_else(|| panic!("falta {c} en {j:?}"))
    };
    assert_eq!(campo("estado"), "descargada");
    assert_eq!(campo("version"), nueva);
    assert_eq!(campo("sha256"), Huella::de_contenido(&vsix).to_string());
    let ruta = PathBuf::from(campo("ruta"));
    assert_eq!(
        std::fs::read(&ruta).unwrap(),
        vsix,
        "VSIX idéntica a la servida"
    );
    assert!(ruta.starts_with(b.datos().join("extension")), "{ruta:?}");
}

/// Instalar encima con el demonio anterior en marcha deja funcionando el nuevo, sin que nadie lo
/// reinicie a mano. Repetirlo no lo toca, y una recompilación con el mismo número de versión sí.
/// Sin `--apply` y sin demonio en marcha no se mueve nada.
#[test]
fn instalar_encima_reinicia_el_demonio_anterior() {
    let b = Banco::nuevo("instalar-reinicia");
    let (nueva, bytes) = b.nueva();
    let anterior = Some(b.arrancar_demonio(&b.raiz));
    assert_eq!(b.version_del_demonio().as_deref(), Some(b.actual.as_str()));

    let o = b.instalar_encima(&bytes, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.pid_del_demonio(), anterior, "{}", texto(&o));

    let o = b.instalar_encima(&bytes, &["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert!(texto(&o).contains("Demonio reiniciado"), "{}", texto(&o));
    assert_eq!(b.instalada(), nueva);
    assert_eq!(b.version_del_demonio().as_deref(), Some(nueva.as_str()));
    let reiniciado = b.pid_del_demonio();
    assert_ne!(reiniciado, anterior);

    let o = b.instalar_encima(&bytes, &["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.pid_del_demonio(), reiniciado, "{}", texto(&o));

    let recompilado = [bytes.as_slice(), b"\0"].concat();
    let o = b.instalar_encima(&recompilado, &["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.version_del_demonio().as_deref(), Some(nueva.as_str()));
    assert_ne!(b.pid_del_demonio(), reiniciado, "{}", texto(&o));

    b.apagar_demonio();
    let o = b.instalar_encima(&bytes, &["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.pid_del_demonio(), None, "{}", texto(&o));
}

/// Dos instalaciones con la misma base comparten demonio: instalar en una no para el de la otra, y
/// lo dice.
#[test]
fn instalar_no_toca_el_demonio_de_otra_instalacion() {
    let b = Banco::nuevo("instalar-ajeno");
    let (_, bytes) = b.nueva();
    let otra = b.cajon.join("otra");
    comun::cajon::instalar_en(&otra, EXE);
    let ajeno = Some(b.arrancar_demonio(&otra));

    let o = b.instalar_encima(&bytes, &["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto(&o));
    assert_eq!(b.pid_del_demonio(), ajeno, "{}", texto(&o));
    assert!(texto(&o).contains("de otra instalación"), "{}", texto(&o));
}
