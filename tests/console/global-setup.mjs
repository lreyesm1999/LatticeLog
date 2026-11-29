// Starts a throwaway per-user service with the demo store registered, for the console tests. The service runs with
// its own config and data folders (LATTICELOG_CONFIG_DIR / LATTICELOG_DATA_DIR) and port, so it never touches the
// user's real service. LATTICELOG_BIN names the native CLI to test (default: the release build of the crate).
import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

export default async function globalSetup() {
  const exe = process.platform === "win32" ? "latticelog.exe" : "latticelog";
  const bin = resolve(process.env.LATTICELOG_BIN || join("..", "..", "tools", "llog-scan-rust", "target", "release", exe));
  const dir = mkdtempSync(join(tmpdir(), "latticelog-console-"));
  const env = {
    ...process.env,
    NO_COLOR: "1",
    LATTICELOG_CONFIG_DIR: join(dir, "config"),
    LATTICELOG_DATA_DIR: join(dir, "data"),
  };
  const run = (...args) => execFileSync(bin, args, { env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });

  const demo = run("demo", join(dir, "logs", "demo-store"));
  const trace = /incident trace: ([0-9a-f]{32})/.exec(demo)?.[1];
  if (!trace) throw new Error(`latticelog demo printed no incident trace:\n${demo}`);
  run("roots", "add", join(dir, "logs"));
  const port = String(20000 + Math.floor(Math.random() * 20000));
  run("service", "start", "--port", port);
  const url = run("ui", "--no-open").split(/\r?\n/)[0].trim();
  if (!url.includes("#token=")) throw new Error(`latticelog ui printed no console link: ${url}`);

  // The state file lives in the run's own unpredictable folder; workers inherit its path through the environment.
  process.env.LATTICELOG_CONSOLE_STATE = join(dir, "state.json");
  writeFileSync(process.env.LATTICELOG_CONSOLE_STATE, JSON.stringify({ bin, dir, url, trace, env: { LATTICELOG_CONFIG_DIR: env.LATTICELOG_CONFIG_DIR, LATTICELOG_DATA_DIR: env.LATTICELOG_DATA_DIR } }));
  return async () => {
    try { run("service", "stop"); } catch { /* already stopped: nothing to clean up */ }
  };
}
