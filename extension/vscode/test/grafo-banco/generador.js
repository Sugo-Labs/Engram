'use strict';
/*
 * Generador DETERMINISTA de un grafo con la forma de la respuesta de `admin.grafo` (7.1) y de
 * `admin.grafoEntidad` (7.2), del tamaño del corpus real por defecto. Misma semilla, mismo grafo:
 * las medidas de repintado de dos ejecuciones son comparables.
 *
 * Los datos son ficticios: ningún texto ni proyecto sale de un corpus real.
 */
(function (g) {
    'use strict';

    /** PRNG mulberry32: pequeño, rápido y reproducible en cualquier navegador. */
    function azar(semilla) {
        var a = semilla >>> 0;
        return function () {
            a = (a + 0x6D2B79F5) >>> 0;
            var t = a;
            t = Math.imul(t ^ (t >>> 15), t | 1);
            t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
            return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
        };
    }

    /**
     * @param {Object} [o]
     * @param {number} [o.nodos=2300]
     * @param {number} [o.parecido=4000] Pares de la clase parecido.
     * @param {number} [o.hermanas=950]
     * @param {number} [o.juntas=650]
     * @param {number} [o.entidad=26000]
     * @param {number} [o.proyectos=12] Proyectos de tamaños dispares (reparto tipo 1/k).
     * @param {number} [o.fraccionSinProyecto=0.34]
     * @param {number} [o.semilla=1]
     * @returns {{grafo: Object, entidad: {revision: string, entidad: Array}}}
     */
    function generarGrafo(o) {
        o = o || {};
        var n = o.nodos || 2300;
        var nProy = o.proyectos || 12;
        var fraccionSin = o.fraccionSinProyecto === undefined ? 0.34 : o.fraccionSinProyecto;
        var r = azar(o.semilla || 1);

        // Zonas: una por proyecto y 8 para los Sparks sin proyecto, repartidas en anillos.
        var zonas = nProy + 8;
        var centros = [];
        for (var z = 0; z < zonas; z++) {
            var ang = z * 2.399963; // ángulo áureo: reparto sin solaparse
            var rad = 40 * Math.sqrt(z + 1);
            // La tercera coordenada reparte las zonas en profundidad en cinco capas.
            centros.push([Math.cos(ang) * rad, Math.sin(ang) * rad, ((z % 5) - 2) * 30]);
        }
        var pesos = [];
        var suma = 0;
        for (var k = 0; k < nProy; k++) { pesos.push(1 / (k + 1)); suma += pesos[k]; }

        var proyecto = new Array(n);
        var zona = new Array(n);
        var x = new Array(n);
        var y = new Array(n);
        var zc = new Array(n);
        var miembros = [];
        for (var q = 0; q < zonas; q++) miembros.push([]);
        for (var i = 0; i < n; i++) {
            var p = -1;
            if (r() >= fraccionSin) {
                var t = r() * suma;
                for (p = 0; p < nProy - 1 && t > pesos[p]; p++) t -= pesos[p];
                zona[i] = p;
            } else {
                zona[i] = nProy + Math.floor(r() * 8);
            }
            proyecto[i] = p;
            var c = centros[zona[i]];
            x[i] = +(c[0] + ((r() + r() + r()) / 3 - 0.5) * 70).toFixed(3);
            y[i] = +(c[1] + ((r() + r() + r()) / 3 - 0.5) * 70).toFixed(3);
            zc[i] = +(c[2] + ((r() + r() + r()) / 3 - 0.5) * 70).toFixed(3);
            miembros[zona[i]].push(i);
        }

        // Proyectos ordenados por tamaño descendente (como los entrega el motor).
        var cuenta = new Array(nProy).fill(0);
        proyecto.forEach(function (p2) { if (p2 >= 0) cuenta[p2]++; });
        var orden = cuenta.map(function (_, idx) { return idx; }).sort(function (a2, b2) { return cuenta[b2] - cuenta[a2] || a2 - b2; });
        var nuevo = new Array(nProy);
        orden.forEach(function (viejo, pos) { nuevo[viejo] = pos; });
        var proyectos = orden.map(function (viejo, pos) {
            return { nombre: 'Proyecto ' + String(pos + 1).padStart(2, '0'), n: cuenta[viejo], encendido: pos === 0 || pos === 3 };
        });

        var nodos = [];
        var textos = [];
        var id = 0;
        for (var j = 0; j < n; j++) {
            id += 1 + Math.floor(r() * 3);
            var pj = proyecto[j] >= 0 ? nuevo[proyecto[j]] : -1;
            nodos.push([id, x[j], y[j], zc[j], +(r() * r()).toFixed(2), pj]);
            textos.push(['Disparador de ejemplo número ' + id, pj >= 0 ? 'tema-' + (pj % 5) : 'tema-suelto']);
        }

        // Pares: el 85 % dentro de la misma zona (los grafos reales son agrupados), el resto al azar.
        function pares(cantidad) {
            var vistos = new Set();
            var salida = [];
            var intentos = 0;
            while (salida.length < cantidad && intentos < cantidad * 50) {
                intentos++;
                var a = Math.floor(r() * n);
                var b;
                if (r() < 0.85) {
                    var m = miembros[zona[a]];
                    b = m[Math.floor(r() * m.length)];
                } else {
                    b = Math.floor(r() * n);
                }
                if (a === b) continue;
                var lo = a < b ? a : b;
                var hi = a < b ? b : a;
                var clave = lo * n + hi;
                if (vistos.has(clave)) continue;
                vistos.add(clave);
                salida.push([lo, hi]);
            }
            return salida;
        }

        var parecido = pares(o.parecido === undefined ? 4000 : o.parecido).map(function (p3) { return [p3[0], p3[1], +(0.6 + r() * 0.35).toFixed(2)]; });
        var hermanas = pares(o.hermanas === undefined ? 950 : o.hermanas);
        var juntas = pares(o.juntas === undefined ? 650 : o.juntas).map(function (p4) { return [p4[0], p4[1], 2 + Math.floor(r() * 4)]; });
        var entidad = pares(o.entidad === undefined ? 26000 : o.entidad).map(function (p5) { return [p5[0], p5[1], +(r() * 0.25).toFixed(2)]; });

        var minX = Infinity, minY = Infinity, minZ = Infinity, maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
        for (var u = 0; u < n; u++) {
            minX = Math.min(minX, x[u]); maxX = Math.max(maxX, x[u]);
            minY = Math.min(minY, y[u]); maxY = Math.max(maxY, y[u]);
            minZ = Math.min(minZ, zc[u]); maxZ = Math.max(maxZ, zc[u]);
        }
        var revision = 'banco-' + n + '-' + (o.semilla || 1);
        return {
            grafo: {
                revision: revision, nodos: nodos, textos: textos, proyectos: proyectos,
                relaciones: { parecido: parecido, hermanas: hermanas, juntas: juntas },
                caja: [minX, minY, minZ, maxX, maxY, maxZ], recortado: false
            },
            entidad: { revision: revision, entidad: entidad }
        };
    }

    var api = { generarGrafo: generarGrafo };
    if (typeof module === 'object' && module.exports) module.exports = api;
    else g.GeneradorGrafo = api;
})(typeof self !== 'undefined' ? self : this);
