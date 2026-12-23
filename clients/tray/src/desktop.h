#pragma once

#include <QtCore/QObject>
#include <QtCore/QString>

#include <cstddef>

namespace fallingfast {

// Qt's platform plugin ("wayland", "xcb", "windows", "offscreen").
QString desktopPlatformName();

// KWin's blur effect is on (KWindowEffects; false without KF6 WindowSystem).
bool desktopKWinBlur();

// Blur behind a rounded rectangle of the window, in its logical pixels.
bool desktopBlurBehind(QObject* window, double x, double y, double w, double h, double radius);

// Shows, raises and focuses the window, with the compositor's activation
// token when there is one (Wayland's xdg-activation).
void desktopActivate(QObject* window, const QString& token);

}
