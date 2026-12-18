// Guardián de la 5.0 de SUGO Engram (decisión D-725). Es el ÚNICO JavaScript del
// motor y no forma parte del producto: la 5.0 es un ejecutable de Rust y no se instala con npm.
//
// Por qué existe: cualquier 4.x que lance su `npm run upgrade` de siempre salta al último tag
// (esta 5.0) y ejecuta `npm install`. Sin este guardián vería un fallo genérico; con él, npm corre
// el `preinstall` del `package.json` de la raíz, este guion explica el camino (descargar el
// instalador de la 5.0, que ofrece trasladar las memorias) y sale con error, así que el upgrade
// viejo vuelve solo a la versión que tenía y la 4.x sigue funcionando.
//
// Este fichero es el ÚNICO dueño del texto (nadie más en el repositorio lo repite); una prueba de
// Rust (`motor/tests/guardian_npm.rs`) comprueba que lo esencial está y que no manda a ninguna
// versión intermedia. CommonJS y sin sintaxis moderna a propósito: tiene que correr con el Node de
// cualquier 4.x en Windows, Linux y macOS, y un fichero evita las comillas frágiles de una línea
// en `cmd` y en `sh`.
'use strict';

var TEXTO = 'Engram 5 ya no usa Node. Esta instalación 4.x sigue funcionando tal cual y no se ha cambiado nada. Para pasar a la 5, descarga el instalador desde la página de versiones del proyecto (https://github.com/Sugo-Labs/Engram/releases): al instalar se te ofrecerá trasladar tus memorias. Antes de pasar a la 5, cierra todos los clientes que usan Engram (Claude Code, Antigravity, Cursor, VS Code…).';

process.stderr.write('\nSUGO Engram: ' + TEXTO + '\n\n');
process.exit(1);
