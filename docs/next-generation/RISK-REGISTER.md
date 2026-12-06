# Registro de riesgos

| id | riesgo | prob. | impacto | mitigación | estado |
|---|---|---|---|---|---|
| R-01 | Un falso negativo del índice oculta evidencia | baja | crítico | predicado completo siempre; oráculo aleatorio; mutaciones; ficheros dañados y ajenos en pruebas | vigilado en CI |
| R-02 | `.lidx` manipulado a propósito (el CRC no autentica) | baja | alto | mismo control de acceso que los segmentos; borrable y reconstruible; `index --check` | aceptado y documentado |
| R-03 | Los filtros contienen hashes de valores, incluidos los sensibles | media | medio | junto a los segmentos, que los contienen en claro; se borran con ellos (también en `erase`); el cifrado en reposo debe cubrirlos | abierto (P18) |
| R-04 | Cursores de ingesta más nuevos que los datos hacen perder reenvíos | baja | crítico | se escriben tras el `fsync` del sellado; el backup lee el checkpoint antes de la instantánea; prueba con y sin checkpoint | mitigado |
| R-05 | Abrir sin verificar bloques retrasa la detección de corrupción | media | medio | CRC en cada lectura; `verify`; la compactación relee y compara | aceptado |
| R-06 | Versiones 0.2.0-alpha.5 o anteriores leen los nuevos ficheros | alta | bajo | el códec Contextual es del formato 0.1; ficheros golden y lector Python | comprobado |
| R-07 | Máquina de referencia inestable: resultados o fallos espurios | alta | medio | 4 CPU fijadas, repeticiones, comparación intercalada | abierto |
| R-08 | Sin medidas en Windows de estos cambios | alta | medio | las pruebas corren en CI para Windows; los benchmarks no | abierto |
| R-09 | Ampliar el alcance a texto libre (plantillas, tokenización) diluye la ventaja de los eventos tipados | media | medio | fuera de alcance en este programa | vigente |
| R-10 | Código sin licencia (LogLite, LogPrism, DeLog, Tracezip, Horus) | media | alto | no copiar; solo ideas publicadas | vigente |
| R-11 | Inyección de instrucciones por el texto de los logs | alta | alto | texto marcado como no confiable; la valla Markdown impide romper el formato, no la inyección; corpus propio por los tipos de LogJack como regresión (MCP-03, `tests/injection.rs`): todo texto de log declarado, no decide la selección | mitigado; el riesgo de que un modelo siga el texto sigue abierto |
| R-12 | Alcance excesivo: diez fases a medias | alta | alto | orden del plan maestro; una fase activa; criterios de paso | vigilado |
| R-13 | El coste de indexar crece con atributos de cardinalidad alta | media | medio | presupuesto de 1/16 por bloque; medido en BENCHMARKS | mitigado |
