// The Activity view: rows show what each request used, with its badges;
// Clear and Back are signals. The words come from activity.rs.
import QtQuick
import QtTest
import ".."

Item {
    id: root
    width: 520
    height: 900

    Theme {
        id: looks
    }

    function rows() {
        return [
            {
                title: "Open the downloads folder",
                state: "done",
                outcome: "Sent",
                time: "140 ms",
                calls: "No model",
                tokens: "",
                scope: "",
                cost: "",
                badges: ["Instant"]
            },
            {
                title: "Find the invoice",
                state: "done",
                time: "8.2 s",
                calls: "4 model calls",
                tokens: "at least 5,200 tokens in, 310 out",
                scope: "Main model + pointer",
                cost: "at least $0.0042",
                badges: ["Local pointer"],
                modality: "Voice",
                kinds: [
                    {
                        name: "Main model",
                        text: "3 calls \u00b7 5,000 tokens in (4,000 cached), 300 out"
                    },
                    {
                        name: "Speech to text",
                        text: "1 call \u00b7 2.4 s of audio"
                    }
                ]
            },
            {
                title: "Empty the trash",
                state: "done",
                time: "3.1 s",
                calls: "2 model calls",
                tokens: "1,200 tokens in, 80 out",
                scope: "Main model",
                cost: "",
                badges: ["Dexter"]
            }
        ];
    }

    Popover {
        id: popover
        theme: looks
        width: 392
        height: implicitHeight
    }

    SignalSpy {
        id: cleared
        target: popover
        signalName: "activityCleared"
    }

    SignalSpy {
        id: copied
        target: popover
        signalName: "activityCopied"
    }

    TestCase {
        name: "Activity"
        when: windowShown

        function init() {
            popover.activity = root.rows();
            popover.activityShown = false;
            cleared.clear();
            copied.clear();
        }

        function child(name) {
            const item = findChild(popover, name);
            verify(item !== null, name + " exists");
            return item;
        }

        function test_rows_show_tokens_and_badges() {
            mouseClick(child("activityOpen"));
            verify(popover.activityShown);
            verify(child("activityView").visible);
            verify(!child("activityEmpty").visible);
            const list = child("activityList");
            tryCompare(list, "count", 3);
            tryVerify(() => findChild(list, "activityRow-2") !== null, 2000, "every row is laid out");

            const instant = findChild(list, "activityRow-0");
            verify(instant !== null);
            compare(findChild(instant, "activityRowTitle").text, "Open the downloads folder");
            verify(findChild(instant, "activityBadge-Instant") !== null, "Instant badge");
            compare(findChild(instant, "activityRowDetails").text, "Sent \u00b7 140 ms \u00b7 No model", "sent, not checked: never Done");
            verify(!findChild(instant, "activityRowScope").visible, "no totals, nothing counted");

            const counted = findChild(list, "activityRow-1");
            const details = findChild(counted, "activityRowDetails").text;
            verify(details.indexOf("at least 5,200 tokens in, 310 out") >= 0, details);
            verify(details.indexOf("at least $0.0042") >= 0, details);
            compare(findChild(counted, "activityRowScope").text, "Counts: Main model + pointer");
            verify(findChild(counted, "activityBadge-Local pointer") !== null);

            compare(findChild(counted, "activityModality").text, "Voice");
            verify(!findChild(instant, "activityModality").visible, "no modality, no label");
            // Opened, it shows each kind's numbers.
            const toggle = findChild(counted, "activityRowToggle");
            verify(toggle.visible);
            compare(toggle.text, "Show by kind");
            mouseClick(counted);
            compare(counted.expanded, true);
            compare(toggle.text, "Hide by kind");
            tryVerify(() => findChild(counted, "activityKind") !== null);
            verify(findChild(counted, "activityKind").text.indexOf("Main model: 3 calls") === 0);
            verify(!findChild(instant, "activityRowToggle").visible, "nothing to open");
            // A running task's new numbers leave it open.
            const view = child("activityView");
            const before = view.rows;
            view.rows = JSON.parse(JSON.stringify(before));
            compare(findChild(list, "activityRow-1"), counted, "not built anew");
            compare(counted.expanded, true);

            const dexter = findChild(list, "activityRow-2");
            verify(findChild(dexter, "activityBadge-Dexter") !== null);
            verify(findChild(dexter, "activityRowDetails").text.indexOf("$") < 0, "no cost unless reported");
        }

        function test_a_result_stays_readable_and_can_be_copied() {
            const rows = root.rows();
            rows[0].id = 3;
            rows[1].id = 2;
            rows[1].outcome = "Failed";
            rows[1].text = "The page asked for a sign in. ".repeat(12);
            popover.activity = rows;
            mouseClick(child("activityOpen"));
            const list = child("activityList");
            tryVerify(() => findChild(list, "activityRow-1") !== null, 2000);
            verify(!findChild(findChild(list, "activityRow-0"), "activityResult").visible, "nothing said, nothing shown");
            const row = findChild(list, "activityRow-1");
            compare(findChild(row, "activityRowDetails").text.indexOf("Failed \u00b7 8.2 s"), 0);
            const words = findChild(row, "activityRowText");
            tryCompare(words, "lineCount", 4);
            const whole = findChild(row, "activityRowWhole");
            compare(whole.label, "All of it");
            mouseClick(whole);
            tryVerify(() => words.lineCount > 4);
            compare(row.expanded, false, "the row's own press is another thing");
            compare(whole.label, "Less");
            mouseClick(whole);
            tryCompare(words, "lineCount", 4);
            const copy = findChild(row, "activityRowCopy");
            mouseClick(copy);
            compare(copied.count, 1);
            compare(copied.signalArguments[0][0], 2);
            compare(copy.label, "Copied");
            compare(row.expanded, false);
        }

        function test_clear_and_back() {
            popover.activityShown = true;
            mouseClick(child("activityClear"));
            compare(cleared.count, 1);
            popover.activity = [];
            verify(child("activityEmpty").visible);
            verify(!child("activityClear").enabled, "nothing to clear");
            mouseClick(child("activityBack"));
            verify(!popover.activityShown);
            verify(child("activityOpen").visible, "the popover is back");
        }

        function test_escape_closes_the_view_first() {
            popover.activityShown = true;
            popover.forceActiveFocus();
            keyClick(Qt.Key_Escape);
            verify(!popover.activityShown);
        }
    }
}
