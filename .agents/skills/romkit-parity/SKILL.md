---
name: romkit-parity
description: Verificar la paridad de una herramienta ROMKit migrada a Rust, contratos de proyecto, importación, guardado y binarios.
---

# romkit-parity

1. Localiza la herramienta en la matriz de docs/rust-migration.md y anota la revisión Python o Rust de referencia.
2. Ejecuta el mismo fixture y flujo con ambas versiones. Compara los contratos persistentes, salidas, errores, copias, configuraciones y límites documentados.
3. Para programas Windows, valida el binario real y la interfaz; no declares paridad solo a partir de pruebas del núcleo. No copies credenciales o datos personales al repositorio.
4. Entrega qué coincidió, qué cambió y qué quedó sin verificar. No retires la versión antigua ni cambies licencias como parte de una prueba.
