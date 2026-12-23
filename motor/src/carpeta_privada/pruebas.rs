//! La carpeta privada sobre el disco de verdad: qué se cierra, qué no se toca y qué se dice.

use super::*;
use std::fs;

/// Carpeta de prueba propia, que se borra al soltarla.
struct Banco(PathBuf);

impl Banco {
    fn nuevo(nombre: &str) -> Self {
        let d =
            std::env::temp_dir().join(format!("engram-privada-{nombre}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    /// Una instalación abierta a otras cuentas, con `bin/`, ejecutable, `data/` y una carpeta dentro.
    fn instalacion_abierta(&self) -> PathBuf {
        let raiz = self.0.join("Engram");
        for c in ["bin", "data/copias", "skills/minar", "recursos"] {
            fs::create_dir_all(raiz.join(c)).unwrap();
        }
        fs::write(raiz.join("bin").join(ejecutable()), "exe").unwrap();
        for f in ["memories.db", "copias/a.db", "suelto.txt"] {
            fs::write(raiz.join("data").join(f), "x").unwrap();
        }
        for f in ["skills/minar/SKILL.md", "recursos/adn.json"] {
            fs::write(raiz.join(f), "x").unwrap();
        }
        instalacion::marcar(&raiz).unwrap();
        abrir_a_otros(&raiz);
        raiz
    }
}

impl Drop for Banco {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ejecutable() -> String {
    format!("engram{}", std::env::consts::EXE_SUFFIX)
}

/// Deja pasar a otras cuentas: en Windows, el grupo Usuarios por su SID, heredable.
#[cfg(windows)]
fn abrir_a_otros(ruta: &Path) {
    let h = if ruta.is_dir() { "(OI)(CI)" } else { "" };
    icacls(ruta, &["/grant", &format!("*S-1-5-32-545:{h}M")]);
}

#[cfg(unix)]
fn abrir_a_otros(ruta: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let modo = if ruta.is_dir() { 0o755 } else { 0o644 };
    fs::set_permissions(ruta, fs::Permissions::from_mode(modo)).unwrap();
}

#[cfg(windows)]
fn icacls(ruta: &Path, args: &[&str]) -> String {
    let s = std::process::Command::new("icacls")
        .arg(ruta)
        .args(args)
        .output()
        .unwrap();
    assert!(s.status.success(), "icacls {args:?} falló en {ruta:?}");
    String::from_utf8_lossy(&s.stdout).into_owned()
}

/// ¿Entra el grupo Usuarios o Todos? Lo dice `icacls`, no el código que se prueba.
#[cfg(windows)]
fn entran_otros(ruta: &Path) -> bool {
    let nombre = ruta.file_name().unwrap().to_string_lossy().into_owned();
    ["*S-1-5-32-545", "*S-1-1-0"]
        .iter()
        .any(|sid| icacls(ruta, &["/findsid", sid]).contains(&nombre))
}

#[cfg(unix)]
fn entran_otros(ruta: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(ruta).unwrap().permissions().mode() & 0o077 != 0
}

/// Los permisos tal como los enseña el sistema, para comprobar que no cambian.
#[cfg(windows)]
fn permisos(ruta: &Path) -> String {
    icacls(ruta, &[])
}

#[cfg(unix)]
fn permisos(ruta: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    format!("{:o}", fs::metadata(ruta).unwrap().permissions().mode())
}

#[test]
fn la_carpeta_nueva_nace_cerrada() {
    let b = Banco::nuevo("nueva");
    abrir_a_otros(&b.0);
    let raiz = b.0.join("a").join("Engram");
    assert!(crear(&raiz).unwrap());
    assert!(!entran_otros(&raiz));
    assert!(!crear(&raiz).unwrap(), "la segunda vez ya existía");
    let f = raiz.join("dentro.txt");
    fs::write(&f, "x").unwrap();
    #[cfg(windows)]
    {
        assert!(!entran_otros(&f), "lo de dentro hereda la lista cerrada");
        // Tres entradas y ninguna heredada: el usuario, SYSTEM y Administradores.
        let texto = permisos(&raiz);
        assert_eq!(texto.matches("(OI)(CI)(F)").count(), 3, "{texto}");
        assert!(!texto.contains("(I)"), "{texto}");
    }
    // Un fichero que ocupa el sitio no es una carpeta.
    assert!(crear(&f).is_err());
}

#[test]
fn una_instalacion_abierta_se_cierra_entera_y_la_segunda_vez_no_se_toca() {
    let b = Banco::nuevo("abierta");
    let raiz = b.instalacion_abierta();
    let datos = raiz.join("data");
    // Un permiso puesto a mano en un fichero de dentro sobrevive a cerrar la raíz.
    abrir_a_otros(&datos.join("copias").join("a.db"));
    let ambito = Ambito::de_la_instalacion(&raiz).con_base(&datos.join("memories.db"));
    let dentro = [
        raiz.clone(),
        raiz.join("bin"),
        raiz.join("bin").join(ejecutable()),
        datos.clone(),
        datos.join("memories.db"),
        datos.join("copias"),
        datos.join("copias").join("a.db"),
        datos.join("suelto.txt"),
    ];
    let antes = dentro.iter().map(|r| permisos(r)).collect::<Vec<_>>();
    let visto = ambito.examinar(true);
    assert!(!visto.de_fiar());
    assert!(visto
        .hallazgos
        .iter()
        .any(|h| h.que == Que::Abierta && h.ruta == raiz));
    assert_eq!(
        antes,
        dentro.iter().map(|r| permisos(r)).collect::<Vec<_>>(),
        "mirar no cambia nada"
    );

    let hecho = ambito.asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.hallazgos, vec![], "{:?}", hecho.lineas());
    assert!(hecho.cerradas.contains(&raiz));
    for r in &dentro {
        assert!(!entran_otros(r), "{} sigue abierta", r.display());
    }
    assert_eq!(fs::read(datos.join("memories.db")).unwrap(), b"x");
    fs::write(datos.join("nuevo.txt"), "x").unwrap();

    let antes = permisos(&raiz);
    let otra = ambito.asegurar(Esfuerzo::Completo);
    assert_eq!(otra, Informe::default());
    assert_eq!(permisos(&raiz), antes);
    assert!(ambito.examinar(true).de_fiar());
}

/// Lo que lee el agente son órdenes que ejecuta en nombre del usuario: un permiso puesto a mano ahí
/// también se quita. En Unix basta con cerrar la raíz.
#[cfg(windows)]
#[test]
fn lo_que_lee_el_agente_tambien_se_recorre() {
    let b = Banco::nuevo("agente");
    let raiz = b.instalacion_abierta();
    let ambito = Ambito::de_la_instalacion(&raiz);
    ambito.asegurar(Esfuerzo::Completo);
    for (carpeta, fichero) in [
        ("skills", "skills/minar/SKILL.md"),
        ("recursos", "recursos/adn.json"),
    ] {
        abrir_a_otros(&raiz.join(fichero));
        let visto = ambito.examinar(true);
        assert_eq!(visto.hallazgos.len(), 1, "{visto:?}");
        assert_eq!(visto.hallazgos[0].ruta, raiz.join(carpeta));
        ambito.asegurar(Esfuerzo::Completo);
        assert!(!entran_otros(&raiz.join(fichero)));
    }
}

/// En Windows un permiso puesto en un fichero vale aunque su carpeta esté cerrada.
#[cfg(windows)]
#[test]
fn un_permiso_ajeno_dentro_de_una_carpeta_cerrada_se_ve_y_se_quita() {
    let b = Banco::nuevo("dentro");
    let raiz = b.instalacion_abierta();
    let ambito = Ambito::de_la_instalacion(&raiz);
    ambito.asegurar(Esfuerzo::Completo);
    let f = raiz.join("data").join("copias").join("a.db");
    abrir_a_otros(&f);
    // Y otro con la herencia cortada, al que cerrar la raíz no llega.
    let suelto = raiz.join("data").join("suelto.txt");
    icacls(&suelto, &["/inheritance:d"]);
    abrir_a_otros(&suelto);
    let visto = ambito.examinar(true);
    assert_eq!(visto.hallazgos.len(), 1, "{visto:?}");
    assert_eq!(visto.hallazgos[0].que, Que::AbiertosDentro(2));
    ambito.asegurar(Esfuerzo::Completo);
    assert!(!entran_otros(&f) && !entran_otros(&suelto));
    assert!(ambito.examinar(true).de_fiar());
}

/// Niega un derecho hasta al dueño, y que valga también si las pruebas las lanza un administrador.
#[cfg(windows)]
fn negar_al_dueno(ruta: &Path, derecho: &str) {
    sistema::soltar_privilegios_de_copia();
    // `/L`: en un enlace, el propio enlace.
    icacls(ruta, &["/deny", &format!("*S-1-3-4:({derecho})"), "/L"]);
}

/// El dueño conserva siempre el derecho a leer los permisos, salvo que haya una entrada OWNER RIGHTS
/// (S-1-3-4): con ella se reproduce, sin otra cuenta, la carpeta cuyo dueño deja fuera al usuario.
#[cfg(windows)]
fn negar_ver_permisos(ruta: &Path) {
    negar_al_dueno(ruta, "RC");
    let s = std::process::Command::new("icacls")
        .arg(ruta)
        .arg("/L")
        .output();
    assert!(!s.unwrap().status.success(), "aún se ven los permisos");
}

#[cfg(windows)]
#[test]
fn si_no_dejan_ver_los_permisos_no_se_sigue_y_no_se_toca_nada() {
    for negado in [
        "",
        "bin",
        "data",
        "skills",
        "recursos",
        "data/memories.db",
        ".env",
    ] {
        let b = Banco::nuevo("negada");
        let raiz = b.instalacion_abierta();
        fs::write(raiz.join(".env"), "CLAVE=x").unwrap();
        let sitio = if negado.is_empty() {
            raiz.clone()
        } else {
            raiz.join(negado)
        };
        negar_ver_permisos(&sitio);
        let ambito =
            Ambito::de_la_instalacion(&raiz).con_base(&raiz.join("data").join("memories.db"));
        for informe in [
            ambito.examinar(false),
            ambito.asegurar(Esfuerzo::Arranque),
            ambito.asegurar(Esfuerzo::Completo),
        ] {
            let motivo = informe.negativa().expect("debe negarse");
            assert!(motivo.contains("/setowner"), "{motivo}");
            assert!(informe.cerradas.is_empty(), "{informe:?}");
            assert!(!informe.de_fiar());
        }
        let otra = if negado == "bin" { "data" } else { "bin" };
        assert!(entran_otros(&raiz.join(otra)), "no se ha tocado nada");
    }
}

/// La carpeta de una base de fuera es del usuario: no poder mirarla no para a Engram.
#[cfg(windows)]
#[test]
fn si_no_dejan_ver_la_carpeta_de_una_base_de_fuera_solo_se_avisa() {
    let b = Banco::nuevo("negada-fuera");
    let raiz = b.instalacion_abierta();
    let carpeta = b.0.join("compartida");
    fs::create_dir_all(&carpeta).unwrap();
    fs::write(carpeta.join("m.db"), "x").unwrap();
    negar_ver_permisos(&carpeta);
    let hecho = Ambito::de_la_instalacion(&raiz)
        .con_base(&carpeta.join("m.db"))
        .asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.negativa(), None, "{hecho:?}");
    assert!(matches!(hecho.hallazgos[0].que, Que::SinComprobar(_)));
    assert!(!hecho.hallazgos[0].es_fallo());
}

/// Lo de dentro cuyo dueño no deja ni mirarlo es de otra cuenta: para todo, esté donde esté y aunque
/// ya estuviera todo cerrado, y no se toca nada. Un enlace cuenta por su dueño, no por adónde lleva.
#[cfg(windows)]
#[test]
fn algo_ajeno_dentro_de_cualquier_carpeta_para_a_engram() {
    let b = Banco::nuevo("negada-dentro");
    let fuera = b.0.join("fuera");
    fs::create_dir_all(&fuera).unwrap();
    for cerrada in [false, true] {
        for ajeno in [
            "bin/otro.dll",
            "data/copias/a.db",
            "data/memories.db-wal",
            "skills/minar/SKILL.md",
            "recursos/adn.json",
            "skills/enlace",
        ] {
            let raiz = b.instalacion_abierta();
            let sitio = ajeno.split('/').fold(raiz.clone(), |r, p| r.join(p));
            if ajeno == "skills/enlace" {
                enlazar_carpeta(&fuera, &sitio);
            } else {
                fs::write(&sitio, "x").unwrap();
            }
            let ambito =
                Ambito::de_la_instalacion(&raiz).con_base(&raiz.join("data").join("memories.db"));
            if cerrada {
                assert_eq!(ambito.asegurar(Esfuerzo::Arranque).hallazgos, vec![]);
            }
            negar_ver_permisos(&sitio);
            let carpeta = raiz.join(ajeno.split('/').next().unwrap());
            let hecho = ambito.asegurar(Esfuerzo::Arranque);
            assert!(hecho.negativa().is_some(), "{ajeno}: {hecho:?}");
            assert!(
                hecho
                    .hallazgos
                    .iter()
                    .any(|h| h.ruta == carpeta && h.que == Que::AjenosDentro(1)),
                "{ajeno}: {hecho:?}"
            );
            assert!(hecho.cerradas.is_empty(), "{ajeno}: no se toca nada");
            assert_eq!(ambito.examinar(true).negativa(), hecho.negativa());
            fs::remove_dir_all(&raiz).unwrap();
        }
    }
}

/// La base puede estar en la instalación y fuera de `data/`: su diario lleva lo mismo que ella.
#[cfg(windows)]
#[test]
fn el_diario_ajeno_de_una_base_de_dentro_para_a_engram() {
    for sufijo in ["-wal", "-shm"] {
        let b = Banco::nuevo("diario");
        let raiz = b.instalacion_abierta();
        let carpeta = raiz.join("otra");
        fs::create_dir_all(&carpeta).unwrap();
        let diario = carpeta.join(format!("m.db{sufijo}"));
        fs::write(&diario, "x").unwrap();
        negar_ver_permisos(&diario);
        let hecho = Ambito::de_la_instalacion(&raiz)
            .con_base(&carpeta.join("m.db"))
            .asegurar(Esfuerzo::Arranque);
        assert!(hecho.negativa().is_some(), "{sufijo}: {hecho:?}");
    }
}

/// Con dueños ajenos de verdad, y la raíz ya cerrada. Solo un administrador puede crear ese caso.
#[cfg(unix)]
#[test]
#[ignore = "necesita ejecutarse como root para poner un fichero a nombre de otra cuenta"]
fn algo_ajeno_dentro_para_a_engram_y_lo_huerfano_no() {
    use std::os::unix::fs::lchown;
    let b = Banco::nuevo("ajeno-dentro");
    let raiz = b.instalacion_abierta();
    std::os::unix::fs::symlink("/etc", raiz.join("skills/enlace")).unwrap();
    let ambito = Ambito::de_la_instalacion(&raiz).con_base(&raiz.join("data/memories.db"));
    ambito.asegurar(Esfuerzo::Completo);
    for (ajeno, carpeta) in [
        ("bin", ""),
        ("data/suelto.txt", "data"),
        ("data/copias/a.db", "data"),
        ("skills/enlace", "skills"),
        ("recursos/adn.json", "recursos"),
    ] {
        lchown(raiz.join(ajeno), Some(3_999_999_999), None).unwrap();
        assert_eq!(ambito.asegurar(Esfuerzo::Arranque).negativa(), None);
        lchown(raiz.join(ajeno), Some(1), None).unwrap();
        let hecho = ambito.asegurar(Esfuerzo::Arranque);
        assert!(hecho.negativa().is_some(), "{ajeno}: {hecho:?}");
        if !carpeta.is_empty() {
            let esperado = Hallazgo {
                ruta: raiz.join(carpeta),
                que: Que::AjenosDentro(1),
            };
            assert_eq!(hecho.hallazgos, vec![esperado], "{ajeno}");
        }
        lchown(raiz.join(ajeno), Some(0), None).unwrap();
    }
    assert_eq!(ambito.asegurar(Esfuerzo::Arranque), Informe::default());
}

/// De una cuenta que ya no existe y además abierta: se cierra, y se avisa del dueño igualmente.
#[cfg(unix)]
#[test]
#[ignore = "necesita ejecutarse como root para poner una carpeta a nombre de otra cuenta"]
fn una_carpeta_huerfana_y_abierta_se_cierra_y_se_avisa() {
    let b = Banco::nuevo("huerfana");
    let raiz = b.instalacion_abierta();
    std::os::unix::fs::chown(&raiz, Some(3_999_999_999), None).unwrap();
    let hecho = Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.negativa(), None);
    assert!(hecho.cerradas.contains(&raiz), "{hecho:?}");
    assert!(matches!(hecho.hallazgos[0].que, Que::Huerfana(_)));
    assert!(!entran_otros(&raiz));
}

/// Lo que desaparece mientras se mira no es de nadie.
#[test]
fn lo_que_ya_no_esta_no_cuenta_como_ajeno() {
    let b = Banco::nuevo("borrado");
    let mut dentro = Dentro::recorrido(Recorrido::Duenos, &b.0);
    assert!(dentro.uno(&b.0.join("ya-no-esta")).is_ok());
    dentro.recorrer(&b.0.join("tampoco"), 0);
    assert!(dentro.cuantos == 0 && dentro.primer_fallo.is_none());
}

/// Una carpeta que no se deja cerrar no para a Engram: se dice, y lo de dentro que sí es del usuario
/// se cierra. El testigo que el demonio crea ahí nace privado, sin heredar lo que reparte la carpeta.
#[cfg(windows)]
#[test]
fn en_una_carpeta_que_no_se_deja_cerrar_lo_de_dentro_se_cierra_igual() {
    let b = Banco::nuevo("no-se-deja");
    let raiz = b.instalacion_abierta();
    let datos = raiz.join("data");
    abrir_a_otros(&datos);
    // OWNER RIGHTS sin `WRITE_DAC`: ni el dueño puede cambiar la lista.
    negar_al_dueno(&datos, "WDAC");
    let hecho = Ambito::de_la_instalacion(&raiz)
        .con_base(&datos.join("memories.db"))
        .asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.negativa(), None, "{hecho:?}");
    assert!(
        hecho
            .hallazgos
            .iter()
            .any(|h| h.ruta == datos && matches!(h.que, Que::NoSePudoCerrar(_))),
        "{hecho:?}"
    );
    assert!(entran_otros(&datos));
    for f in ["memories.db", "suelto.txt", "copias/a.db"] {
        assert!(!entran_otros(&datos.join(f)), "{f}");
    }
    let testigo = datos.join("daemon.token");
    crate::demonio::testigo::Testigo::crear(&testigo).unwrap();
    fs::write(datos.join("testigo-de-control"), "x").unwrap();
    assert!(!entran_otros(&testigo));
    assert!(entran_otros(&datos.join("testigo-de-control")));
}

