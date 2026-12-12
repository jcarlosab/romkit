---
name: romkit-format-adapter
description: Añadir o revisar soporte de ROM/ISO de PSP, PS2 y PSX sin asumir formatos, escrituras ni compatibilidad universal.
---

# romkit-format-adapter

1. Identifica revisión, medio, formato de recurso y códec con evidencia. Separa lector, extracción, exportación, escritura y prueba real.
2. Conserva el original, impón límites, rechaza rutas fuera de la raíz y registra offsets, tamaño, terminador y tokens al confirmar candidatos.
3. Escribe solo con un handler explícito. Para texto más largo, comprueba reconstrucción, referencias, alineación y checksums requeridos; sin soporte, devuelve un error localizado.
4. Usa fixtures sintéticos: válido, truncado, corrupto, idéntico tras round-trip, cambios de tamaño y fallo al desbordar. Reabre y verifica salidas nuevas; nunca sobrescribas el original.
5. Registra los límites y qué se probó en emulador, si se probó.
