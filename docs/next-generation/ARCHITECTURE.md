# Arquitectura objetivo

Los nombres Lattice* son subsistemas dentro del mismo ejecutable, no servicios.

```
              escritura                                     lectura
SDK ─► lote ─► Store::write ─► bloque Contextual ─┬─► segmento .llog (verdad)
                    │                             │        ▲
                    │   claves de las filas       │        │ solo los bloques que sobreviven
                    └─► sidecar::Builder ─────────┘        │
                              │ al sellar                  │
                              ▼                            │
                       index/seg-N.lidx (derivado) ─► Predicate::rules_out ─► walk ─► predicado completo ─► evidencia
```

## Capas y contratos

| capa | contrato | pieza actual |
|---|---|---|
| Verdad | segmento autocontenido, CRC, catálogo duplicado | [`.llog` v0.1 a v0.4](../../specs/llog-format-v0.md) |
| Derivado | reconstruible, versionado, ligado al segmento por id + footer, ignorable | `.lidx` v1 ([especificación](../../specs/block-index-v1.md)) |
| Directorio en memoria | copias O(1), elementos inmutables | `server/log.rs` (`Log<T>`) |
| Plan | por condición: qué índice sirve; por bloque: por qué se descarta | `query::Expr::{rules_out, explain}` |
| Ejecución | predicado completo sobre lo que queda | `walk_configured` |
| Evidencia | cobertura, procedencia, presupuesto | `evidence.rs`, `mcp_context.rs` |

## Decisiones de diseño vigentes

- **Publicación O(1).** `Log<T>` guarda los elementos en trozos que se duplican, dentro de `OnceLock`; copiarlo es un contador.
  Es Rust seguro y no bloquea a los lectores. Un único escritor extiende; si otra copia ya ocupó el hueco, se copia.
- **Índice como fichero aparte**, no como extensión del footer ([NG-0001](decisions/NG-0001-sidecar-index.md)): se puede añadir a
  segmentos antiguos, borrar, cambiar de versión y leer solo cuando la consulta lo necesita.
- **Contextual antes que columnar** ([NG-0002](decisions/NG-0002-contextual-codec.md)).
- **El checkpoint de ingesta se escribe al sellar**, de modo que abrir un almacén cuesta lo que sus footers. Los datos siguen
  mandando: sin checkpoint se recalcula todo. El backup lee el checkpoint **antes** de tomar la instantánea.
- **Abrir no verifica los bloques sellados.** El CRC se comprueba al leerlos y `verify` los recorre todos.
- **Las pasadas de indexación continúan un segmento abierto** de menos de 256 KiB y 1 h; cualquier otro uso del almacén lo sella.
- **Compactar fusiona bloques y compara cada registro** con su origen, por la exportación sin pérdidas, antes de borrar nada.
- **Tras un corte de luz**, lo que no es un bloque completo se aparta en `recovered/`; un daño seguido de bloques completos
  detiene el almacén sin tocarlo (`specs/durability.md`).

## Diseño previsto

- **LatticeGraph**: por segmento, CSR estático de aristas *observadas* (padre de operación, padre de span, misma traza) como
  fichero derivado con las reglas de `.lidx`; recorridos acotados que cruzan segmentos por hash de id. Cada arista lleva su
  clase: observada, inferida por regla (con la regla), correlación estadística, coincidencia temporal o desconocida. Los relojes
  desfasados se marcan, no se corrigen.
- **LatticeDiff**: evento → clave canónica por reglas de normalización versionadas; Myers por ejecución y conjuntos contra
  conjuntos para líneas base; estructura y tiempo por separado.
- **LatticePattern**: grafo de sucesión directa exacto por tipo de operación, conteos por ventana y pruebas deterministas.
- **MCP**: estado en el token de continuación, no en la sesión (la norma 2026-07-28 la elimina); entregas por diferencia de `ref`.
