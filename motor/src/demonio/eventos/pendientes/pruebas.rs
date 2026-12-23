//! Los tres momentos contra un almacén real: qué se dice, cuándo y cuántas veces.

use std::path::PathBuf;
use std::sync::Mutex;

use super::super::zona::zona_del_usuario;
use super::super::{session_start, user_prompt};
use super::*;
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pendientes::cierre::{cerrar, Cierre};
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::config::Config;
use crate::herramientas::contexto::FuenteDeDocumento;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::EntornoHerramientas;
use crate::json::{escribir, leer, objeto};
use crate::pendientes::avisos::{payload, CommitGuardado, TurnoAcabado};

pub(in crate::demonio::eventos) const T0: i64 = 1_780_000_000_000;
const MINUTO: i64 = 60_000;
pub(in crate::demonio::eventos) const PIE: &str = "Arreglar el pie de la web en la vista móvil";
/// Comparte casi todas las palabras con [`PIE`]: el embebedor sintético compara palabras.
const COMMIT_DEL_PIE: &str = "Arreglar el pie de la web en la vista móvil estrecha";
pub(in crate::demonio::eventos) const TITULAR: &str = "Pendientes de web";

pub(in crate::demonio::eventos) struct Banco {
    pub(in crate::demonio::eventos) raiz: PathBuf,
    pub(in crate::demonio::eventos) web: String,
    pub(in crate::demonio::eventos) base: Mutex<Almacen>,
    /// El modelo de parecidos está cargado.
    modelo: bool,
    /// La última: se borra cuando la base ya está cerrada.
    carpeta: Carpeta,
}

