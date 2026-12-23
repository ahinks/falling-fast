// Falling Fast: what the client needs to know of the windows on its own
// hidden KWin, never loaded anywhere else. It gives each app's window the
// whole screen (dialogs float) and reports all of them, menus and other popups
// too, when they change.
"use strict";

const OWNER = "@OWNER@";

function clean(value) {
    return String(value === undefined || value === null ? "" : value).replace(/[\t\n\r]/g, " ");
}

// Whether a window that is to fill the screen does so yet. Until then what
// the app says of its elements and where KWin has the window disagree.
function settled(w) {
    const s = workspace.virtualScreenSize;
    const g = w.frameGeometry;
    return !(w.normalWindow && !w.transient && w.maximizable) || (g.width >= s.width && g.height >= s.height);
}

function report() {
    const lines = [];
    for (const w of workspace.stackingOrder) {
        if (!(w.normalWindow || w.dialog || w.utility || w.popupWindow)) {
            continue;
        }
        const g = w.clientGeometry;
        const b = w.bufferGeometry;
        lines.push([w.internalId, w.pid, Math.round(g.x), Math.round(g.y), Math.round(g.width),
            Math.round(g.height), w === workspace.activeWindow ? 1 : 0, settled(w) ? 1 : 0, w.resourceClass, w.resourceName,
            w.desktopFileName, w.caption, Math.round(b.x), Math.round(b.y), Math.round(b.width),
            Math.round(b.height), w.popupWindow ? 1 : 0].map(clean).join("\t"));
    }
    callDBus(OWNER, "/org/fallingfast/Desk", "org.fallingfast.Desk", "Report", lines.join("\n"));
}

function watch(w) {
    if (w.normalWindow && !w.transient) {
        w.noBorder = true;
        w.setMaximize(true, true);
    }
    w.frameGeometryChanged.connect(report);
    w.captionChanged.connect(report);
    w.windowClassChanged.connect(report);
}

workspace.windowAdded.connect(w => {
    watch(w);
    report();
});
workspace.windowRemoved.connect(report);
workspace.windowActivated.connect(report);
workspace.stackingOrder.forEach(watch);
report();
