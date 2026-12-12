# ROMKit

Herramientas para inspeccionar y organizar ROMs. Todas son aplicaciones de Windows escritas en Rust con una ventana WebView2 (incluido en Windows 10 y 11).

- **Studio** analiza imágenes, extrae recursos de ISO de PSP, busca textos e imágenes y exporta proyectos de traducción. Admite la sustitución de PNG compatibles y la creación de parches BPS.
- **Translator** abre proyectos de Studio para editar, guardar y validar textos.
- **[ROMKit Scraper](src/rust/crates/scraper/README.md)** busca carátulas en Libretro y SteamGridDB y las guarda para Cannoli, EmulationStation / RetroPie o ES-DE.
- **[Gestor de ROMs](src/rust/crates/gestor-roms/README.md)** detecta duplicados y gestiona partidas guardadas y trucos.
- **[Retro M3U Organizer](src/rust/crates/m3u-organizer/README.md)** organiza juegos multidisco.

Las versiones anteriores, en Python, siguen disponibles en las [publicaciones de GitHub](https://github.com/jcarlosab/romkit/releases) (por ejemplo, [Studio Base 1.2.2](https://github.com/jcarlosab/romkit/releases/download/v1.2.2/ROMKit-Studio-Base-1.2.2-windows-x64.exe)).

## Estructura

- `src/rust/`: workspace Rust (`crates/studio`, `crates/translator`, `crates/romkit-core`, `crates/romkit-shell`, `crates/scraper`, `crates/m3u-organizer`, `crates/gestor-roms`, `crates/romkit-language`) y los iconos comunes (`assets/`).
- `tests/parity/reference/`: referencia de paridad congelada que generó la versión Python antes de retirarla.
- `packaging/`: compilación de las aplicaciones (`build.ps1`).
- `build/` y `dist/`: intermedios y ejecutables generados; no se guardan en Git.

## Compilar y probar

Desde la raíz, con Rust instalado:

```powershell
cargo test --manifest-path src/rust/Cargo.toml --workspace --locked
```

```powershell
powershell -ExecutionPolicy Bypass -File packaging/build.ps1
```

Sin argumentos compila todo; también acepta `studio`, `translator`, `scraper`, `m3u-organizer` o `gestor-roms`. Cada ejecutable se publica en `dist/<app>/` solo si compila y pasa la prueba de arranque. Consulta [packaging/README.md](packaging/README.md).

El piloto de detección de idioma se ejecuta así:

```sh
printf '%s\n' 'Please wait here until the guard returns with your map.' 'Save' | cargo run --manifest-path src/rust/Cargo.toml --locked -p romkit-language
```

## Licencias

Studio, Translator y su núcleo se distribuyen bajo la [licencia MIT](LICENSE). Las utilidades conservan sus propios términos (Retro M3U Organizer, GPL-3.0).

## Migración a Rust

Consulta el [plan y matriz de paridad](docs/rust-migration.md) y el [seguimiento en Notion](https://app.notion.com/p/42efeb7738a88117986afa16f7fe49ea?pvs=204).