impl Banco {
    pub(in crate::demonio::eventos) fn nuevo() -> Banco {
        fijar_reloj(T0);
        let carpeta = Carpeta::nueva();
        let raiz = carpeta.fichero("raiz");
        let web = carpeta.fichero("web");
        for d in [raiz.join("data"), web.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let anclajes = "data/anchors-qwen-gguf.default.json";
        std::fs::copy(repo.join(anclajes), raiz.join(anclajes)).unwrap();
        let (almacen, _) = Almacen::abrir(Opciones {
            ruta: carpeta.fichero("pendientes.db"),
            perfil: PERFIL_POR_DEFECTO,
            estricto: false,
            sincronizacion: Sincronizacion::Normal,
            modo: ModoAlmacen::Demonio,
            reloj: reloj_del_arnes,
        })
        .unwrap();
        Banco {
            web: web.to_string_lossy().into_owned(),
            carpeta,
            raiz,
            base: Mutex::new(almacen),
            modelo: true,
        }
    }

    /// El ADN real: sin él el arranque falla y no ocupa nada.
    pub(in crate::demonio::eventos) fn copiar_adn(&self) {
        let adn = "recursos/adn.json";
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        std::fs::create_dir_all(self.raiz.join("recursos")).unwrap();
        std::fs::copy(repo.join(adn), self.raiz.join(adn)).unwrap();
    }

    pub(in crate::demonio::eventos) fn apuntar(
        &self,
        titulo: &str,
        cambio: impl FnOnce(&mut NuevaPendiente<'_>),
    ) -> IdMemoria {
        let vector = EmbebedorSintetico.vector_de_documento(titulo).unwrap();
        let mut n = NuevaPendiente {
            trigger: titulo,
            cue_kind: "event",
            project_scope: Some("web"),
            vector: &vector,
            ..NuevaPendiente::default()
        };
        cambio(&mut n);
        self.base
            .lock()
            .unwrap()
            .escribir(|t| insertar_pendiente(t, &n))
            .unwrap()
            .id
    }

    fn evento<T>(
        &self,
        ahora: i64,
        config: &[(&str, &str)],
        f: impl FnOnce(&EntornoEvento<'_, Mutex<Almacen>>) -> T,
    ) -> T {
        fijar_reloj(ahora);
        let mut pares = vec![("ENGRAM_DISABLE_STARTUP_NOTICES", "1")];
        pares.extend_from_slice(config);
        let config = Config::desde_pares(pares);
        let herramientas = EntornoHerramientas::nuevo(&config, None, None);
        let ruta_bd = self.carpeta.fichero("pendientes.db");
        let cargado = || self.modelo;
        let e = EntornoEvento::nuevo(
            &self.base,
            &herramientas,
            &config,
            &self.raiz,
            &ruta_bd,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            ahora,
            zona_del_usuario(&config, ahora),
        )
        .con_modelo(&cargado);
        let r = f(&e);
        let registro = e.registro();
        assert!(
            !registro
                .iter()
                .any(|l| l.contains("[pendientes]") || l.contains("[traspaso]")),
            "{registro:?}"
        );
        r
    }

    /// El evento de un mensaje, con la superficie y los campos extra dados.
    pub(in crate::demonio::eventos) fn mensaje_de(
        &self,
        ahora: i64,
        prompt: &str,
        superficie: Option<&str>,
        extra: &str,
        config: &[(&str, &str)],
    ) -> String {
        let p = leer(&format!(
            r#"{{"prompt":{},"session_id":"s1","cwd":{}{extra}}}"#,
            escribir(&Valor::Texto(prompt.into())).unwrap(),
            escribir(&Valor::Texto(self.web.clone())).unwrap(),
        ))
        .unwrap();
        self.evento(ahora, config, |e| {
            user_prompt(
                e,
                &Entrada {
                    payload: Some(&p),
                    client_id: Some("claude-code"),
                    client_surface: superficie,
                    ..Entrada::default()
                },
            )
        })
    }

    pub(in crate::demonio::eventos) fn mensaje(&self, ahora: i64, prompt: &str) -> String {
        self.mensaje_de(ahora, prompt, Some("cli"), "", &[])
    }

    pub(in crate::demonio::eventos) fn empezar(&self, ahora: i64, origen: &str) -> String {
        self.empezar_en("s1", ahora, origen)
    }

    pub(in crate::demonio::eventos) fn empezar_en(
        &self,
        sesion: &str,
        ahora: i64,
        origen: &str,
    ) -> String {
        let p = objeto([
            ("source", Valor::Texto(origen.into())),
            ("session_id", Valor::Texto(sesion.into())),
            ("cwd", Valor::Texto(self.web.clone())),
        ]);
        self.evento(ahora, &[], |e| {
            session_start(
                e,
                &Entrada {
                    payload: Some(&p),
                    client_id: Some("claude-code"),
                    ..Entrada::default()
                },
            )
        })
    }

    fn aviso<const N: usize>(
        &self,
        ahora: i64,
        superficie: &str,
        campos: [(&'static str, Valor); N],
        f: impl FnOnce(&EntornoEvento<'_, Mutex<Almacen>>, &Entrada<'_>) -> String,
    ) -> String {
        let sesion = Valor::Texto("s1".into());
        let p = payload(Some(&sesion), Some(&self.web), campos);
        self.evento(ahora, &[], |e| {
            f(
                e,
                &Entrada {
                    payload: Some(&p),
                    client_surface: Some(superficie),
                    ..Entrada::default()
                },
            )
        })
    }

    fn commit(&self, ahora: i64, mensaje: &str) -> String {
        let c = CommitGuardado {
            mensaje: mensaje.into(),
            en_subagente: false,
        };
        self.aviso(ahora, "cli", c.campos(), tras_commit)
    }

    fn cierre(&self, ahora: i64, turno: &TurnoAcabado) -> String {
        self.cierre_en("cli", ahora, turno)
    }

    fn cierre_en(&self, superficie: &str, ahora: i64, turno: &TurnoAcabado) -> String {
        self.aviso(ahora, superficie, turno.campos(), cierre_turno)
    }

    fn vivos(&self) -> Vec<crate::almacen::modelo::Pendiente> {
        let mut a = self.base.lock().unwrap();
        a.leer(|l| listar_pendientes(l, None, T0)).unwrap()
    }

    fn cerrar(&self, id: IdMemoria) {
        self.base
            .lock()
            .unwrap()
            .escribir(|t| cerrar(t, id, Cierre::Hecho, Some("prueba"), None))
            .unwrap();
    }
}

/// Un turno en el que el asistente nombró todos los vivos.
fn los_dijo(b: &Banco) -> TurnoAcabado {
    let vivos = b.vivos();
    TurnoAcabado {
        nombrados: vivos.iter().map(|f| f.id).collect(),
        ..TurnoAcabado::default()
    }
}

/// Un turno que hizo algo y empezó en `empezo`.
fn turno(empezo: i64) -> TurnoAcabado {
    TurnoAcabado {
        hizo_algo: true,
        empezo: Some(empezo),
        ..TurnoAcabado::default()
    }
}

#[test]
fn se_dicen_con_el_primer_mensaje_y_no_con_el_segundo() {
    let b = Banco::nuevo();
    b.apuntar(PIE, |_| {});
    b.empezar(T0, "startup");
    let primero = b.mensaje(T0 + 1, "Vamos a mirar el catálogo de productos");
    assert!(
        primero.contains(&format!("{TITULAR} (1 de 1)\n#")),
        "{primero}"
    );
    assert!(
        primero.starts_with("🕐"),
        "la hora sigue la primera: {primero}"
    );
    let segundo = b.mensaje(T0 + 2, "Y ahora mira también las categorías");
    assert!(!segundo.contains('📋'), "{segundo}");
}

#[test]
fn se_dicen_aunque_solo_se_salude_y_lo_parecido_espera_al_mensaje_que_dice_algo() {
    let b = Banco::nuevo();
    b.apuntar(PIE, |_| {});
    for i in 0..6 {
        b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {});
    }
    b.empezar(T0, "startup");
    let saludo = b.mensaje(T0 + 1, "hola");
    assert!(saludo.contains(TITULAR), "{saludo}");
    assert!(!saludo.contains("SE PARECEN"), "{saludo}");
    let corto = b.mensaje(T0 + 2, "sigue con ello");
    assert!(!corto.contains('📋'), "{corto}");
    let peticion = b.mensaje(T0 + 3, COMMIT_DEL_PIE);
    assert!(
        peticion.contains("SE PARECEN A LO QUE PIDE EL USUARIO"),
        "{peticion}"
    );
    assert!(peticion.contains(PIE), "{peticion}");
    assert!(!peticion.contains("Encargo0"), "{peticion}");
    let otra = b.mensaje(T0 + 4, COMMIT_DEL_PIE);
    assert!(!otra.contains('📋'), "{otra}");
}

#[test]
fn con_el_modelo_sin_cargar_se_dicen_igual_y_el_parecido_se_mira_despues() {
    let mut b = Banco::nuevo();
    b.apuntar(PIE, |_| {});
    for i in 0..6 {
        b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {});
    }
    b.modelo = false;
    let primero = b.mensaje(T0 + 1, COMMIT_DEL_PIE);
    assert!(
        primero.contains(TITULAR) && !primero.contains("SE PARECEN"),
        "{primero}"
    );
    let frio = b.mensaje(T0 + 2, COMMIT_DEL_PIE);
    assert!(!frio.contains('📋'), "{frio}");
    b.modelo = true;
    let caliente = b.mensaje(T0 + 3, COMMIT_DEL_PIE);
    assert!(caliente.contains("SE PARECEN"), "{caliente}");
}

#[test]
fn sin_nadie_delante_ni_se_dicen_ni_se_gasta_la_vez() {
    let b = Banco::nuevo();
    b.apuntar(PIE, |_| {});
    let sin_persona = format!(
        ",\"{CAMPO}\":true",
        CAMPO = crate::pendientes::avisos::CAMPO_SIN_PERSONA
    );
    let peticion = "Revisa el catálogo de la web";
    let mudos = [
        b.mensaje_de(T0, peticion, Some("sdk-cli"), "", &[]),
        b.mensaje_de(T0, peticion, Some("sdk-py"), "", &[]),
        b.mensaje_de(T0, peticion, None, &sin_persona, &[]),
        b.mensaje(T0, "<task-notification>\nacabó la tarea en segundo plano"),
        b.mensaje_de(
            T0,
            peticion,
            Some("cli"),
            "",
            &[("ENGRAM_PENDIENTES_DISABLE", "1")],
        ),
    ];
    for t in mudos {
        assert!(!t.contains('📋'), "{t}");
    }
    assert!(b.mensaje(T0 + 1, peticion).contains(TITULAR));
}

#[test]
fn al_compactar_vuelven_como_contexto_y_al_limpiar_se_dicen_otra_vez() {
    let b = Banco::nuevo();
    b.apuntar(PIE, |_| {});
    b.empezar(T0, "startup");
    b.mensaje(T0 + 1, "Mira el catálogo de productos");
    b.cierre(T0 + 2, &los_dijo(&b));
    b.empezar(T0 + 2, "compact");
    let tras = b.mensaje(T0 + 3, "sigue con el catálogo");
    assert!(
        tras.contains("contexto tras compactar") && tras.contains(PIE),
        "{tras}"
    );
    assert!(!tras.contains("díselos"), "{tras}");
    let otra = b.mensaje(T0 + 4, "sigue con el catálogo");
    assert!(!otra.contains('📋'), "{otra}");
    b.empezar(T0 + 5, "clear");
    assert!(b.mensaje(T0 + 6, "otra cosa distinta").contains("díselos"));
}

/// Las líneas de los que se dicen al usuario.
fn lineas_dichas(t: &str) -> Vec<&str> {
    let (_, lista) = t.split_once(TITULAR).unwrap_or_else(|| panic!("{t}"));
    let mut dichas: Vec<&str> = lista
        .lines()
        .skip(1)
        .take_while(|l| l.starts_with('#'))
        .collect();
    dichas.sort_unstable();
    dichas
}

#[test]
fn si_se_compacta_antes_de_decirlos_se_dicen_los_mismos() {
    let b = Banco::nuevo();
    for i in 0..9 {
        b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {});
    }
    b.empezar(T0, "startup");
    let primero = b.mensaje(T0 + 1, "hola");
    b.empezar(T0 + 2, "compact");
    let otra_vez = b.mensaje(T0 + 3, "sigue");
    assert!(otra_vez.contains("díselos"), "{otra_vez}");
    assert_eq!(lineas_dichas(&primero).len(), 5);
    assert_eq!(lineas_dichas(&primero), lineas_dichas(&otra_vez));
    // Y al acabar se comprueba como la primera vez.
    assert!(b
        .cierre(T0 + 4, &TurnoAcabado::default())
        .starts_with("📋 Falta decirle"));
    assert!(!b.mensaje(T0 + 5, "sigue").contains('📋'));
}

#[test]
fn el_repaso_se_ofrece_por_proyecto_y_se_vuelve_a_ofrecer_si_no_lo_dijo() {
    const OFRECE: &str = "¿Los repaso?";
    let mut b = Banco::nuevo();
    let web = b.web.clone();
    let tienda = b.carpeta.fichero("tienda");
    std::fs::create_dir_all(&tienda).unwrap();
    for i in 0..10 {
        b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {});
        b.apuntar(&format!("Otro{i} diferente{i}"), |n| {
            n.project_scope = Some("Tienda");
        });
    }
    let t1 = T0 + 15 * 24 * 60 * MINUTO;
    let sesion = |b: &Banco, ahora: i64| {
        b.empezar(ahora, "startup");
        b.mensaje(ahora + 1, "hola")
    };
    let en_web = sesion(&b, t1);
    assert!(en_web.contains(OFRECE), "{en_web}");
    // Ofrecerlo en un proyecto no lo calla en otro.
    b.web = tienda.to_string_lossy().into_owned();
    assert!(sesion(&b, t1 + 10).contains(OFRECE));
    assert_eq!(b.cierre(t1 + 12, &los_dijo(&b)), "");
    assert!(!sesion(&b, t1 + 20).contains(OFRECE), "ya lo oyó");
    b.web = web;
    assert!(!sesion(&b, t1 + 30).contains(OFRECE));
    // Si al acabar el turno no consta que dijera la lista, tampoco dijo la pregunta.
    let t2 = t1 + 31 * 24 * 60 * MINUTO;
    assert!(sesion(&b, t2).contains(OFRECE));
    assert_ne!(b.cierre(t2 + 2, &TurnoAcabado::default()), "");
    assert!(sesion(&b, t2 + 10).contains(OFRECE));
    // Compactar a mitad tampoco lo pierde.
    b.empezar(t2 + 12, "compact");
    assert!(b.mensaje(t2 + 13, "sigue").contains(OFRECE));
}

#[test]
fn una_nota_que_comprueba_el_modelo_no_cuenta_como_dicha() {
    let b = Banco::nuevo();
    b.apuntar(PIE, |n| n.condicion = Some("llegue el correo"));
    assert!(b.mensaje(T0 + 1, "hola").contains("PARA TI"));
    let fila = &b.vivos()[0];
    assert_eq!((fila.veces_dicha, fila.dicha_en), (0, Some(T0 + 1)));
}

#[test]
fn si_el_arranque_viaja_en_el_mismo_mensaje_y_no_caben_los_dos_esperan_al_siguiente() {
    let b = Banco::nuevo();
    b.copiar_adn();
    b.apuntar(PIE, |_| {});
    let primero = b.mensaje(T0, "Mira el catálogo de productos");
    assert!(
        primero.contains("REFLEJOS") && !primero.contains(TITULAR),
        "{primero}"
    );
    assert!(b.mensaje(T0 + 1, "sigue con ello").contains(TITULAR));
}

#[test]
fn una_vencida_que_ya_se_dice_no_se_avisa_dos_veces() {
    let b = Banco::nuevo();
    let vence = |n: &mut NuevaPendiente<'_>| {
        n.cue_kind = "time";
        n.due_at = Some(T0 + MINUTO);
    };
    b.apuntar(PIE, vence);
    let t = b.mensaje(T0 + 2 * MINUTO, "Mira el catálogo de productos");
    assert_eq!(t.matches(PIE).count(), 1, "{t}");
    // Una que vence más tarde, con la lista ya dicha, sí se avisa.
    b.apuntar("Llamar al proveedor", |n| {
        n.cue_kind = "time";
        n.due_at = Some(T0 + 3 * MINUTO);
    });
    let t = b.mensaje(T0 + 4 * MINUTO, "Mira el catálogo de productos");
    assert_eq!(t.matches("Llamar al proveedor").count(), 1, "{t}");
}

