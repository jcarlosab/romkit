# ROMKit

Herramientas para inspeccionar y organizar ROMs.

- **Studio** analiza imágenes, extrae recursos de ISO de PSP, busca textos e imágenes y exporta proyectos de traducción. Admite la sustitución de PNG compatibles y la creación de parches BPS.
- **Translator** abre proyectos de Studio para editar, guardar y validar textos.

[Studio Base para Windows](https://github.com/jcarlosab/romkit/releases/download/v1.2.2/ROMKit-Studio-Base-1.2.2-windows-x64.exe) · [Translator para Windows](https://github.com/jcarlosab/romkit/releases/download/v1.2.2/ROMKit-Translator-1.2.2-windows-x64.exe)

## Ejecutar desde el código

Con Python 3.13 o posterior y uv, ejecuta estos comandos desde la raíz del repositorio.

```sh
uv sync --locked
uv run romkit-studio
uv run romkit-translator
```

## Utilidades

- [Gestor de ROMs](tools/gestor-roms/README.md) para detectar duplicados, verificar ROMs y gestionar partidas y trucos.
- [ROMKit Scraper](tools/scraper/README.md) para buscar carátulas.
- [Retro M3U Organizer](tools/m3u-organizer/README.md) para organizar juegos multidisco.

Studio, Translator y su núcleo se distribuyen bajo la [licencia MIT](LICENSE). Las utilidades conservan sus propios términos.
