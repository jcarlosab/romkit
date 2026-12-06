# ROMKit · Migración a Rust

Decisión: migrar todas las herramientas manteniendo la funcionalidad. La edición Base actual es la referencia; las capacidades históricas retiradas no se darán por presentes ni se restaurarán en bloque. Esta rama añade una base Rust y un detector experimental, no sustituye ninguna aplicación.

## Inventario y puertas de paridad

| Herramienta | Base actual que conservar | Primera prueba antes de sustituirla |
| --- | --- | --- |
| Studio (Python/PySide6) | ISO PSP: identificar, extraer, inventariar, localizar textos/imágenes y exportar proyectos; importar PNG compatibles a una ISO nueva; crear BPS a partir de una imagen destino | ISO PSP sintética: comparar archivos y hashes, JSONL e IDs, PNG e ISO reabierta, y aplicar BPS para reproducir el destino |
| Translator (Python/PySide6) | Abrir, editar, guardar y validar proyectos sin imagen original; proteger tokens, revisar bytes y sustituir caracteres con vista previa | Abrir un proyecto de Python en Rust y a la inversa; guardar sin perder campos desconocidos, estados, notas, controles ni caracteres, y volver a abrir |
| Gestor de ROMs (ya Rust) | Duplicados y restauración en cuarentena, biblioteca, guardados, trucos y verificación según formato; interfaz local y configuración de Windows | Mantener acceso a la configuración/partidas, comprobar duplicados y restauración en una carpeta temporal; no reescribir ni mover al workspace de forma incidental |
| Scraper (Python/Tkinter) | Libretro y SteamGridDB, selección y previsualización, migración entre Cannoli/EmulationStation/ES-DE, procedencia, XML y copias; protección de credenciales de Windows | Respuestas simuladas de proveedores; comparar árbol, imágenes, .source.json y XML; probar migración y proteger claves/rutas. No copiar credenciales reales al repo |
| Retro M3U Organizer (Python/Tkinter, GPL-3.0) | Agrupación manual y automática, orden, rutas relativas y archivos auxiliares de multidisco | Inventario y listas equivalentes, previsualizar y comprobar reversión/colisiones con CUE/BIN y otros formatos documentados. Preservar su licencia y separación de distribución |
| Distribución | Binarios de Windows, configuraciones, ayuda y flujo de lanzamiento existentes | Prueba del ejecutable real en Windows, no solo cargo test. Mantener el binario legado disponible hasta el corte |