#[test]
fn tras_un_commit_se_pregunta_por_los_que_se_parecen_y_no_se_repite_enseguida() {
    let mut b = Banco::nuevo();
    let pie = b.apuntar(PIE, |_| {});
    b.apuntar("Llamar al proveedor de cajas", |_| {});
    b.apuntar(COMMIT_DEL_PIE, |n| n.project_scope = Some("otra-web"));
    assert_eq!(b.commit(T0, "Sube la versión del catálogo"), "");
    b.modelo = false;
    assert_eq!(b.commit(T0, COMMIT_DEL_PIE), "", "sin el modelo no se mide");
    b.modelo = true;
    let nota = b.commit(T0, COMMIT_DEL_PIE);
    assert!(nota.contains(&format!("#{pie} · {PIE}")), "{nota}");
    assert_eq!(
        nota.matches('#').count(),
        1,
        "solo el que se parece y es de aquí: {nota}"
    );
    assert_eq!(b.commit(T0 + MINUTO, COMMIT_DEL_PIE), "");
    assert_ne!(b.commit(T0 + 11 * MINUTO, COMMIT_DEL_PIE), "");
    b.cerrar(pie);
    assert_eq!(b.commit(T0 + 30 * MINUTO, COMMIT_DEL_PIE), "");
}

