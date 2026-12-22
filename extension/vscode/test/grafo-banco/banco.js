'use strict';
/*
 * Banco de pruebas de navegador del mapa. Hace de ANFITRIÓN: contesta al puente como lo haría el
 * panel de VS Code (misma conversación, ver puente.js), con un grafo generado o leído de un JSON, y
 * MIDE el repintado al girar y acercar con el pintor elegido (`?pintor=` o el selector; por defecto el
 * automático, como en la extensión). Criterios: 2D, < 50 ms con las tres clases fuertes y < 150 ms con
 * la de entidad (36); GPU, < 16 ms de p95 en ambos casos (35 y 51).
 *
 * MEDIDA: `js` es lo que tarda el código de pintado; `total` suma además la espera a que el pintor
 * termine (`pintor.esperar()`: la GPU, o el volcado de un píxel del 2D), que no deja fuera el
 * trabajo diferido. El criterio se evalúa sobre `total`.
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
    var selPintor = document.getElementById('banco-pintor');

    function aplicarTema(nombre) {
        var vars = VARIABLES[nombre] || VARIABLES.oscuro;
        Object.keys(vars).forEach(function (k) { document.documentElement.style.setProperty(k, vars[k]); });
        document.body.className = nombre === 'claro' ? 'vscode-light' : 'vscode-dark';
        selTema.value = nombre;
    }

    /** Un mensaje para la vista, en el turno siguiente como el postMessage del panel real. */
    function entregar(m) { setTimeout(function () { if (g.bancoEntrega) g.bancoEntrega(m); }, 0); }

    /** Lo que haría el panel: datos primero y, después, la entidad. */
    function enviarDatos() {
        if (!datos) return;
        entregar({ type: 'datos', datos: datos.grafo, clases: clasesGuardadas || undefined });
        setTimeout(function () { entregar({ type: 'entidad', revision: datos.entidad.revision, entidad: datos.entidad.entidad }); }, 30);
    }

    /** Mensajes de la vista al «anfitrión». */
    g.bancoRecibe = function (m) {
        // Como el panel real: los ajustes del usuario antes de los datos.
        if (m.type === 'listo' || m.type === 'recargar') entregar({ type: 'ajustes', animacion: params.get('animacion') !== '0' });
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

    /** Límites del criterio según el pintor activo: [fuertes, con entidad] en ms de p95 (35 y 36). */
    function limitesDelCriterio() {
        return instancia.pintor.nombre() === 'gpu' ? { fuertes: 16, conEntidad: 16, criterio: '35' } : { fuertes: 50, conEntidad: 150, criterio: '36' };
    }

    /**
     * Mide `pasos` repintados alternando giro y zoom de la cámara.
     * @param {Object<string, boolean>} clases Leyenda con la que medir.
     * @param {number} pasos
     * @returns {Promise<{pasos: number, js: Object, total: Object}>}
     */
    async function medir(clases, pasos) {
        instancia.ponerClases(clases);
        instancia.encajar();
        instancia.repintarAhora();
        await instancia.pintor.esperar();
        var js = [];
        var total = [];
        for (var k = 0; k < pasos; k++) {
            if (k % 2 === 0) instancia.girarPor(k % 4 === 0 ? 9 : -9, 5);
            else instancia.acercarPor(k % 4 === 1 ? -40 : 40);
            var t0 = performance.now();
            js.push(instancia.repintarAhora());
            await instancia.pintor.esperar();
            total.push(performance.now() - t0);
        }
        function resumen(v) {
            var suma = 0;
            v.forEach(function (x) { suma += x; });
            return { media: +(suma / v.length).toFixed(1), p95: +percentil(v, 0.95).toFixed(1), max: +Math.max.apply(null, v).toFixed(1) };
        }
        return { pasos: pasos, js: resumen(js), total: resumen(total) };
    }

    async function medirTodo() {
        var lineas = instancia.modelo.numLineas('parecido') + instancia.modelo.numLineas('hermanas') + instancia.modelo.numLineas('juntas');
        var fuertes = await medir({ parecido: true, hermanas: true, juntas: true, entidad: false }, 60);
        var conEntidad = await medir({ parecido: true, hermanas: true, juntas: true, entidad: true }, 60);
        var lim = limitesDelCriterio();
        var res = {
            pintor: instancia.pintor.nombre(),
            nodos: instancia.modelo.n, lineasFuertes: lineas, lineasEntidad: instancia.modelo.numLineas('entidad'),
            ventana: Math.round(instancia.caja.clientWidth) + 'x' + Math.round(instancia.caja.clientHeight),
            fuertes: fuertes, conEntidad: conEntidad,
            cumple: { criterio: lim.criterio, fuertes: fuertes.total.p95 < lim.fuertes, conEntidad: conEntidad.total.p95 < lim.conEntidad }
        };
        document.getElementById('resultado').textContent = JSON.stringify(res, null, 1);
        document.title = 'RESULTADO ' + JSON.stringify(res);
        return res;
    }

    function mostrarMedida(r) {
        var lim = limitesDelCriterio();
        document.getElementById('resultado').textContent = JSON.stringify(r, null, 1) + '\n' + instancia.pintor.nombre() + ': criterio ' + lim.criterio
            + ' (p95 total < ' + lim.fuertes + '/' + lim.conEntidad + ' ms)';
    }

    /** Espera a la entidad y, si se pidió la GPU, a que ya sea el pintor activo (llega después del primer dibujo con el 2D). */
    function cuandoEntidadLista(fn) {
        var intentos = 0;
        (function esperar() {
            var entidad = instancia.modelo.numLineas('entidad') !== null;
            var pintorListo = params.get('pintor') === '2d' || instancia.pintor.nombre() === 'gpu' || instancia.pintor.motivo();
            if ((entidad && pintorListo) || ++intentos > 400) fn();
            else setTimeout(esperar, 50);
        })();
    }

    document.getElementById('banco-tema').addEventListener('change', function (e) { aplicarTema(e.target.value); });
    document.getElementById('banco-generar').addEventListener('click', function () { ponerDatos(g.GeneradorGrafo.generarGrafo()); });
    document.getElementById('banco-medir-fuertes').addEventListener('click', function () {
        medir({ parecido: true, hermanas: true, juntas: true, entidad: false }, 60).then(mostrarMedida);
    });
    document.getElementById('banco-medir-entidad').addEventListener('click', function () {
        medir({ parecido: true, hermanas: true, juntas: true, entidad: true }, 60).then(mostrarMedida);
    });
    // Cambiar de pintor recarga la página con `?pintor=`: la elección se hace al crear la vista.
    selPintor.addEventListener('change', function (e) {
        var p = new URLSearchParams(location.search);
        p.set('pintor', e.target.value);
        location.search = p.toString();
    });
    document.getElementById('banco-fichero').addEventListener('change', function (e) {
        var f = e.target.files[0];
        if (!f) return;
        f.text().then(function (t) { ponerDatos(JSON.parse(t)); });
    });

    aplicarTema(params.get('tema') === 'claro' ? 'claro' : 'oscuro');
    var pintorPedido = ['gpu', '2d'].indexOf(params.get('pintor')) !== -1 ? params.get('pintor') : 'auto';
    selPintor.value = pintorPedido;
    instancia = g.GrafoVista.mapa.crear(document.getElementById('grafo'), g.GrafoVista.puente, { pintor: pintorPedido });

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
