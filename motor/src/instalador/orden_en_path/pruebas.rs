//! Pruebas de la orden `engram` en el PATH: la parte de Windows con un registro en memoria (jamás
//! el real) y la de Unix sobre carpetas temporales con un directorio personal inventado.

use super::*;
use crate::instalador::consola::Consola;
use crate::instalador::entorno::Reloj;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Lo que el registro falso guarda y cuenta.
struct Estado {
    valor: RefCell<Option<ValorPath>>,
    escrituras: Cell<usize>,
    difusiones: Cell<usize>,
    lectura_falla: RefCell<Option<String>>,
    escritura_falla: Cell<bool>,
    difusion_falla: Cell<bool>,
}

/// Registro en memoria: el valor `Path` del usuario de un Windows de mentira.
pub(super) struct RegistroFalso(Rc<Estado>);

impl RegistroFalso {
    pub(super) fn nuevo(inicial: Option<ValorPath>) -> Self {
        Self(Rc::new(Estado {
            valor: RefCell::new(inicial),
            escrituras: Cell::new(0),
            difusiones: Cell::new(0),
            lectura_falla: RefCell::new(None),
            escritura_falla: Cell::new(false),
            difusion_falla: Cell::new(false),
        }))
    }

    /// El mundo que lee y escribe este registro.
    pub(super) fn mundo(&self) -> MundoPath {
        let (l, e, d) = (self.0.clone(), self.0.clone(), self.0.clone());
        MundoPath {
            leer: Box::new(move || match l.lectura_falla.borrow().clone() {
                Some(motivo) => Err(motivo),
                None => Ok(l.valor.borrow().clone()),
            }),
            escribir: Box::new(move |v| {
                if e.escritura_falla.get() {
                    return Err("acceso denegado".to_string());
                }
                *e.valor.borrow_mut() = Some(v.clone());
                e.escrituras.set(e.escrituras.get() + 1);
                Ok(())
            }),
            difundir: Box::new(move || {
                d.difusiones.set(d.difusiones.get() + 1);
                if d.difusion_falla.get() {
                    Err("ventanas sin responder".to_string())
                } else {
                    Ok(())
                }
            }),
        }
    }

    fn valor(&self) -> Option<ValorPath> {
        self.0.valor.borrow().clone()
    }

    fn escrituras(&self) -> usize {
        self.0.escrituras.get()
    }

    fn difusiones(&self) -> usize {
        self.0.difusiones.get()
    }
}

fn valor(texto: &str, expandible: bool) -> ValorPath {
    ValorPath {
        texto: texto.to_string(),
        expandible,
    }
}

/// Un entorno de pruebas con los campos mínimos.
fn entorno(
    plataforma: Plataforma,
    home: &str,
    raiz: &str,
    path: Option<&str>,
    mundo: MundoPath,
) -> Entorno {
    let exe = match plataforma {
        Plataforma::Windows => r"C:\externo\engram.exe".to_string(),
        Plataforma::Posix => "/externo/engram".to_string(),
    };
    Entorno {
        plataforma,
        home: home.into(),
        cwd: home.into(),
        cwd_origen: home.into(),
        raiz: raiz.into(),
        variables: path
            .map(|p| ("PATH".to_string(), p.to_string()))
            .into_iter()
            .collect(),
        reloj: Reloj::Sistema,
        ejecutor_claude: Box::new(|_| None),
        sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
        editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
        path_usuario: mundo,
        nombre_corto: Box::new(|_| None),
        exe_actual: exe,
        version: "9.9.9".into(),
    }
}

fn windows(raiz: &str, path: Option<&str>, registro: &RegistroFalso) -> Entorno {
    entorno(
        Plataforma::Windows,
        r"C:\Users\u",
        raiz,
        path,
        registro.mundo(),
    )
}

const BIN: &str = r"C:\Engram\bin";

/// Sin variables de entorno que expandir.
fn sin_variables(_: &str) -> Option<String> {
    None
}

// ---- Reglas puras del valor Path ----

