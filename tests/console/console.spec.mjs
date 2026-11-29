// Browser tests of the web console: the flows a user goes through on a fresh install with the demo store (see
// global-setup.mjs). They check what the page shows, not how it is built, so a redesign keeps them valid as long as
// the same things stay reachable.
import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";
import { STATE } from "./global-setup.mjs";

const state = JSON.parse(readFileSync(STATE, "utf8"));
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

test("Overview and Storage show the store's numbers", async ({ page }) => {
  await page.goto(state.url);
  await page.locator("#tabs").getByRole("button", { name: "Overview" }).click();
  await expect(page.locator("#stat-cards")).not.toBeEmpty();
  await page.locator("#tabs").getByRole("button", { name: "Storage" }).click();
  await expect(page.locator("#catalog-cards")).toContainText(/8,?042/);
});