#[test]
fn si_el_turno_acaba_sin_decirlos_se_piden_una_vez() {
    let b = Banco::nuevo();
    let pie = b.apuntar(PIE, |_| {});
    let mudo = TurnoAcabado::default();
    assert_eq!(
        b.cierre(T0, &mudo),
        "",
        "aún no se le ha dado nada que decir"
    );
    b.mensaje(T0 + 1, "Mira el catálogo de productos");
    let orden = b.cierre(T0 + 2, &mudo);
    assert!(
        orden.starts_with("📋 Falta decirle") && orden.contains(&format!("#{pie} ")),
        "{orden}"
    );
    assert_eq!(b.cierre(T0 + 3, &mudo), "", "no se insiste");
}

#[test]
fn si_dijo_menos_de_la_mitad_se_le_piden_solo_los_que_faltan() {
    let b = Banco::nuevo();
    let ids: Vec<_> = (0..4)
        .map(|i| b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {}))
        .collect();
    b.mensaje(T0 + 1, "Mira el catálogo de productos");
    let dijo_uno = TurnoAcabado {
        nombrados: vec![ids[2]],
        ..TurnoAcabado::default()
    };
    let orden = b.cierre(T0 + 2, &dijo_uno);
    for (i, id) in ids.iter().enumerate() {
        assert_eq!(orden.contains(&format!("#{id} ")), i != 2, "{orden}");
    }
}

