//! Banco de pruebas del flujo: una instalación real en una carpeta temporal (diario, `bin/`, base
//! SQLite de verdad) con «ejecutables» de texto, y unos puertos falsos que anotan cada efecto en
//! orden, cortan la luz en el hito que se les pida y vigilan las reglas que el flujo no debe romper
//! (las anotan como `VIOLACION: ...` en el registro).

use super::puertos::{Corte, Hito, Puertos};
use super::{ejecutar, Desenlace, Instalacion, Modo};
use crate::actualizador::cerrojo;
use crate::actualizador::diario::{Diario, Fase, Lectura};
use crate::actualizador::firma::FirmaPublicada;
use crate::actualizador::intercambio::pruebas_comunes::falsa;
use crate::actualizador::intercambio::Bin;
use crate::actualizador::manifiesto::{Activo, Manifiesto, ManifiestoVerificado};
use crate::actualizador::objetivo::Objetivo;
use crate::actualizador::pruebas_canal::{clave, llavero, OBJETIVO};
use crate::actualizador::version::Version;
use crate::almacen::esquema::pruebas_copia_previa::alta;
use crate::almacen::esquema::{esquema_de_fichero, fijar_version, VERSION_MAXIMA};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::cifra::Huella;
use std::path::{Path, PathBuf};

pub(super) const ANTERIOR: &str = "exe 5.0.0";
pub(super) const NUEVO: &str = "exe 5.1.0";

pub(super) fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

/// Release firmada con la clave de pruebas 1, cuyo activo es `contenido`.
pub(super) fn release(version: &str, esquema: u32, contenido: &str) -> ManifiestoVerificado {
    let v = v(version);
    let texto = Manifiesto::nuevo(
        v,
        esquema,
        1,
        1_796_551_200_000,
        vec![Activo {
            objetivo: OBJETIVO,
            nombre: OBJETIVO.artefacto(&v),
            bytes: contenido.len() as u64,
            sha256: Huella::de_contenido(contenido.as_bytes()),
        }],
    )
    .unwrap()
    .a_texto()
    .unwrap();
    let firma = FirmaPublicada::firmar(texto.as_bytes(), &clave(1)).a_texto();
    Manifiesto::verificar(texto.as_bytes(), firma.as_bytes(), &llavero(1)).unwrap()
}

/// Qué puerto falla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fallo {
    Consultar,
    Bajar,
    /// El nuevo descargado dice otra versión.
    VersionDescargada,
    PararDemonio,
    /// El nuevo, ya colocado como `bin/engram`, no arranca.
    ColocadoNoArranca,
    Migrar,
    ArrancarDemonio,
    /// El demonio arranca con otra versión.
    DemonioOtraVersion,
    Instalar,
    /// La migración sube el esquema Y se lleva la copia previa (para que la vuelta falle).
    MigrarYPerderCopia,
}

/// Los puertos falsos.
pub(super) struct Falsos {
    pub(super) release: Option<ManifiestoVerificado>,
    pub(super) contenido: String,
    pub(super) fallos: Vec<Fallo>,
    pub(super) corte_en: Option<usize>,
    pub(super) hitos: usize,
    pub(super) registro: Vec<String>,
    pub(super) demonio_vivo: bool,
    pub(super) probado: bool,
    pub(super) responder: bool,
    pub(super) esquema_nuevo: u32,
    pub(super) datos: PathBuf,
    pub(super) bin: Bin,
}

impl Falsos {
    pub(super) fn falla(&self, f: Fallo) -> bool {
        self.fallos.contains(&f)
    }

    fn violacion(&mut self, regla: &str) {
        self.registro.push(format!("VIOLACION: {regla}"));
    }

    /// El registro sin los hitos (solo efectos).
    pub(super) fn efectos(&self) -> Vec<&str> {
        self.registro
            .iter()
            .filter(|r| !r.starts_with("hito:"))
            .map(String::as_str)
            .collect()
    }

    pub(super) fn violaciones(&self) -> Vec<&String> {
        self.registro
            .iter()
            .filter(|r| r.starts_with("VIOLACION"))
            .collect()
    }
}