#[test]
fn la_entrada_se_anade_al_final_y_conserva_el_tipo() {
    for expandible in [true, false] {
        let actual = valor(r"C:\a;%USERPROFILE%\b", expandible);
        assert_eq!(
            calcular_alta(Some(&actual), BIN, &sin_variables),
            Alta::Nuevo(valor(r"C:\a;%USERPROFILE%\b;C:\Engram\bin", expandible))
        );
    }
    // Sin valor se crea expandible; con un `;` final no se deja una entrada vacía de por medio; con
    // el valor vacío no empieza por `;`.
    assert_eq!(
        calcular_alta(None, BIN, &sin_variables),
        Alta::Nuevo(valor(BIN, true))
    );
    assert_eq!(
        calcular_alta(Some(&valor(r"C:\a;", false)), BIN, &sin_variables),
        Alta::Nuevo(valor(r"C:\a;C:\Engram\bin", false))
    );
    assert_eq!(
        calcular_alta(Some(&valor("", true)), BIN, &sin_variables),
        Alta::Nuevo(valor(BIN, true))
    );
}

#[test]
fn no_se_duplica_con_otra_forma_de_escribir_la_misma_carpeta() {
    for ya in [
        r"C:\a;C:\Engram\bin;C:\b",
        r"C:\a;c:\engram\BIN\;C:\b",
        r#"C:\a;"C:\Engram\bin";C:\b"#,
        r"C:\a; C:\Engram\bin ;C:\b",
        r"C:\a;C:/Engram/bin",
    ] {
        assert_eq!(
            calcular_alta(Some(&valor(ya, true)), BIN, &sin_variables),
            Alta::YaEsta,
            "{ya}"
        );
    }
    // Una variable desconocida no casa: se deja y se añade la nuestra.
    assert!(matches!(
        calcular_alta(Some(&valor(r"%ENGRAM%\bin", true)), BIN, &sin_variables),
        Alta::Nuevo(_)
    ));
}

#[test]
fn una_entrada_con_variables_cuenta_solo_si_el_valor_es_expandible() {
    let perfil = |n: &str| {
        n.eq_ignore_ascii_case("PERFIL")
            .then(|| r"C:\Engram".to_string())
    };
    for (texto, expandible, figura) in [
        (r"C:\a;%PERFIL%\bin", true, true),
        (r"C:\a;%perfil%\bin\", true, true),
        (r"%no%perfil%\bin", true, false),
        (r"%NADA%;%PERFIL%\bin", true, true),
        (r"C:\a;%PERFIL%\bin", false, false),
        (r"C:\a;%PERFIL\bin", true, false),
    ] {
        let r = calcular_alta(Some(&valor(texto, expandible)), BIN, &perfil);
        assert_eq!(r == Alta::YaEsta, figura, "{texto} {expandible}: {r:?}");
    }
}

#[test]
fn una_entrada_del_usuario_con_variables_vale_como_puesta_y_la_retirada_no_la_toca() {
    let suya = valor(r"%userprofile%\AppData\Local\Engram\bin", true);
    let reg = RegistroFalso::nuevo(Some(suya.clone()));
    let mut e = windows(r"C:\Users\u\AppData\Local\Engram", None, &reg);
    e.variables
        .insert("USERPROFILE".into(), r"C:\Users\u".into());
    assert_eq!(planificar(&e).tipo, Tipo::Omitir);
    assert_eq!(calcular_baja(&suya, &e.bin()), None);
}

#[test]
fn pasado_el_tope_no_se_escribe() {
    let largo = "x".repeat(TOPE_CARACTERES - 5);
    let r = calcular_alta(Some(&valor(&largo, true)), BIN, &sin_variables);
    assert!(matches!(r, Alta::Tope(n) if n > TOPE_CARACTERES), "{r:?}");
    // Justo en el tope aún cabe.
    let justo = "x".repeat(TOPE_CARACTERES - BIN.len() - 1);
    assert!(matches!(
        calcular_alta(Some(&valor(&justo, true)), BIN, &sin_variables),
        Alta::Nuevo(_)
    ));
}

#[test]
fn la_baja_quita_solo_la_entrada_propia_y_respeta_el_resto_tal_cual() {
    let actual = valor(
        r"C:\a;;C:\Engram\bin;%X%\b;c:\engram\bin\;C:\Engram\binx",
        true,
    );
    assert_eq!(
        calcular_baja(&actual, BIN),
        Some(valor(r"C:\a;;%X%\b;C:\Engram\binx", true))
    );
    assert_eq!(calcular_baja(&valor(r"C:\a;C:\b", false), BIN), None);
}

// ---- Windows con el registro en memoria ----

#[test]
fn windows_planifica_sin_escribir_aplica_una_vez_y_la_segunda_pasada_no_cambia_nada() {
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\a;C:\b", true)));
    let e = windows(r"C:\Engram", None, &reg);
    let a = planificar(&e);
    assert_eq!(
        (a.tipo, matches!(a.efecto, Efecto::OrdenEnPath)),
        (Tipo::Fusionar, true)
    );
    assert!(
        a.descripcion.contains("terminal nueva"),
        "{}",
        a.descripcion
    );
    assert_eq!(reg.escrituras(), 0, "planificar no escribe");

    let (mut consola, _) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::Completo);
    assert_eq!(
        reg.valor(),
        Some(valor(r"C:\a;C:\b;C:\Engram\bin", true)),
        "se añade al final y se conserva el tipo"
    );
    assert_eq!((reg.escrituras(), reg.difusiones()), (1, 1));

    // Segunda pasada: ni plan ni escritura ni difusión.
    assert_eq!(planificar(&e).tipo, Tipo::Omitir);
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::Completo);
    assert_eq!((reg.escrituras(), reg.difusiones()), (1, 1));
}

