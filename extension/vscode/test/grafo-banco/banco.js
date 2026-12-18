'use strict';
/*
 * Banco de pruebas de navegador del mapa. Hace de ANFITRIÓN: contesta al puente como lo haría el
 * panel de VS Code (misma conversación, ver puente.js), con un grafo generado o leído de un JSON, y
 * MIDE el repintado al mover y ampliar (criterio 31: < 50 ms con las tres clases fuertes y < 150 ms
 * con la de entidad).
 *
 * MEDIDA: `js` es lo que tarda el código de pintado; `total` suma además un volcado de un píxel
 * (`getImageData`), que obliga al navegador a terminar de rasterizar y por tanto no deja fuera el
 * trabajo diferido de la GPU. El criterio se evalúa sobre `total`.
 */
(function (g) {
    'use strict';

    var VARIABLES = {
        oscuro: {
            '--vscode-editor-background': '#1e1e1e', '--vscode-foreground': '#cccccc', '--vscode-descriptionForeground': '#9d9d9d',
            '--vscode-panel-border': '#80808059', '--vscode-sideBar-background': '#252526',
            '--vscode-charts-red': '#f14c4c', '--vscode-charts-orange': '#d18616', '--vscode-charts-yellow': '#cca700',
            '--vscode-charts-green': '#89d185', '--vscode-charts-blue': '#3794ff', '--vscode-charts-purple': '#b180d7',
            '--vscode-terminal-ansiCyan': '#11a8cd', '--vscode-terminal-ansiMagenta': '#bc3fbc'
        },
        claro: {
            '--vscode-editor-background': '#ffffff', '--vscode-foreground': '#3b3b3b', '--vscode-descriptionForeground': '#717171',
            '--vscode-panel-border': '#80808059', '--vscode-sideBar-background': '#f3f3f3',
            '--vscode-charts-red': '#e51400', '--vscode-charts-orange': '#d18616', '--vscode-charts-yellow': '#bf8803',
            '--vscode-charts-green': '#388a34', '--vscode-charts-blue': '#1a85ff', '--vscode-charts-purple': '#652d90',
            '--vscode-terminal-ansiCyan': '#0598bc', '--vscode-terminal-ansiMagenta': '#bc05bc'
        }
    };

    var params = new URLSearchParams(location.search);
    var estado = document.getElementById('banco-estado');
    var selTema = document.getElementById('banco-tema');
    var datos = null; // {grafo, entidad}
    var clasesGuardadas = null;
    var instancia = null;

    function aplicarTema(nombre) {
        var vars = VARIABLES[nombre] || VARIABLES.oscuro;
        Object.keys(vars).forEach(function (k) { document.documentElement.style.setProperty(k, vars[k]); });
        document.body.className = nombre === 'claro' ? 'vscode-light' : 'vscode-dark';
        selTema.value = nombre;
    }

    /** Lo que haría el panel: datos primero y, después, la entidad. */
    function enviarDatos() {
        if (!datos) return;
        g.postMessage({ type: 'datos', datos: datos.grafo, clases: clasesGuardadas || undefined }, '*');
        setTimeout(function () { g.postMessage({ type: 'entidad', revision: datos.entidad.revision, entidad: datos.entidad.entidad }, '*'); }, 30);
    }

    /** Mensajes de la vista al «anfitrión». */
    g.bancoRecibe = function (m) {
        if (m.type === 'listo' || m.type === 'recargar') enviarDatos();
        else if (m.type === 'clases') clasesGuardadas = m.clases;
        else if (m.type === 'abrirDetalle') estado.textContent = 'La vista pide abrir el detalle del Spark ' + m.id;
    };

    function ponerDatos(d) {
        // Acepta la respuesta 7.1 sola o el envoltorio {grafo, entidad}.
        datos = d.grafo ? d : { grafo: d, entidad: { revision: d.revision, entidad: [] } };
        estado.textContent = datos.grafo.nodos.length + ' nodos';
        enviarDatos();
    }

    function percentil(v, p) {
        var s = v.slice().sort(function (a, b) { return a - b; });
        return s[Math.min(s.length - 1, Math.floor(s.length * p))];
    }

    /**
     * Mide `pasos` repintados alternando arrastre y ampliación sobre el centro del lienzo.
     * @param {Object<string, boolean>} clases Leyenda con la que medir.
     * @param {number} pasos
     * @returns {{pasos: number, js: Object, total: Object}}
     */
    function medir(clases, pasos) {
        instancia.ponerClases(clases);
        instancia.encajar();
        instancia.repintarAhora();
        var ctx = instancia.lienzo.getContext('2d');
        var r = instancia.lienzo.getBoundingClientRect();
        var js = [];
        var total = [];
        for (var k = 0; k < pasos; k++) {
            if (k % 2 === 0) instancia.moverPor(k % 4 === 0 ? 9 : -9, 5);
            else instancia.ampliarSobre(k % 4 === 1 ? 1.04 : 1 / 1.04, r.width / 2, r.height / 2);
            var t0 = performance.now();
            js.push(instancia.repintarAhora());
            ctx.getImageData(0, 0, 1, 1);
            total.push(performance.now() - t0);
        }
        function resumen(v) {
            var suma = 0;
            v.forEach(function (x) { suma += x; });
            return { media: +(suma / v.length).toFixed(1), p95: +percentil(v, 0.95).toFixed(1), max: +Math.max.apply(null, v).toFixed(1) };
        }
        return { pasos: pasos, js: resumen(js), total: resumen(total) };
    }

    function medirTodo() {
        var lineas = instancia.modelo.numLineas('parecido') + instancia.modelo.numLineas('hermanas') + instancia.modelo.numLineas('juntas');
        var fuertes = medir({ parecido: true, hermanas: true, juntas: true, entidad: false }, 60);
        var conEntidad = medir({ parecido: true, hermanas: true, juntas: true, entidad: true }, 60);
        var res = {
            nodos: instancia.modelo.n, lineasFuertes: lineas, lineasEntidad: instancia.modelo.numLineas('entidad'),
            ventana: Math.round(instancia.lienzo.clientWidth) + 'x' + Math.round(instancia.lienzo.clientHeight),
            fuertes: fuertes, conEntidad: conEntidad,
            cumple: { fuertes: fuertes.total.p95 < 50, conEntidad: conEntidad.total.p95 < 150 }
        };
        document.getElementById('resultado').textContent = JSON.stringify(res, null, 1);
        document.title = 'RESULTADO ' + JSON.stringify(res);
        return res;
    }

    function cuandoEntidadLista(fn) {
        var intentos = 0;
        (function esperar() {
            if (instancia.modelo.numLineas('entidad') !== null || ++intentos > 200) fn();
            else setTimeout(esperar, 50);
        })();
    }

    document.getElementById('banco-tema').addEventListener('change', function (e) { aplicarTema(e.target.value); });
    document.getElementById('banco-generar').addEventListener('click', function () { ponerDatos(g.GeneradorGrafo.generarGrafo()); });
    document.getElementById('banco-medir-fuertes').addEventListener('click', function () {
        var r = medir({ parecido: true, hermanas: true, juntas: true, entidad: false }, 60);
        document.getElementById('resultado').textContent = JSON.stringify(r, null, 1) + '\ncriterio 31 (< 50 ms, p95 total): ' + (r.total.p95 < 50 ? 'CUMPLE' : 'NO CUMPLE');
    });
    document.getElementById('banco-medir-entidad').addEventListener('click', function () {
        var r = medir({ parecido: true, hermanas: true, juntas: true, entidad: true }, 60);
        document.getElementById('resultado').textContent = JSON.stringify(r, null, 1) + '\ncriterio 31 (< 150 ms, p95 total): ' + (r.total.p95 < 150 ? 'CUMPLE' : 'NO CUMPLE');
    });
    document.getElementById('banco-fichero').addEventListener('change', function (e) {
        var f = e.target.files[0];
        if (!f) return;
        f.text().then(function (t) { ponerDatos(JSON.parse(t)); });
    });

    aplicarTema(params.get('tema') === 'claro' ? 'claro' : 'oscuro');
    instancia = g.GrafoVista.mapa.crear(document.getElementById('grafo'), g.GrafoVista.puente);

    // Clases con las que arranca la leyenda (?clases=parecido,hermanas): las demás quedan quitadas.
    // Se mandan junto a los datos, como haría el panel al restaurar lo guardado.
    var pedidas = params.get('clases');
    if (pedidas !== null) {
        var lista = pedidas.split(',');
        clasesGuardadas = {};
        ['parecido', 'hermanas', 'juntas', 'entidad'].forEach(function (c) { clasesGuardadas[c] = lista.indexOf(c) !== -1; });
    }

    /**
     * Carga un script de datos (p. ej. el datos.js de la herramienta mapa_de_un_fichero, que deja el
     * envoltorio {grafo, entidad} en self.DATOS_MAPA). Un <script src> sí funciona sobre file://,
     * donde fetch está bloqueado.
     */
    function cargarScriptDeDatos(ruta) {
        return new Promise(function (resolver, rechazar) {
            var s = document.createElement('script');
            s.onload = function () { resolver(g.DATOS_MAPA); };
            s.onerror = function () { rechazar(new Error('no se pudo cargar ' + ruta)); };
            s.src = ruta;
            document.head.appendChild(s);
        });
    }

    // Un JSON de la URL se lee con fetch: Chrome lo bloquea sobre file://. Sin servidor, usa
    // ?datosJs=, el selector de fichero o abre el navegador con --allow-file-access-from-files.
    var url = params.get('datos');
    var scriptDatos = params.get('datosJs');
    var inicio = scriptDatos
        ? cargarScriptDeDatos(scriptDatos)
        : url
            ? fetch(url).then(function (r) { return r.json(); })
            : Promise.resolve(g.GeneradorGrafo.generarGrafo());
    inicio.then(ponerDatos).then(function () {
        if (params.get('auto') === '1') cuandoEntidadLista(function () { setTimeout(medirTodo, 100); });
    }).catch(function (e) { estado.textContent = 'No se pudo cargar los datos: ' + e.message + ' (usa el selector de fichero).'; });
})(self);
