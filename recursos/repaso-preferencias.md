## Cómo guardar o cambiar una preferencia: el repaso

Guardar una preferencia no es añadir una línea: es repasar el conjunto entero y dejarlo mejor. Se hace así.

1. **Lee todas las capas en modo repaso.** Una llamada por capa: `get_preferences(capa: "<nombre>", repaso: true)`, la base incluida (`capa: "base"`). La lista de capas con su tamaño va arriba. Si una capa viene en varias partes, léelas todas: cada una dice cómo pedir la siguiente. Sin repasar todas en la revisión vigente, el motor rechaza la propuesta y te dice cuáles faltan.
2. **Decide la capa.** La base es para cómo quiere el usuario que se trabaje, siempre. Si la situación se reconoce por un lenguaje, una familia de proyecto o una actividad concreta, va a una capa. Si no hay capa que encaje, propón crearla (`crear_capa`) con su «cuándo» y, si hay ficheros que la delatan, sus patrones.
3. **Busca la misma regla en otro sitio.** Si ya existe, retócala o fúndela; no la dupliques. Busca también contradicciones con lo que ya está escrito y señálalas: no las resuelvas por tu cuenta.
4. **Toca solo lo que la regla nueva obligue.** No reescribas lo que ya funciona ni «aproveches» para limpiar. Cada entrada que desaparece lleva su destino y su motivo (`fundir`, `partir`, `retirar`).
5. **Comprueba cada «cuándo aplica».** Tiene que describir una situación reconocible («vas a escribir código Rust»), no un tema suelto.
6. **Propón, enseña y espera.** Llama a `set_preference` con `plan` y `revision`. El motor devuelve el «antes y después» y un token. Enséñale al usuario ese texto TAL CUAL, sin resumirlo, y espera su respuesta en otro turno. Solo con su sí, llama a `set_preference` con `confirmar: "<token>"`.

Operaciones del plan: `crear`, `retocar`, `mover`, `fundir`, `partir`, `retirar`, `ordenar`, `crear_capa`, `retocar_capa`, `retirar_capa` y `restaurar` (esta última va sola). Un plan es todo o nada. Si el motor dice que otra sesión guardó antes, vuelve a leer y a proponer.