#[test]
fn windows_sin_valor_lo_crea_expandible() {
    let reg = RegistroFalso::nuevo(None);
    let e = windows(r"C:\Engram", None, &reg);
    let (mut consola, _) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    aplicar(&mut cx).unwrap();
    assert_eq!(reg.valor(), Some(valor(BIN, true)));
}

#[test]
fn windows_si_no_se_puede_el_paso_avisa_y_no_falla() {
    // No se puede leer: «revisar a mano» en el plan y aviso al aplicar, sin escribir.
    let reg = RegistroFalso::nuevo(None);
    *reg.0.lectura_falla.borrow_mut() = Some("sin acceso".into());
    let e = windows(r"C:\Engram", None, &reg);
    let a = planificar(&e);
    assert_eq!(a.tipo, Tipo::Manual);
    assert!(
        a.descripcion.contains("sin acceso") && a.descripcion.contains(r"C:\externo\engram.exe")
    );
    let (mut consola, memoria) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::ConAviso);
    assert!(
        memoria.texto().contains("ruta completa"),
        "{}",
        memoria.texto()
    );
    assert_eq!(reg.escrituras(), 0);

    // El PATH pasaría del tope: no se escribe.
    let reg = RegistroFalso::nuevo(Some(valor(&"x".repeat(TOPE_CARACTERES), true)));
    let e = windows(r"C:\Engram", None, &reg);
    assert_eq!(planificar(&e).tipo, Tipo::Manual);
    let (mut consola, _) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::ConAviso);
    assert_eq!(reg.escrituras(), 0);

    // La escritura falla: aviso, nada a medias. La difusión falla: el valor ya está y se avisa.
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\a", true)));
    reg.0.escritura_falla.set(true);
    let e = windows(r"C:\Engram", None, &reg);
    let (mut consola, _) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::ConAviso);
    assert_eq!(reg.valor(), Some(valor(r"C:\a", true)));
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\a", true)));
    reg.0.difusion_falla.set(true);
    let e = windows(r"C:\Engram", None, &reg);
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::ConAviso);
    assert_eq!(reg.valor(), Some(valor(r"C:\a;C:\Engram\bin", true)));
}

