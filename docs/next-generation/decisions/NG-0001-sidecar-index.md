# NG-0001 — El índice por bloque vive en un fichero derivado · aceptada (2026-11-30)

**Contexto.** El filtro del footer es por segmento (hasta 64 MiB) y no cubre atributos. Hace falta granularidad de bloque.

**Alternativas.**
1. *Extensión del footer (tag 2, formato 0.4 compatible)*. Se lee siempre entera al abrir, aunque la consulta no la use; no se
   puede añadir a segmentos ya escritos; cada cambio del índice es un cambio de formato con nuevos golden.
2. *Bloque de tipo nuevo*. Los lectores 0.3 rechazan tipos desconocidos: rompe la lectura.
3. *Fichero aparte* ligado al segmento por id, posición y CRC del footer. **Elegida.**

**Filtro.** Bloom clásico de 10 bits y 7 hashes por bloque. Con unas 4.000 claves por bloque, un filtro binary fuse apenas ahorra
bits (cálculo de la investigación: ~10,3 frente a ~11,5 bits a igual tasa) y añade construcción con reintentos. Solo claves
exactas: Grafana retiró en octubre de 2026 los bloom de Loki, nacidos para texto libre.

**Planificador v1.** Presupuesto de 1/16 de los bytes del bloque; entran primero los ids y después los atributos con menos valores
distintos. Los flotantes solo llevan rango. No usa historial de consultas: eso es INDEX-04, y necesita primero consultas reales
que observar.

**Consecuencias.** Sin cambio de formato; el índice se puede reconstruir, comprobar (`index --check` compara byte a byte) y borrar.
Coste medido: 1,7 % del segmento y unas décimas de microsegundo por evento (BENCHMARKS §3 y §4). Los backups no lo incluyen. El segmento
activo no tiene índice.
