// The Get started page: what each step says and asks for, and that it asks
// for nothing twice by itself.
pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import ".."

Item {
    id: root
    width: 600
    height: 1400

    Theme {
        id: looks
    }

    Component {
        id: page

        GetStarted {
            width: 560
            height: implicitHeight
            theme: looks
            scrolling: false
            windows: true
            view: root.sample({})
        }
    }

    function sample(over) {
        return Object.assign({
            providers: [
                {
                    name: "OpenRouter",
                    needs_key: true
                },
                {
                    name: "Anthropic",
                    needs_key: true
                },
                {
                    name: "Local",
                    needs_key: false
                },
                {
                    name: "ChatGPT plan",
                    needs_key: false
                }
            ],
            provider: "ChatGPT plan",
            needs_key: false,
            key_saved: false,
            codex_install: "irm https://chatgpt.com/codex/install.ps1 | iex",
            pull_command: "",
            ptt_key: "Ctrl+Space",
            setup: root.setup("todo", "Codex is not installed."),
            browser: {
                connected: 0
            },
            engines: {
                small: {
                    ollama: false,
                    link: "https://ollama.com/download"
                }
            }
        }, over);
    }

    function setup(state, text, working) {
        return {
            working: working || false,
            error: "",
            took: state === "ready" ? "1.1 s" : "",
            rows: [
                {
                    id: "model",
                    state: state,
                    text: text
                }
            ]
        };
    }

    TestCase {
        name: "GetStarted"
        when: windowShown

        SignalSpy {
            id: spy
        }

        function make(over) {
            return createTemporaryObject(page, root, {
                view: root.sample(over || {})
            });
        }

        function watch(item, name) {
            spy.target = item;
            spy.signalName = name;
            spy.clear();
        }

        function press(item, name) {
            const button = findChild(item, name);
            verify(button, name);
            verify(button.visible, name + " is shown");
            mouseClick(button);
        }

        function test_what_is_missing_comes_with_its_command() {
            const p = make();
            const steps = findChild(p, "aiSteps").text;
            verify(steps.indexOf("irm https://chatgpt.com/codex/install.ps1 | iex") > 0);
            verify(steps.indexOf("PowerShell, not as administrator") > 0);
            verify(steps.indexOf("codex login") > 0);
            compare(findChild(p, "modelSays").text, "Codex is not installed.");
            watch(p, "copyRequested");
            press(p, "codexInstall");
            press(p, "codexLogin");
            compare(spy.signalArguments.map(a => a[0]), ["codex-install", "codex-login"]);
        }

        function broken(why) {
            return root.sample({
                setup: Object.assign(root.setup("todo", "default: " + why), {
                    why: why
                })
            });
        }

        function test_codex_says_only_what_is_wrong_and_what_is_left_to_do() {
            const p = make();
            p.view = broken("It is not here. Install it yourself from your account: do this.");
            compare(findChild(p, "modelSays").text, "It is not here.");
            // Installed, not signed in: one command is left.
            p.view = broken("the Codex CLI is not signed in. Run `codex login`.");
            verify(findChild(p, "modelSays").text.indexOf("The Codex CLI is not signed in.") === 0);
            verify(!findChild(p, "codexInstall").visible);
            verify(findChild(p, "codexLogin").primary);
            verify(findChild(p, "aiSteps").text.indexOf("install.ps1") < 0);
        }

        function test_next_waits_for_an_ai_and_skip_never_does() {
            const p = make();
            verify(!findChild(p, "nextStep").enabled);
            watch(p, "closeRequested");
            press(p, "skipStart");
            compare(spy.count, 1);
            p.view = root.sample({
                setup: root.setup("ready", "It answered.")
            });
            compare(findChild(p, "stepNote-1").text, "ChatGPT plan, 1.1 s");
            press(p, "nextStep");
            compare(p.step, 2);
            press(p, "nextStep");
            compare(p.step, 3);
            compare(findChild(p, "nextStep").label, "Finish");
            press(p, "nextStep");
            compare(spy.count, 2);
        }

        function test_a_pick_is_sent_and_the_same_one_is_not() {
            const p = make();
            const kind = findChild(p, "aiKind");
            watch(p, "changed");
            kind.picked("chatgpt");
            compare(spy.count, 0);
            kind.picked("key");
            kind.picked("local");
            compare(spy.signalArguments.map(a => a[0] + "=" + a[1]), ["provider=OpenRouter", "provider=Local"]);
        }

        function test_a_new_pick_is_tried_once_by_itself() {
            const p = make();
            watch(p, "checkRequested");
            const untried = {
                setup: root.setup("unknown", "Not tried yet.")
            };
            p.view = root.sample(untried);
            wait(20);
            p.view = root.sample(untried);
            wait(20);
            tryCompare(spy, "count", 1);
            // Another kind is another question.
            p.view = root.sample(Object.assign({
                provider: "Local"
            }, untried));
            tryCompare(spy, "count", 2);
        }

        function test_a_key_is_tried_once_it_is_saved() {
            const keyed = {
                provider: "Anthropic",
                needs_key: true,
                setup: root.setup("todo", "Anthropic needs its key.")
            };
            const p = make(keyed);
            verify(!findChild(p, "modelSays").visible, "the empty field says it");
            watch(p, "checkRequested");
            p.view = root.sample(Object.assign({}, keyed, {
                setup: root.setup("unknown", "Not tried yet.")
            }));
            wait(20);
            compare(spy.count, 0, "not before there is a key");
            p.view = root.sample(Object.assign({}, keyed, {
                key_saved: true,
                setup: root.setup("unknown", "Not tried yet.")
            }));
            tryCompare(spy, "count", 1);
            // Refused, then replaced: tried again.
            p.view = root.sample(Object.assign({}, keyed, {
                key_saved: true,
                setup: root.setup("todo", "The key was refused. Paste it again.")
            }));
            verify(findChild(p, "modelSays").visible);
            findChild(p, "startKey").keySaved("made-up");
            wait(20);
            compare(spy.count, 1, "not with the old one");
            p.view = root.sample(Object.assign({}, keyed, {
                key_saved: true,
                setup: root.setup("unknown", "Not tried yet.")
            }));
            tryCompare(spy, "count", 2);
        }

        function test_a_check_that_did_not_run_is_said_once_and_not_repeated() {
            const p = make();
            watch(p, "checkRequested");
            // As the app does: the answer comes back as a new view.
            p.checkRequested.connect(() => p.view = root.sample({
                        setup: Object.assign(root.setup("unknown", "default is not tried yet."), {
                            error: "The check did not run."
                        })
                    }));
            p.view = root.sample({
                setup: root.setup("unknown", "default is not tried yet.")
            });
            tryCompare(spy, "count", 1);
            wait(20);
            compare(spy.count, 1);
            compare(findChild(p, "startMessage").text, "The check did not run.");
            verify(!findChild(p, "modelSays").visible);
            verify(!findChild(p, "codexInstall").visible, "nobody knows yet whether it is missing");
            verify(findChild(p, "startCheck").visible);
        }

        function test_coming_back_checks_only_while_something_is_missing() {
            const p = make();
            watch(p, "checkRequested");
            p.cameBack();
            compare(spy.count, 1);
            p.view = root.sample({
                setup: root.setup("todo", "", true)
            });
            p.cameBack();
            p.view = root.sample({
                setup: root.setup("ready", "It answered.")
            });
            p.cameBack();
            compare(spy.count, 1);
        }

        function test_a_local_model_gives_its_download() {
            const p = make({
                provider: "Local",
                pull_command: "ollama pull qwen3-vl:4b-instruct",
                setup: root.setup("todo", "Ollama does not answer.")
            });
            verify(findChild(p, "aiSteps").text.indexOf("ollama pull qwen3-vl:4b-instruct") > 0);
            watch(p, "linkRequested");
            press(p, "getOllama");
            compare(spy.signalArguments[0][0], "https://ollama.com/download");
            watch(p, "copyRequested");
            press(p, "copyPull");
            compare(spy.signalArguments[0][0], "pull");
        }

        function test_the_first_tasks_ask_for_the_right_mode() {
            const p = make({
                setup: root.setup("ready", "It answered."),
                browser: {
                    connected: 1
                }
            });
            p.open(3);
            waitForRendering(p);
            watch(p, "tryRequested");
            press(p, "tryPractice");
            press(p, "tryBrowser");
            compare(spy.signalArguments[0][0], "dry-run");
            compare(spy.signalArguments[0][1], "scroll down");
            compare(spy.signalArguments[1][0], "browser");
        }

        function test_nothing_to_try_without_what_it_needs() {
            const p = make();
            p.open(3);
            verify(!findChild(p, "tryPractice").visible);
            p.view = root.sample({
                setup: root.setup("ready", "It answered.")
            });
            verify(findChild(p, "tryPractice").visible);
            verify(!findChild(p, "tryBrowser").visible, "no browser yet");
        }

        function test_the_keyboard_reaches_every_step() {
            const p = make();
            p.forceActiveFocus();
            findChild(p, "step-3").forceActiveFocus();
            keyClick(Qt.Key_Return);
            compare(p.step, 3);
            watch(p, "closeRequested");
            keyClick(Qt.Key_Escape);
            compare(spy.count, 1);
        }
    }
}
