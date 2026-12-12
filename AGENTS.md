# Instrucciones para trabajar en ROMKit

- El código está en `src/rust/` (workspace con Studio, Translator, Scraper, Retro M3U Organizer, Gestor de ROMs, el núcleo `romkit-core`, la ventana común `romkit-shell` y el piloto `romkit-language`). Los iconos comunes están en `src/rust/assets/`. Mantén los lectores de formatos en el núcleo.
- La compilación de las aplicaciones está en `packaging/` (`packaging/build.ps1`). No pongas scripts de compilación junto al código; las salidas van a `build/` y `dist/`, fuera de Git.
- Conserva las ROM y las extracciones originales al analizar o exportar. Publica las salidas en archivos nuevos una vez completadas y verificadas.
- Evita enlaces simbólicos y rutas que salgan del directorio de trabajo. Limita memoria, dimensiones, profundidad, expansión y número de entradas. Propaga la cancelación y conserva los avisos.
- Al sustituir recursos, conserva los metadatos y las regiones intactas. Si el formato requiere ajustar punteros, tamaños o índices, comprueba cada parte de la salida con el lector.
- Valida con recursos sintéticos. Mantén fuera de Git las ROM, extracciones y exportaciones locales. Limita el envío de textos a los servicios que el usuario autorice (sugerencias de traducción, Libretro, SteamGridDB).
- `tests/parity/reference` es la referencia congelada que generó la edición Base (Python) antes de retirarla. No la regeneres: solo cambia ante un cambio deliberado de comportamiento, con su diff revisado y documentado.
- Para validar un ejecutable de Windows, compílalo con `packaging/build.ps1` y comprueba que el informe de `--smoke-test` confirme que la ventana WebView2 cargó la interfaz en la plataforma `windows`.

## Desarrollo en Rust

- Sigue la matriz de [docs/rust-migration.md](docs/rust-migration.md).
- Empieza por detección de inglés y PSP. Separa lectura de imagen, formatos de recursos, códecs, clasificación y escritura. Ningún formato pasa a escritor sin round-trip positivo y casos negativos.
- Congela el contrato de proyecto salvo migración explícita: JSONL/TOML, IDs, tokens, notas y campos desconocidos. No trunques ni sustituyas caracteres en silencio. Para desbordamiento, bloquea salvo que el writer del formato pueda reconstruir y verificar la salida.
- Conserva las muestras de juegos localmente y fuera de Git. Las pruebas del repositorio usan material sintético o redistribuible. Mantén licencias y configuración por herramienta; no transfieras claves ni rutas privadas.
- Ejecuta el formato, clippy y `cargo test --workspace --locked` con el manifiesto `src/rust/Cargo.toml`. El Gestor de ROMs (`crates/gestor-roms`) no sigue rustfmt ni está limpio de clippy: no lo reformatees en un cambio ajeno. Registra por separado pruebas unitarias, paridad, aplicación Windows real y prueba en emulador. No las des por realizadas sin evidencia.