/// Lo mismo en Unix, donde la carpeta abierta no reparte permisos pero la máscara sí deja leer.
#[cfg(unix)]
#[test]
fn el_testigo_nace_privado_en_una_carpeta_abierta() {
    let b = Banco::nuevo("testigo");
    abrir_a_otros(&b.0);
    let testigo = b.0.join("daemon.token");
    crate::demonio::testigo::Testigo::crear(&testigo).unwrap();
    fs::write(b.0.join("control"), "x").unwrap();
    assert!(entran_otros(&b.0) && entran_otros(&b.0.join("control")));
    assert!(!entran_otros(&testigo));
}

#[cfg(windows)]
fn enlazar_carpeta(destino: &Path, enlace: &Path) {
    let s = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(enlace)
        .arg(destino)
        .output()
        .unwrap();
    assert!(s.status.success(), "mklink falló");
}

#[cfg(unix)]
fn enlazar_carpeta(destino: &Path, enlace: &Path) {
    std::os::unix::fs::symlink(destino, enlace).unwrap();
}

#[test]
fn un_enlace_de_dentro_no_se_sigue() {
    let b = Banco::nuevo("union");
    let fuera = b.0.join("fuera");
    fs::create_dir_all(&fuera).unwrap();
    fs::write(fuera.join("ajeno.txt"), "x").unwrap();
    abrir_a_otros(&fuera);
    abrir_a_otros(&fuera.join("ajeno.txt"));
    let raiz = b.instalacion_abierta();
    enlazar_carpeta(&fuera, &raiz.join("data").join("union"));
    let antes = (permisos(&fuera), permisos(&fuera.join("ajeno.txt")));
    let hecho = Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Completo);
    assert_eq!(hecho.hallazgos, vec![]);
    assert!(!entran_otros(&raiz.join("data")));
    assert_eq!(
        (permisos(&fuera), permisos(&fuera.join("ajeno.txt"))),
        antes
    );
}