Reutilizar [la prueba S1-17 de referencia](https://github.com/jcarlosab/romkit/blob/v1.2.2/tests/integration/test_translation_workflow.py) y su ISO sintética: los archivos se retiraron en la simplificación a Base. Adaptar sus contratos al código actual, no copiar el paquete retirado completo. Mantener project.toml, JSONL e IDs de los proyectos ya creados o proveer migración reversible y explícita.

## P0 · Detección eficaz de texto inglés

1. Separar **descubrir cadenas**, **decodificar bytes** e **identificar idioma**. El filtro actual de plausibilidad de Python no distingue inglés de otros idiomas latinos. Analizar las partes visibles después de separar los tokens con el adaptador; nunca modificar fuente, offsets o tokens para mejorar la puntuación.
2. Clasificar localmente en inglés, otro o revisión. Nombres propios, «OK», «Save», rutas, identificadores, duplicados y fragmentos mezclados no deben entrar como diálogo inglés por defecto. Lingua aporta puntuación comparativa, no una probabilidad calibrada. Los umbrales y veto de evidencia inglesa del piloto son provisionales. La salida del MVP no filtra ni borra candidatos.
3. En una segunda fase, usar contexto de líneas vecinas dentro del mismo recurso/tabla y de la misma revisión. No mezclar idiomas, voces ni recursos solo por proximidad de offsets. El contexto puede recuperar textos cortos para revisión; no debe ocultar incertidumbre.
4. Banco etiquetado con diálogos, menús cortos, nombres, ruido, inglés real y negativos de español, francés, alemán, italiano, portugués, neerlandés, japonés, coreano, chino y ruso, además de idiomas no cubiertos y segmentos mixtos. Decodificaciones y layouts variados. Usar material sintético o redistribuible; muestras autorizadas de juegos se evalúan localmente y no se suben al repositorio.
5. Separar calibración y evaluación **por juego y revisión**, agrupando duplicados; no dividir filas de una misma tabla entre ambos conjuntos. Reportar precisión, cobertura de aprobados, recall (incluidas las abstenciones), tasa de falsos positivos, revisión manual y latencia/memoria por plataforma y longitud. Objetivo preliminar: ≥98% de precisión para aceptación automática en validación ciega, sin sacrificar cobertura frente a la línea base; si no se acredita con tamaños y resultados por segmento, todo queda como sugerencia. Comparar Lingua con el detector base y el mismo detector con/sin contexto antes de decidir.
6. El piloto de esta rama se ejecuta con 'cargo run --manifest-path rust/Cargo.toml -p romkit-language'. Lee una cadena visible por línea en UTF-8 y emite cinco columnas TSV: veredicto, motivo, lengua mejor puntuada, puntuación y margen. No analiza una imagen ni sustituye al escáner de Studio.

## Extracción común, no un escritor universal

Flujo compartido: imagen → detectar plataforma/contenedor → inventariar → identificar formato de recurso → obtener candidatos → clasificar → comprobar → exportar. Separar un lector de imagen de los códecs/formatos de texto y perfiles opcionales, identificados por juego y revisión. Registrar soporte como inventario, extracción, exportación, escritura o prueba en emulador: son niveles distintos.

- PSP primero: ISO e inventario; reutilizar el lector de sistema de archivos cuando el formato se repita, y conectar decodificadores para los recursos reconocidos.
- PS2 después: identificar medios y estructuras compatibles; no todo disco ni todo archivo de PS2 se trata igual. Compartir lo que demuestren las pruebas de fixtures.
- PSX después: CUE/BIN con pistas y layouts de sector explícitos y métodos de escritura específicos que verifiquen lo que cambien; no convertir ciegamente a ISO ni perder audio.
- ROM de cartucho u otros contenedores: incorporar niveles de soporte por formato. Cuando la estructura no se reconozca, solo candidatos de lectura con procedencia, sin escritura. Mantener límites de memoria/rutas y cancelación del programa actual.

## Caracteres y desbordamientos

- Portar la función «Caracteres especiales…» con vistas por perfil (juego/revisión/asset): carácter, byte o glifo, entradas afectadas, bytes, riesgos para tokens, y vista/ deshacer. Ser capaz de distinguir «el códec no lo puede representar» de «falta el glifo en la fuente». El proyecto conserva Unicode; la codificación de exportación preserva los bytes originales de controles y aplica las sustituciones explícitas, no una transliteración global. Los cambios de fuente/glifos requieren soporte explícito y verificación visual.
- Medir **bytes finales** con el códec real, terminadores y controles; validar por separado ancho visual y saltos. En modo estricto, si no cabe, bloquear la salida y localizar la entrada; una edición más breve es la alternativa segura.
- Permitir crecimiento solo si el handler entiende el formato y puede verificarlo: reubicar/reconstruir tabla o recurso, ajustar referencias, tamaños, alineación y contenedor/checksums aplicables. Nunca truncar, pisar el siguiente texto ni escribir punteros inferidos sin evidencia. Si no se acredita el writer para esa variante, la opción queda inactiva. Pruebas: ida y vuelta sin cambios, más corto, exacto, desbordado que bloquea y crecimiento permitido con reapertura.

## Botón «Generar ISO/ROM de prueba»

Ponlo en Studio, no en Translator. En Base existe «Importar imágenes…» (ISO con PNG) y «Crear parche delta…» (BPS a partir de una imagen destino), no el flujo general desde un proyecto de texto. El botón nuevo presenta revisión/base, formato y validación: fuente exacta y hashes, referencias, códecs, límites y recursos compatibles. Si algún cambio activo no se puede escribir, explica cuál y bloquea salvo que el usuario lo excluya explícitamente. Genera en temporal, reabre y verifica; deja el original intacto y publica solo en una ruta nueva al finalizar. Generar BPS verificado será opcional cuando el destino pueda reproducirse. Mostrar la ruta y los avisos; «verificación estructural» no significa «probado en emulador».

## Secuencia de trabajo

- M0: inventario anterior, fixtures, resultados de referencia y paridad reproducible.
- M1: detector offline y comparación ciega; luego port del lector/inventario PSP y enlace reversible con extracción.
- M2: contratos de proyecto, caracteres y validación; port de Studio y Translator por flujos, no solo pantallas. Mantener la elección de interfaz abierta hasta una prueba en Windows.
- M3: un writer PSP verificado y botón de prueba; luego PS2, PSX y demás perfiles por evidencia.
- M4: adaptar las utilidades restantes, incorporar gradualmente el Gestor existente si aporta valor y verificar binarios/releases. Se puede avanzar en utilidades sin interferir con el núcleo.
- Corte: no retirar Python, scripts o distribuciones legadas hasta pasar la matriz, con salida anterior recuperable. Ningún formato se promociona por existir un prototipo.

## Uso por Codex

- AGENTS.md establece la política de paridad y seguridad de archivos.
- Skills de proyecto: romkit-language-eval, romkit-format-adapter, romkit-parity.
- Agentes de proyecto: format_mapper (lectura), language_eval (medición) y parity_reviewer (revisión). Son configuraciones disponibles, no agentes ya ejecutados.
- Referencias: [Cargo workspaces](https://doc.rust-lang.org/cargo/reference/workspaces.html), [Lingua Rust](https://docs.rs/lingua/1.8.0/lingua/), [configuración de agentes](https://learn.chatgpt.com/docs/agent-configuration/subagents).
