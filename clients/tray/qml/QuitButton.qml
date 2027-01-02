// Quits Falling Fast. While a task runs, the first press says that quitting
// stops it, and a second one within a few seconds does it.
import QtQuick

GlassButton {
    id: quit

    // Some assistant has a task.
    property bool busy: false
    property string idleLabel: "Quit"
    property bool armed: false

    signal quitRequested

    label: armed ? "Stop tasks and quit" : idleLabel
    onBusyChanged: if (!busy)
        armed = false
    onVisibleChanged: armed = false
    onClicked: {
        if (busy && !armed) {
            armed = true;
            forget.restart();
        } else {
            armed = false;
            quitRequested();
        }
    }

    Timer {
        id: forget
        interval: 5000
        onTriggered: quit.armed = false
    }
}
