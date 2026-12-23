// Falling Fast: keeps the windows of the apps its user chose to hide out of
// every screen capture, through KWin's Window.excludeFromCapture (Plasma 6.6
// and later). Loaded by Falling Fast while it runs; once its D-Bus name is
// gone (quit or crashed) this undoes what it did and stops.
"use strict";

const OWNER = @OWNER@;
let names = @NAMES@;
const mine = []; // the windows this script hid: only these are shown again
const watched = [];
let done = false;

// As privacy::app_key compares names.
function key(name) {
    return String(name || "").trim().toLowerCase().replace(/\.exe$/, "").replace(/[ _-]/g, "");
}

function listed(window) {
    const file = String(window.desktopFileName || "");
    const own = [window.resourceClass, window.resourceName, file, file.slice(file.lastIndexOf(".") + 1)];
    return own.some(name => key(name) !== "" && names.indexOf(key(name)) >= 0);
}

function apply(window) {
    if (done || !window || typeof window.excludeFromCapture !== "boolean") {
        return;
    }
    const at = mine.indexOf(window);
    if (listed(window)) {
        // One the user hid already stays theirs.
        if (!window.excludeFromCapture) {
            window.excludeFromCapture = true;
            if (at < 0) {
                mine.push(window);
            }
        }
    } else if (at >= 0) {
        mine.splice(at, 1); // first: the change below calls this again
        window.excludeFromCapture = false;
    }
}

function watch(window) {
    if (!window || watched.indexOf(window) >= 0) {
        return;
    }
    watched.push(window);
    window.windowClassChanged.connect(() => apply(window));
    window.desktopFileNameChanged.connect(() => apply(window));
    // The script of a Falling Fast that quit seconds ago shows its windows
    // again: this one hides them in the same moment, not at its next tick.
    if (window.excludeFromCaptureChanged) {
        window.excludeFromCaptureChanged.connect(() => apply(window));
    }
    apply(window);
}

function forget(window) {
    for (const list of [mine, watched]) {
        const at = list.indexOf(window);
        if (at >= 0) {
            list.splice(at, 1);
        }
    }
}

function all() {
    for (const window of workspace.stackingOrder) {
        watch(window);
        apply(window);
    }
}

function restore() {
    done = true;
    for (const window of mine) {
        window.excludeFromCapture = false;
    }
    mine.length = 0;
}

const timer = new QTimer();

function call(method, ...args) {
    callDBus(OWNER, "/org/fallingfast/Hide", "org.fallingfast.Hide", method, ...args);
}

function tick() {
    callDBus("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", OWNER, alive => {
        if (done) {
            return;
        }
        if (!alive) {
            restore();
            timer.stop();
            return;
        }
        call("Names", text => {
            names = text ? String(text).split("\n") : [];
            all();
        });
        // Whether this KWin can hide at all, asked of the windows themselves.
        call("Report", workspace.stackingOrder.some(window => typeof window.excludeFromCapture === "boolean"));
    });
}

workspace.windowAdded.connect(watch);
workspace.windowRemoved.connect(forget);
all();
timer.interval = 3000;
timer.timeout.connect(tick);
timer.start();
tick();
