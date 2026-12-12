# Referencia de paridad

Salidas que generó la edición Base (Python) antes de retirarla. Las pruebas de `src/rust` las leen y exigen el mismo resultado; ya no se pueden regenerar, así que solo cambian ante un cambio deliberado de comportamiento, documentado con su diff.

## Qué contiene `reference/`

- `psp-synthetic.iso`: ISO PSP sintética de 67 584 bytes, creada con el reloj fijado (2000-01-01 UTC). No contiene datos de juegos.
- `psp-synthetic.json`: resumen de lo observable en cada paso, sin rutas absolutas:
  - `open`: SHA-256, tamaño y plataforma detectada.
  - `extract`: inventario de recursos.
  - `analyze`: recursos analizados, candidatos de texto y modo de detección.
  - `export`: candidatos marcados, unidades JSONL, hashes y árbol del proyecto editorial (sin `.romkit`).
  - `workspace`: metadatos que quedan en el workspace.
  - `translator`: edición, guardado y reapertura de la primera unidad con el orden y los IDs intactos.
  - `contracts`: casos negativos. Se **rechaza** un campo desconocido en el JSONL sin tocar el archivo.
  - `source_unchanged`: la ISO original no cambia (bytes y fecha).
- `psp-synthetic/project` y `psp-synthetic/edited`: `project.toml` y `text/main.jsonl` exportados y editados, para comparar byte a byte.
- `scanner-corpus.json`: 973 muestras sintéticas (frases y casos en el borde de cada regla, en las seis codificaciones, ruido y tablas) con los candidatos del escáner, los veredictos de plausibilidad e IDs estables.
- `m3u-corpus.json`: 4 302 nombres de archivo con lo que decide Retro M3U Organizer (extensión de disco, número de disco y nombre limpio).
- `translator-corpus.json`: 318 unidades con la validación, los controles y caracteres especiales, los planes de sustitución, `html.unescape` y las URL/respuestas de sugerencias de Translator.
- `images-corpus.json`: recursos sintéticos (GIM de los ocho formatos, PNG válidos y dañados, JPEG/GIF/BMP/WebP, BND/ZIP/gzip/zlib anidados) con el texto exacto de `imagenes.json` y el SHA-256 de cada imagen exportada.
- `rebuild-corpus.json`: una ISO PSP sintética (comprimida), los PNG editados y, por escenario, el SHA-256 de la ISO reconstruida o el error esperado.
- `scraper-corpus.json`: lo que decide ROMKit Scraper sin red: nombres normalizados, elecciones automáticas, búsquedas, ratios de parecido, respuestas simuladas de SteamGridDB y Libretro, `public_url`, y exportaciones/migraciones sobre árboles sintéticos con el resultado y el árbol final.
- `delta-corpus.json`: pares original/modificado generados con un LCG (sin binarios guardados), el SHA-256 de cada parche BPS y los errores ante parches alterados.

## Pruebas que la usan

`src/rust/crates/romkit-core/tests/parity.rs` recorre abrir → extraer → analizar → marcar → exportar → editar en Translator sobre `psp-synthetic.iso` y exige igualdad exacta de cada sección de `psp-synthetic.json` y de los archivos de `psp-synthetic/`. `scanner_corpus.rs`, `translator_corpus.rs`, `images_corpus.rs`, `rebuild_corpus.rs` y `delta_corpus.rs` comparan los corpus correspondientes; `crates/m3u-organizer/tests/parity.rs`, el de M3U, y `crates/scraper/tests/corpus.rs`, el de Scraper.

```powershell
cargo test --manifest-path src/rust/Cargo.toml --workspace --locked
```

Fuera de esta referencia: ejecutables de Windows (se comprueban con `packaging/build.ps1`) y pruebas en emulador.
