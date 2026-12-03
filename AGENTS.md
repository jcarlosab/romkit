# Instrucciones para trabajar en ROMKit

- Studio, Translator y el núcleo compartido están en `src/`. Mantén los lectores de formatos en el núcleo y las utilidades independientes en `tools/`.
- Conserva las ROM y las extracciones originales al analizar o exportar. Publica las salidas en archivos nuevos una vez completadas y verificadas.
- Evita enlaces simbólicos y rutas que salgan del directorio de trabajo. Limita memoria, dimensiones, profundidad, expansión y número de entradas. Propaga la cancelación y conserva los avisos.
- Al sustituir recursos, conserva los metadatos y las regiones intactas. Si el formato requiere ajustar punteros, tamaños o índices, comprueba cada parte de la salida con el lector.
- Valida con recursos sintéticos. Mantén fuera de Git las ROM, extracciones y exportaciones locales. Limita el envío de textos a los servicios que el usuario autorice para las sugerencias de traducción.
- Para validar un ejecutable de Windows, comprueba la salida de `--smoke-test <informe.json>` y que el informe nuevo confirme la ventana, `frozen: true` y la plataforma `windows`.