impl Puertos for Falsos {
    fn consultar(&mut self, version: Option<Version>) -> Result<ManifiestoVerificado, String> {
        self.registro.push(format!("consultar {version:?}"));
        if self.falla(Fallo::Consultar) {
            return Err("sin red".into());
        }
        self.release.clone().ok_or("sin release".into())
    }

    fn bajar(
        &mut self,
        _m: &ManifiestoVerificado,
        objetivo: Objetivo,
        destino: &Path,
    ) -> Result<(), String> {
        self.registro.push("bajar".into());
        assert_eq!(objetivo, OBJETIVO);
        if self.falla(Fallo::Bajar) {
            return Err("huella distinta".into());
        }
        let contenido = if self.falla(Fallo::VersionDescargada) {
            "exe 5.0.9".to_string()
        } else {
            self.contenido.clone()
        };
        std::fs::write(destino, contenido).map_err(|e| e.to_string())
    }

    fn version_de(&self, ejecutable: &Path) -> Option<Version> {
        let colocado = ejecutable == self.bin.ejecutable();
        if colocado
            && self.falla(Fallo::ColocadoNoArranca)
            && std::fs::read_to_string(ejecutable).ok().as_deref() == Some(self.contenido.as_str())
        {
            return None;
        }
        falsa(ejecutable)
    }

    fn migrar(&mut self, ejecutable: &Path, base: &Path) -> Result<(), String> {
        self.registro.push("migrar".into());
        if self.demonio_vivo {
            self.violacion("migrar con el demonio vivo");
        }
        if ejecutable != self.bin.ejecutable() {
            self.violacion("migrar con otro ejecutable");
        }
        if self.falla(Fallo::Migrar) {
            return Err("esquema futuro".into());
        }
        if esquema_de_fichero(base).unwrap().unwrap_or(0) < self.esquema_nuevo {
            let c = crate::almacen::pruebas_comunes::abrir(base);
            fijar_version(&c, self.esquema_nuevo).unwrap();
        }
        if self.falla(Fallo::MigrarYPerderCopia) {
            let d = Diario::abrir(&crate::actualizador::diario::ruta_en(&self.datos));
            if let Lectura::Valido(d) = d {
                for c in d.conservados() {
                    if let Some(copia) = &c.copia {
                        let _ = std::fs::remove_file(copia.copia());
                    }
                }
            }
        }
        Ok(())
    }

    fn parar_demonio(&mut self) -> Result<(), String> {
        self.registro.push("parar".into());
        if self.falla(Fallo::PararDemonio) {
            return Err("no responde".into());
        }
        self.demonio_vivo = false;
        Ok(())
    }

    fn arrancar_demonio(&mut self) -> Result<Version, String> {
        self.registro.push("arrancar".into());
        if self.falla(Fallo::ArrancarDemonio) {
            return Err("no arranca".into());
        }
        let v = self
            .version_de(self.bin.ejecutable())
            .ok_or("bin/engram no arranca")?;
        self.demonio_vivo = true;
        if self.falla(Fallo::DemonioOtraVersion) {
            return Ok(Version::nueva(9, 9, 9));
        }
        Ok(v)
    }

    fn instalar(&mut self, ejecutable: &Path) -> Result<(), String> {
        self.registro.push("instalar".into());
        if cerrojo::tomar(&self.datos).is_err() {
            self.violacion("instalar con el cerrojo tomado");
        }
        if falsa(ejecutable).map(|v| v.to_string()) != Some("5.1.0".into()) {
            self.violacion("instalar sin el ejecutable nuevo");
        }
        if self.falla(Fallo::Instalar) {
            return Err("sin permisos".into());
        }
        Ok(())
    }

    fn ahora_ms(&self) -> i64 {
        1_796_551_200_000
    }

    fn confirmar(&mut self, _pregunta: &str) -> bool {
        self.registro.push("confirmar".into());
        self.responder
    }

    fn hito(&mut self, hito: Hito) -> Result<(), Corte> {
        self.registro.push(format!("hito:{hito:?}"));
        if hito == Hito::Colocado && self.demonio_vivo {
            self.violacion("colocar con el demonio vivo");
        }
        if hito == Hito::DemonioArrancado {
            self.probado = true;
        }
        if hito == Hito::Confirmado && !self.probado {
            self.violacion("confirmar sin probar");
        }
        self.hitos += 1;
        if self.corte_en == Some(self.hitos) {
            return Err(Corte);
        }
        Ok(())
    }
}

