# Gestor de ROMs

Un único ejecutable (`dist\gestor-roms\GestorRoms.exe`, Rust) con su propia ventana. La interfaz se
sirve en local (`http://127.0.0.1:8790`) y se muestra con Microsoft Edge WebView2, que viene con
Windows 10 y 11. Al cerrar la ventana se cierra el gestor. Si ya está abierto, lanzarlo otra vez trae
su ventana al frente.

Si WebView2 no está instalado, avisa y usa el navegador como antes: abre una consola que hay que dejar
abierta mientras lo uses. Los datos de WebView2 se guardan en `%LOCALAPPDATA%\GestorRoms\WebView2`.

**Carpeta de ROMs:** si la carpeta configurada no existe (o en el primer arranque no tiene
subcarpetas), se abre el selector de carpetas de Windows. Después se puede cambiar con
«Cambiar carpeta…» en la cabecera o en Guardados › Ajustes; se guarda en la configuración.

```
GestorRoms.exe                 usa la carpeta guardada (por defecto G:\Roms)
GestorRoms.exe "D:\Otra\Roms"  otra carpeta de ROMs
GestorRoms.exe --browser          en el navegador con consola, como antes
GestorRoms.exe --port 9000 --no-browser   solo el servidor, sin ventana ni navegador
```

## Pestañas

- **Resumen / Duplicados / Avisos / Biblioteca / Cuarentena**: dos tipos de grupo, separados.
  *Copia idéntica*: mismo contenido (mismo tamaño, hash rápido y hash completo), con la copia que
  se recomienda conservar. *Mismo juego, distinta versión*: mismo título y disco en el mismo
  sistema pero contenido distinto (revisión, región, traducción o hack); solo informa, con las
  etiquetas que distinguen cada archivo, y no recomienda ninguno. También avisa de archivos raros,
  mal ubicados o discos que faltan. Lo que muevas va a `G:\Roms\_Duplicados` y se puede restaurar.
- **Guardados**: partidas y save states de DuckStation, PPSSPP, Dolphin, Azahar/Citra, Vita3K,
  PCSX2, RetroArch… asociados a su ROM, con imagen (icono PSP, captura de PPSSPP y DuckStation,
  icono de tarjeta PS1), copias de seguridad con fecha, restauración y cuarentena.
- **Trucos**: busca en la base de datos pública de libretro (GitHub), muestra una vista previa y
  guarda los trucos en `Documentos\GestorRoms\Trucos\<Sistema>\<Juego>.cht` (formato RetroArch).
  Puedes añadir trucos propios y descargar de golpe los de todo un sistema. No hay fuente online
  para GameCube, PS2, 3DS ni Neo Geo CD (sí puedes añadirlos a mano).

Nada se borra sin pasar por una cuarentena (salvo quitar un truco de tu propio .cht, que pide confirmación).

## Archivos

- Datos de la ventana (WebView2): `%LOCALAPPDATA%\GestorRoms\WebView2`
- Configuración y caché: `%APPDATA%\GestorRoms\` (`config.json`, `roms_cache.json`)
- Copias y cuarentena de guardados: `Documentos\GestorRoms\Copias` y `\Cuarentena` (cambiables en Ajustes)

## Compilar

Forma parte del workspace `src/rust/`. Desde la raíz del repositorio:

```powershell
powershell -ExecutionPolicy Bypass -File packaging/build.ps1 gestor-roms
```

O solo con Cargo: `cargo build --release --locked --manifest-path src/rust/Cargo.toml -p gestor-roms`.
(La interfaz `index.html` va incrustada en el ejecutable.)

`packaging/build.ps1` publica el ejecutable solo si `--smoke-test` confirma que la ventana carga la
interfaz. La prueba se ejecuta con `APPDATA`, `LOCALAPPDATA` y el perfil de usuario en una carpeta
temporal, para no tocar tu configuración.
