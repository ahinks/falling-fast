// Marking a part of the screen: the box that was dragged, and nothing when it
// was given up.
import QtQuick
import QtTest
import ".."

Item {
    width: 100
    height: 100

    PartPicker {
        id: picker
        screens: [Application.screens[0]]
        onClosed: tests.closes++
        onPicked: (screen, x, y, w, h) => tests.box = [screen, x, y, w, h]
    }

    TestCase {
        id: tests
        name: "PartPicker"
        when: windowShown

        property int closes: 0
        property var box: null

        function init() {
            closes = 0;
            box = null;
            show();
        }

        function show() {
            picker.open = true;
            tryVerify(() => picker.screenLayer(0) !== null && picker.screenLayer(0).visible);
            tryVerify(() => board().width > 0);
        }

        function board() {
            return findChild(picker.screenLayer(0).contentItem, "board");
        }

        function test_a_box_dragged_up_and_left_is_the_same_box() {
            const b = board();
            mousePress(b, 220, 160);
            mouseMove(b, 120, 100);
            mouseMove(b, 60, 40);
            mouseRelease(b, 60, 40);
            compare(box, [0, 60, 40, 160, 120]);
            compare(closes, 1);
            verify(!picker.open);
            tryVerify(() => picker.screenLayer(0) === null);
        }

        function test_a_click_or_a_right_click_marks_nothing() {
            mouseClick(board(), 50, 50);
            compare([box, closes], [null, 1]);
            show();
            mousePress(board(), 50, 50, Qt.RightButton);
            compare([box, closes], [null, 2]);
        }

        function test_esc_gives_up() {
            board().forceActiveFocus();
            const w = picker.screenLayer(0);
            w.requestActivate();
            tryVerify(() => w.active);
            keyClick(Qt.Key_Escape);
            compare([box, closes], [null, 1]);
        }
    }
}