#[test]
fn la_raiz_puede_ser_un_enlace_y_se_cierra_su_destino() {
    let b = Banco::nuevo("raiz-enlace");
    let raiz = b.instalacion_abierta();
    let enlace = b.0.join("enlace");
    enlazar_carpeta(&raiz, &enlace);
    let hecho = Ambito::de_la_instalacion(&enlace).asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.hallazgos, vec![]);
    assert!(!entran_otros(&raiz));
    #[cfg(windows)]
    assert!(!entran_otros(&raiz.join("data").join("memories.db")));
}

#[test]
fn en_un_clon_solo_se_vigila_data() {
    let b = Banco::nuevo("clon");
    let raiz = b.instalacion_abierta();
    fs::write(
        raiz.join("package.json"),
        format!("{{\"name\":\"{}\"}}", crate::rutas::NOMBRE_PAQUETE),
    )
    .unwrap();
    let ambito = Ambito::de_la_instalacion(&raiz);
    let hecho = ambito.asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.cerradas, vec![raiz.join("data")]);
    for intacta in ["", "bin", "skills", "recursos"] {
        assert!(entran_otros(&raiz.join(intacta)), "{intacta}");
    }
    assert!(!entran_otros(&raiz.join("data")));
    #[cfg(windows)]
    assert!(!entran_otros(&raiz.join("data").join("memories.db")));
    // Sin marca de instalación tampoco se da por hecho que la carpeta sea de Engram.
    let suelta = b.0.join("suelta");
    fs::create_dir_all(&suelta).unwrap();
    abrir_a_otros(&suelta);
    Ambito::de_la_instalacion(&suelta).asegurar(Esfuerzo::Completo);
    assert!(entran_otros(&suelta));
}

