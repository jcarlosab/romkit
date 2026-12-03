# Gestor de ROMs

Un único ejecutable (`dist\GestorRoms.exe`, Rust) que abre la interfaz en el navegador
(`http://127.0.0.1:8790`). Deja abierta la ventana de consola mientras lo uses; ciérrala para salir.
Si ya está abierto, al lanzarlo otra vez solo abre el navegador.

**Carpeta de ROMs:** si la carpeta configurada no existe (o en el primer arranque no tiene
subcarpetas), se abre el selector de carpetas de Windows. Después se puede cambiar con
«Cambiar carpeta…» en la cabecera o en Guardados › Ajustes; se guarda en la configuración.

```
GestorRoms.exe                 usa la carpeta guardada (por defecto G:\Roms)
GestorRoms.exe "D:\Otra\Roms"  otra carpeta de ROMs
GestorRoms.exe --port 9000 --no-browser
```

## Pestañas

- **Resumen / Duplicados / Avisos / Biblioteca / Cuarentena**: duplicados exactos (por contenido),
  varias versiones del mismo juego (se recomienda la más reciente: versión más alta y, si empatan,
  fecha más nueva), avisos de archivos raros, mal ubicados o discos que faltan. Lo que muevas va a
  `G:\Roms\_Duplicados` y se puede restaurar.
- **Guardados**: partidas y save states de DuckStation, PPSSPP, Dolphin, Azahar/Citra, Vita3K,
  PCSX2, RetroArch… asociados a su ROM, con imagen (icono PSP, captura de PPSSPP y DuckStation,
  icono de tarjeta PS1), copias de seguridad con fecha, restauración y cuarentena.
- **Trucos**: busca en la base de datos pública de libretro (GitHub), muestra una vista previa y
  guarda los trucos en `Documentos\GestorRoms\Trucos\<Sistema>\<Juego>.cht` (formato RetroArch).
  Puedes añadir trucos propios y descargar de golpe los de todo un sistema. No hay fuente online
  para GameCube, PS2, 3DS ni Neo Geo CD (sí puedes añadirlos a mano).

- **Verificar**: calcula el CRC32 y el SHA1 de cada ROM y los compara con las bases de datos
  No-Intro (cartuchos) y Redump (discos) de libretro-database. Clasifica cada ROM en: correcta
  (y su nombre oficial si el tuyo es distinto), distinta al original (el juego existe pero el
  contenido no coincide: traducción, parche o mal volcado), modificada (traducciones y hacks
  etiquetados), desconocida o no verificable. Tiene en cuenta la cabecera iNES de NES, la de
  copiador de SNES y el orden de bytes de N64. Los CSO de PSP se pueden descomprimir para
  verificarlos (opcional, lento). CHD, 7z y RVZ no se pueden verificar. Se puede importar un DAT
  oficial propio por sistema.

Nada se borra sin pasar por una cuarentena (salvo quitar un truco de tu propio .cht, que pide confirmación).

## Archivos

- Configuración y caché: `%APPDATA%\GestorRoms\` (`config.json`, `roms_cache.json`,
  `verify_cache.json`, bases de datos en `dats\`, DATs importados en `dats\propios\`)
- Copias y cuarentena de guardados: `Documentos\GestorRoms\Copias` y `\Cuarentena` (cambiables en Ajustes)

## Compilar

```
cargo build --release
```
(La interfaz `index.html` va incrustada en el ejecutable.)
