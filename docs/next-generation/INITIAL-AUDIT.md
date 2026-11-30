# Auditoría inicial — motor de inteligencia de eventos

Fecha: 2026-11-30. Código auditado: `29794ef` (0.2.0-alpha.5 + documentación). Este documento describe el estado **antes**
de los cambios de este programa; lo que se corrigió después está en [IMPLEMENTATION-STATUS.md](IMPLEMENTATION-STATUS.md).

## 1. Alcance y método

- Leídos por completo: `index.rs`, `lib.rs`, `records.rs`, `server/{query,read,evidence,reports,local,local_index,exchange}.rs`,
  `server/store/*`, `mcp_query.rs`, `mcp_context.rs`, `sdks/rust/src/writer.rs`, las partes de `server/mod.rs`, `wire.rs`,
  `service.rs` y `cli_main.rs` que escriben, indexan o consultan, y las especificaciones de formato, consulta y durabilidad.
- **No leídos por completo**: instaladores, registro de clientes MCP, consola web, replicación, importadores de texto, SDK de
  Python/TypeScript/PHP (solo se comprobó qué codificación envían) y `sdks/rust/src/logger.rs`.
- Línea base: Debian 12 (Docker sobre WSL2, ext4), 4 CPU fijadas de un i9-14900KF, Rust 1.100.0, caché caliente. La máquina es
  inestable con todos los núcleos y tenía otros contenedores activos; los números sirven para comparar antes y después en
  las mismas condiciones, no para dimensionar. **No hay medidas en Windows**: el enlazador GNU local no puede crear las
  bibliotecas de importación (`dlltool` no encuentra `as`).
- Pruebas en la línea base: **47 de 47** correctas (Linux; unidades, golden, CLI, servicio y herramientas).
- Todo lo medido se reproduce con [`lab.py`](../../research/next-generation/experiments/lab.py) y
  [`workload.py`](../../research/next-generation/experiments/workload.py); datos en
  [`results/`](../../research/next-generation/results).

## 2. Arquitectura real

```
SDK (Python/Rust/Node/PHP) ── JSONL local ──► servicio por usuario ── reindexa cada 5 s ──► almacén .llog
                           └─ LLIB + JSONL + gzip ──► latticelog-server ── group commit ──► almacén .llog
almacén: segments/seg-N.llog (≤ 64 MiB o 1 h) · MANIFEST.jsonl · INGEST-CHECKPOINT.json · LOCK
lectura: ReadSnapshot (CLI, MCP) o catálogo en memoria (servidor) → walk() → predicado sobre cada registro
```

| camino crítico | dónde | observación |
|---|---|---|
| escritura | `store::Store::write` → `Block::encode` → DEFLATE → `write_all` | un escritor por almacén, bajo un `Mutex` |
| publicación | `store::publish` / `Arc::make_mut` | clonaba el directorio completo (§4.1) |
| durabilidad | `Namespace::join_commit` → `confirm_ingest` | el `fsync` se hace **con el mutex del escritor tomado** |
| lectura | `server::walk_configured` | un hilo, bloque a bloque, decodifica la fila completa |
| índice | footer (`index.rs`) | se validaba y se descartaba casi entero (§4.2) |
| apertura | `Store::open` → `recover_segment` | decodificaba todos los registros de todos los segmentos |
| MCP | `LocalStore::open` por llamada | abre todos los segmentos en cada llamada |

## 3. Qué existe ya de lo que pide el programa

| propuesta | estado en `29794ef` |
|---|---|
| Zone maps de tiempo, secuencia y severidad | existen por bloque |
| Índices de evento y servicio | se escriben por bloque (0.3); el lector los descartaba |
| Bloom de traza/operación/correlación | se escribe por segmento; **ningún lector lo consultaba** |
| Predicado tipado, cursores, cobertura, procedencia | existen y están probados |
| `--explain` | texto fijo, sin cifras por índice |
| Agregaciones desde metadatos | la especificación las prometía; el motor nativo siempre escaneaba |
| Códec Contextual (diccionario, deltas, tabla de trazas) | el formato lo define y todos los lectores lo leen; **ningún escritor nativo lo emitía** |
| Planificador de códecs | existía en .NET; se perdió con él |
| Group commit, deduplicación, recuperación, backup verificado, réplica | existen |
| Presupuesto de tokens, continuación y censos en MCP | existen (Evidence v2) |
| Grafo, diff, patrones, sesiones de investigación | no existen |
| Fuzzing, proptest, Miri, Loom, Criterion | no existen |

## 4. Hallazgos medidos

### 4.1 Escritura cuadrática con lotes pequeños — crítico

