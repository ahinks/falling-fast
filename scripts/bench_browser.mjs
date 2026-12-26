// The browser half of scripts/bench_tasks.py: Chromium with the extension in a
// fresh profile, connected to the brain that runs. Prints "ready", and ends
// when its input closes.   node scripts/bench_browser.mjs PROFILE
import { createRequire } from "node:module";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const { chromium } = createRequire(join(root, "clients/browser/tests/e2e.mjs"))("playwright");
const ext = join(root, "src/fallingfast/browser/extension");
const ctx = await chromium.launchPersistentContext(process.argv[2], {
  ...(process.env.BROWSER ? { executablePath: process.env.BROWSER } : { channel: "chromium" }),
  headless: process.env.HEADED !== "1", viewport: null, colorScheme: "light",
  args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`, "--window-size=1200,900", "--lang=en-US", // date fields read the same everywhere
    ...(process.env.BROWSER && process.env.HEADED !== "1" ? ["--headless=new"] : [])],
  ignoreDefaultArgs: process.env.BROWSER ? ["--disable-extensions", "--headless"] : [],
});
ctx.on("dialog", () => {}); // left open for the extension: Playwright would answer them
const worker = ctx.serviceWorkers()[0] || (await ctx.waitForEvent("serviceworker"));
const you = ctx.pages()[0];
const panel = await ctx.newPage();
await panel.goto(`chrome-extension://${new URL(worker.url()).host}/panel.html`);
await panel.waitForFunction(() => document.querySelector("#status").textContent === "Ready", null, { timeout: 20000 });
// A fresh profile reads nothing before somebody agreed to it.
await panel.evaluate(() => document.querySelector("#agreed").click());
await panel.waitForFunction(() => document.querySelector("#agree").hidden);
await you.bringToFront();
console.log("ready");
process.stdin.resume().on("end", async () => { await ctx.close(); process.exit(0); });