#[test]
fn la_base_de_fuera_se_protege_y_su_carpeta_solo_se_avisa() {
    let b = Banco::nuevo("fuera");
    let raiz = b.instalacion_abierta();
    Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Completo);
    let carpeta = b.0.join("compartida");
    fs::create_dir_all(&carpeta).unwrap();
    abrir_a_otros(&carpeta);
    let base = carpeta.join("m.db");
    let (wal, shm, vecino) = (
        carpeta.join("m.db-wal"),
        carpeta.join("m.db-shm"),
        carpeta.join("otro.txt"),
    );
    for f in [&base, &wal, &shm, &vecino] {
        fs::write(f, "x").unwrap();
        abrir_a_otros(f);
    }
    let antes = permisos(&carpeta);
    let hecho = Ambito::de_la_instalacion(&raiz)
        .con_base(&base)
        .asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.hallazgos.len(), 1, "{hecho:?}");
    assert_eq!(hecho.hallazgos[0].que, Que::CarpetaDeLaBaseAbierta);
    assert!(!hecho.hallazgos[0].es_fallo());
    assert!(!entran_otros(&base) && !entran_otros(&wal) && !entran_otros(&shm));
    assert!(entran_otros(&vecino));
    assert_eq!(permisos(&carpeta), antes);
}

