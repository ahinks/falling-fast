// Makes the pictures and targets of the pointer test (scripts/bench_pointer.py):
//   node benchmarks/pointer/make.mjs
// Six everyday screens written here. Each target is a control whose place the
// browser knows, and an instruction as the planner writes it.
import { writeFileSync } from "node:fs";
import { createRequire } from "node:module";
const { chromium } = createRequire(import.meta.url)("playwright");
const here = new URL(".", import.meta.url).pathname;
const css = `*{box-sizing:border-box}body{margin:0;font:14px/1.4 'DejaVu Sans',sans-serif;color:#1d1d22;background:#fff;width:1280px;height:800px;overflow:hidden}
button{font:inherit;padding:6px 14px;border:1px solid #bbb;border-radius:6px;background:#f6f6f8}button.p{background:#5b3fd6;color:#fff;border-color:#5b3fd6}
input,select{font:inherit;padding:6px 8px;border:1px solid #bbb;border-radius:6px}.bar{display:flex;gap:8px;align-items:center;padding:10px 16px;border-bottom:1px solid #ddd;background:#fafafc}
.row{display:flex;gap:12px;align-items:center;padding:9px 16px;border-bottom:1px solid #eee}.g{flex:1}h1{font-size:20px;margin:0}`;
const icon = (d, t, label) =>
  `<button data-t="${t}" title="${label}" style="padding:5px 7px"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="#333" stroke-width="2"><path d="${d}"/></svg></button>`;
