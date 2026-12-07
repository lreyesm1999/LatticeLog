# Golden files `.llog` v0.4 (actuales)

Formato 0.4: contextos `ingest` compactos (spec §5, bit 0 de `required_features`, `format_minor` 4). Generados por el
escritor nativo con `LATTICELOG_GOLDEN_V04=<dir> cargo test --features server-pilot --lib write_golden_v04 -- --ignored`
(`tools/llog-scan-rust/src/server/rewrite_tests.rs`).

- `contextual-deflate.llog`: un segmento sellado escrito por la ingesta. Dos productores (`11…11` y `22…22`) envían
  cuatro lotes de tres registros cada uno, alternándose. Los registros de un lote usan dos contextos, así que cada lote
  añade dos contextos `ingest`. Hay de los tres tipos: con el productor completo (el primero de cada productor), referidos
  al anterior del mismo productor con diferencia 3, y referidos al de su propio lote con diferencia 0.
- `expected.llog.jsonl`: su exportación sin pérdida; los contextos compactos aparecen como el contexto Custom `ingest`
  que representan.
- `corrupt-truncated.llog`: cortado a mitad del último bloque Records (sin footer).
- `corrupt-bitflip.llog`: un bit cambiado en el primer bloque Context. Su CRC falla y la copia del catálogo del footer
  mantiene legibles todos los registros.

Las variantes Raw y Structural no existen: el escritor nativo solo escribe Contextual con DEFLATE.

Verificación: `cargo test --features server-pilot --manifest-path tools/llog-scan-rust/Cargo.toml --test golden` y
`python -I tools/pyllog/llog.py verify-golden tests/GoldenFiles/v0.1 tests/GoldenFiles/v0.2 tests/GoldenFiles/v0.3 tests/GoldenFiles/v0.4`.
