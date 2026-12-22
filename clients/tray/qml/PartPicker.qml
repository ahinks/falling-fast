// "Ask about this part": while open, a layer over every screen to drag a box
// on. Esc, a right click or a click without a drag leaves nothing marked.
// The layer closes before anything looks at the screen.
pragma ComponentBehavior: Bound
import QtQuick

Item {
    id: picker

    property Theme theme: Theme {}
    property var screens: Application.screens
    property bool open: false

    // Before a window is first shown (OverlayHost.prepare).
    signal windowCreated(Window window)
    // This window is to take the keyboard, for Esc.
    signal keysWanted(Window window)
    // A box on a screen (its index), in that screen's logical pixels.
    signal picked(int screen, real x, real y, real w, real h)
    // The layer went away, with or without a box.
    signal closed

    function screenLayer(index: int): Window {
        return layers.objectAt(index) as Window;
    }

    function finish(screen: int, box: rect) {
        open = false;
        if (box.width >= 4 && box.height >= 4)
            picked(screen, box.x, box.y, box.width, box.height);
        closed();
    }

    Instantiator {
        id: layers
        model: picker.open ? picker.screens : []
        delegate: Layer {}
    }

    component Layer: Window {
        id: layer

        required property var modelData
        required property int index

        screen: modelData
        x: modelData.virtualX
        y: modelData.virtualY
        width: modelData.width
        height: modelData.height
        color: "transparent"
        transientParent: null
        title: "Falling Fast: mark a part"
        flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.X11BypassWindowManagerHint
        property bool prepared: false
        visible: prepared

        Component.onCompleted: {
            picker.windowCreated(layer);
            prepared = true;
            if (index === 0)
                picker.keysWanted(layer);
        }

        Item {
            id: board
            objectName: "board"
            anchors.fill: parent
            focus: true
            Accessible.role: Accessible.Pane
            Accessible.name: "Drag a box around the part to ask about. Esc cancels."
            Keys.onEscapePressed: picker.finish(layer.index, Qt.rect(0, 0, 0, 0))

            property point from
            property point to
            readonly property rect box: Qt.rect(Math.min(from.x, to.x), Math.min(from.y, to.y), Math.abs(to.x - from.x), Math.abs(to.y - from.y))

            // The dim is four sides, so the box itself stays clear.
            Repeater {
                model: [Qt.rect(0, 0, board.width, board.box.y), Qt.rect(0, board.box.y + board.box.height, board.width, board.height - board.box.y - board.box.height), Qt.rect(0, board.box.y, board.box.x, board.box.height), Qt.rect(board.box.x + board.box.width, board.box.y, board.width - board.box.x - board.box.width, board.box.height)]
                Rectangle {
                    required property rect modelData
                    x: modelData.x
                    y: modelData.y
                    width: modelData.width
                    height: modelData.height
                    color: "#000000"
                    opacity: 0.35
                }
            }

            Rectangle {
                objectName: "box"
                visible: board.box.width > 0 && board.box.height > 0
                x: board.box.x - 2
                y: board.box.y - 2
                width: board.box.width + 4
                height: board.box.height + 4
                radius: 4
                color: "transparent"
                border.width: 2
                border.color: picker.theme.accent
            }

            Rectangle {
                visible: !area.pressed
                anchors.horizontalCenter: parent.horizontalCenter
                y: 48
                width: hint.implicitWidth + 36
                height: 40
                radius: 20
                color: "#e6181622"
                Text {
                    id: hint
                    anchors.centerIn: parent
                    text: "Drag a box around the part to ask about. Esc cancels."
                    color: "#ffffff"
                    font.pixelSize: 14
                    font.weight: Font.Medium
                }
            }

            MouseArea {
                id: area
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.RightButton
                cursorShape: Qt.CrossCursor
                onPressed: mouse => {
                    if (mouse.button === Qt.RightButton) {
                        picker.finish(layer.index, Qt.rect(0, 0, 0, 0));
                        return;
                    }
                    board.from = Qt.point(mouse.x, mouse.y);
                    board.to = board.from;
                }
                onPositionChanged: mouse => {
                    board.to = Qt.point(Math.max(0, Math.min(board.width, mouse.x)), Math.max(0, Math.min(board.height, mouse.y)));
                }
                onReleased: mouse => {
                    if (mouse.button === Qt.LeftButton)
                        picker.finish(layer.index, board.box);
                }
            }
        }
    }
}