const people = ["Ana Torres", "Ben Okafor", "Chloe Martin", "Deniz Kaya", "Elif Aydin", "Farid Rahimi", "Grace Lin", "Hugo Silva", "Ines Moreau", "Jonas Weber", "Kira Novak", "Liam Byrne"];
const pages = {
  settings: `<div class=bar><h1>Settings</h1></div><div style="display:flex"><div style="width:220px;border-right:1px solid #ddd;height:740px">
    ${["General", "Appearance", "Notifications", "Privacy", "Keyboard", "Network", "Storage", "About"].map((n) => `<div class=row data-t="nav-${n}">${n}</div>`).join("")}</div><div class=g style="padding:20px">
    ${["Start at login", "Show previews", "Play sounds", "Check for updates", "Send crash reports"].map((n, i) => `<div class=row><span class=g>${n}</span><input type=checkbox data-t="check-${i}" ${i % 2 ? "checked" : ""}></div>`).join("")}
    <div class=row><span class=g>Language</span><select data-t=lang><option>English</select></div><div style="margin-top:300px;text-align:right"><button data-t=cancel>Cancel</button> <button data-t=apply>Apply</button> <button class=p data-t=ok>OK</button></div></div></div>`,
  mail: `<div class=bar><button class=p data-t=compose>Compose</button><input data-t=search placeholder="Search mail" style="width:420px"><span class=g></span><button data-t=refresh>Refresh</button></div>
    ${people.map((n, i) => `<div class=row data-t="mail-${i}"><input type=checkbox data-t="pick-${i}"><b style="width:150px">${n}</b><span class=g>${["Lunch on Friday?", "Invoice 2087", "Photos from the trip", "Meeting notes", "Your order has shipped", "Question about the budget"][i % 6]}</span><span>${9 + i}:15</span></div>`).join("")}`,
  toolbar: `<div class=bar>${icon("M12 5v14M5 12h14", "new", "New")}${icon("M4 7h6l2 2h8v10H4z", "open", "Open folder")}${icon("M5 4h11l3 3v13H5zM8 4v5h7V4M8 20v-6h8v6", "save", "Save")}${icon("M9 14L4 9l5-5M4 9h10a6 6 0 010 12h-3", "undo", "Undo")}${icon("M15 14l5-5-5-5M20 9H10a6 6 0 000 12h3", "redo", "Redo")}${icon("M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13", "trash", "Delete")}${icon("M11 4a7 7 0 100 14 7 7 0 000-14M16 16l5 5", "find", "Find")}
    <span class=g></span><button data-t=share>Share</button></div><div style="padding:40px 200px;font-size:16px"><h1>Trip plan</h1>${"<p>We leave early on Saturday and stop for lunch on the way. Everyone brings water, a map and a warm coat.</p>".repeat(6)}</div>`,
  table: `<div class=bar><h1>Orders</h1><span class=g></span><button data-t=export>Export</button></div><div class=row><b style="width:100px">Order</b><b style="width:240px">Customer</b><b style="width:140px" data-t=sort-total>Total</b><b class=g>Status</b></div>
    ${people.map((n, i) => `<div class=row><span style="width:100px">#${4100 + i * 7}</span><span style="width:240px">${n}</span><span style="width:140px">${(i * 37 + 12.5).toFixed(2)}</span><span class=g>${i % 3 ? "Paid" : "Open"}</span><button data-t="edit-${i}">Edit</button><button data-t="view-${i}">View</button></div>`).join("")}<div class=bar style="justify-content:center"><button data-t=prev>Previous</button><button data-t=page3>3</button><button data-t=next>Next</button></div>`,
  calendar: `<div class=bar><button data-t=back>&lt;</button><h1>March 2027</h1><button data-t=forward>&gt;</button></div><div style="display:grid;grid-template-columns:repeat(7,1fr);gap:4px;padding:16px">
    ${Array.from({ length: 31 }, (_, i) => `<div data-t="day-${i + 1}" style="height:110px;border:1px solid #ddd;border-radius:6px;padding:8px">${i + 1}${i === 11 ? '<div style="background:#dcd4ff;margin-top:8px;padding:2px 6px">Dentist</div>' : ""}</div>`).join("")}</div>`,
  dialog: `<div class=bar><h1>Files</h1></div>${["Budget.ods", "Letter.odt", "Photo.png", "Notes.txt"].map((n) => `<div class=row data-t="file-${n}">${n}</div>`).join("")}<div style="position:absolute;inset:0;background:#0005"></div>
    <div style="position:absolute;left:400px;top:260px;width:480px;background:#fff;border-radius:12px;padding:24px;box-shadow:0 10px 40px #0006"><button data-t=x style="position:absolute;right:12px;top:12px;padding:2px 8px">×</button><h1>Rename file</h1><p>New name</p><input data-t=name value="Budget.ods" style="width:100%"><div style="text-align:right;margin-top:24px"><button data-t=keep>Keep old name</button> <button class=p data-t=rename>Rename</button></div></div>`,
};
const ask = {
  settings: [["apply", 'Click the "Apply" button'], ["cancel", 'Click the "Cancel" button'], ["check-2", 'Click the checkbox for "Play sounds"'], ["nav-Privacy", 'Click "Privacy" in the list on the left'], ["lang", "Click the language menu"]],
  mail: [["compose", 'Click the "Compose" button'], ["search", "Click the search box"], ["pick-3", "Click the checkbox next to the mail from Deniz Kaya"], ["mail-6", "Click the mail from Grace Lin"], ["refresh", 'Click the "Refresh" button']],
  toolbar: [["save", "Click the save icon"], ["undo", "Click the undo icon"], ["trash", "Click the trash can icon"], ["find", "Click the magnifying glass icon"], ["share", 'Click the "Share" button']],
  table: [["edit-4", 'Click the "Edit" button in the row of Elif Aydin'], ["view-9", 'Click the "View" button in the row of Jonas Weber'], ["next", 'Click the "Next" button'], ["export", 'Click the "Export" button'], ["page3", "Click page 3"]],
  calendar: [["day-12", "Click March 12"], ["day-24", "Click day 24"], ["forward", "Click the arrow to the next month"], ["day-31", "Click day 31"], ["back", "Click the arrow to the month before"]],
  dialog: [["rename", 'Click the "Rename" button'], ["keep", 'Click the "Keep old name" button'], ["name", "Click the name field"], ["x", "Close the dialog with the x in its corner"]],
};
const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
const targets = [], controls = {};
for (const [name, html] of Object.entries(pages)) {
  await page.setContent(`<!doctype html><style>${css}</style>${html}`);
  await page.screenshot({ path: `${here}${name}.jpg`, type: "jpeg", quality: 85 });
  // What the screen's accessibility list would say: role, name, place.
  controls[name] = await page.evaluate(() =>
    [...document.querySelectorAll("button,input,select,[data-t],h1,b,span,p")].flatMap((e) => {
      const b = e.getBoundingClientRect(), text = e.innerText?.trim().replace(/\s+/g, " ") ?? "";
      const role = { BUTTON: "AXButton", SELECT: "AXPopUpButton", H1: "AXHeading", SPAN: "AXStaticText", B: "AXStaticText", P: "AXStaticText" }[e.tagName]
        ?? (e.type === "checkbox" ? "AXCheckBox" : e.tagName === "INPUT" ? "AXTextField" : "AXRow");
      const title = e.title || e.placeholder || (e.type === "checkbox" ? e.parentElement.innerText.trim().split("\n")[0] : text);
      return title && b.y + b.height <= 800 ? [{ role, title, x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.width), h: Math.round(b.height) }] : [];
    }));
  for (const [t, instruction] of ask[name]) {
    const b = await page.locator(`[data-t="${t}"]`).first().boundingBox();
    if (!b || b.y + b.height > 800) throw new Error(`${name}: ${t} is not on the picture`);
    targets.push({ page: name, instruction, box: [b.x, b.y, b.width, b.height].map((v) => Math.round(v)) });
  }
}
await browser.close();
writeFileSync(`${here}controls.json`, `{\n${Object.entries(controls).map(([k, v]) => `  "${k}": [\n${v.map((c) => "    " + JSON.stringify(c)).join(",\n")}\n  ]`).join(",\n")}\n}\n`);
writeFileSync(`${here}targets.json`, `[\n${targets.map((t) => "  " + JSON.stringify(t)).join(",\n")}\n]\n`);
console.log(`${targets.length} targets`);
