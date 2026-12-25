// The plain screenshot half of scripts/bench_screenshots.py: a browser that
// takes one JSON list of actions a line and answers with a picture.
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

const root = resolve(import.meta.dirname, "..");
const { chromium } = createRequire(join(root, "clients/browser/tests/e2e.mjs"))("playwright");
const browser = await chromium.launch(process.env.BROWSER ? { executablePath: process.env.BROWSER } : {});
const ctx = await browser.newContext({ viewport: { width: 1200, height: 800 }, locale: "en-US" });
let page = await ctx.newPage(), said = [];
const watch = (p) => p.on("dialog", async (d) => { said.push(`dialog "${d.message()}", answered with OK`); await d.accept(); });
watch(page);
ctx.on("page", (p) => { page = p; watch(p); });
const run = {
  open: (url) => page.goto(url),
  back: () => page.goBack(),
  click: async (x, y, n = 1) => { await page.mouse.move(x, y); await page.mouse.click(x, y, { clickCount: n }); },
  type: (text) => page.keyboard.type(text),
  key: (key) => page.keyboard.press(key),
  scroll: async (dy) => { await page.mouse.move(600, 400); await page.mouse.wheel(0, dy); },
  wait: (ms) => page.waitForTimeout(Math.min(ms, 10000)),
  // An open list box is not in the picture, so choosing in one gets a word of its own.
  choose: (x, y, label) => page.evaluate(([x, y, label]) => {
    const el = document.elementFromPoint(x, y)?.closest("select, label")?.closest("select") ?? document.elementFromPoint(x, y);
    const o = [...(el?.options ?? [])].find((o) => o.label.trim() === label);
    if (!o) throw new Error(el?.options ? "it offers: " + [...el.options].map((o) => o.label).join(", ") : "no list box there");
    el.value = o.value;
    for (const kind of ["input", "change"]) el.dispatchEvent(new Event(kind, { bubbles: true }));
  }, [x, y, label]),
};
console.log("ready");
for await (const line of createInterface({ input: process.stdin })) {
  said = [];
  for (const [word, ...args] of JSON.parse(line)) {
    try { await run[word](...args); } catch (e) { said.push(`${word} failed: ${String(e.message).split("\n")[0]}`); break; }
    await page.waitForTimeout(150);
  }
  await page.waitForTimeout(300);
  const jpeg = await page.screenshot({ type: "jpeg", quality: 80 });
  console.log(JSON.stringify({ said, url: page.url(), jpeg: jpeg.toString("base64") }));
}
await browser.close();
