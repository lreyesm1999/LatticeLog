// Browser tests of the web console: the flows a user goes through on a fresh install with the demo store (see
// global-setup.mjs). They check what the page shows, not how it is built, so a redesign keeps them valid as long as
// the same things stay reachable.
import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";

const state = JSON.parse(readFileSync(process.env.LATTICELOG_CONSOLE_STATE, "utf8"));
const origin = new URL(state.url).origin;

test("the link from 'latticelog ui' connects and keeps the token out of the address bar", async ({ page }) => {
  await page.goto(state.url);
  await expect(page.locator("#status-text")).toHaveText(/(Live|Connected) · 1 source/);
  await expect(page.locator("#tabs")).toBeVisible();
  expect(page.url()).not.toContain("token");
});

test("a wrong token is refused with a message", async ({ page }) => {
  await page.goto(`${origin}/ui#token=wrong-token`);
  await expect(page.locator("#connect")).toBeVisible();
  await expect(page.locator("#connect-error")).not.toBeEmpty();
  await expect(page.locator("#app")).toBeHidden();
});

test("Sources lists the demo store and opening it shows its events", async ({ page }) => {
  await page.goto(state.url);
  await page.locator("#tabs").getByRole("button", { name: "Sources" }).click();
  const row = page.locator("#ex-list tr.source", { hasText: "demo-store" });
  await expect(row).toBeVisible();
  await row.dblclick();
  await expect(page.locator("#view-search")).toBeVisible();
  await expect(page.locator("#events tr[class^='r-']").first()).toBeVisible();
});

test("an error search finds only errors, and an event opens with its fields", async ({ page }) => {
  await page.goto(state.url);
  await page.locator("#tabs").getByRole("button", { name: "Search" }).click();
  await page.locator("#range").selectOption({ label: "All time" });
  await page.locator("#where").fill("level >= ERROR");
  await page.locator("#where").press("Enter");
  const rows = page.locator("#events tr[class^='r-']");
  await expect(rows.first()).toBeVisible();
  // The list refreshes in place: wait until no row below ERROR is left.
  await expect(page.locator("#events tr[class^='r-']:not(.r-ERROR):not(.r-FATAL)")).toHaveCount(0);

  await rows.first().click();
  await expect(page.locator("#detail")).toBeVisible();
  await expect(page.locator("#detail-title")).not.toBeEmpty();
  await expect(page.locator("#detail-json")).toContainText(state.trace);
  await page.keyboard.press("Escape");
  await expect(page.locator("#detail")).toBeHidden();
});

test("Access allows an address and creates a key that is shown once, then both are taken back", async ({ page }) => {
  await page.goto(state.url);
  await page.locator("#tabs").getByRole("button", { name: "Access" }).click();
  const view = page.locator("#view-access");
  await expect(view).toContainText("Only this machine can connect");

  await page.locator("#allow-input").fill("192.0.2.0/24");
  await view.getByRole("button", { name: "Allow" }).click();
  await expect(view.locator("td", { hasText: "192.0.2.0/24" })).toBeVisible();
  await expect(view).toContainText("Other machines on the allowlist can connect");

  // The new key is shown once, in a dialog, like the server's tokens.
  await view.getByRole("tab", { name: /^Keys/ }).click();
  await page.locator("#key-name").fill("console-test");
  await view.getByRole("button", { name: "Create key" }).click();
  const shown = page.getByRole("dialog");
  await expect(shown.locator(".adm-secret")).toHaveText(/^llk_[0-9a-f]{64}$/);
  await shown.locator("button.primary", { hasText: "Close" }).click(); // the dialog also has an X named Close
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const row = view.locator("tr", { hasText: "console-test" });
  await expect(row).toContainText("never");

  // Revoking asks first, with what it does.
  await row.getByRole("button", { name: "Revoke" }).click();
  const confirm = page.getByRole("dialog");
  await expect(confirm).toContainText("Whoever uses it loses access at once.");
  await confirm.getByRole("button", { name: "Revoke" }).click();
  await expect(view).toContainText("No keys yet");
  await view.getByRole("tab", { name: /^Addresses/ }).click();
  await view.locator("tr", { hasText: "192.0.2.0/24" }).getByRole("button", { name: "Remove" }).click();
  await expect(view).toContainText("Only this machine can connect");
});

test.describe("in Spanish", () => {
  test.use({ locale: "es-ES" });

  test("Access is shown in Spanish, its file picker included", async ({ page }) => {
    await page.goto(state.url);
    await page.locator("#tabs").getByRole("button", { name: "Acceso" }).click();
    const view = page.locator("#view-access");
    await expect(view).toContainText("Solo esta máquina puede conectarse");
    await expect(view.getByRole("button", { name: "Permitir" })).toBeVisible();
    await view.getByRole("tab", { name: /^Claves/ }).click();
    await expect(view.getByRole("button", { name: "Crear clave" })).toBeVisible();
    await view.getByRole("tab", { name: /^Certificado/ }).click();
    await expect(view.getByRole("button", { name: "Copiar la huella" })).toBeVisible();
    await view.getByText("Usar tu propio certificado (PFX)").click();
    await expect(view.getByRole("button", { name: "Elegir fichero…" })).toBeVisible();
    await expect(view).toContainText("Ningún fichero elegido");
    await expect(view).not.toContainText("Only this machine can connect");
  });
});

test("Overview and Storage show the store's numbers", async ({ page }) => {
  await page.goto(state.url);
  await page.locator("#tabs").getByRole("button", { name: "Overview" }).click();
  await expect(page.locator("#stat-cards")).not.toBeEmpty();
  await page.locator("#tabs").getByRole("button", { name: "Storage" }).click();
  await expect(page.locator("#catalog-cards")).toContainText(/8,?042/);
});