/// Una instalación de prueba con `bin/engram.exe` = [`ANTERIOR`] y, si se pide, una base de
/// esquema [`VERSION_MAXIMA`] con memorias.
pub(super) struct Banco {
    pub(super) carpeta: Carpeta,
    pub(super) bin: Bin,
}

/// Memorias que lleva la base de prueba.
pub(super) const MEMORIAS: i64 = 5;

impl Banco {
    pub(super) fn nuevo(con_base: bool) -> Banco {
        let carpeta = Carpeta::nueva();
        let raiz = carpeta.fichero("raiz");
        let bin = Bin::de_ejecutable(&raiz.join("bin").join("engram.exe")).unwrap();
        std::fs::create_dir_all(bin.carpeta()).unwrap();
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        std::fs::write(bin.ejecutable(), ANTERIOR).unwrap();
        let b = Banco { carpeta, bin };
        if con_base {
            let mut o = Opciones::nuevas(b.base());
            o.modo = ModoAlmacen::Mantenimiento;
            let mut a = Almacen::abrir(o).unwrap().0;
            alta(&mut a, 1..=MEMORIAS);
        }
        b
    }

    pub(super) fn raiz(&self) -> PathBuf {
        self.carpeta.fichero("raiz")
    }

    pub(super) fn datos(&self) -> PathBuf {
        self.raiz().join("data")
    }

    pub(super) fn base(&self) -> PathBuf {
        self.datos().join("memories.db")
    }

    /// La instalación vista por un ejecutable que corre desde `bin/engram` (su versión es la
    /// de lo que haya ahí).
    pub(super) fn inst(&self) -> Instalacion {
        let actual = falsa(self.bin.ejecutable()).unwrap_or(v("5.0.0"));
        Instalacion {
            raiz: self.raiz(),
            bin: self.bin.clone(),
            datos: self.datos(),
            base: self.base(),
            cache: self.datos().join("update-check.json"),
            en_marcha: self.bin.ejecutable().to_path_buf(),
            actual,
            esquema_max: VERSION_MAXIMA,
            objetivo: Some(OBJETIVO),
        }
    }

    /// Puertos que publican la v5.1.0 con el esquema `esquema` y no fallan.
    pub(super) fn falsos(&self, esquema: u32) -> Falsos {
        Falsos {
            release: Some(release("5.1.0", esquema, NUEVO)),
            contenido: NUEVO.to_string(),
            fallos: Vec::new(),
            corte_en: None,
            hitos: 0,
            registro: Vec::new(),
            demonio_vivo: true,
            probado: false,
            responder: true,
            esquema_nuevo: esquema,
            datos: self.datos(),
            bin: self.bin.clone(),
        }
    }

    pub(super) fn correr(&self, modo: Modo, p: &mut Falsos) -> Desenlace {
        ejecutar(&self.inst(), modo, p)
    }

    pub(super) fn diario(&self) -> Diario {
        match Diario::abrir(&crate::actualizador::diario::ruta_en(&self.datos())) {
            Lectura::Valido(d) => d,
            Lectura::Ausente => Diario::vacio(),
            Lectura::Ilegible(e) => panic!("diario ilegible: {e}"),
        }
    }

    /// Contenido de `bin/engram`.
    pub(super) fn instalado(&self) -> String {
        std::fs::read_to_string(self.bin.ejecutable()).unwrap_or_default()
    }

    /// ¿Hay en `bin/` un fichero con el contenido `contenido` (instalado o conservado)?
    pub(super) fn hay_en_bin(&self, contenido: &str) -> bool {
        std::fs::read_dir(self.bin.carpeta())
            .unwrap()
            .flatten()
            .any(|e| std::fs::read_to_string(e.path()).ok().as_deref() == Some(contenido))
    }

    pub(super) fn esquema(&self) -> Option<u32> {
        esquema_de_fichero(&self.base()).unwrap()
    }

    pub(super) fn fase(&self) -> Fase {
        *self.diario().fase()
    }
}