Cada `append` publica el segmento activo en un `Arc`. El siguiente `append` hacía `Arc::make_mut` sobre él y copiaba todas las
entradas de bloque (con sus mapas) y todos los contextos del segmento; cada lote añade al menos un contexto `ingest`. 8.000
lotes de un evento, ACK `os`: el 10 % inicial tarda 0,36 ms (p50) y el final 5,5 ms; 19,5 s de CPU para 8.000 eventos. El
segmento se rota por tamaño (64 MiB) o edad (1 h), así que el efecto dura hasta una hora. Es una causa probada de latencia
creciente con lotes pequeños. **No** está probado que explique las regresiones p99 del informe de group commit: aquella
prueba usa lotes mayores.

### 4.2 El índice se escribe y no se usa — crítico

1 M de eventos: buscar un `trace_id` que no existe decodifica todo, 404 ms, igual que uno que existe (402 ms).
`event = 'no.such.event'`, 382–400 ms. `stats --by level` y `--by event`, ~395 ms, aunque el footer contiene las cuentas.
`specs/query-language.md`, `docs/quality/nonfunctional-requirements.md` («met») y los borradores de lanzamiento afirmaban lo
contrario: eran propiedades del motor .NET que se perdieron al retirarlo, y las pruebas que lo vigilaban se fueron con él.

### 4.3 El servicio relee todo el almacén cada 5 segundos — crítico

`local_index::refresh` abría el almacén para escritura, lo que decodifica todos los registros, aunque no hubiera nada nuevo.
Por millón de eventos indexados: 397 ms por pasada, es decir cerca del 8 % de un núcleo en reposo y creciendo con el historial.
Con un registro nuevo: 1,1–1,6 s, y cada pasada con datos sella un segmento nuevo.

### 4.4 Los ficheros nativos pesan más que JSONL + gzip — alto

Los cuatro SDK envían JSONL, la normalización crea un bloque Raw y todos los escritores (ingesta, importación, compactación)
lo copian como Raw + DEFLATE rápido. Carga sintética de microservicios: 54 B/evento frente a 47 de JSONL + gzip-6. El README
decía que los tamaños medidos con .NET «siguen describiendo los ficheros de hoy»: no era cierto, porque .NET escribía
Structural/Contextual. Además, la compactación conserva los límites de los bloques de entrada: no fusiona bloques pequeños.

### 4.5 Apertura del servidor proporcional a los datos — alto

Con 1 M de eventos, la primera consulta tras reiniciar tarda 426–438 ms: decodifica todo para reconstruir los cursores de
deduplicación. `INGEST-CHECKPOINT.json` existía pero solo se escribía en operaciones administrativas y no acortaba la lectura.

### 4.6 Desviación de la especificación — medio

`llog-format-v0.md` §3.6 exige decodificar con la copia del catálogo del footer; el lector indexado la ignoraba y fallaba si
un bloque de catálogo estaba dañado aunque la copia fuese válida.

## 5. Hallazgos por lectura, sin medir todavía

| id | hallazgo | siguiente paso |
|---|---|---|
| A-01 | `confirm_ingest` mantiene el mutex del escritor durante el `fsync`; los demás `append` esperan | medir con `fsync` fuera del mutex (CORE-05) |
| A-02 | `sync_all` donde bastaría `fdatasync` en Linux | medir (CORE-06) |
| A-03 | cada línea JSONL se analiza a `serde_json::Value`; es la mayor parte del coste de ingesta (3,5 µs/evento de CPU en total) | perfilar; es la premisa de la fase II |
| A-04 | `Block::read` valida y materializa la fila completa antes de evaluar el predicado | materialización tardía (QUERY-02), tras perfilar |
| A-05 | `text CONTAINS` no tiene índice: 780 ms por millón | filtro de n-gramas por bloque (INDEX-05) |
| A-06 | `walk` usa un solo hilo | escaneo paralelo por segmentos (QUERY-03) |
| A-07 | dos decodificadores del mismo formato (`records.rs` y `wire.rs`) | unificar cuando se toque la proyección |
| A-08 | una pasada de indexación con datos sella un segmento | agrupar (CORE-07) |
| A-09 | MCP 2026-07-28 elimina `initialize`; el servidor negocia hasta 2025-11-25 | MCP-01 |
| A-10 | los contextos `ingest` (uno por lote) crecen en el catálogo | medir con lotes pequeños |

`unsafe`: dos usos de FFI de Windows y uno en una prueba. No se propone añadir más.

## 6. Garantías que no se pueden romper

Reconstrucción exacta (exportación JSONL sin pérdidas), referencias `llog://` estables bajo compactación, cobertura explícita en
cada respuesta, deduplicación por `(producer, sequence)` recalculable desde los datos, ACK que nunca afirma más de lo alcanzado,
cola rota nunca interpretada, lectura de 0.1, 0.2 y 0.3, y texto de logs marcado como no confiable.

## 7. Deuda principal

La retirada de .NET dejó promesas sin vigilancia: el oráculo de consultas, las pruebas de resúmenes de bloque, las de caída del
proceso y el laboratorio comparativo. Ese es el patrón detrás de 4.2, 4.4 y 4.6, y por eso el primer entregable no es una función
nueva sino recuperar el motor y sus pruebas diferenciales.