/// Lleva claves de API: ni la carpeta cerrada que lo rodea ni la de un clon lo eximen.
#[test]
fn el_env_se_cierra_siempre() {
    let b = Banco::nuevo("env");
    let raiz = b.instalacion_abierta();
    Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Completo);
    let env = raiz.join(".env");
    fs::write(&env, "CLAVE=x").unwrap();
    abrir_a_otros(&env);
    assert!(entran_otros(&env));
    let hecho = Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Arranque);
    assert_eq!(hecho.cerradas, vec![env.clone()], "{hecho:?}");
    assert!(!entran_otros(&env));
    assert_eq!(fs::read(&env).unwrap(), b"CLAVE=x");

    fs::write(
        raiz.join("package.json"),
        format!("{{\"name\":\"{}\"}}", crate::rutas::NOMBRE_PAQUETE),
    )
    .unwrap();
    abrir_a_otros(&env);
    Ambito::de_la_instalacion(&raiz).asegurar(Esfuerzo::Arranque);
    assert!(!entran_otros(&env), "también en un clon");
}

#[test]
fn sin_nada_en_disco_no_hay_nada_que_decir() {
    let b = Banco::nuevo("vacio");
    let ambito = Ambito::de_la_carpeta(&b.0.join("no-existe")).con_base(Path::new(":memory:"));
    assert_eq!(ambito.asegurar(Esfuerzo::Completo), Informe::default());
    assert!(ambito.examinar(true).de_fiar());
}

