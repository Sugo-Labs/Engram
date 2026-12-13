# Piezas adoptadas del motor

Lo que NO es código propio de Engram y se lleva a propósito (decisiones del dueño, anotadas en
`MIGRACION.md` §3). Cada pieza dice qué es, de dónde sale, con qué licencia y dónde vive.

| Pieza | Tipo | Dónde vive | Procedencia detallada |
| --- | --- | --- | --- |
| SQLite 3.54.1 (amalgama oficial) | librería de terceros, sin tocar | `motor/adoptadas/sqlite/` | `motor/adoptadas/sqlite/PROCEDENCIA.txt` |
| Logaritmo natural de fdlibm (`__ieee754_log`) | algoritmo ajeno PORTADO a Rust | `motor/src/inferencia/matematicas/fdlibm_log.rs` | abajo |

## Logaritmo de fdlibm (`ln_como_js`)

- Qué es: porte a Rust de `e_log.c` de fdlibm (Sun Microsystems, 1993), tal como lo lleva V8 en
  `src/base/ieee754.cc` (función `log`). Es el algoritmo de `Math.log` de V8.
- Fuente del porte: V8 13.6.233.10 (la de Node 24.11.0), `src/base/ieee754.cc`, etiqueta de ese
  número en el repositorio público de V8. SHA-256 del fichero consultado:
  `1bf999809d4c4c1d31ad5ff3578d32614796f159e08b9e7782560d017721a0c2`.
- Fecha y decisión: 29/11/2026, decisión del dueño («Opción A»: adoptar el logaritmo de fdlibm
  para que el PMI dé el mismo número que JavaScript).
- Licencia: la original de Sun, conservada íntegra y literal en la cabecera del fichero:
  «Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved. Developed at SunSoft, a Sun
  Microsystems, Inc. business. Permission to use, copy, modify, and distribute this software is
  freely granted, provided that this notice is preserved.» Compatible con la AGPL de Engram.
- Cambios respecto al original: solo las macros de acceso a palabras de la `double`
  (`EXTRACT_WORDS`, `GET_HIGH_WORD`, `SET_HIGH_WORD`) pasan a `f64::to_bits` / `f64::from_bits`;
  las constantes van como bits hexadecimales. Sin `unsafe` y sin crates.
- Verificación: `motor/tests/fdlibm_log_diferencial.rs` compara, bit a bit y sin tolerancia, contra
  `Math.log` de Node (`motor/tests/datos/gen_fdlibm_log.mjs` genera `fdlibm_log_node.json`).
