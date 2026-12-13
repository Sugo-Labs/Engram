# SUGO Engram — Reglas de arranque (carril PULL, agnóstico)

<!-- SEMILLA del carril PULL. El instalador (init-engram.js → generateAgentsMd) toma este
     texto y le ANEXA los reflejos del genoma (renderBlock('reflex') desde recursos/adn.json) al
     generar AGENTS.md / GEMINI.md. NO dupliques aquí el ADN ni el manual de las tools: el
     ADN vive SOLO en recursos/adn.json; cada tool trae su descripción por MCP. Mantén esto mínimo. -->

Tienes un servidor MCP `engram`: memoria asociativa persistente entre sesiones
(lo que un agente aprende hoy, otro lo recuerda mañana). Cada herramienta
(`recall`, `remember`, `supersede`, …) ya trae su manual en su propia descripción;
aquí va lo ÚNICO que no te llega solo: los HÁBITOS que disparas tú cada sesión.
El primero (adn-021) es el ARRANQUE: si tus preferencias del usuario NO están ya
en tu contexto (en este carril PULL no entran solas), cárgalas con
`get_preferences()` antes de nada. La REFERENCIA del genoma NO se carga al
arrancar: `get_adn(kind:'reference')` bajo demanda (pedir `'all'` duplicaría los
reflejos, que ya los tienes aquí).
