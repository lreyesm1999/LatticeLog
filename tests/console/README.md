# Web console browser tests

Playwright tests of the web console (`tools/llog-scan-rust/ui`) as served by the per-user service. The global
setup creates a throwaway service: it writes the demo store with `latticelog demo`, registers its folder with
`latticelog roots add`, starts `latticelog service start --port <random>`, and opens the link that
`latticelog ui --no-open` prints. The service has its own config and data folders (`LATTICELOG_CONFIG_DIR`,
`LATTICELOG_DATA_DIR`) and port, so it never touches your own service. It is stopped when the run ends.

The tests cover:

- connecting with the link's token, which is then removed from the address bar;
- refusing a wrong token;
- the Sources list and opening the demo store;
- a `level >= ERROR` search that shows only errors;
- the event detail, which carries the incident trace id;
- the Overview and Storage tabs;
- the Access tab: allowing a network, creating a key that is shown once, revoking it and removing the network.
- the server console's Configuration page (`server-config.spec.mjs`), against a throwaway `latticelog-server` that
  the spec starts under a small supervisor (it starts the server again when it exits with code 75, as a service
  manager would): a refused folder marked on its field, saving S3 copies with their keys (which must not appear in
  `server.toml`), restarting from the page, and the page in Spanish. `LATTICELOG_SERVER_BIN` names the server to test.

CI runs them in the `console` job of `.github/workflows/ci.yml`.

To run them locally:

```sh
cargo build --release --features server-pilot --bin latticelog --bin latticelog-server --manifest-path tools/llog-scan-rust/Cargo.toml
cd tests/console
npm ci
npx playwright install chromium
npx playwright test
```

`LATTICELOG_BIN` points the tests at another `latticelog` executable. The default is the release build above.
