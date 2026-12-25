#pragma once

#include <QtCore/QString>
#include <QtGui/QGuiApplication>
#include <memory>

#include "rust/cxx.h"

namespace fallingfast {

// A QApplication (Qt Widgets) behind the QGuiApplication interface, made with
// the process's arguments. Closing the last window does not quit it.
std::unique_ptr<QGuiApplication> trayApplicationNew(const rust::Vec<rust::String>& args);

// Puts `text` on the clipboard (a Copy button in Settings). What it copies can
// be a secret: after `clearAfterMs` (when above 0) the clipboard is cleared if
// it still holds that text, and nothing else keeps it.
void copyToClipboard(const QString& text, int clearAfterMs);

// The text on the clipboard; empty when there is none. On Wayland an app sees
// it only while one of its windows has the keyboard.
QString clipboardText();

// The person's Documents folder, or empty.
QString documentsFolder();

// How far right the pointer is, over all screens; NaN where an app is not
// told (Wayland).
double pointerX();

}
