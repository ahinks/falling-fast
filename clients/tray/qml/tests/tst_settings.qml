// The Settings window: what it shows for the view the app sends, and what it
// asks for. It decides nothing: every change is a signal.
import QtQuick
import QtTest
import ".."

Item {
    id: root
    width: 760
    // The whole window at its full height, so every button can be clicked.
    height: 3000

    Theme {
        id: looks
    }

    function sample() {
        return {
            providers: [
                {
                    name: "OpenRouter",
                    needs_key: true
                },
                {
                    name: "Local",
                    needs_key: false
                }
            ],
            provider: "OpenRouter",
            model: "",
            default_model: "anthropic/claude-haiku-5.5",
            backup: {
                options: ["OpenRouter", "Anthropic"],
                provider: "",
                model: "",
                default_model: "",
                needs_key: false,
                key_saved: false,
                same: false
            },
            key_hint: "One key for many models: openrouter.ai/keys",
            needs_key: true,
            key_saved: false,
            openai_key_saved: false,
            openai_key_extra: true,
            local: {
                vendors: ["ollama", "lmstudio", "vllm", "openai-compatible"],
                vendor: "ollama",
                address: "",
                allow_cleartext: false,
                warning: "",
                cleartext: false
            },
            pointer: {
                mode: "auto",
                fixed: -1,
                servers: [],
                status: "Not tested yet.",
                testing: false,
                results: [],
                note: "Works in Private mode. Frames of the chosen app go to this server."
            },
            mcp: {
                on: false,
                starting: false,
                running: false,
                url: "http://127.0.0.1:8766/mcp",
                error: "",
                token_saved: false
            },
            speak_replies: true,
            ptt_key: "Ctrl+Space",
            look: "FollowSystem",
            confirm_countdown_s: 10,
            confirmations: true,
            hard_blocks: true,
            offline_check: false,
            daily_cap_usd: 0,
            start_at_login: false,
            wake: {
                on: false,
                busy: false,
                removable: false,
                note: "Downloads about 100 MB once."
            },
            hidden_apps: "1Password, KeePassXC",
            hidden_apps_note: "Their windows are black in pictures of your screen.",
            drive_consent: false,
            drive_platform: true,
            message: "",
            keyring_error: "",
            engines: {
                dexter: {
                    installed: false,
                    size: "Downloads about 5.1 GB: the model 4.5 GB and PyTorch for the processor (CPU) about 600 MB.",
                    job: {
                        running: false,
                        step: "",
                        fraction: -1
                    },
                    status: "",
                    too_slow: false,
                    message: "",
                    can_install: true
                },
                small: {
                    model: "qwen3-vl:2b-instruct",
                    size: "Downloads about 1.9 GB through Ollama.",
                    ollama: false,
                    link: "https://ollama.com/download",
                    missing: "Ollama is not installed. Get it from https://ollama.com/download, then come back here.",
                    job: {
                        running: false,
                        step: "",
                        fraction: -1
                    },
                    in_use: false,
                    message: ""
                }
            }
        };
    }

    SettingsWindow {
        id: window
        theme: looks
        width: 720
        height: implicitHeight
        scrolling: false
        view: root.sample()
    }

    SignalSpy {
        id: learned
        target: window
        signalName: "learnedEdited"
    }

    SignalSpy {
        id: changed
        target: window
        signalName: "changed"
    }

    SignalSpy {
        id: keySaved
        target: window
        signalName: "keySaved"
    }

    SignalSpy {
        id: copied
        target: window
        signalName: "copyRequested"
    }

    SignalSpy {
        id: closing
        target: window
        signalName: "closeRequested"
    }

    SignalSpy {
        id: engineInstall
        target: window
        signalName: "engineInstallRequested"
    }

    SignalSpy {
        id: engineCancel
        target: window
        signalName: "engineCancelRequested"
    }

    SignalSpy {
        id: engineRemove
        target: window
        signalName: "engineRemoveRequested"
    }

    SignalSpy {
        id: browserLooked
        target: window
        signalName: "browserLookRequested"
    }

    SignalSpy {
        id: browserAsked
        target: window
        signalName: "browserSetupRequested"
    }

    SignalSpy {
        id: storeAsked
        target: window
        signalName: "browserStoreRequested"
    }

    SignalSpy {
        id: checkAsked
        target: window
        signalName: "setupCheckRequested"
    }

    SignalSpy {
        id: quitAsked
        target: window
        signalName: "quitRequested"
    }

    SignalSpy {
        id: skillAsked
        target: window
        signalName: "skillRequested"
    }
    SignalSpy {
        id: link
        target: window
        signalName: "linkRequested"
    }

    Component {
        id: shortWindow

        SettingsWindow {
            width: 720
            height: 500
        }
    }

    Component {
        id: signalSpy

        SignalSpy {}
    }

    TestCase {
        name: "Settings"
        when: windowShown

        function init() {
            window.view = root.sample();
            changed.clear();
            keySaved.clear();
            copied.clear();
            closing.clear();
        }

        // A new object each time: a view changed in place and assigned again is no change.
        function show(view) {
            window.view = JSON.parse(JSON.stringify(view));
        }

        function child(name) {
            const item = findChild(window, name);
            verify(item !== null, name + " exists");
            return item;
        }

        function test_what_it_learned_is_listed_and_can_be_changed() {
            verify(!findChild(window, "learnedOn").visible);
            const view = root.sample();
            view.learned = {
                on: true,
                auto: false,
                learned: [
                    {
                        id: "a1",
                        request: "export the report",
                        name: "",
                        on: true,
                        ends: "",
                        steps: ["Press \"Reports\"", "Press \"Export\""],
                        uses: 2,
                        saved_tokens: 8200
                    }
                ]
            };
            show(view);
            verify(child("learnedOn").visible);
            compare(child("learnedSteps-0").text, "Press \"Reports\", then Press \"Export\".\n2 replays, about 8,200 tokens saved");
            // New numbers leave a name being typed alone.
            const name = child("learnedName-0");
            view.learned.learned[0].uses = 3;
            show(JSON.parse(JSON.stringify(view)));
            compare(child("learnedName-0"), name, "not built anew");
            verify(child("learnedSteps-0").text.indexOf("3 replays") >= 0);
            // Another entry comes first while a name is typed: it goes to
            // the one it was typed for.
            const moved = JSON.parse(JSON.stringify(view));
            moved.learned.learned.push(Object.assign({}, moved.learned.learned[0], {
                id: "b2",
                request: "something else"
            }));
            show(JSON.parse(JSON.stringify(moved)));
            learned.clear();
            const typed = child("learnedName-0").inputItem;
            typed.forceActiveFocus();
            typed.text = "Monthly report";
            moved.learned.learned.reverse();
            show(moved);
            compare(typed.text, "Monthly report");
            keyClick(Qt.Key_Return);
            compare(learned.count, 1);
            compare(learned.signalArguments[0][0], "a1");
            compare(learned.signalArguments[0][2], "Monthly report");
            // Clicking elsewhere ends it as Enter does.
            typed.focus = false;
            learned.clear();
            typed.forceActiveFocus();
            typed.text = "Weekly";
            const back = JSON.parse(JSON.stringify(moved));
            back.learned.learned.reverse();
            show(back);
            typed.focus = false;
            compare(learned.count, 1);
            compare(learned.signalArguments[0][0], "b2");
            compare(learned.signalArguments[0][2], "Weekly");
            show(JSON.parse(JSON.stringify(view)));
            learned.clear();
            waitForRendering(window);
            mouseClick(child("learnedAuto"));
            compare(learned.signalArguments[0][0], "");
            compare(learned.signalArguments[0][1], "auto");
            compare(learned.signalArguments[0][2], "true");
            mouseClick(child("learnedForget-0"));
            compare(learned.signalArguments[1][0], "a1");
            compare(learned.signalArguments[1][1], "remove");
        }

        function test_local_engines_show_their_size_first_and_can_be_cancelled() {
            engineInstall.clear();
            engineCancel.clear();
            engineRemove.clear();
            link.clear();
            const size = child("dexterSize");
            verify(size.visible, "the size shows before anything downloads");
            verify(size.text.indexOf("5.1 GB") >= 0, size.text);
            mouseClick(child("dexterInstall"));
            compare(engineInstall.count, 1);
            compare(engineInstall.signalArguments[0][0], "dexter");

            let view = root.sample();
            view.engines.dexter.job = {
                running: true,
                step: "Downloading the model",
                fraction: 0.42
            };
            show(view);
            const job = child("dexterJob");
            verify(job.visible);
            verify(!child("dexterInstall").visible, "no second install while one runs");
            mouseClick(findChild(job, "cancel"));
            compare(engineCancel.count, 1);
            compare(engineCancel.signalArguments[0][0], "dexter");

            // Timing the first step ends on its own: no Cancel that does nothing.
            view.engines.dexter.job = {
                running: true,
                step: "Timing one step on this PC",
                fraction: -1,
                cancellable: false
            };
            show(view);
            verify(!findChild(child("dexterJob"), "cancel").visible);

            // Too slow: said plainly, removal offered.
            view = root.sample();
            view.engines.dexter.installed = true;
            view.engines.dexter.too_slow = true;
            view.engines.dexter.status = "This PC is too slow for Dexter-1: one step takes 9.8 s, and it needs under 1.0 s. Normal clicking is used. Remove it to free 5.1 GB?";
            show(view);
            verify(child("dexterStatus").text.indexOf("too slow") >= 0);
            verify(!child("dexterSize").visible);
            mouseClick(child("dexterRemove"));
            compare(engineRemove.count, 1);
            compare(engineRemove.signalArguments[0][0], "dexter");
        }

        function test_without_ollama_the_small_model_links_to_its_download() {
            link.clear();
            engineInstall.clear();
            verify(!child("smallInstall").visible, "nothing to download with");
            verify(child("ollamaMissing").text.indexOf("https://ollama.com/download") >= 0);
            mouseClick(child("getOllama"));
            compare(link.count, 1);
            compare(link.signalArguments[0][0], "https://ollama.com/download");

            const view = root.sample();
            view.engines.small.ollama = true;
            view.engines.small.missing = "";
            show(view);
            verify(!child("getOllama").visible);
            verify(child("smallSize").text.indexOf("1.9 GB") >= 0);
            mouseClick(child("smallInstall"));
            compare(engineInstall.count, 1);
            compare(engineInstall.signalArguments[0][0], "small");
        }

        function test_the_wake_phrase_says_its_size_and_its_download_can_go() {
            verify(child("wakeNote").text.includes("100 MB"), "the size comes first");
            verify(!child("wakePhrase").checked && !child("wakeRemove").visible);
            changed.clear();
            child("wakePhrase").toggled(true);
            compare(changed.signalArguments[0][0], "wake_phrase");
            compare(changed.signalArguments[0][1], "true");
            const view = root.sample();
            view.wake.removable = true;
            show(view);
            engineRemove.clear();
            mouseClick(child("wakeRemove"));
            compare(engineRemove.signalArguments[0][0], "wake");
        }

        function test_the_apps_to_hide_are_one_field() {
            compare(child("hiddenApps").value, "1Password, KeePassXC");
            verify(child("hiddenAppsNote").visible);
            changed.clear();
            child("hiddenApps").committed("KeePassXC");
            compare(changed.signalArguments[0][0], "hidden_apps");
            compare(changed.signalArguments[0][1], "KeePassXC");
        }

        function test_local_hides_the_key_field() {
            verify(child("providerKey").visible, "a provider with a key shows its field");
            const view = root.sample();
            view.provider = "Local";
            view.needs_key = false;
            show(view);
            verify(!child("providerKey").visible, "Local needs no key");
            verify(child("localServer").visible, "its server settings show instead");
        }

        function test_a_stronger_model_can_take_over() {
            verify(!child("backupModel").visible, "nobody takes over until you choose");
            verify(!child("backupKey").visible);
            const alone = child("backupNote").text;
            const view = root.sample();
            view.backup.provider = "Anthropic";
            view.backup.default_model = "claude-haiku-5-5";
            view.backup.needs_key = true;
            show(view);
            verify(child("backupModel").visible);
            verify(child("backupKey").visible, "its key can be saved here");
            verify(child("backupNote").text !== alone);
            verify(child("backupNote").text.indexOf("Anthropic gets the screen") >= 0, "it says who sees the screen");
            view.backup.same = true;
            show(JSON.parse(JSON.stringify(view)));
            verify(child("backupNote").text.indexOf("same model") >= 0);
        }

        function test_remote_http_shows_the_warning() {
            const view = root.sample();
            view.provider = "Local";
            view.needs_key = false;
            show(view);
            verify(!child("localWarning").visible);
            verify(!child("localCleartext").visible);

            view.local.address = "http://192.168.1.20:11434";
            view.local.warning = "Screenshots would cross your network unencrypted. Use https, an SSH tunnel, or allow it below.";
            view.local.cleartext = true;
            show(view);
            verify(child("localWarning").visible);
            compare(child("localWarning").text, view.local.warning);
            verify(child("localCleartext").visible);
            verify(!child("localCleartext").checked, "off by default");
            mouseClick(child("localCleartext"));
            compare(changed.count, 1);
            compare(changed.signalArguments[0][0], "local.allow_cleartext");
            compare(changed.signalArguments[0][1], "true");
        }

        function test_pointer_copy_names_private_mode() {
            const note = child("pointerNote").text;
            verify(note.indexOf("Private mode") >= 0, note);
            verify(note.indexOf("Frames of the chosen app go to this server") >= 0, note);
        }

        function test_prompts_warn_when_off_and_the_offline_check_says_what_it_costs() {
            show(root.sample());
            verify(!child("confirmationsWarning").visible, "prompts are on by default");
            verify(child("confirmSecondsRow").visible);
            verify(child("offlineCheckNote").text.indexOf("OpenAI gets a screenshot") >= 0);
            let ask = child("confirmations");
            ask.toggled(false);
            compare(changed.signalArguments[0][0], "confirmations");
            compare(changed.signalArguments[0][1], "false");
            child("offlineCheck").toggled(true);
            compare(changed.signalArguments[1][0], "offline_check");
            compare(changed.signalArguments[1][1], "true");
            child("hardBlocks").toggled(false);
            compare(changed.signalArguments[2][0], "hard_blocks");
            compare(changed.signalArguments[2][1], "false");
            verify(!child("codexFast").visible, "only for the ChatGPT plan");
            const view = root.sample();
            view.provider = "ChatGPT plan";
            show(view);
            verify(child("codexFast").visible && !child("codexFast").checked);
            child("codexFast").toggled(true);
            compare(changed.signalArguments[3][0], "codex_fast");
            compare(changed.signalArguments[3][1], "true");
            view.hard_blocks = false;
            show(view);
            verify(child("hardBlocksNote").text.indexOf("ask first") >= 0);
            view.confirmations = false;
            view.offline_check = true;
            show(view);
            verify(child("confirmationsWarning").visible);
            verify(child("confirmationsWarning").text.indexOf("without asking") >= 0);
            verify(!child("confirmSecondsRow").visible, "no question, no countdown");
            verify(child("hardBlocksNote").text.indexOf("nothing asks") >= 0, "both off says so");
            verify(child("stopNote").visible, "the stop keys have no switch");
            verify(child("offlineCheckNote").text.indexOf("no screenshot") >= 0);
        }

        function test_the_longest_job_is_set_in_minutes() {
            const view = root.sample();
            view.long_job_minutes = 30;
            show(view);
            compare(child("longJob").value, "30");
            verify(child("longJobNote").text.indexOf("only while it gets somewhere") > 0);
            child("longJob").committed("0");
            compare(changed.signalArguments[0][0], "long_job_minutes");
            compare(changed.signalArguments[0][1], "0");
            view.long_job_minutes = 0;
            show(view);
            compare(child("longJob").value, "0");
            verify(child("longJobNote").text.indexOf("10 turns") > 0);
        }

        function test_being_told_is_on_until_turned_off() {
            show(root.sample());
            verify(child("tellMe").checked, "on by default");
            child("tellMe").toggled(false);
            compare(changed.signalArguments[0][0], "tell_me");
            compare(changed.signalArguments[0][1], "false");
        }

        function test_the_daily_limit_is_empty_until_set_and_says_what_it_counts() {
            show(root.sample());
            compare(child("dailyCap").value, "");
            verify(child("dailyCapNote").text.indexOf("No limit") >= 0);
            child("dailyCap").committed("2.50");
            compare(changed.signalArguments[0][0], "daily_cap_usd");
            compare(changed.signalArguments[0][1], "2.50");
            const view = root.sample();
            view.daily_cap_usd = 2.5;
            show(view);
            compare(child("dailyCap").value, "2.5");
            verify(child("dailyCapNote").text.indexOf("without a price") >= 0, "unknown costs are owned up to");
        }

        function test_drive_consent_can_be_revoked() {
            verify(!child("revokeDrive").visible, "nothing to take back before consent");
            let view = root.sample();
            view.drive_consent = true;
            show(view);
            verify(child("revokeDrive").visible);
            verify(child("driveState").text.indexOf("allowed") >= 0);
            mouseClick(child("revokeDrive"));
            compare(changed.count, 1);
            compare(changed.signalArguments[0][0], "drive_consent");
            compare(changed.signalArguments[0][1], "false");
            view = root.sample();
            show(view);
            verify(!child("revokeDrive").visible, "gone once the consent is");
        }

        function test_auto_status_line_shows_the_chosen_server_and_its_time() {
            const view = root.sample();
            view.pointer.status = "Using home-box, 180 ms per step";
            view.pointer.results = [
                {
                    name: "this PC",
                    text: "9.8 s",
                    ok: true
                },
                {
                    name: "home-box",
                    text: "180 ms",
                    ok: true
                }
            ];
            show(view);
            compare(child("pointerStatus").text, "Using home-box, 180 ms per step");
            compare(findChild(window, "pointerResult").text, "this PC: 9.8 s");
        }

        function test_the_pointer_can_be_chosen_and_tested() {
            const view = root.sample();
            view.pointer.servers = [
                {
                    name: "home-box",
                    url: "wss://home.example/ws",
                    allow_cleartext: false,
                    key_saved: false,
                    warning: "",
                    cleartext: false
                }
            ];
            show(view);
            const tested = signalSpy.createObject(window, {
                target: window,
                signalName: "testRequested"
            });
            mouseClick(child("testPointer"));
            compare(tested.count, 1);
            // The server is a choice next to Auto and Off (and the Flow itself).
            verify(child("pointerChoice").children.length >= 3, "Auto, Off and the server");
        }

        function test_a_key_is_cleared_from_the_field_when_saved() {
            const field = findChild(child("providerKey"), "keyField");
            field.inputItem.forceActiveFocus();
            field.inputItem.text = "sk-or-v1-0123456789abcdef";
            mouseClick(findChild(child("providerKey"), "keySave"));
            compare(keySaved.count, 1);
            compare(keySaved.signalArguments[0][0], "provider");
            compare(keySaved.signalArguments[0][1], "sk-or-v1-0123456789abcdef");
            compare(field.inputItem.text, "", "the key does not stay in the field");
            // The echo is hidden while it is typed.
            compare(field.inputItem.echoMode, TextInput.Password);
        }

        function test_other_ais_copy_buttons_and_the_http_switch() {
            mouseClick(child("copyClaudeCode"));
            mouseClick(child("copyCodex"));
            mouseClick(child("copyCursor"));
            verify(!child("addToHermes").visible, "no link, no button");
            compare(copied.count, 3);
            compare(copied.signalArguments[0][0], "claude-code");
            compare(copied.signalArguments[1][0], "codex");
            compare(copied.signalArguments[2][0], "cursor");
            verify(!child("mcpDetails").visible, "no URL or token buttons while the server is off");
            mouseClick(child("mcpSwitch"));
            compare(changed.signalArguments[0][0], "mcp_http");
            compare(changed.signalArguments[0][1], "true");

            const view = root.sample();
            view.mcp.skill = "add";
            view.mcp.hermes_link = "hermes://mcp/install?name=fallingfast&config=e30";
            view.mcp.on = true;
            view.mcp.running = true;
            show(view);
            child("addSkill").clicked();
            compare(skillAsked.count, 1);
            verify(!child("skillThere").visible);
            verify(child("mcpDetails").visible);
            compare(child("mcpUrl").text, "http://127.0.0.1:8766/mcp");
            mouseClick(child("copyHeader"));
            compare(copied.signalArguments[3][0], "mcp-header");
        }

        function test_what_is_missing_is_at_the_top_and_leads_to_its_section() {
            const view = root.sample();
            view.setup = {
                working: false,
                error: "",
                rows: [
                    {
                        id: "model",
                        title: "Model",
                        state: "todo",
                        text: "OpenRouter needs its key.",
                        go: "models"
                    },
                    {
                        id: "browser",
                        title: "Browser",
                        state: "ready",
                        text: "Connected.",
                        go: ""
                    }
                ]
            };
            show(view);
            verify(child("setupShow-model").visible);
            verify(!child("setupShow-browser").visible);
            child("setupShow-model").clicked();
            child("checkSetup").clicked();
            compare(checkAsked.count, 1);
            view.setup.working = true;
            view.setup.error = "The check did not run.";
            show(view);
            verify(!child("checkSetup").enabled);
            verify(child("setupError").visible);
        }

        function test_a_section_is_scrolled_to() {
            const low = shortWindow.createObject(root, {
                view: root.sample()
            });
            const scroll = findChild(low, "settingsScroll");
            compare(scroll.contentY, 0);
            low.show("browser");
            verify(scroll.contentY > 100);
            verify(scroll.contentY <= scroll.contentHeight - scroll.height);
            low.destroy();
        }

        function test_the_list_at_the_side_goes_to_every_section() {
            const low = shortWindow.createObject(root, {
                view: root.sample()
            });
            const scroll = findChild(low, "settingsScroll");
            compare(low.current, "ready");
            for (const id of ["models", "pointer", "engines", "browser", "ais", "voice", "look", "safety", "privacy"]) {
                const row = findChild(low, "section-" + id);
                verify(row.visible, id);
                row.clicked();
                compare(low.current, id);
                const heading = low.headings[id];
                const top = heading.mapToItem(scroll, 0, 0).y;
                verify(top >= 0 && top < scroll.height, id + " shows at " + top);
            }
            findChild(low, "section-ready").clicked();
            compare(scroll.contentY, 0);
            low.destroy();
        }

        function test_scrolling_marks_the_section_in_sight() {
            const low = shortWindow.createObject(root, {
                view: root.sample()
            });
            const scroll = findChild(low, "settingsScroll");
            findChild(low, "section-privacy").clicked();
            scroll.contentY = low.headings["browser"].y;
            compare(low.current, "browser");
            low.destroy();
        }

        function test_done_and_quit_stay_in_sight_however_far_it_is_scrolled() {
            const low = shortWindow.createObject(root, {
                view: root.sample()
            });
            low.show("privacy");
            for (const name of ["closeSettings", "quitFromSettings"]) {
                const button = findChild(low, name);
                const y = button.mapToItem(low, 0, 0).y;
                verify(y > 0 && y + button.height < low.height, name + " at " + y);
            }
            low.destroy();
        }

        function test_what_it_learned_is_in_the_list_only_when_there_is_such_a_section() {
            verify(!child("section-learned").visible);
            const view = root.sample();
            view.learned = {
                on: true,
                auto: false,
                learned: []
            };
            show(view);
            verify(child("section-learned").visible);
        }

        function test_quit_asks_once_more_only_while_something_runs() {
            quitAsked.clear();
            child("quitFromSettings").clicked();
            compare(quitAsked.count, 1);
            window.busy = true;
            child("quitFromSettings").clicked();
            compare(quitAsked.count, 1, "the first press says what it stops");
            compare(child("quitFromSettings").label, "Stop tasks and quit");
            child("quitFromSettings").clicked();
            compare(quitAsked.count, 2);
            window.busy = false;
        }

        function test_the_browser_is_set_up_here() {
            const view = root.sample();
            show(view);
            verify(!child("browserUpdate").visible);
            child("setUpBrowser").clicked();
            compare(browserAsked.count, 1);
            view.browser = {
                working: false,
                error: "",
                steps: [
                    {
                        browser: "Edge",
                        page: "edge://extensions",
                        press: "turn on Developer mode, press Load unpacked",
                        pick: "/data/chrome",
                        open: "file:///data/chrome"
                    }
                ]
            };
            show(view);
            verify(child("browserHow").text.endsWith("3. Pick this: /data/chrome"));
            const before = copied.count;
            child("copyPage-Edge").clicked();
            compare(copied.signalArguments[before][0], "page:Edge");
        }

        function test_a_browser_with_a_store_page_gets_one_button() {
            const step = (name, store) => ({
                        browser: name,
                        page: "about:x",
                        press: "press it",
                        pick: "/data",
                        open: "file:///data",
                        installed: true,
                        store: store
                    });
            const view = root.sample();
            view.browser = {
                working: false,
                error: "",
                steps: [step("Edge", "https://store.example/edge"), step("Firefox", "")]
            };
            show(view);
            const edge = findChild(window, "browserStep-Edge");
            const firefox = findChild(window, "browserStep-Firefox");
            verify(!findChild(edge, "browserHow").visible);
            verify(!findChild(edge, "copyPage-Edge").visible);
            verify(findChild(firefox, "browserHow").visible);
            verify(!findChild(firefox, "addTo-Firefox").visible);
            verify(child("browserUpdate").text.indexOf("Firefox forgets") === 0);
            compare(child("addTo-Edge").label, "Add to Edge");
            child("addTo-Edge").clicked();
            compare(storeAsked.signalArguments[0][0], "Edge");
            view.browser.steps = [step("Edge", "https://store.example/edge")];
            show(view);
            verify(!child("browserUpdate").visible, "a store updates it by itself");
        }

        function test_only_installed_browsers_show_and_it_says_when_one_connects() {
            const step = (name, installed) => ({
                        browser: name,
                        page: "about:x",
                        press: "press it",
                        pick: "/data",
                        open: "file:///data",
                        installed: installed
                    });
            const view = root.sample();
            verify(!child("browserConnected").visible, "no steps, no word");
            verify(!child("browserLook").running);
            const before = browserLooked.count;
            view.browser = {
                working: false,
                error: "",
                connected: 0,
                steps: [step("Chrome", false), step("Edge", true)]
            };
            show(view);
            tryVerify(() => browserLooked.count > before, 2000, "it looks at once");
            compare(child("browserLook").interval, 4000);
            verify(child("browserConnected").text.indexOf("Not connected yet") === 0);
            verify(findChild(window, "browserStep-Edge") !== null);
            verify(findChild(window, "browserStep-Chrome") === null);
            child("otherBrowsers").clicked();
            verify(findChild(window, "browserStep-Chrome") !== null);
            child("otherBrowsers").clicked();
            view.browser.connected = 1;
            show(view);
            compare(child("browserConnected").text, "Connected.");
            verify(child("browserLook").interval > 4000, "nothing left to hurry for");
            // None found: every one is offered, with nothing more to show.
            view.browser.steps = [step("Chrome", false), step("Edge", false)];
            show(view);
            verify(findChild(window, "browserStep-Chrome") !== null);
            verify(!child("otherBrowsers").visible);
        }

        function test_a_busy_port_shows_its_copy_with_the_switch_off() {
            const view = root.sample();
            view.mcp.error = "Port 8766 is in use by another program.";
            show(view);
            verify(child("mcpError").visible);
            compare(child("mcpError").text, "Port 8766 is in use by another program.");
            verify(!child("mcpSwitch").checked);
        }

        function test_done_and_escape_close_the_window() {
            mouseClick(child("closeSettings"));
            compare(closing.count, 1);
            window.forceActiveFocus();
            keyClick(Qt.Key_Escape);
            compare(closing.count, 2);
        }

        // Typed and not entered: Done, Escape and a choice all save it.
        function test_a_typed_field_is_saved_without_enter() {
            const field = child("hiddenApps").inputItem;
            const ways = [() => mouseClick(child("closeSettings")), () => keyClick(Qt.Key_Escape), () => window.commit()];
            ways.forEach((leave, i) => {
                changed.clear();
                field.forceActiveFocus();
                field.text = "App " + i;
                compare(changed.count, 0);
                leave();
                compare(changed.count, 1, "way " + i);
                compare(changed.signalArguments[0][1], "App " + i);
            });
        }

        function test_the_stop_key_named_is_the_bound_one() {
            window.stopKey = "Meta+Alt+Esc";
            verify(child("stopNote").text.indexOf("Meta+Alt+Esc") >= 0);
            window.stopKey = "";
            verify(child("stopNote").text.indexOf("No stop key") === 0);
            window.stopKey = "Super+Esc";
        }

        function test_no_em_dash_in_the_copy() {
            const texts = [];
            function walk(item) {
                if ("text" in item && typeof item.text === "string")
                    texts.push(item.text);
                for (let i = 0; i < item.children.length; ++i)
                    walk(item.children[i]);
            }
            const view = root.sample();
            view.mcp.running = true;
            view.drive_consent = true;
            show(view);
            walk(window);
            verify(texts.length > 20);
            for (const t of texts)
                verify(t.indexOf("\u2014") < 0, t);
        }
    }
}