#[test]
fn a_una_sesion_de_programa_no_se_le_pide_nada_al_cerrar() {
    let (b, _) = con_la_lista_dicha();
    let hecho = TurnoAcabado {
        commits: vec![COMMIT_DEL_PIE.into()],
        ..turno(T0 + 10 * MINUTO)
    };
    for superficie in ["sdk-cli", "sdk-ts", "sdk-py"] {
        assert_eq!(b.cierre_en(superficie, T0 + 11 * MINUTO, &hecho), "");
    }
    // Ni se da por preguntado: a una persona se le pregunta igual.
    assert_ne!(b.cierre(T0 + 11 * MINUTO, &hecho), "");
}

#[test]
fn si_dijo_la_mitad_consta_como_dicho() {
    let b = Banco::nuevo();
    let ids: Vec<_> = (0..4)
        .map(|i| b.apuntar(&format!("Encargo{i} distinto{i}"), |_| {}))
        .collect();
    b.mensaje(T0 + 1, "Mira el catálogo de productos");
    let dijo = TurnoAcabado {
        nombrados: ids[..2].to_vec(),
        ..TurnoAcabado::default()
    };
    assert_eq!(b.cierre(T0 + 2, &dijo), "");
    assert_eq!(b.cierre(T0 + 3, &TurnoAcabado::default()), "");
}

