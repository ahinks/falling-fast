// The popover: the task field, refusals, the target picker, the cards, and
// the companion when it cannot float.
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

    Popover {
        id: popover
        theme: looks
        width: 392
    }

    SignalSpy {
        id: settingsAsked
        target: popover
        signalName: "settingsRequested"
    }

    SignalSpy {
        id: quitAsked
        target: popover
        signalName: "quitRequested"
    }

    SignalSpy {
        id: marks
        target: popover
        signalName: "markRequested"
    }

    SignalSpy {
        id: forgets
        target: popover
        signalName: "markForgotten"
    }

    SignalSpy {
        id: deskToggled
        target: popover
        signalName: "ownDesktopToggled"
    }
    SignalSpy {
        id: deskOpened
        target: popover
        signalName: "deskOpened"
    }
    SignalSpy {
        id: cancelled
        target: popover
        signalName: "scheduledCancelled"
    }
    SignalSpy {
        id: submitted
        target: popover
        signalName: "submitted"
    }

    SignalSpy {
        id: stopped
        target: popover
        signalName: "stopRequested"
    }

    SignalSpy {
        id: offerAnswered
        target: popover
        signalName: "offerAnswered"
    }

    SignalSpy {
        id: answerKept
        target: popover
        signalName: "answerKept"
    }

    SignalSpy {
        id: closed
        target: popover
        signalName: "closeRequested"
    }

    SignalSpy {
        id: pillAnswered
        target: popover
        signalName: "pillAnswered"
    }

    SignalSpy {
        id: pillApproved
        target: popover
        signalName: "pillApproved"
    }

    SignalSpy {
        id: pillCancelled
        target: popover
        signalName: "pillCancelled"
    }

    SignalSpy {
        id: dismissed
        target: popover
        signalName: "dismissed"
    }

    function card(aid, status, queued) {
        return {
            aid: aid,
            number: aid + 1,
            title: "Task " + (aid + 1),
            status: status,
            tone: "running",
            detail: "",
            queued: queued,
            busy: true,
            closable: aid > 0,
            instant: false,
            replay: "",
            offer: "",
            kept: false,
            plan: "",
            answer: "",
            saved: ""
        };
    }

    TestCase {
        name: "Popover"
        when: windowShown

        function init() {
            submitted.clear();
            deskToggled.clear();
            deskOpened.clear();
            stopped.clear();
            closed.clear();
            popover.cards = [];
            popover.refusal = "";
            popover.mode = "dry-run";
            popover.privateMode = false;
            popover.ownDesktop = false;
            popover.ownDesktopOffer = "";
            popover.deskAsked = false;
            popover.deskView = "";
            looks.reduceMotion = false;
            popover.listening = false;
            popover.companionInside = false;
            popover.drops = [];
            popover.pills = [];
            pillAnswered.clear();
            pillApproved.clear();
            pillCancelled.clear();
            dismissed.clear();
            findChild(popover, "field").text = "";
            // Cards removed above go at the next turn of the event loop.
            wait(0);
        }

        function test_a_card_marks_a_request_that_ran_without_a_model() {
            const plain = root.card(0, "Done", 0);
            const quick = root.card(1, "Done", 0);
            quick.instant = true;
            popover.cards = [plain, quick];
            wait(0);
            verify(!findChild(popover, "instant-0").visible);
            verify(findChild(popover, "instant-1").visible, "Instant badge");
        }

        function test_a_card_asks_to_keep_the_steps_and_marks_a_replay() {
            const asking = root.card(0, "Done", 0);
            asking.offer = "Next time I can do this without the model";
            asking.plan = "Press \"Export\"";
            popover.cards = [asking];
            verify(findChild(popover, "offer-0").visible);
            compare(findChild(popover, "plan-0").text, "Press \"Export\"");
            offerAnswered.clear();
            mouseClick(findChild(popover, "keepNot-0"));
            compare(offerAnswered.count, 1);
            compare(offerAnswered.signalArguments[0][1], false);
            mouseClick(findChild(popover, "keep-0"));
            compare(offerAnswered.signalArguments[1][1], true);
            const again = root.card(0, "Done", 0);
            again.replay = "Replayed";
            popover.cards = [again];
            verify(!findChild(popover, "offer-0").visible);
            verify(findChild(popover, "instant-0").visible);
        }

        function test_a_long_answer_can_be_read_copied_and_saved() {
            const card = root.card(0, "Done", 0);
            card.busy = false;
            popover.cards = [card];
            verify(!findChild(popover, "answer-0").visible);
            card.answer = "The 9:05 is the cheapest of them all.\n".repeat(20);
            popover.cards = [JSON.parse(JSON.stringify(card))];
            verify(findChild(popover, "answer-0").visible);
            const all = findChild(popover, "allOfIt-0");
            verify(all.visible, "twenty lines are more than it shows at first");
            const folded = findChild(popover, "answer-0").implicitHeight;
            all.clicked();
            tryVerify(() => findChild(popover, "answer-0").implicitHeight > folded + 100);
            compare(all.label, "Less");
            answerKept.clear();
            findChild(popover, "copyAnswer-0").clicked();
            findChild(popover, "saveAnswer-0").clicked();
            compare([answerKept.signalArguments[0][1], answerKept.signalArguments[1][1]], [false, true]);
            card.saved = "Copied.";
            popover.cards = [JSON.parse(JSON.stringify(card))];
            compare(findChild(popover, "saved-0").text, "Copied.");
            compare(all.label, "Less", "it stays open");
        }

        function test_a_part_of_the_screen_can_be_marked_and_let_go() {
            const mark = findChild(popover, "mark");
            verify(!mark.visible, "not where nothing works from the screen");
            popover.canMark = true;
            tryVerify(() => mark.x > 0);
            marks.clear();
            forgets.clear();
            mouseClick(mark);
            compare([marks.count, forgets.count], [1, 0]);
            popover.partMarked = true;
            compare(findChild(popover, "placeholder").text, "Ask about the marked part");
            compare(mark.Accessible.name, "Forget the marked part");
            mouseClick(mark);
            compare([marks.count, forgets.count], [1, 1]);
            popover.partMarked = false;
            popover.canMark = false;
        }

        function test_settings_and_quit_are_named_at_the_bottom() {
            settingsAsked.clear();
            quitAsked.clear();
            mouseClick(findChild(popover, "settingsOpen"));
            compare(settingsAsked.count, 1);
            compare(findChild(popover, "quit").label, "Quit");
            mouseClick(findChild(popover, "quit"));
            compare(quitAsked.count, 1);
        }

        function test_quit_says_first_that_it_stops_a_task() {
            quitAsked.clear();
            popover.cards = [root.card(0, "Working", 0)];
            mouseClick(findChild(popover, "quit"));
            compare(quitAsked.count, 0);
            compare(findChild(popover, "quit").label, "Stop tasks and quit");
            // The task ends meanwhile: there is nothing to warn about.
            popover.cards = [];
            compare(findChild(popover, "quit").label, "Quit");
            popover.cards = [root.card(0, "Working", 0)];
            mouseClick(findChild(popover, "quit"));
            mouseClick(findChild(popover, "quit"));
            compare(quitAsked.count, 1);
        }

        function test_what_waits_for_its_time_is_listed_and_can_be_cancelled() {
            verify(!findChild(popover, "scheduled").visible);
            const rows = [];
            for (let i = 1; i <= 6; ++i)
                rows.push({
                    id: i,
                    title: "Reminder: " + i,
                    when: "at 9:0" + i
                });
            popover.scheduled = rows;
            verify(findChild(popover, "scheduled").visible);
            verify(findChild(popover, "scheduled-4"));
            verify(!findChild(popover, "scheduled-5"), "four rows, and how many more");
            verify(findChild(popover, "scheduledMore").visible);
            tryVerify(() => findChild(popover, "scheduled-2").y > findChild(popover, "scheduled-1").y);
            cancelled.clear();
            mouseClick(findChild(popover, "cancel-2"));
            compare(cancelled.count, 1);
            compare(cancelled.signalArguments[0][0], 2);
            popover.scheduled = [];
            verify(!findChild(popover, "scheduled").visible);
        }

        function test_a_card_says_sent_or_not_checked_when_nothing_proved_it_worked() {
            const checked = root.card(0, "Done", 0);
            checked.tone = "done";
            const sent = root.card(1, "Sent", 0);
            sent.tone = "done";
            const unknown = root.card(2, "Not checked", 0);
            unknown.tone = "idle";
            popover.cards = [checked, sent, unknown];
            wait(0);
            compare(findChild(popover, "status-0").text, "Done");
            compare(findChild(popover, "status-1").text, "Sent");
            compare(findChild(popover, "status-2").text, "Not checked");
            compare(findChild(popover, "dot-1").color, looks.toneColor("done"));
            compare(findChild(popover, "dot-2").color, looks.toneColor("idle"), "no done colour without a reading");
        }

        function test_placeholder_is_ask_fallingfast_anything() {
            const placeholder = findChild(popover, "placeholder");
            compare(placeholder.text, "Ask Falling Fast anything");
            verify(placeholder.visible);
            const field = findChild(popover, "field");
            field.forceActiveFocus();
            keyClick(Qt.Key_O);
            verify(!placeholder.visible);
        }

        function test_enter_sends_the_request_and_clears_the_field() {
            const field = findChild(popover, "field");
            field.forceActiveFocus();
            field.text = "open files";
            keyClick(Qt.Key_Return);
            compare(submitted.count, 1);
            compare(submitted.signalArguments[0][0], "open files");
            compare(field.text, "");
            keyClick(Qt.Key_Return);
            compare(submitted.count, 1, "an empty field sends nothing");
        }

        function test_three_cards_max_with_queue_counts() {
            popover.cards = [root.card(0, "Working", 2), root.card(1, "Working", 3), root.card(2, "Working", 0), root.card(3, "Working", 1)];
            const cards = findChild(popover, "cards");
            compare(cards.count, 3);
            compare(findChild(popover, "queued-0").text, "2 waiting");
            compare(findChild(popover, "queued-1").text, "3 waiting");
            verify(!findChild(popover, "queued-2").visible, "nothing waiting, nothing shown");
            compare(findChild(popover, "queued-3"), null);
        }

        function test_cards_keep_their_place_when_one_closes() {
            popover.cards = [root.card(0, "Working", 0), root.card(1, "Done", 0), root.card(2, "Working", 0)];
            const third = findChild(popover, "card-2");
            popover.cards = [root.card(0, "Working", 0), root.card(2, "Working", 0)];
            compare(findChild(popover, "cards").count, 2);
            compare(findChild(popover, "card-2"), third, "the same card, not a new one");
            compare(findChild(popover, "card-1"), null);
        }

        function test_refusal_copy_appears() {
            const refusal = findChild(popover, "refusal");
            verify(!refusal.visible);
            popover.refusal = "Already 3 requests waiting. Wait or say stop.";
            verify(refusal.visible);
            compare(refusal.text, "Already 3 requests waiting. Wait or say stop.");
            popover.refusal = "Three assistants are already working. Wait for one to finish or stop one.";
            compare(refusal.text, "Three assistants are already working. Wait for one to finish or stop one.");
        }

        function test_every_card_shows_brain_disconnected() {
            const gone = [root.card(0, "Brain disconnected", 0), root.card(1, "Brain disconnected", 0)];
            gone[0].tone = gone[1].tone = "disconnected";
            popover.cards = gone;
            compare(findChild(popover, "status-0").text, "Brain disconnected");
            compare(findChild(popover, "status-1").text, "Brain disconnected");
        }

        function test_stop_and_close_name_their_card() {
            popover.cards = [root.card(0, "Working", 0), root.card(1, "Working", 0)];
            // Laid out (until then both cards sit at the top, one over the other).
            waitForRendering(popover);
            verify(!findChild(popover, "close-0").visible, "the first assistant has no close");
            mouseClick(findChild(popover, "stop-1"));
            compare(stopped.count, 1);
            compare(stopped.signalArguments[0][0], 1);
            mouseClick(findChild(popover, "close-1"));
            compare(closed.count, 1);
            compare(closed.signalArguments[0][0], 1);
        }

        function test_target_picker_for_background_and_private() {
            const picker = findChild(popover, "targetPicker");
            popover.mode = "dry-run";
            verify(!picker.visible);
            popover.mode = "background";
            verify(picker.visible);
            popover.mode = "guide";
            verify(!picker.visible);
            popover.privateMode = true;
            verify(picker.visible);
        }

        function test_a_browser_task_has_no_app_and_no_private_switch() {
            const chip = findChild(popover, "private");
            verify(chip.visible);
            popover.privateMode = true;
            popover.mode = "browser";
            verify(!findChild(popover, "targetPicker").visible);
            verify(!chip.visible);
            verify(findChild(popover, "caption").text.includes("its own browser tabs"));
        }

        function test_background_can_have_a_desktop_of_its_own() {
            const chip = findChild(popover, "ownDesktop");
            const picker = findChild(popover, "targetPicker");
            popover.mode = "background";
            verify(!chip.visible, "not where there is no such thing");
            popover.ownDesktopOffer = "ready";
            verify(chip.visible && picker.visible);
            verify(findChild(popover, "private").visible, "keeping requests needs it");
            tryVerify(() => picker.width > 150 && chip.width > 60, 1000, "both fit");
            mouseClick(chip);
            compare(deskToggled.count, 1);
            compare(deskToggled.signalArguments[0][0], true);
            popover.ownDesktop = true;
            verify(!picker.visible, "no app to choose: it opens its own");
            verify(!findChild(popover, "private").visible, "all of it is the assistant's");
            verify(findChild(popover, "caption").text.includes("Yours stays yours"));
            const view = findChild(popover, "deskView");
            verify(!view.visible, "nothing runs yet");
            popover.deskView = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
            tryVerify(() => view.visible && view.height > 100);
            mouseClick(view);
            compare(deskOpened.count, 1);
            popover.mode = "guide";
            verify(!chip.visible && !view.visible, "Background only");
        }

        function test_what_a_desktop_of_its_own_needs_is_said_when_asked() {
            const missing = findChild(popover, "ownDesktopMissing");
            popover.mode = "background";
            popover.ownDesktopOffer = "A desktop of its own needs openbox.";
            verify(!missing.visible, "nobody asked");
            mouseClick(findChild(popover, "ownDesktop"));
            verify(missing.visible);
            compare(missing.text, "A desktop of its own needs openbox.");
        }

        function test_every_mode_fits_its_segment() {
            for (const name of ["dry-run", "guide", "background", "browser", "drive"]) {
                const segment = findChild(popover, "mode-" + name);
                verify(segment.width >= segment.children[1].implicitWidth + 4, name + " " + segment.width + " for " + segment.children[1].implicitWidth);
            }
        }

        function test_reduce_motion_stops_the_sheen_and_breathing() {
            popover.cards = [root.card(0, "Waiting for you", 0)];
            const glass = findChild(popover, "glass");
            const dot = findChild(popover, "dot-0");
            verify(glass.animated);
            verify(dot.breathing);
            looks.reduceMotion = true;
            verify(!glass.animated);
            verify(!dot.breathing);
        }

        function test_no_layer_shell_moves_the_companion_into_the_popover() {
            const companion = findChild(popover, "companion");
            popover.companionNote = "Floating companion unavailable on this desktop";
            popover.drops = [{
                    aid: 0,
                    number: 1,
                    numbered: false,
                    say: "Opening Files",
                    label: ""
                }];
            popover.pills = [{
                    aid: 0,
                    number: 1,
                    numbered: false,
                    confirm_id: "c1",
                    summary: "Delete 12 files",
                    countdown_s: 30
                }];
            verify(!companion.visible, "it floats: nothing here");
            verify(findChild(popover, "pill-0") === null);

            popover.companionInside = true;
            verify(companion.visible);
            compare(findChild(popover, "companionNote").text, "Floating companion unavailable on this desktop");
            tryVerify(() => findChild(popover, "companionLine-0") !== null, 1000, "the drop's words");
            const pill = findChild(popover, "pill-0");
            verify(pill !== null, "the pill");
            compare(findChild(pill, "summary").text, "Delete 12 files");
            mouseClick(findChild(pill, "approve"));
            compare(pillAnswered.count, 1);
            compare(pillAnswered.signalArguments[0][0], 0);
            compare(pillAnswered.signalArguments[0][1], "c1");
            compare(pillAnswered.signalArguments[0][2], true);
        }

        function test_listening_shows_on_the_mic_and_in_the_field() {
            compare(findChild(popover, "mic").Accessible.name, "Hold to talk");
            popover.listening = true;
            compare(findChild(popover, "placeholder").text, "Listening");
            compare(findChild(popover, "mic").Accessible.name, "Listening");
        }

        function test_a_long_state_never_covers_the_name() {
            popover.headline = "Brain disconnected, in quite a wide font";
            wait(0);
            const title = findChild(popover, "title");
            const headline = findChild(popover, "headline");
            verify(title.x + title.contentWidth <= headline.x, title.contentWidth + " " + headline.x);
            verify(headline.truncated);
        }

        function test_the_header_says_listening_in_the_accent_while_the_microphone_is_open() {
            popover.headline = "Ready";
            compare(findChild(popover, "headline").text, "Ready");
            popover.listening = true;
            compare(findChild(popover, "headline").text, "Listening");
            compare(findChild(popover, "headline").color, popover.theme.accent);
            popover.listening = false;
            compare(findChild(popover, "headline").text, "Ready");
            verify(findChild(popover, "headline").color !== popover.theme.accent);
        }

        function test_the_keyboard_answers_the_lowest_numbered_pill() {
            const asking = (aid, id) => ({
                    aid: aid,
                    number: aid + 1,
                    numbered: true,
                    confirm_id: id,
                    summary: "Delete 12 files",
                    countdown_s: 30
                });
            const field = findChild(popover, "field");
            field.forceActiveFocus();
            field.text = "open files";
            keyClick(Qt.Key_Escape);
            compare(dismissed.count, 1, "nothing asks: Esc closes");
            compare(pillCancelled.count, 0);

            popover.pills = [asking(2, "c2"), asking(1, "c1")];
            compare(popover.lowestAskingAid, 1);
            keyClick(Qt.Key_Return, Qt.ControlModifier);
            compare(pillApproved.count, 1, "Ctrl+Enter approves");
            compare(pillApproved.signalArguments[0][0], 1, "the lowest-numbered");
            compare(submitted.count, 0, "and sends nothing");
            compare(field.text, "open files");
            keyClick(Qt.Key_Escape);
            compare(pillCancelled.count, 1, "Esc cancels");
            compare(pillCancelled.signalArguments[0][0], 1);
            compare(dismissed.count, 1);
            keyClick(Qt.Key_Return);
            compare(submitted.count, 1, "Enter alone still sends");
        }

        function test_a_waiting_question_shows_here_on_every_desktop() {
            const asks = {
                aid: 0,
                number: 1,
                numbered: false,
                confirm_id: "c7",
                summary: "Send the mail",
                countdown_s: 600,
                waits: true,
                waiting: false
            };
            popover.pills = [asks];
            verify(findChild(popover, "pill-0") === null, "it floats first");
            asks.waiting = true;
            popover.pills = [asks];
            tryVerify(() => findChild(popover, "pill-0") !== null, 1000);
            const pill = findChild(popover, "pill-0");
            verify(!findChild(pill, "ring").visible, "no countdown");
            verify(findChild(pill, "keysHint").text.indexOf("Esc cancels") > 0);
            findChild(popover, "field").forceActiveFocus();
            keyClick(Qt.Key_Return, Qt.ControlModifier);
            compare(pillApproved.count, 1);

            // Another view covers it: no key answers it unseen.
            popover.activityShown = true;
            compare(popover.lowestAskingAid, -1);
            keyClick(Qt.Key_Escape);
            compare(pillCancelled.count, 0);
            verify(!popover.activityShown, "Esc went back first");
            keyClick(Qt.Key_Escape);
            compare(pillCancelled.count, 1);

            mouseClick(findChild(pill, "cancel"));
            compare(pillAnswered.signalArguments[0][1], "c7");
            compare(pillAnswered.signalArguments[0][2], false);
            popover.pills = [];
            tryVerify(() => findChild(popover, "pill-0") === null, 1000, "closed");
        }

        function test_a_pill_shown_here_loses_its_countdown_when_it_runs_out() {
            const asks = {
                aid: 0,
                number: 1,
                numbered: false,
                confirm_id: "c8",
                summary: "Send the mail",
                countdown_s: 0.3,
                waits: true,
                waiting: false
            };
            popover.companionInside = true;
            popover.pills = [asks];
            const pill = findChild(popover, "pill-0");
            verify(findChild(pill, "ring").visible);
            tryVerify(() => pill.over, 2000);
            compare(pillAnswered.count, 0);
            popover.pills = [Object.assign({}, asks, {
                    waiting: true
                })];
            verify(!findChild(pill, "ring").visible);
            mouseClick(findChild(pill, "approve"));
            compare(pillAnswered.signalArguments[0][2], true);
        }

        function test_unbound_global_keys_are_said_under_the_header() {
            const note = findChild(popover, "keysProblem");
            verify(!note.visible);
            popover.keysProblem = "Ctrl+Space and Super+Esc are not available on this desktop.";
            verify(note.visible);
            compare(note.text, "Ctrl+Space and Super+Esc are not available on this desktop.");
            popover.keysProblem = "";
        }
    }
}
