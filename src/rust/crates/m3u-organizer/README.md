# Retro M3U Organizer

Organiza juegos multidisco de PlayStation, SEGA Saturn y Dreamcast y genera listas `.m3u` con rutas relativas. Es la versión Rust de la utilidad; la de Python se retiró tras comprobar la paridad.

## Uso

- **Modo automático:** elige una carpeta; se agrupan los discos por marcadores como `(Disc 1)`, `[CD 2]` o `- D3`. Marca los juegos y genera sus listas.
- **Modo manual:** añade los discos, ordénalos, escribe el nombre del juego y elige la carpeta de destino.

Al generar, los discos se mueven a una subcarpeta con el nombre del juego y el `.m3u` se crea junto a ella:

```text
Final Fantasy VII.m3u
Final Fantasy VII/
  Final Fantasy VII (Disc 1).chd
  Final Fantasy VII (Disc 2).chd
```

Admite `.chd`, `.bin`, `.cue`, `.iso`, `.gdi`, `.cdi`, `.ccd` y `.img`. Revisa los archivos auxiliares de los formatos que los necesiten (por ejemplo, los `.bin` a los que apunta un `.cue`).

### Seguridad

- No sobrescribe discos ni listas existentes, ni entra en subcarpetas o enlaces simbólicos.
- Rechaza nombres de juego que no sean un nombre de archivo válido en Windows o que salgan de la carpeta de destino.
- Si dos archivos tienen el mismo número de disco, el juego queda bloqueado hasta resolverlo.
- Si un movimiento falla, devuelve los discos ya movidos a su sitio; el `.m3u` se escribe al final, tras verificarlo.

## Línea de órdenes

```powershell
& "dist/m3u-organizer/Retro M3U Organizer.exe" --scan D:\roms\psx
```

`--scan` muestra en JSON los juegos encontrados sin mover nada. `--smoke-test <informe.json>` abre la ventana y escribe un informe al cargar la interfaz.

La ventana usa WebView2 (incluido en Windows 10/11) y guarda sus datos en `%LOCALAPPDATA%\RetroM3UOrganizer\WebView2`.

## Compilar

```powershell
powershell -ExecutionPolicy Bypass -File packaging/build.ps1 m3u-organizer
```

## Licencia

GPL-3.0. Consulta [LICENSE](LICENSE).