#[test]
fn windows_la_retirada_quita_solo_lo_de_esta_instalacion_y_difunde() {
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\a;C:\Engram\bin;C:\Otra\bin", false)));
    let e = windows(r"C:\Engram", None, &reg);
    let a = planificar_retirada(&e).expect("hay algo que retirar");
    assert_eq!(
        (a.tipo, matches!(a.efecto, Efecto::RetirarOrdenEnPath)),
        (Tipo::Retirar, true)
    );
    let (mut consola, _) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar_retirada(&mut cx).unwrap(), Cierre::Completo);
    assert_eq!(reg.valor(), Some(valor(r"C:\a;C:\Otra\bin", false)));
    assert_eq!(reg.difusiones(), 1);
    // Ya no queda nada nuestro; y la entrada de OTRA instalación no se toca jamás.
    assert!(planificar_retirada(&e).is_none());
    let otra = RegistroFalso::nuevo(Some(valor(r"C:\a;C:\Otra\bin", true)));
    assert!(planificar_retirada(&windows(r"C:\Engram", None, &otra)).is_none());
    // Un fallo al retirar es un aviso: nunca detiene la desinstalación.
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\Engram\bin", true)));
    reg.0.escritura_falla.set(true);
    let e = windows(r"C:\Engram", None, &reg);
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar_retirada(&mut cx).unwrap(), Cierre::ConAviso);
}

/// Causa raíz: si el valor ya estaba escrito y solo fallaba el aviso a las ventanas abiertas, el
/// cierre decía «No se ha dejado engram en el PATH», que es falso. Ahora dice que SÍ quedó y que las
/// terminales ya abiertas (o hasta reiniciar sesión) pueden no verlo.
#[test]
fn windows_si_solo_falla_la_difusion_el_aviso_dice_que_si_quedo_en_el_path() {
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\a", true)));
    reg.0.difusion_falla.set(true);
    let e = windows(r"C:\Engram", None, &reg);
    let (mut consola, memoria) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar(&mut cx).unwrap(), Cierre::ConAviso);
    let texto = memoria.texto();
    assert!(!texto.contains("No se ha dejado"), "{texto}");
    assert!(
        texto.contains("se ha añadido al PATH") && texto.contains("ventanas sin responder"),
        "{texto}"
    );
    assert!(texto.contains("terminales"), "{texto}");
    // Y el valor sí está escrito.
    assert_eq!(reg.valor(), Some(valor(r"C:\a;C:\Engram\bin", true)));
}

/// Causa raíz: si no se podía LEER el PATH al desinstalar, la retirada daba «nada que quitar» y
/// callaba, dejando una entrada que quizá sigue ahí. Ahora sale una línea de «revisar a mano» con
/// la causa, sin detener la desinstalación (es informativa).
#[test]
fn windows_si_no_se_puede_leer_el_path_al_retirar_lo_dice_en_vez_de_callar() {
    let reg = RegistroFalso::nuevo(Some(valor(r"C:\Engram\bin", true)));
    *reg.0.lectura_falla.borrow_mut() = Some("sin acceso".into());
    let e = windows(r"C:\Engram", None, &reg);
    let a = planificar_retirada(&e).expect("un PATH ilegible se dice, no se calla");
    assert_eq!(a.tipo, Tipo::Manual);
    assert!(matches!(a.efecto, Efecto::Ninguno));
    assert!(
        a.descripcion.contains("sin acceso") && a.descripcion.contains(r"C:\Engram\bin"),
        "{}",
        a.descripcion
    );
    assert_eq!(reg.escrituras(), 0);
    // Aplicar la retirada tampoco calla si el estado cambió entre planificar y aplicar.
    let (mut consola, memoria) = Consola::en_memoria();
    let mut cx = Contexto {
        entorno: &e,
        consola: &mut consola,
    };
    assert_eq!(aplicar_retirada(&mut cx).unwrap(), Cierre::ConAviso);
    assert!(
        memoria.texto().contains("sin acceso"),
        "{}",
        memoria.texto()
    );
}

