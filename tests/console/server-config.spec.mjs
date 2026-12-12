// The Configuration page of the server console (Admin → Configuration): an administrator sets the backup folder and
// S3 remote copies with their keys, sees a refused value marked on its field, saves, and restarts the server from the
// page. The server runs under a small supervisor here that starts it again when it exits for a restart (exit code
// 75), as a Windows service, a systemd unit or a container with a restart policy would. LATTICELOG_SERVER_BIN names
// the server to test (default: the release build of the crate).
import { test, expect } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

const exe = process.platform === "win32" ? "latticelog-server.exe" : "latticelog-server";
const bin = resolve(process.env.LATTICELOG_SERVER_BIN || join("..", "..", "tools", "llog-scan-rust", "target", "release", exe));
const ADMIN = "console-config-admin-secret";
const ACCESS_KEY = "AKIA-CONSOLE-TEST-1234";
const SECRET_KEY = "console-secret-key-5678";

const lab = { dir: "", data: "", origin: "", child: null, stopping: false, starts: 0 };

/** Starts the server and resolves with its address once it listens; starts it again whenever it exits with 75. */
function start(port) {
  return new Promise((resolveStart, reject) => {
    const env = { ...process.env, LATTICELOG_SUPERVISED: "1" };
    for (const name of ["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN", "LATTICELOG_REPLICA_TOKEN", "LATTICELOG_S3_ENDPOINT", "LATTICELOG_S3_REGION", "AWS_REGION"]) delete env[name];
    const child = spawn(bin, ["serve", "--data", lab.data, "--tokens", join(lab.dir, "tokens.json"), "--listen", `http://127.0.0.1:${port}`],
      { env, stdio: ["ignore", "pipe", "inherit"] });
    lab.child = child;
    lab.starts += 1;
    createInterface({ input: child.stdout }).once("line", (line) => resolveStart(line.trim().replace(/\/$/, "")));
    child.once("error", reject);
    child.once("exit", (code) => {
      if (!lab.stopping && code === 75) start(port).catch(() => {});
    });
  });
}

test.beforeAll(async () => {
  lab.dir = mkdtempSync(join(tmpdir(), "latticelog-server-console-"));
  lab.data = join(lab.dir, "data");
  const sha = execFileSync(bin, ["hash-token", ADMIN], { encoding: "utf8" }).trim();
  writeFileSync(join(lab.dir, "tokens.json"), JSON.stringify({ tokens: [{ id: "admin", sha256: sha, scopes: ["read", "ingest", "admin"], namespaces: ["*"] }] }));
  const port = 20000 + Math.floor(Math.random() * 20000);
  lab.origin = await start(port);
});

test.afterAll(async () => {
  lab.stopping = true;
  lab.child?.kill();
});

async function openConfiguration(page) {
  await page.goto(`${lab.origin}/ui#token=${ADMIN}`);
  await page.locator('#tabs [data-view="admin"]').click();
  await page.locator("#adm-nav a[href='#admin/configuration']").click();
}

test("the Configuration page saves S3 copies without writing the keys to server.toml, then restarts the server", async ({ page }) => {
  page.on("dialog", (dialog) => dialog.accept());
  await openConfiguration(page);
  const view = page.locator("#adm-main");
  await expect(view.getByRole("heading", { name: "Configuration", level: 1 })).toBeVisible();
  await expect(view).toContainText("All in order");

  // A value the next start would refuse is marked on its field, and nothing is written.
  await view.getByLabel("Backup folder").fill("ns");
  await view.getByRole("button", { name: "Save configuration" }).click();
  await expect(view.locator(".field-error").filter({ hasText: "outside the data folder" })).toBeVisible();
  expect(existsSync(join(lab.data, "server.toml"))).toBe(false);

  await view.getByLabel("Backup folder").fill("backups");
  await view.getByLabel("Remote copies").fill("s3://console-logs/backups");
  await view.getByLabel("Endpoint").fill("http://127.0.0.1:9");
  await view.getByLabel("Access key").fill(ACCESS_KEY);
  await view.getByLabel("Secret key").fill(SECRET_KEY);
  await view.getByRole("button", { name: "Save configuration" }).click();
  await expect(view).toContainText("Restart needed");
  // Secrets are write-only: the page keeps no value and says one is stored.
  await expect(view.getByLabel("Access key")).toHaveValue("");
  await expect(view.getByLabel("Access key")).toHaveAttribute("placeholder", "Stored: type to replace it");

  const file = readFileSync(join(lab.data, "server.toml"), "utf8");
  expect(file).toContain('backup_dir = "backups"');
  expect(file).toContain("s3://console-logs/backups");
  expect(file).not.toContain(ACCESS_KEY);
  expect(file).not.toContain(SECRET_KEY);

  // Restart from the page: the supervisor starts the server again, which then runs with the saved values.
  const starts = lab.starts;
  await view.getByRole("button", { name: "Restart now" }).click();
  await page.locator("dialog").getByRole("button", { name: "Restart", exact: true }).click();
  await expect.poll(() => lab.starts, { timeout: 30000 }).toBe(starts + 1);
  await expect(view).toContainText("All in order", { timeout: 60000 });
  await expect(view.getByLabel("Backup folder")).toHaveValue("backups");
  await expect(view).not.toContainText("Restart needed");
});

test.describe("in Spanish", () => {
  test.use({ locale: "es-ES" });

  test("the Configuration page is shown in Spanish", async ({ page }) => {
    await openConfiguration(page);
    const view = page.locator("#adm-main");
    await expect(view.getByRole("heading", { name: "Configuración", level: 1 })).toBeVisible();
    await expect(view.getByLabel("Carpeta de backups")).toBeVisible();
    await expect(view.getByLabel("Clave de acceso")).toHaveAttribute("placeholder", "Guardado: escribe para reemplazarlo");
    await expect(view.getByRole("button", { name: "Guardar la configuración" })).toBeVisible();
    await expect(view).not.toContainText("Save configuration");
  });
});
