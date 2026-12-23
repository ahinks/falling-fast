// The mode switch: four modes, and Drive locked unless the person consented
// and Drive is unlocked on this platform.
import QtQuick
import QtTest
import ".."

Item {
    id: root
    width: 400
    height: 120

    Theme {
        id: looks
    }

    ModeSwitch {
        id: modes
        theme: looks
        width: 324
        mode: "dry-run"
    }

    SignalSpy {
        id: picked
        target: modes
        signalName: "picked"
    }

    SignalSpy {
        id: lockedPicked
        target: modes
        signalName: "lockedPicked"
    }

    TestCase {
        name: "ModeSwitch"
        when: windowShown

        function init() {
            picked.clear();
            lockedPicked.clear();
            modes.mode = "dry-run";
            modes.driveConsent = false;
            modes.drivePlatform = true;
        }

        function test_five_modes_in_order() {
            const names = ["dry-run", "guide", "background", "browser", "drive"];
            const labels = ["Dry run", "Guide", "Background", "Browser", "Drive"];
            for (let i = 0; i < names.length; ++i) {
                const segment = findChild(modes, "mode-" + names[i]);
                verify(segment, names[i]);
                compare(segment.label, labels[i]);
            }
            const dry = findChild(modes, "mode-dry-run");
            const drive = findChild(modes, "mode-drive");
            verify(dry.x < drive.x);
        }

        // A desktop font wider than usual is the same as a narrower switch.
        function test_the_names_never_touch() {
            for (const width of [324, 305, 290]) {
                modes.width = width;
                wait(0);
                let end = -100;
                for (const name of ["dry-run", "guide", "background", "browser", "drive"]) {
                    const label = findChild(modes, "label-" + name);
                    const x = label.mapToItem(modes, 0, 0).x;
                    verify(x >= end + 4, width + ": " + name + " starts at " + x + ", the last ended at " + end);
                    end = x + label.width;
                }
                verify(end < width, width + ": the last name ends inside");
            }
            modes.width = 324;
        }

        function test_picking_a_mode_asks_for_it() {
            mouseClick(findChild(modes, "mode-background"));
            compare(picked.count, 1);
            compare(picked.signalArguments[0][0], "background");
        }

        function test_drive_locked_without_consent() {
            const drive = findChild(modes, "mode-drive");
            verify(drive.locked);
            mouseClick(drive);
            compare(picked.count, 0);
            compare(lockedPicked.count, 1);
            compare(modes.mode, "dry-run");
        }

        function test_drive_locked_where_the_platform_flag_is_off() {
            modes.driveConsent = true;
            modes.drivePlatform = false;
            const drive = findChild(modes, "mode-drive");
            verify(drive.locked);
            mouseClick(drive);
            compare(picked.count, 0);
        }

        function test_drive_with_consent_and_the_flag() {
            modes.driveConsent = true;
            modes.drivePlatform = true;
            const drive = findChild(modes, "mode-drive");
            verify(!drive.locked);
            mouseClick(drive);
            compare(picked.count, 1);
            compare(picked.signalArguments[0][0], "drive");
        }

        function test_the_keyboard_picks_too() {
            const guide = findChild(modes, "mode-guide");
            guide.forceActiveFocus();
            keyClick(Qt.Key_Space);
            compare(picked.count, 1);
            compare(picked.signalArguments[0][0], "guide");
        }
    }
}
