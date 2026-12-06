# Instrucciones para trabajar en ROMKit

- Studio, Translator y el núcleo compartido están en `src/`. Mantén los lectores de formatos en el núcleo y las utilidades independientes en `tools/`.
- Conserva las ROM y las extracciones originales al analizar o exportar. Publica las salidas en archivos nuevos una vez completadas y verificadas.
- Evita enlaces simbólicos y rutas que salgan del directorio de trabajo. Limita memoria, dimensiones, profundidad, expansión y número de entradas. Propaga la cancelación y conserva los avisos.
- Al sustituir recursos, conserva los metadatos y las regiones intactas. Si el formato requiere ajustar punteros, tamaños o índices, comprueba cada parte de la salida con el lector.
- Valida con recursos sintéticos. Mantén fuera de Git las ROM, extracciones y exportaciones locales. Limita el envío de textos a los servicios que el usuario autorice para las sugerencias de traducción.
- Para validar un ejecutable de Windows, comprueba la salida de `--smoke-test <informe.json>` y que el informe nuevo confirme la ventana, `frozen: true` y la plataforma `windows`.

## Migración a Rust

- Sigue la matriz de [docs/rust-migration.md](docs/rust-migration.md). Mantén el legado como oráculo hasta pasar la puerta de paridad de cada herramienta. El Gestor de ROMs ya está en Rust; no lo reescribas ni cambies su ubicación en un PR ajeno.
- Empieza por detección de inglés y PSP. Separa lectura de imagen, formatos de recursos, códecs, clasificación y escritura. Ningún formato pasa a escritor sin round-trip positivo y casos negativos.
- Congela el contrato de proyecto salvo migración explícita: JSONL/TOML, IDs, tokens, notas y campos desconocidos. No trunques ni sustituyas caracteres en silencio. Para desbordamiento, bloquea salvo que el writer del formato pueda reconstruir y verificar la salida.
- Conserva las muestras de juegos localmente y fuera de Git. Las pruebas del repositorio usan material sintético o redistribuible. Mantén licencias y configuración por herramienta; no transfieras claves ni rutas privadas.
- Para cambios en el workspace Rust, ejecuta el formato, clippy y cargo test --workspace --locked con el manifiesto rust/Cargo.toml. Registra por separado pruebas unitarias, paridad, aplicación Windows real y prueba en emulador. No las des por realizadas sin evidencia.
