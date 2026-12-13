//! Prueba DIFERENCIAL de `engram almacen estadisticas` contra `bin/stats.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): pantalla y JSON sobre bases vacía, con datos, con más de 20
//! topics, con pendientes y con sesiones de varios clientes y superficies. Zona fija UTC+2 (las
//! fechas de Node salen en la del sistema; el generador corre en una fecha de horario de verano).
//!
//! La ayuda y el uso erróneo se comparan por código y nº de líneas (cambia el nombre de la orden).

use std::path::Path;

use super::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco};
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;

fn correr(args: &[String]) -> (i32, String, String) {
    let por_defecto = || Err::<std::path::PathBuf, String>("ruta por defecto".to_owned());
    let vivo = |_: &Path| false;
    let dir = || None;
    let entorno = Entorno {
        config: &crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &vivo,
        dir_datos: &dir,
        reloj: crate::compat_js::ahora_ms,
        zona: ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos: &crate::herramientas::SinEmbebedor,
        consultas: &crate::herramientas::SinEmbebedor,
        ttl_handoff_ms: 14.0 * 86_400_000.0,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let c = ejecutar_con(args, &entorno, &mut out, &mut err);
    (
        c,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn estadisticas_da_lo_mismo_que_stats_js() {
    let banco = Banco::cargar();
    for c in banco.casos("estadisticas") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let mut args = vec![
            "estadisticas".to_owned(),
            "--db".to_owned(),
            ruta.to_str().unwrap().to_owned(),
        ];
        args.extend(c.args.iter().map(|a| match a.as_str() {
            "--help" => "--ayuda".to_owned(),
            otro => otro.to_owned(),
        }));
        let (codigo, out, err) = correr(&args);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        if c.nombre.contains("ayuda")
            || c.nombre.contains("desconocida")
            || c.nombre.contains("posicional")
        {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, codigo, &out, &err);
        } else {
            igual(&format!("{}: stdout", c.nombre), &out, &c.stdout);
            assert_eq!(err, "", "{}: stderr", c.nombre);
        }
    }
}

#[test]
fn estadisticas_sin_base_falla_con_1_y_no_la_crea() {
    let (codigo, _, _) = correr(&[
        "estadisticas".to_owned(),
        "--db".to_owned(),
        "no/existe.db".to_owned(),
    ]);
    assert_eq!(codigo, 1);
    assert!(!Path::new("no/existe.db").exists());
}