/// Causa raíz: la ruta completa con espacios se daba entre comillas y, pegada tal cual en
/// PowerShell, no se ejecuta (haría falta `&` delante). En Windows se pide la ruta corta al dueño
/// del nombre corto y la orden sale SIN comillas; sin corta útil queda la ruta entre comillas.
#[test]
fn la_orden_con_ruta_de_espacios_usa_la_ruta_corta_sin_comillas_si_el_sistema_la_da() {
    let sin = RegistroFalso::nuevo(None);
    let mut e = windows(r"C:\Engram", Some(r"C:\Windows"), &sin);
    e.exe_actual = r"C:\Mis programas\engram.exe".into();
    e.nombre_corto = Box::new(|r| {
        (r == r"C:\Mis programas\engram.exe").then(|| r"C:\MISPRO~1\engram.exe".to_string())
    });
    assert_eq!(orden(&e, "doctor"), r"C:\MISPRO~1\engram.exe doctor");

    // Sin corta (volumen sin nombres 8.3), o una «corta» que sigue con espacios o es la misma ruta:
    // la ruta larga entre comillas, como siempre.
    for corta in [
        None,
        Some(r"C:\Mis programas\engram.exe"),
        Some(r"C:\Mis p~1\engram.exe"),
    ] {
        e.nombre_corto = Box::new(move |_| corta.map(str::to_string));
        assert_eq!(
            orden(&e, "doctor"),
            r#""C:\Mis programas\engram.exe" doctor"#,
            "{corta:?}"
        );
    }

    // Fuera de Windows no existe la ruta corta aunque el doble la diera.
    let mut p = entorno(
        Plataforma::Posix,
        "/home/u",
        "/opt/engram",
        Some("/usr/bin"),
        sin.mundo(),
    );
    p.exe_actual = "/opt/mis programas/engram".into();
    p.nombre_corto = Box::new(|_| Some("/opt/CORTA".to_string()));
    assert_eq!(orden(&p, "doctor"), r#""/opt/mis programas/engram" doctor"#);
}

#[test]
fn los_mensajes_piden_la_orden_al_dueno_y_cambian_con_el_estado() {
    // Con la carpeta ya en el PATH de esta terminal basta el nombre y no hay nota.
    let reg = RegistroFalso::nuevo(Some(valor(BIN, true)));
    let e = windows(r"C:\Engram", Some(r"C:\Windows;C:\Engram\bin"), &reg);
    assert_eq!(orden(&e, "doctor"), "engram doctor");
    assert_eq!(orden(&e, ""), "engram");
    assert_eq!(nota_de_cierre(&e), None);

    // Puesta en el registro pero esta terminal no lo ve: ruta completa y aviso de terminal nueva.
    let e = windows(r"C:\Engram", Some(r"C:\Windows"), &reg);
    assert_eq!(orden(&e, "doctor"), r"C:\externo\engram.exe doctor");
    let nota = nota_de_cierre(&e).unwrap();
    assert!(nota.contains("terminal nueva"), "{nota}");

    // No se pudo dejar: ruta completa, entre comillas si lleva espacios, y el motivo.
    let sin = RegistroFalso::nuevo(None);
    *sin.0.lectura_falla.borrow_mut() = Some("sin acceso".into());
    let mut e = windows(r"C:\Engram", Some(r"C:\Windows"), &sin);
    e.exe_actual = r"C:\Mis programas\engram.exe".into();
    assert_eq!(
        orden(&e, "doctor"),
        r#""C:\Mis programas\engram.exe" doctor"#
    );
    let nota = nota_de_cierre(&e).unwrap();
    assert!(
        nota.contains("sin acceso") && nota.contains("ruta completa"),
        "{nota}"
    );
}

/// La entrada del valor `Path` de la clave `Environment` es de verdad `HKCU`, y un directorio
/// personal inventado no es el perfil real: el mundo real se niega a leer o escribir. Solo mira
/// el registro (no escribe ni difunde nada).
#[cfg(windows)]
#[test]
fn el_mundo_real_de_windows_se_niega_con_un_directorio_personal_que_no_es_el_del_perfil() {
    let m = MundoPath::real(r"C:\No\Es\El\Perfil");
    let motivo = (m.leer)().unwrap_err();
    assert!(motivo.contains("perfil"), "{motivo}");
    assert!((m.escribir)(&valor("x", false)).is_err());
}

// ---- Unix sobre carpetas temporales ----

#[cfg(unix)]
mod unix {
    use super::*;
    use std::path::PathBuf;

    /// Un directorio personal y una raíz temporales con el ejecutable instalado.
    struct Maquina {
        base: PathBuf,
        home: String,
        raiz: String,
        local_bin: String,
    }

    impl Maquina {
        fn nueva(nombre: &str, con_local_bin: bool) -> Self {
            let base = std::env::temp_dir()
                .join(format!("engram-orden-path-{nombre}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let (home, raiz) = (base.join("home"), base.join("raiz"));
            std::fs::create_dir_all(raiz.join("bin")).unwrap();
            std::fs::write(raiz.join("bin").join("engram"), b"exe").unwrap();
            let local_bin = home.join(".local").join("bin");
            if con_local_bin {
                std::fs::create_dir_all(&local_bin).unwrap();
            } else {
                std::fs::create_dir_all(&home).unwrap();
            }
            let s = |p: &Path| p.to_string_lossy().into_owned();
            Self {
                home: s(&home),
                raiz: s(&raiz),
                local_bin: s(&local_bin),
                base,
            }
        }

        fn entorno(&self, path: Option<&str>) -> Entorno {
            entorno(
                Plataforma::Posix,
                &self.home,
                &self.raiz,
                path,
                RegistroFalso::nuevo(None).mundo(),
            )
        }

        fn enlace(&self) -> PathBuf {
            PathBuf::from(&self.local_bin).join("engram")
        }

        fn exe(&self) -> PathBuf {
            PathBuf::from(&self.raiz).join("bin").join("engram")
        }
    }

    impl Drop for Maquina {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn aplicar_en(e: &Entorno) -> Cierre {
        let (mut consola, _) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: e,
            consola: &mut consola,
        };
        aplicar(&mut cx).unwrap()
    }

    #[test]
    fn crea_el_enlace_y_la_segunda_pasada_no_cambia_nada() {
        let m = Maquina::nueva("crea", true);
        let e = m.entorno(Some(&format!("/usr/bin:{}", m.local_bin)));
        let a = planificar(&e);
        assert_eq!(
            (a.tipo, matches!(a.efecto, Efecto::OrdenEnPath)),
            (Tipo::Enlazar, true)
        );
        assert!(
            std::fs::symlink_metadata(m.enlace()).is_err(),
            "planificar no escribe"
        );
        assert_eq!(aplicar_en(&e), Cierre::Completo);
        assert_eq!(std::fs::read_link(m.enlace()).unwrap(), m.exe());
        assert_eq!(planificar(&e).tipo, Tipo::Omitir);
        assert_eq!(aplicar_en(&e), Cierre::Completo);
        // Con el enlace puesto y la carpeta en el PATH, el nombre a secas ya funciona.
        assert_eq!(orden(&e, "doctor"), "engram doctor");
        assert_eq!(nota_de_cierre(&e), None);
    }

    /// Un `engram` AJENO antes del nuestro en el PATH gana al teclear el nombre: decir «basta el
    /// nombre» mandaría al usuario a otro programa. Gana la primera carpeta que lo tiene, como el
    /// intérprete de órdenes, no «cualquiera de ellas».
    #[test]
    fn un_engram_ajeno_antes_en_el_path_no_cuenta_como_el_nuestro() {
        let m = Maquina::nueva("sombra", true);
        std::os::unix::fs::symlink(m.exe(), m.enlace()).unwrap();
        let ajena = Path::new(&m.home).join("ajena");
        std::fs::create_dir_all(&ajena).unwrap();
        std::fs::write(ajena.join("engram"), b"otro").unwrap();
        let ajena = ajena.to_string_lossy().into_owned();
        let exe = m.exe().to_string_lossy().into_owned();
        let e = m.entorno(Some(&format!("{ajena}:{}", m.local_bin)));
        assert_eq!(orden(&e, "doctor"), format!("{exe} doctor"));
        // Con el nuestro primero, sí basta el nombre.
        let e = m.entorno(Some(&format!("{}:{ajena}", m.local_bin)));
        assert_eq!(orden(&e, "doctor"), "engram doctor");
    }

    #[test]
    fn reapunta_el_enlace_de_otra_instalacion_de_engram() {
        let m = Maquina::nueva("reapunta", true);
        std::os::unix::fs::symlink("/vieja/raiz/bin/engram", m.enlace()).unwrap();
        let e = m.entorno(Some(&m.local_bin));
        let a = planificar(&e);
        assert!(a.descripcion.contains("reapuntar"), "{}", a.descripcion);
        assert_eq!(aplicar_en(&e), Cierre::Completo);
        assert_eq!(std::fs::read_link(m.enlace()).unwrap(), m.exe());
        // Sin restos del enlace temporal.
        let restos: Vec<_> = std::fs::read_dir(&m.local_bin).unwrap().flatten().collect();
        assert_eq!(restos.len(), 1);
    }

    #[test]
    fn no_pisa_lo_ajeno() {
        // Un fichero real llamado engram.
        let m = Maquina::nueva("fichero", true);
        std::fs::write(m.enlace(), b"mio").unwrap();
        let e = m.entorno(Some(&m.local_bin));
        assert_eq!(planificar(&e).tipo, Tipo::Manual);
        assert_eq!(aplicar_en(&e), Cierre::ConAviso);
        assert_eq!(std::fs::read(m.enlace()).unwrap(), b"mio");
        // Un enlace a otra cosa que no es un ejecutable de Engram.
        let m = Maquina::nueva("ajeno", true);
        std::os::unix::fs::symlink("/usr/bin/otra-cosa", m.enlace()).unwrap();
        let e = m.entorno(Some(&m.local_bin));
        assert_eq!(planificar(&e).tipo, Tipo::Manual);
        assert_eq!(aplicar_en(&e), Cierre::ConAviso);
        assert_eq!(
            std::fs::read_link(m.enlace()).unwrap(),
            PathBuf::from("/usr/bin/otra-cosa")
        );
    }

    #[test]
    fn sin_carpeta_en_el_path_cae_a_la_ruta_completa() {
        // La carpeta no existe.
        let m = Maquina::nueva("sin-carpeta", false);
        let e = m.entorno(Some(&m.local_bin));
        assert_eq!(planificar(&e).tipo, Tipo::Manual);
        assert_eq!(aplicar_en(&e), Cierre::ConAviso);
        assert!(!Path::new(&m.local_bin).exists(), "no se crea la carpeta");
        let exe = m.exe().to_string_lossy().into_owned();
        assert_eq!(orden(&e, "doctor"), format!("{exe} doctor"));
        let nota = nota_de_cierre(&e).unwrap();
        assert!(nota.contains("no existe") && nota.contains(&exe), "{nota}");
        // Existe pero no figura en el PATH.
        let m = Maquina::nueva("fuera-del-path", true);
        let e = m.entorno(Some("/usr/bin"));
        assert_eq!(planificar(&e).tipo, Tipo::Manual);
        assert_eq!(aplicar_en(&e), Cierre::ConAviso);
        assert!(std::fs::symlink_metadata(m.enlace()).is_err());
        assert!(nota_de_cierre(&e).unwrap().contains("PATH"));
    }

    #[test]
    fn la_retirada_quita_solo_el_enlace_de_esta_instalacion() {
        let m = Maquina::nueva("retira", true);
        let e = m.entorno(Some(&m.local_bin));
        assert!(planificar_retirada(&e).is_none(), "sin enlace no hay nada");
        std::os::unix::fs::symlink(m.exe(), m.enlace()).unwrap();
        assert!(planificar_retirada(&e).is_some());
        let (mut consola, _) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno: &e,
            consola: &mut consola,
        };
        assert_eq!(aplicar_retirada(&mut cx).unwrap(), Cierre::Completo);
        assert!(std::fs::symlink_metadata(m.enlace()).is_err());
        assert!(
            m.exe().is_file(),
            "el ejecutable al que apuntaba no se toca"
        );
        // El de otra instalación (aunque sea de Engram) no es de esta: se queda.
        std::os::unix::fs::symlink("/vieja/raiz/bin/engram", m.enlace()).unwrap();
        assert!(planificar_retirada(&e).is_none());
    }
}
