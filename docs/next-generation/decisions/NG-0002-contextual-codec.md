# NG-0002 — Emitir el códec Contextual; no diseñar un bloque columnar · aceptada (2026-11-30)

**Contexto.** El programa pide investigar almacenamiento columnar. El motor nativo solo escribía bloques Raw y ocupaba más que
JSONL + gzip-6.

**Experimento E-004** ([`columnar_estimate.py`](../../../research/next-generation/experiments/columnar_estimate.py), 100.000
eventos sintéticos, bloques de 4096, DEFLATE de zlib como única variable):

| disposición | nivel 1 | nivel 6 | nivel 9 |
|---|---:|---:|---:|
| Raw (B/evento) | 47,1 | 39,3 | 38,2 |
| Contextual (ya definido en 0.1) | 34,6 | 32,0 | 31,9 |
| Columnas por campo y atributo | 35,7 | 34,6 | 34,4 |

**Decisión.** Implementar el escritor Contextual. El columnar **no** pasa a prototipo: en esta carga es peor que Contextual a todos
los niveles y exigiría un formato nuevo. Se reabre si una carga real muestra ≥ 15 % menos bytes que Contextual, o si un perfil
demuestra que la proyección por columnas compensa en lectura.

**Límites.** Una carga, sintética; las columnas se comprimieron en un solo flujo DEFLATE y sin delta por atributo más allá de
enteros. μSlope (2,34× frente a zstd-3 según sus autores) usa tablas por esquema y zstd, no comparables directamente.

**Verificación.** Exportación JSONL idéntica byte a byte a la del motor anterior (100.000 eventos y demo); lector Python sin
incidencias; golden con todos los tipos; compactación y reexportación. El orden del diccionario (frecuencia o aparición) no
cambia el tamaño (4,04 frente a 4,03 MB).
