---
name: romkit-language-eval
description: Evaluar detección offline de texto inglés en ROMKit, calibrar abstención y comparar idiomas, ruido y cadenas cortas.
---

# romkit-language-eval

1. Lee docs/rust-migration.md y ejecuta la línea base de src/rust/Cargo.toml.
2. Trabaja sobre texto decodificado y visible. Conserva el original y aparta controles según el perfil; no apliques reglas de idioma al binario.
3. Etiqueta inglés, otros idiomas, casos ambiguos y contenido técnico. Separa por juego/revisión y deduplica antes de dividir calibración y evaluación.
4. Registra comandos, versión del modelo y corpus, matriz por plataforma y longitud, precisión, recall, cobertura, abstenciones y latencia/memoria. No uses el mismo corpus para mover el umbral y afirmar eficacia.
5. No actives filtrado automático en Studio; exige el criterio de aceptación documentado. Usa únicamente fixtures sintéticos/redistribuibles en Git.
