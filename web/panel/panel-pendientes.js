/*
 * SUGO Engram — Panel local: la pestaña Pendientes (define el global EngramPanelPendientes).
 *
 * Qué está vencido, pospuesto o en espera (y de quién) lo dice el demonio: aquí solo se pinta y se
 * pide. Todo texto va por textContent. Usa las ayudas de panel.js ($, fetchJSON, mostrarError),
 * que se llaman ya cargado el panel.
 */
(function (g) {
    'use strict';

    var RUTA = '/api/pendientes';
    var ABIERTOS_HASTA = 20;  // con más pendientes en total, los proyectos salen plegados
    var datos = null;        // última lista del demonio
    var abiertos = new Map(); // lo que la persona abrió o cerró: cada pintado reconstruye los bloques
    var posponiendo = null;  // id con las opciones de posponer a la vista
    var ocupado = false;     // una acción en marcha: no se admite otra
    var turno = 0;           // descarta la respuesta de una carga que ya no es la última

    function elemento(etiqueta, clase, texto) {
        var e = document.createElement(etiqueta);
        if (clase) e.className = clase;
        if (texto !== undefined) e.textContent = texto;
        return e;
    }

    function boton(texto, clase, pulsar) {
        var b = elemento('button', 'boton' + (clase ? ' ' + clase : ''), texto);
        b.type = 'button';
        b.disabled = ocupado;
        b.addEventListener('click', pulsar);
        return b;
    }

    function plegable(clase, clave, deEntrada) {
        var d = elemento('details', clase);
        var guardado = abiertos.get(clave);
        d.open = guardado === undefined ? deEntrada : guardado;
        // Abrirlo al pintar también lanza `toggle`: solo se guarda lo que se aparta de la entrada.
        d.addEventListener('toggle', function () {
            if (d.open !== deEntrada || abiertos.has(clave)) abiertos.set(clave, d.open);
        });
        return d;
    }

    function fecha(ms) { return new Date(ms).toLocaleDateString('es-ES'); }

    function contar(n, uno, varios) { return n + ' ' + (n === 1 ? uno : varios); }

    function ficha(p) { return '#' + p.id + ' · ' + p.titulo; }

    /** Quién firma, dicho a la persona que mira: «usuario» es ella. */
    function firma(quien) { return quien === 'usuario' ? 'ti' : quien; }

    /** Principio (hora local) del día que cae `dias` y `meses` después de hoy. */
    function dentroDe(dias, meses) {
        var d = new Date(Date.now());
        d.setHours(0, 0, 0, 0);
        // Sin el recorte al último día, un mes después del 31 de enero caería en marzo.
        var dia = d.getDate();
        d.setDate(1);
        d.setMonth(d.getMonth() + meses);
        var ultimo = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
        d.setDate(Math.min(dia, ultimo) + dias);
        return d.getTime();
    }

    /** `AAAA-MM-DD` de un selector de fecha, en hora local; null si no hay fecha. */
    function diaElegido(texto) {
        var m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(texto || '');
        return m ? new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])).getTime() : null;
    }

    function paraSelector(ms) {
        var d = new Date(ms);
        var dos = function (n) { return (n < 10 ? '0' : '') + n; };
        return d.getFullYear() + '-' + dos(d.getMonth() + 1) + '-' + dos(d.getDate());
    }

    function estado(texto, reintentar) {
        var cont = $('pend-estado');
        cont.textContent = texto;
        cont.hidden = !texto;
        if (reintentar) cont.appendChild(boton('Reintentar', '', cargar));
    }

    function aviso(texto) {
        var cont = $('pend-aviso');
        cont.textContent = texto;
        cont.hidden = !texto;
    }

    /** El rechazo del demonio, dicho a la persona: el de reabrir está escrito para el modelo. */
    function enLlano(motivo) {
        return /no está entre los cerrados/.test(motivo)
            ? 'Ese pendiente ya no está entre los cerrados: puede que ya se haya reabierto. Actualiza la lista.'
            : motivo;
    }

    /** Lo que se cuenta tras una acción, nombrando a los que iban después. */
    function frase(cuerpo, r) {
        var cabeza = {
            hecho: 'Hecho: ',
            descartar: 'Descartado: ',
            reabrir: 'Otra vez en la lista: ',
            posponer: 'Pospuesto hasta el ' + (cuerpo.hasta ? fecha(cuerpo.hasta) : '') + ': '
        }[cuerpo.accion] + ficha(r) + '.';
        if (!r.siguientes || !r.siguientes.length) return cabeza;
        var lista = r.siguientes.map(ficha).join(', ');
        var rotulo = {
            hecho: ' Ahora toca: ' + lista + '.',
            descartar: ' Dependía de este: ' + lista + '. Decide si sigue teniendo sentido.',
            reabrir: ' Vuelven a esperar a este: ' + lista + '.'
        }[cuerpo.accion];
        return cabeza + (rotulo || '');
    }

    function actuar(cuerpo) {
        if (ocupado) return Promise.resolve();
        ocupado = true;
        aviso('');
        limpiarError();
        pintar();
        return fetchJSON(RUTA, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(cuerpo)
        }).then(function (r) {
            posponiendo = null;
            aviso(frase(cuerpo, r));
        }, function (e) {
            mostrarError(enLlano(e.message));
        }).then(function () {
            ocupado = false;
            return cargar();
        });
    }

    function opcionesDePosponer(p) {
        var fila = elemento('div', 'pend-acciones');
        var posponer = function (hasta) { return actuar({ accion: 'posponer', id: p.id, hasta: hasta }); };
        fila.appendChild(boton('Mañana', '', function () { return posponer(dentroDe(1, 0)); }));
        fila.appendChild(boton('Una semana', '', function () { return posponer(dentroDe(7, 0)); }));
        fila.appendChild(boton('Un mes', '', function () { return posponer(dentroDe(0, 1)); }));
        var selector = elemento('input', 'control pend-fecha');
        selector.type = 'date';
        selector.min = paraSelector(dentroDe(1, 0));
        selector.setAttribute('aria-label', 'Elegir fecha');
        fila.appendChild(selector);
        fila.appendChild(boton('Posponer a esa fecha', '', function () {
            var hasta = diaElegido(selector.value);
            if (hasta === null) { mostrarError('Elige una fecha.'); return undefined; }
            return posponer(hasta);
        }));
        return fila;
    }

    function etiquetas(p) {
        var e = [];
        if (p.vencido) e.push('vencido el ' + fecha(p.vence));
        if (p.espera === 'usuario') e.push('espera tu respuesta');
        if (p.pospuesto_hasta) e.push('pospuesto hasta el ' + fecha(p.pospuesto_hasta));
        if (p.esperando_a) e.push('después del #' + p.esperando_a.id);
        if (p.condicion) e.push('con condición');
        return e;
    }

    function lineas(p) {
        var l = [];
        if (p.condicion) l.push('Cuando: ' + p.condicion);
        if (p.esperando_a) l.push('Espera a ' + '#' + p.esperando_a.id + (p.esperando_a.titulo ? ' · ' + p.esperando_a.titulo : ''));
        if (p.vence && !p.vencido) l.push('Vence el ' + fecha(p.vence));
        var origen = 'Apuntado el ' + fecha(p.creado) + (p.apuntado_por ? ' por ' + firma(p.apuntado_por) : '');
        if (p.cambiado > p.creado) origen += ' · cambiado el ' + fecha(p.cambiado);
        l.push(origen);
        if (p.origen) l.push('Carpeta: ' + p.origen);
        if (p.veces_dicho) l.push('Se te ha dicho ' + contar(p.veces_dicho, 'vez', 'veces'));
        return l;
    }

    function bloquePendiente(p) {
        var bloque = plegable('pend-item', 'i:' + p.id, false);
        var cabecera = elemento('summary', 'pend-cabecera-item');
        cabecera.appendChild(elemento('span', 'pend-titulo', ficha(p)));
        etiquetas(p).forEach(function (t) { cabecera.appendChild(elemento('span', 'pend-etiqueta', t)); });
        bloque.appendChild(cabecera);

        var cuerpo = elemento('div', 'pend-cuerpo-item');
        // El título ya está entero en la cabecera: aquí solo el detalle propio.
        if (p.detalle) cuerpo.appendChild(elemento('div', 'pref-lesson', p.detalle));
        lineas(p).forEach(function (t) { cuerpo.appendChild(elemento('div', 'pref-nota', t)); });
        var acciones = elemento('div', 'pend-acciones');
        acciones.appendChild(boton('Hecho', 'boton-team', function () { return actuar({ accion: 'hecho', id: p.id }); }));
        acciones.appendChild(boton('Posponer', '', function () {
            posponiendo = posponiendo === p.id ? null : p.id;
            pintar();
        }));
        acciones.appendChild(boton('Descartar', 'boton-peligro', function () {
            if (!window.confirm('¿Descartar este pendiente?\n\n' + ficha(p))) return undefined;
            return actuar({ accion: 'descartar', id: p.id });
        }));
        cuerpo.appendChild(acciones);
        if (posponiendo === p.id) cuerpo.appendChild(opcionesDePosponer(p));
        bloque.appendChild(cuerpo);
        return bloque;
    }

    function bloqueProyecto(proyecto, deEntrada) {
        var bloque = plegable('pref-capa', 'p:' + proyecto.nombre, deEntrada);
        var cabecera = elemento('summary', 'pref-capa-cabecera');
        cabecera.appendChild(elemento('span', 'pref-capa-nombre', proyecto.nombre || 'Sin proyecto'));
        cabecera.appendChild(elemento('span', 'pref-nota',
            ' · ' + contar(proyecto.pendientes.length, 'pendiente', 'pendientes')));
        bloque.appendChild(cabecera);
        var cuerpo = elemento('div', 'pref-capa-cuerpo');
        proyecto.pendientes.forEach(function (p) { cuerpo.appendChild(bloquePendiente(p)); });
        bloque.appendChild(cuerpo);
        return bloque;
    }

    function tarjetaCerrado(c) {
        var t = elemento('div', 'pref-card');
        t.appendChild(elemento('div', 'pref-trigger', ficha(c)));
        if (c.detalle) t.appendChild(elemento('div', 'pref-lesson', c.detalle));
        var como = (c.como === 'descartado' ? 'Descartado' : 'Hecho') + ' el ' + fecha(c.cerrado_en) +
            (c.cerrado_por ? ' por ' + firma(c.cerrado_por) : '') + (c.proyecto ? ' · ' + c.proyecto : '');
        t.appendChild(elemento('div', 'pref-nota', como));
        if (c.prueba) t.appendChild(elemento('div', 'pref-nota', (c.como === 'descartado' ? 'Motivo: ' : 'Prueba: ') + c.prueba));
        var acciones = elemento('div', 'pend-acciones');
        acciones.appendChild(boton('Reabrir', '', function () { return actuar({ accion: 'reabrir', id: c.id }); }));
        t.appendChild(acciones);
        return t;
    }

    function pintar() {
        var listado = $('pend-listado');
        var cerrados = $('pend-cerrados');
        listado.textContent = '';
        cerrados.textContent = '';
        if (!datos) return;
        var total = datos.proyectos.reduce(function (n, p) { return n + p.pendientes.length; }, 0);
        datos.proyectos.forEach(function (p) { listado.appendChild(bloqueProyecto(p, total <= ABIERTOS_HASTA)); });
        $('pend-contador').textContent = contar(total, 'pendiente', 'pendientes');
        estado(total ? '' : 'No hay nada pendiente.');
        if (!datos.cerrados.length) return;
        var bloque = plegable('pref-capa', 'cerrados', false);
        var cabecera = elemento('summary', 'pref-capa-cabecera');
        cabecera.appendChild(elemento('span', 'pref-capa-nombre', 'Cerrados'));
        cabecera.appendChild(elemento('span', 'pref-nota', ' · últimos ' + datos.cerrados.length));
        bloque.appendChild(cabecera);
        var cuerpo = elemento('div', 'pref-capa-cuerpo');
        datos.cerrados.forEach(function (c) { cuerpo.appendChild(tarjetaCerrado(c)); });
        bloque.appendChild(cuerpo);
        cerrados.appendChild(bloque);
    }

    function cargar() {
        var mio = ++turno;
        if (!datos) estado('Cargando…');
        return fetchJSON(RUTA).then(function (d) {
            if (mio !== turno) return;
            datos = d;
            pintar();
        }).catch(function (e) {
            if (mio !== turno) return;
            // Sin lista fresca no se enseña la vieja: sus botones podrían actuar sobre otra cosa.
            datos = null;
            pintar();
            $('pend-contador').textContent = '';
            estado('No se pudieron cargar los pendientes: ' + e.message, true);
        });
    }

    /** Al entrar en la pestaña: sin el aviso de la vez anterior y con la lista fresca. */
    function abrir() {
        aviso('');
        posponiendo = null;
        return cargar();
    }

    g.EngramPanelPendientes = { abrir: abrir };
})(window);
