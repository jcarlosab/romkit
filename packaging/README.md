# Compilación de las aplicaciones

Esta carpeta contiene solo lo necesario para compilar; el código está en `src/rust/`.

| App | Código | Paquete de Cargo | Salida |
| --- | --- | --- | --- |
| Studio | `src/rust/crates/studio` + `romkit-core` + `romkit-shell` | `studio` (incluye LICENSE) | `dist/studio/ROMKit Studio.exe` |
| Translator | `src/rust/crates/translator` + `romkit-core` + `romkit-shell` | `translator` (incluye LICENSE) | `dist/translator/ROMKit Translator.exe` |
| Scraper | `src/rust/crates/scraper` + `romkit-core` + `romkit-shell` | `scraper` | `dist/scraper/ROMKit Scraper.exe` |
| Retro M3U Organizer | `src/rust/crates/m3u-organizer` | `m3u-organizer` (incluye su LICENSE GPL-3.0) | `dist/m3u-organizer/Retro M3U Organizer.exe` |
| Gestor de ROMs | `src/rust/crates/gestor-roms` | `gestor-roms` | `dist/gestor-roms/GestorRoms.exe` |

## Uso

Desde la raíz del repositorio, con Rust instalado:

```powershell
powershell -ExecutionPolicy Bypass -File packaging/build.ps1
```

```powershell
powershell -ExecutionPolicy Bypass -File packaging/build.ps1 studio translator
```

`build.ps1`:

1. Compila con `cargo build --release --locked` y copia el ejecutable a `build/packaging/<app>/staging` (los intermedios de Rust quedan en `src/rust/target`).
2. Ejecuta `--smoke-test` y exige que la ventana WebView2 cargue la interfaz en la plataforma `windows`, con los datos de usuario aislados en una carpeta temporal y sin archivos de WebView2 junto al ejecutable. Los informes quedan en `build/packaging/smoke/<app>.json`.
3. Si todo ha ido bien, sustituye `dist/<app>/`. Si algo falla, la publicación anterior se conserva.

`build/` y `dist/` no se guardan en Git.