#[test]
fn cada_texto_dice_donde_y_con_que_orden_se_arregla() {
    let h = |que: Que| Hallazgo {
        ruta: PathBuf::from("CARPETA"),
        que,
    };
    let admin = if cfg!(windows) {
        "/setowner"
    } else {
        "sudo chown"
    };
    for (que, orden, fallo) in [
        (Que::Abierta, INSTALAR, true),
        (Que::AbiertosDentro(3), INSTALAR, true),
        (Que::NoSePudoCerrar("acceso denegado".into()), admin, true),
        (Que::DeOtraCuenta("eva".into()), admin, true),
        (Que::PermisosNegados, admin, true),
        (Que::AjenosDentro(4), admin, true),
        (Que::Huerfana("S-1-5-21-9".into()), admin, false),
        (Que::DiscoSinPermisos, "--en <carpeta>", false),
    ] {
        let h = h(que);
        let t = h.texto();
        assert!(t.contains("CARPETA") && t.contains(orden), "{t}");
        assert!(!t.contains('\u{2014}'), "sin raya larga: {t}");
        assert_eq!(h.es_fallo(), fallo, "{t}");
        // El botón solo para lo que el instalador arregla de verdad.
        assert_eq!(h.lo_arregla_instalar(), orden == INSTALAR, "{t}");
    }
    let mut i = Informe::default();
    i.anotar(Path::new("X"), Que::Huerfana("7".into()));
    i.anotar(Path::new("X"), Que::SinComprobar("error de red".into()));
    i.anotar(
        Path::new("X"),
        Que::NoSePudoCerrar("acceso denegado".into()),
    );
    assert_eq!(i.negativa(), None);
    assert!(!i.de_fiar());
    i.anotar(Path::new("X"), Que::DeOtraCuenta("eva".into()));
    assert!(i.negativa().is_some_and(|t| t.contains("eva")));
    i.hallazgos.clear();
    i.anotar(Path::new("X"), Que::AjenosDentro(4));
    let motivo = i.negativa().unwrap();
    assert!(motivo.contains("Dentro de X hay 4 "), "{motivo}");
}

