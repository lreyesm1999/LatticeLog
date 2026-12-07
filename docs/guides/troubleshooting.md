# Troubleshooting

## Building

**cargo says the package needs a newer `rustc`.** Update the toolchain (`rustup update stable`). CI builds with
Rust 1.100.0 (`rustup toolchain install 1.100.0`).

**The build fails with a linker or OpenSSL error.** Rust needs a native linker: on Windows, Visual Studio Build Tools
with *Desktop development with C++* for the default MSVC toolchain (or the GNU toolchain); on Linux, a C compiler plus
`pkg-config` and the OpenSSL development headers (`libssl-dev` or `openssl-devel`); on macOS, the Xcode command line
tools. You only need them to build; the executables run without them.

**Random compiler crashes or test failures under heavy parallel load.** Rule out the machine first: rerun with
`cargo build -j 1` and, for tests, fewer threads (`cargo test ... -- --test-threads=1`). The reference development
machine is known to corrupt memory under all-core load (see [`docs/benchmarks.md`](../benchmarks.md#hardware)).

## Running the examples

**`demo_api.py`: `ModuleNotFoundError: No module named 'latticelog'`.** The script adds `../../sdks/python` to the
path, so run it from `examples/developer-flow` inside the repository, or `pip install -e sdks/python`. It also needs
`pip install structlog`.

## CLI

**`'<dir>' is not a LatticeLog store (missing STORE.json)`.** The path is not a store folder (an SDK's folder is not
one either). Use a store folder, such as the one `latticelog demo` wrote to, or the name of a source as
`latticelog sources` lists it: `latticelog query orders-api`. Every command that reads a store takes a source name.

**Exit codes.** `0` ok, `1` usage, `2` not found, `3` integrity issues (from `verify`), `4` partial results, `5` data
error, `6` store locked, `10` internal.

**`--explain` output is missing when I redirect.** Explanations and summaries go to stderr, results to stdout:
redirect both (`> out.txt 2>&1`).

**A query returns fewer results than expected.** Check the footer line and `coverage`: `more results: --cursor …`
means there are more pages; `partial_results` means a segment could not be read, and `latticelog verify` tells you
which and why.

## MCP

**The client does not show LatticeLog's tools.** Restart the client after `mcp install`. Then check the entry with
`latticelog mcp install --client <name> --dry-run`. Claude Code and VS Code default to the **project** scope (a file in
the current folder), so run the command in the folder you open in the editor, or pass `--scope user` for Claude Code.

**`list_sources` is empty.** Register the folder your services write into: `latticelog roots add <folder>`, or add a
`latticelog.toml` with `roots = [...]` to the project. `latticelog sources` shows what the server sees.

**Config changes made from an app do not reach the service (Windows).** Fixed in recent releases: config commands now
send the change to the running service. Update with `llog update`.

**Several editors at once.** That is what the background service is for: one index shared by every client. Check it
with `latticelog service status`.

## Service and console

**`llog ui` does not open.** Run `latticelog service status`. The console URL carries the service token in the
`#fragment`; it reads every source of your user, so do not share the link.

**`llog ui` waits a minute and closes, or says the service "refuses the token" (Windows).** The service was started by
an app such as Claude desktop, and Windows kept its endpoint file in that app's private copy of AppData. Since
the release after 0.1.0-alpha.9, the endpoint file lives in `%USERPROFILE%\.latticelog\service`, where every client finds it. After
updating, stop the old service once: end `latticelogw.exe` in Task Manager, or run `latticelog service stop` from
the app's own terminal. Then run `llog ui`, which starts the service through the scheduled task. On its first start
it moves into your real `config.json` the folders you added from the app.

**The service will not start.** Its log is in `<data>/service/` (`%LOCALAPPDATA%\LatticeLog\service` on Windows,
`~/.local/share/latticelog/service` on Linux). `latticelog service run --verbose` runs it in the foreground.

Still stuck? See [`SUPPORT.md`](../../SUPPORT.md).