/// Un banco con la lista ya dicha y dada por buena.
fn con_la_lista_dicha() -> (Banco, IdMemoria) {
    let b = Banco::nuevo();
    let pie = b.apuntar(PIE, |_| {});
    b.mensaje(T0 + 1, "Mira el catálogo de productos");
    let dijo = TurnoAcabado {
        nombrados: vec![pie],
        ..TurnoAcabado::default()
    };
    assert_eq!(b.cierre(T0 + 2, &dijo), "");
    (b, pie)
}

#[test]
fn al_acabar_un_turno_se_pregunta_por_lo_que_puede_haberse_cumplido() {
    let (b, pie) = con_la_lista_dicha();
    let hecho = TurnoAcabado {
        commits: vec![COMMIT_DEL_PIE.into()],
        ..turno(T0 + 10 * MINUTO)
    };
    let sin_obra = TurnoAcabado {
        hizo_algo: false,
        ..hecho.clone()
    };
    assert_eq!(b.cierre(T0 + 11 * MINUTO, &sin_obra), "");
    let ajeno = TurnoAcabado {
        final_de_la_prosa: "He puesto al día el catálogo".into(),
        ..turno(T0 + 10 * MINUTO)
    };
    assert_eq!(b.cierre(T0 + 11 * MINUTO, &ajeno), "");
    let tocado = TurnoAcabado {
        tocados: vec![pie],
        ..hecho.clone()
    };
    assert_eq!(
        b.cierre(T0 + 11 * MINUTO, &tocado),
        "",
        "ya lo ha puesto al día él"
    );
    let pregunta = b.cierre(T0 + 11 * MINUTO, &hecho);
    assert!(
        pregunta.starts_with("📋 Puede que") && pregunta.contains(&format!("#{pie} ")),
        "{pregunta}"
    );
    // Otra vez, solo con un commit nuevo y pasado un rato.
    let despues = turno(T0 + 40 * MINUTO);
    let prosa = TurnoAcabado {
        final_de_la_prosa: COMMIT_DEL_PIE.into(),
        ..despues.clone()
    };
    assert_eq!(b.cierre(T0 + 41 * MINUTO, &prosa), "");
    let con_commit = TurnoAcabado {
        commits: hecho.commits,
        ..despues
    };
    assert_ne!(b.cierre(T0 + 41 * MINUTO, &con_commit), "");
}

#[test]
fn nombrarlo_basta_aunque_no_se_parezca_ni_este_el_modelo() {
    let (mut b, pie) = con_la_lista_dicha();
    b.modelo = false;
    let nombrado = TurnoAcabado {
        nombrados: vec![pie],
        final_de_la_prosa: "Listo".into(),
        ..turno(T0 + 10 * MINUTO)
    };
    assert!(b
        .cierre(T0 + 11 * MINUTO, &nombrado)
        .contains(&format!("#{pie} ")));
}

#[test]
fn el_que_se_apunta_en_el_mismo_turno_no_se_da_por_cumplido() {
    let (b, _) = con_la_lista_dicha();
    fijar_reloj(T0 + 10 * MINUTO);
    let nuevo = b.apuntar("Cambiar la foto de portada", |_| {});
    let nombrado = TurnoAcabado {
        nombrados: vec![nuevo],
        ..turno(T0 + 5 * MINUTO)
    };
    assert_eq!(b.cierre(T0 + 11 * MINUTO, &nombrado), "");
}

#[test]
fn en_el_turno_en_que_los_dice_nombrarlos_no_es_haberlos_cumplido() {
    let b = Banco::nuevo();
    let pie = b.apuntar(PIE, |_| {});
    b.mensaje(T0 + MINUTO, "Mira el catálogo de productos");
    let dijo = TurnoAcabado {
        nombrados: vec![pie],
        ..turno(T0 + MINUTO)
    };
    assert_eq!(b.cierre(T0 + 2 * MINUTO, &dijo), "");
}
