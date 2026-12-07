# Fuzzing (QA-01)

Six [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets feed arbitrary bytes to the readers of untrusted
input. Each must return without panicking, hanging or growing memory without bound, whatever the bytes are. The entry
points are in `src/server/fuzz.rs`, built only with the `fuzzing` feature; this crate is not part of the engine's build.

| target | input | what runs |
|---|---|---|
| `segment` | a segment file; the first byte picks whether its checksums are recomputed | verify, inspect and query a store holding it |
| `block` | codec, record count and payload of a records block | decode against the sample catalog, read every field |
| `index` | body of a `.lidx` file, wrapped in a valid header | load it and plan queries with it |
| `batch` | an LLIB v1 ingest body, or one built around the bytes with a valid checksum | decode it as the server does |
| `jsonl` | a `latticelog.jsonl` document | normalize it as ingest and import do |
| `query` | query text | parse it and run it on the sample store |

## Running

Needs nightly Rust and `cargo install cargo-fuzz` (and a C++ compiler for `libfuzzer-sys`). On Linux:

```sh
cd tools/llog-scan-rust
cargo +nightly fuzz run -O segment fuzz/corpus/segment -- -max_total_time=3600 -rss_limit_mb=2048 -timeout=10
```

A run that finds a failure writes the input to `fuzz/artifacts/<target>/`. Replay it with
`cargo +nightly fuzz run -O <target> fuzz/artifacts/<target>/<file>`. Before reporting a crash, replay it on an idle
machine: an input that does not fail again points to the machine, not to the code.

## Corpus

`fuzz/corpus` holds the seeds, kept small. The `fuzz` workflow uploads the corpus each run grows as an artifact; merge it
with `cargo fuzz cmin` before committing any of it.

Regenerate the seeds with `LATTICELOG_FUZZ_SEEDS=<dir> cargo test --features fuzzing fuzz::tests -- --ignored`. The test
`targets_take_their_seeds_and_damaged_copies` runs every target on its seeds and damaged copies; CI runs it with
`cargo test --features fuzzing --lib fuzz::tests`.
