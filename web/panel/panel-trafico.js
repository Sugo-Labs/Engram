/*
 * SUGO Engram — Panel local: la tarjeta «Tráfico» de la sub-pestaña Colmena (define el global
 * EngramPanelTrafico).
 *
 * Las cifras y el reparto en días o meses los calcula el demonio: aquí solo se pintan. Todo texto va
 * por textContent y las barras son nodos SVG. Usa las ayudas de panel.js ($, fetchJSON, datoEstado,
 * subtituloEstado), que se llaman ya cargado el panel.
 */
(function (g) {
    'use strict';

    var RUTA = '/api/hive/trafico?dias=';
    var PERIODOS = ['7', '30', 'todo'];
    var SVG = 'http://www.w3.org/2000/svg';
    var ANCHO = 420;          // unidades del viewBox
    var ALTO = 96;            // alto de la barra más alta
    var BASE = ALTO + 16;     // deja sitio a la cifra sobre la barra más alta
    var BARRA = 22;
    var MAX_ROTULADAS = 12;   // con más barras no caben una cifra y una etiqueta por barra
    var CADA = 5;
    var COLUMNA_HOLGADA = 42; // por debajo, «sáb 19» se parte en dos líneas
    var MARGEN = 20;          // media etiqueta: lo que separa un texto centrado del borde
    var DIAS = ['domingo', 'lunes', 'martes', 'miércoles', 'jueves', 'viernes', 'sábado'];
    var MESES = ['enero', 'febrero', 'marzo', 'abril', 'mayo', 'junio', 'julio', 'agosto',
        'septiembre', 'octubre', 'noviembre', 'diciembre'];

    var periodo = '7';
    var turno = 0;            // descarta la respuesta de una petición que ya no es la última
    var desactivada = Promise.resolve(false);

    function elemento(etiqueta, clase, texto) {
        var e = document.createElement(etiqueta);
        if (clase) e.className = clase;
        if (texto !== undefined) e.textContent = texto;
        return e;
    }

    function nodo(etiqueta, atributos, texto) {
        var e = document.createElementNS(SVG, etiqueta);
        Object.keys(atributos).forEach(function (k) { e.setAttribute(k, atributos[k]); });
        if (texto !== undefined) e.textContent = texto;
        return e;
    }

    function cifraLegible(n) { return n.toLocaleString('es-ES'); }

    function plural(n, uno, varios) { return n === 1 ? uno : varios; }

    function contar(n, uno, varios) { return cifraLegible(n) + ' ' + plural(n, uno, varios); }

    /** Las partes de un `AAAA-MM-DD`, sin pasar por husos horarios. */
    function partes(iso) {
        var p = iso.split('-').map(Number);
        return { anyo: p[0], mes: p[1] - 1, dia: p[2], semana: new Date(p[0], p[1] - 1, p[2]).getDay() };
    }

    function fechaCorta(iso) { return iso.split('-').reverse().join('/'); }

    function nombreCompleto(iso, porMes) {
        var f = partes(iso);
        if (porMes) return MESES[f.mes] + ' de ' + f.anyo;
        return DIAS[f.semana] + ' ' + f.dia + ' de ' + MESES[f.mes] + ' de ' + f.anyo;
    }

    /** Líneas de la etiqueta bajo una barra. */
    function etiqueta(iso, hoy, porMes, estrecha) {
        var f = partes(iso);
        if (porMes) return [MESES[f.mes].slice(0, 3)];
        if (iso === hoy) return ['hoy'];
        var corto = DIAS[f.semana].slice(0, 3);
        return estrecha ? [corto, String(f.dia)] : [corto + ' ' + f.dia];
    }

    /** Antes de `primer_dia` no se contaba nada: un 0 diría que no hubo tráfico. */
    function sinDatos(tramoDesde, d) {
        if (d.primer_dia === null) return true;
        var largo = d.tramo === 'mes' ? 7 : 10;
        return tramoDesde.slice(0, largo) < d.primer_dia.slice(0, largo);
    }

    function centrado(x) { return Math.max(MARGEN, Math.min(ANCHO - MARGEN, x)); }

    /** La barra con las esquinas de arriba redondeadas. */
    function trazo(centro, ancho, altura) {
        var r = Math.min(4, altura, ancho / 2);
        var x = centro - ancho / 2;
        var y = BASE - altura;
        return 'M' + x + ',' + BASE + 'V' + (y + r) + 'q0,-' + r + ' ' + r + ',-' + r +
            'H' + (x + ancho - r) + 'q' + r + ',0 ' + r + ',' + r + 'V' + BASE + 'z';
    }

    function grafica(d, campo, titulo, maximo) {
        var porMes = d.tramo === 'mes';
        var rotulo = titulo + (porMes ? ' por mes' : ' por día');
        var n = d.serie.length;
        var paso = ANCHO / n;
        var muchas = n > MAX_ROTULADAS;
        var estrecha = !muchas && !porMes && paso < COLUMNA_HOLGADA;
        var alto = BASE + (estrecha ? 40 : 24);

        var masAlta = -1;
        d.serie.forEach(function (t, i) {
            if (!sinDatos(t.desde, d) && (masAlta < 0 || t[campo] >= d.serie[masAlta][campo])) masAlta = i;
        });

        var hablado = d.serie.map(function (t) {
            return nombreCompleto(t.desde, porMes) + ', ' +
                (sinDatos(t.desde, d) ? 'sin datos' : cifraLegible(t[campo]));
        });
        var svg = nodo('svg', {
            viewBox: '0 0 ' + ANCHO + ' ' + alto,
            role: 'img',
            'aria-label': rotulo + ': ' + hablado.join('; ')
        });
        svg.appendChild(nodo('line', { x1: 0, x2: ANCHO, y1: BASE, y2: BASE, 'class': 'trafico-eje' }));

        d.serie.forEach(function (t, i) {
            var falta = sinDatos(t.desde, d);
            var valor = falta ? 0 : t[campo];
            var centro = i * paso + paso / 2;
            var altura = valor ? Math.max(2, valor / maximo * ALTO) : 0;
            var grupo = nodo('g', {});
            grupo.appendChild(nodo('title', {}, nombreCompleto(t.desde, porMes) + ': ' +
                (falta ? 'sin datos' : cifraLegible(valor))));
            grupo.appendChild(nodo('rect', { x: i * paso, y: 0, width: paso, height: alto, 'class': 'trafico-zona' }));
            if (altura) {
                grupo.appendChild(nodo('path', { d: trazo(centro, Math.min(BARRA, paso * 0.65), altura), 'class': 'trafico-barra' }));
            }
            if (falta || !muchas || i === masAlta) {
                // Las rayas van una por columna: apartarlas del borde las juntaría.
                grupo.appendChild(nodo('text', { x: falta ? centro : centrado(centro), y: BASE - altura - 5, 'class': 'trafico-valor' },
                    falta ? '–' : cifraLegible(valor)));
            }
            // Contando desde la última, «hoy» sale siempre y las etiquetas quedan equidistantes.
            if (!muchas || (n - 1 - i) % CADA === 0) {
                etiqueta(t.desde, d.hoy, porMes, estrecha).forEach(function (linea, j) {
                    grupo.appendChild(nodo('text', { x: centrado(centro), y: BASE + 18 + j * 14, 'class': 'trafico-dia' }, linea));
                });
            }
            svg.appendChild(grupo);
        });

        var figura = elemento('figure', 'trafico-figura');
        figura.appendChild(elemento('figcaption', '', rotulo));
        figura.appendChild(svg);
        return figura;
    }

    function cifra(valor, rotulo, detalle) {
        var c = elemento('div', 'metrica');
        c.appendChild(elemento('span', 'metrica-valor', cifraLegible(valor)));
        c.appendChild(elemento('span', 'metrica-etiqueta', rotulo));
        c.appendChild(elemento('span', 'trafico-detalle', detalle));
        return c;
    }

    function grupo(titulo, cifras, figura) {
        var s = elemento('section', 'trafico-grupo');
        s.appendChild(elemento('h3', '', titulo));
        var fila = elemento('div', 'metricas');
        cifras.forEach(function (c) { fila.appendChild(c); });
        s.appendChild(fila);
        s.appendChild(figura);
        return s;
    }

    /** El aviso sobre lo que las cifras no cubren, o null si cubren el periodo entero. */
    function nota(d) {
        if (d.primer_dia === null) return 'Todavía no hay cifras: se empieza a contar cuando la Colmena se conecta.';
        // «Todo» no tiene principio: las entregas guardadas pueden ser anteriores a la cuenta.
        if (d.periodo !== 'todo' && d.primer_dia <= d.serie[0].desde) return null;
        return 'Se cuenta desde el ' + fechaCorta(d.primer_dia) + '. Las memorias entregadas ya se guardaban de antes.';
    }

    function todoACero(d) {
        var sueltas = [d.pides, d.das, d.perdidas].every(function (bloque) {
            return Object.keys(bloque).every(function (k) { return !bloque[k]; });
        });
        return sueltas && d.serie.every(function (t) { return !t.enviadas && !t.recibidas; });
    }

    function pintar(cont, d) {
        var pides = d.pides;
        var das = d.das;
        var maximo = d.serie.reduce(function (m, t) { return Math.max(m, t.enviadas, t.recibidas); }, 1);
        cont.textContent = '';
        var aviso = nota(d);
        if (aviso) cont.appendChild(elemento('p', 'trafico-nota', aviso));

        var dos = elemento('div', 'trafico-dos');
        dos.appendChild(grupo('Lo que pides a tus compañeros', [
            cifra(pides.enviadas, plural(pides.enviadas, 'pregunta enviada', 'preguntas enviadas'),
                cifraLegible(pides.con_respuesta) + ' con respuesta'),
            cifra(pides.memorias, plural(pides.memorias, 'memoria recibida', 'memorias recibidas'),
                'de ' + contar(pides.companeros, 'compañero', 'compañeros'))
        ], grafica(d, 'enviadas', 'Preguntas enviadas', maximo)));
        dos.appendChild(grupo('Lo que das', [
            cifra(das.recibidas, plural(das.recibidas, 'pregunta recibida', 'preguntas recibidas'),
                contar(das.contestables, 'la pudiste contestar', 'las pudiste contestar')),
            cifra(das.memorias, plural(das.memorias, 'memoria entregada', 'memorias entregadas'),
                'a ' + contar(das.companeros, 'compañero', 'compañeros'))
        ], grafica(d, 'recibidas', 'Preguntas recibidas', maximo)));
        cont.appendChild(dos);

        cont.appendChild(subtituloEstado('Lo que se ha perdido'));
        var perdido = elemento('div', 'estado-cuerpo trafico-perdido');
        perdido.appendChild(datoEstado('Preguntas que no salieron por falta de conexión', cifraLegible(d.perdidas.sin_conexion)));
        perdido.appendChild(datoEstado('Entregas cortadas a medias', cifraLegible(d.perdidas.cortadas)));
        perdido.appendChild(datoEstado('Preguntas recibidas que no se pudieron atender', cifraLegible(d.perdidas.sin_atender)));
        cont.appendChild(perdido);
    }

    /**
     * @param {boolean} porEntrada Solo al entrar o refrescar puede ocultarse la tarjeta: al cambiar
     *        de periodo desaparecería con ella el selector con el que volver.
     */
    function cargar(porEntrada) {
        var mio = ++turno;
        $('trafico-cuerpo').textContent = 'Cargando…';
        return Promise.all([fetchJSON(RUTA + periodo), desactivada]).then(function (r) {
            var cont = $('trafico-cuerpo');
            // Sin contenedor, el bloqueo por inactividad ya ha vaciado la página.
            if (mio !== turno || !cont) return;
            pintar(cont, r[0]);
            $('trafico-tarjeta').hidden = porEntrada && r[1] && todoACero(r[0]);
        }).catch(function (e) {
            var cont = $('trafico-cuerpo');
            if (mio !== turno || !cont) return;
            cont.textContent = 'No se pudo leer el tráfico: ' + e.message;
            $('trafico-tarjeta').hidden = false;
        });
    }

    function marcar() {
        PERIODOS.forEach(function (p) {
            var b = $('trafico-periodo-' + p);
            b.classList.toggle('activa', p === periodo);
            b.setAttribute('aria-pressed', String(p === periodo));
        });
    }

    PERIODOS.forEach(function (p) {
        document.getElementById('trafico-periodo-' + p).addEventListener('click', function () {
            periodo = p;
            marcar();
            cargar(false);
        });
    });

    /**
     * Al entrar en la sub-pestaña y con «Refrescar».
     *
     * @param {Promise<{estado: string}>} estadoColmena La respuesta de `/api/hive/status`, que pide
     *        quien llama: con la colmena desactivada y sin cifras no hay tarjeta.
     */
    function abrir(estadoColmena) {
        desactivada = estadoColmena.then(
            function (st) { return st.estado === 'desactivada'; },
            function () { return false; });
        marcar();
        return cargar(true);
    }

    g.EngramPanelTrafico = { abrir: abrir };
})(window);
