# Examples

Every example runs from a clone with the `latticelog` CLI on PATH (an install, or a build from
`tools/llog-scan-rust`, see [Contributing](../CONTRIBUTING.md#local-development)). The commands the guides show are
exercised on every CI run by [`scripts/check-examples.sh`](../scripts/check-examples.sh).

| Example | Shows | Run |
|---|---|---|
| `latticelog demo` | A simulated `orders-api` service: typed events, operations, W3C trace context and one injected incident to investigate (2,000 orders, 8,042 records) | `latticelog demo ./demo-store --orders 2000` |
| [`developer-flow`](developer-flow) | A Python structlog service and a migrated legacy log, asked about by name over MCP | `cd examples/developer-flow && python demo_api.py && python make_legacy_log.py && python ask_mcp.py latticelog` |

Then investigate with the CLI: [Getting started](../docs/guides/getting-started.md).
