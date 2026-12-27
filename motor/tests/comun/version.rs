//! Ejecutables «de otra versión» para las pruebas del actualizador: el MISMO `engram` con el texto
//! de su versión cambiado por otro de igual longitud. Arranca igual, y `--version`, el saludo del
//! demonio y todo lo que lee `CARGO_PKG_VERSION` dicen la versión nueva.
//!
//! Dueño único del parcheo: lo usan la prueba del intercambio con víctima viva y la del flujo
//! completo como proceso (antes vivía copiado dentro de la primera).

use std::path::Path;

/// Los bytes de `ejecutable` con CADA aparición de `vieja` cambiada por `nueva`.
///
/// Tras parchear se exige que no quede ninguna aparición contigua de `vieja` y que `nueva`
/// aparezca: si el compilador hubiera plegado la versión a inmediatos troceados (lo que el dueño
/// `Version::texto_del_ejecutable` impide), el ejecutable seguiría diciendo la vieja y la prueba
/// fallaría lejos y sin pista.
///
/// # Panics
/// Si las dos versiones no miden lo mismo (el binario se rompería), si el ejecutable no contiene
/// `vieja` en texto (la prueba no estaría probando nada) o si el parcheo no la retira entera.
pub fn con_version(ejecutable: &Path, vieja: &str, nueva: &str) -> Vec<u8> {
    assert_eq!(
        vieja.len(),
        nueva.len(),
        "el parcheo exige versiones de la misma longitud"
    );
    let mut bytes = std::fs::read(ejecutable).unwrap();
    let cambios = cambiar_texto(&mut bytes, vieja, nueva);
    assert!(cambios > 0, "el ejecutable no contiene su versión en texto");
    let aparece = |texto: &str| bytes.windows(texto.len()).any(|w| w == texto.as_bytes());
    assert!(
        !aparece(vieja),
        "tras parchear sigue habiendo una aparición contigua de {vieja} en {}",
        ejecutable.display()
    );
    assert!(
        aparece(nueva),
        "tras parchear no aparece {nueva} en {}",
        ejecutable.display()
    );
    bytes
}

/// El ejecutable de `bytes` como si se hubiera recompilado: misma versión y mismo tamaño, otra huella.
/// Cambia una letra de un texto de ayuda.
///
/// No vale añadir bytes al final: en macOS la firma tiene que ser lo último del fichero y el sistema
/// mata al ejecutable que no lo cumple.
///
/// # Panics
/// Si el ejecutable no contiene ese texto (la prueba no estaría cambiando nada).
pub fn recompilado(bytes: &[u8]) -> Vec<u8> {
    let mut otro = bytes.to_vec();
    let cambios = cambiar_texto(
        &mut otro,
        "Con --rerank: recorte de cada documento.",
        "Con --rerank: recorte de cada Documento.",
    );
    assert!(cambios > 0, "el ejecutable no contiene el texto de ayuda");
    otro
}

/// Cambia en `bytes` cada aparición de `viejo` por `nuevo`, que mide lo mismo, y dice cuántas eran.
fn cambiar_texto(bytes: &mut [u8], viejo: &str, nuevo: &str) -> usize {
    let (patron, largo) = (viejo.as_bytes(), viejo.len());
    let mut cambios = 0;
    let mut i = 0;
    while i + largo <= bytes.len() {
        if &bytes[i..i + largo] == patron {
            bytes[i..i + largo].copy_from_slice(nuevo.as_bytes());
            cambios += 1;
            i += largo;
        } else {
            i += 1;
        }
    }
    cambios
}

/// Una versión de la misma longitud que `v` y ESTRICTAMENTE MAYOR que ella, que acaba en 9.
///
/// Si `v` no acaba en 9, se cambia el último dígito por 9. Si ya acaba en 9, se sube un punto el
/// dígito no-9 más a la derecha (`4.22.9` → `4.23.9`): el número de su componente crece sin cambiar
/// de longitud. Las pruebas exigen las dos cosas: la vecina es una actualización de verdad, y el
/// flujo completo fabrica un retroceso cambiando su último dígito por 5, que solo es menor si este
/// es 9.
///
/// Causa del arreglo (auditoría de 09/12/2026): la versión anterior devolvía `…1` cuando `v` acababa
/// en 9, es decir, una versión MENOR; las pruebas del actualizador habrían fallado en cuanto el
/// proyecto llegara a una versión con el parche en 9.
///
/// # Panics
/// Si `v` no tiene ningún dígito distinto de 9 (no hay mayor de la misma longitud).
pub fn vecina(v: &str) -> String {
    if !v.ends_with('9') {
        return format!("{}9", &v[..v.len() - 1]);
    }
    let mut bytes = v.as_bytes().to_vec();
    let i = bytes
        .iter()
        .rposition(|b| b.is_ascii_digit() && *b != b'9')
        .expect("una versión con todos los dígitos en 9 no tiene vecina mayor de igual longitud");
    bytes[i] += 1;
    String::from_utf8(bytes).expect("solo se ha cambiado un dígito ASCII por otro")
}