#[test]
fn un_mismo_problema_se_dice_una_vez_y_los_distintos_todos() {
    let raiz = Path::new("Engram");
    let datos = raiz.join("data");
    let base = datos.join("memories.db");
    let de = |pasos: &[(&Path, Que)]| {
        let mut i = Informe::default();
        for (ruta, que) in pasos {
            i.anotar(ruta, que.clone());
        }
        i.hallazgos
            .into_iter()
            .map(|h| (h.ruta, h.que))
            .collect::<Vec<_>>()
    };
    let solo = |ruta: &Path| vec![(ruta.to_path_buf(), Que::Abierta)];
    // La carpeta abierta con lo de dentro abierto, llegue en el orden que llegue.
    for orden in [
        [raiz, &datos, &base],
        [&base, &datos, raiz],
        [&datos, raiz, &base],
    ] {
        let pasos = orden.map(|r| (r, Que::Abierta));
        assert_eq!(de(&pasos), solo(raiz), "{orden:?}");
    }
    // Con la raíz cerrada manda la carpeta de dentro que está abierta.
    let pasos = [(&*datos, Que::Abierta), (&*base, Que::Abierta)];
    assert_eq!(de(&pasos), solo(&datos));
    // Un nombre que solo empieza igual no está dentro.
    let vecina = Path::new("Engram2");
    let pasos = [(raiz, Que::Abierta), (vecina, Que::Abierta)];
    assert_eq!(de(&pasos).len(), 2);
    // Problemas distintos en los mismos sitios se conservan todos.
    let distintos = [
        (raiz, Que::Abierta),
        (&datos, Que::AjenosDentro(2)),
        (&base, Que::PermisosNegados),
        (raiz, Que::AbiertosDentro(1)),
    ];
    assert_eq!(de(&distintos).len(), 4);
}
