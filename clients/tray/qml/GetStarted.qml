// The first start: pick an AI, connect the browser, try a first task. It
// shows what Settings knows (`view`) and decides nothing: every change is a
// signal. Any step can be left for later.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

FocusScope {
    id: start

    property Theme theme: Theme {}
    property var view: ({})
    property string stopKey: "Win+Esc"
    property bool windows: Qt.platform.os === "windows"
    // False in tests and renders: then it is as tall as what it holds.
    property bool scrolling: true

    readonly property string chatgpt: "ChatGPT plan"
    readonly property var model: row("model")
    readonly property bool modelReady: model.state === "ready"
    readonly property bool missing: model.state === "todo"
    readonly property bool checking: (view.setup || {}).working || false
    readonly property int browsers: (view.browser || {}).connected || 0
    // "chatgpt", "key", "local", or "" for the scripted demo.
    readonly property string kind: view.provider === chatgpt ? "chatgpt" : view.provider === "Local" ? "local" : view.needs_key ? "key" : ""

    // What is wrong. The page has Codex's installing as steps of its own.
    readonly property string why: ((view.setup || {}).why || "").split(" Install it yourself")[0]
    readonly property bool signedOut: kind === "chatgpt" && why.indexOf("not signed in") >= 0

    // The open step, from 1.
    property int step: 1
    // What was asked last, so one pick is asked about once by itself.
    property string asked: ""

    signal changed(string field, string value)
    signal keySaved(string key)
    signal keyRemoved
    signal checkRequested
    signal copyRequested(string kind)
    signal linkRequested(string url)
    signal browserSetupRequested
    signal browserLookRequested
    signal browserStoreRequested(string name)
    // A first request, in the mode it is meant for.
    signal tryRequested(string mode, string text)
    signal settingsRequested
    signal closeRequested
    signal moveRequested

    implicitWidth: 520
    implicitHeight: column.implicitHeight + 48

    Accessible.role: Accessible.Pane
    Accessible.name: "Get started"

    function row(id: string): var {
        return ((view.setup || {}).rows || []).find(r => r.id === id) || ({});
    }

    // Takes the focus from a field, which ends its edit.
    function commit() {
        start.forceActiveFocus();
    }

    function close() {
        start.commit();
        start.closeRequested();
    }

    function open(number: int) {
        start.commit();
        start.step = number;
    }

    // Back from the terminal or the browser. Asking costs nothing while
    // Codex or the local server is missing, and one word once it is there.
    function cameBack() {
        if (step === 1 && !checking && !modelReady && (kind === "chatgpt" || kind === "local"))
            checkRequested();
    }

    // A pick (or a key just saved) is tried by itself, once: one word from it.
    readonly property string untried: {
        const given = kind === "chatgpt" || kind === "local" || (kind === "key" && view.key_saved);
        return given && step === 1 && !checking && model.state === "unknown" && !view.setup.error ? view.provider : "";
    }
    // Later: the check changes the view this came from.
    onUntriedChanged: Qt.callLater(start.tryIt)

    function tryIt() {
        if (untried === "" || untried === asked)
            return;
        asked = untried;
        checkRequested();
    }

    Keys.onEscapePressed: start.close()

    Glass {
        anchors.fill: parent
        theme: start.theme
    }

    component Words: Text {
        Layout.fillWidth: true
        textFormat: Text.PlainText
        color: start.theme.textSecondary
        font.pixelSize: 13
        wrapMode: Text.Wrap
    }

    // One step: its number (a tick once done), its name, what it is now, and
    // its content while it is the open one.
    component Step: Rectangle {
        id: box

        property int number
        property string name
        property bool done: false
        property string note
        readonly property bool opened: start.step === number
        default property alias content: inside.data

        Layout.fillWidth: true
        implicitHeight: 48 + (opened ? inside.implicitHeight + 16 : 0)
        radius: 14
        color: opened ? start.theme.card : "transparent"
        border.width: opened ? 1 : 0
        border.color: start.theme.cardRim

        Rectangle {
            id: head
            objectName: "step-" + box.number
            width: box.width
            height: 48
            radius: box.radius
            color: "transparent"
            border.width: activeFocus ? 2 : 0
            border.color: start.theme.focus
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Accessible.name: "Step " + box.number + ": " + box.name + (box.done ? ", done" : "")
            Accessible.onPressAction: start.open(box.number)
            Keys.onReturnPressed: start.open(box.number)
            Keys.onSpacePressed: start.open(box.number)

            Rectangle {
                x: 14
                anchors.verticalCenter: parent.verticalCenter
                width: 24
                height: 24
                radius: 12
                color: box.done ? start.theme.done : box.opened ? start.theme.badge : start.theme.button

                Text {
                    anchors.centerIn: parent
                    text: box.done ? "\u2713" : box.number
                    color: box.opened || box.done ? start.theme.badgeText : start.theme.text
                    font.pixelSize: 13
                    font.weight: Font.Bold
                }
            }

            Text {
                id: title
                x: 50
                anchors.verticalCenter: parent.verticalCenter
                text: box.name
                color: box.opened || box.done ? start.theme.text : start.theme.textSecondary
                font.pixelSize: 15
                font.weight: Font.DemiBold
            }

            Text {
                objectName: "stepNote-" + box.number
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.left: title.right
                anchors.leftMargin: 12
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignRight
                textFormat: Text.PlainText
                text: box.note
                color: start.theme.textSecondary
                font.pixelSize: 13
                elide: Text.ElideRight
            }

            TapHandler {
                onTapped: start.open(box.number)
            }
        }

        ColumnLayout {
            id: inside
            x: 50
            y: 48
            width: box.width - 64
            visible: box.opened
            spacing: 10
        }
    }

    Flickable {
        id: scroll
        objectName: "startScroll"
        anchors.fill: parent
        anchors.margins: 1
        contentHeight: column.implicitHeight + 46
        interactive: start.scrolling && contentHeight > height
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        ColumnLayout {
            id: column
            x: 23
            y: 23
            width: scroll.width - 46
            spacing: 10

            Text {
                Layout.fillWidth: true
                text: "Get started"
                color: start.theme.text
                font.pixelSize: 22
                font.weight: Font.Bold
                Accessible.role: Accessible.Heading

                DragHandler {
                    target: null
                    onActiveChanged: if (active)
                        start.moveRequested()
                }
            }

            Words {
                Layout.bottomMargin: 4
                text: "Three steps, about two minutes. You can change all of it later."
            }

            Words {
                objectName: "startMessage"
                visible: text !== ""
                text: [start.view.message || "", start.view.keyring_error || "", (start.view.setup || {}).error || ""].filter(t => t !== "").join(" ")
                color: start.theme.alert
            }

            // ---------------------------------------------------------- 1
            Step {
                number: 1
                name: "Pick your AI"
                done: start.modelReady
                note: start.modelReady ? start.view.provider + ", " + start.view.setup.took : ""

                GlassChoice {
                    objectName: "aiKind"
                    Layout.fillWidth: true
                    theme: start.theme
                    options: [
                        {
                            value: "chatgpt",
                            label: start.chatgpt
                        },
                        {
                            value: "key",
                            label: "API key"
                        },
                        {
                            value: "local",
                            label: "This computer"
                        }
                    ]
                    current: start.kind
                    onPicked: value => {
                        start.commit();
                        if (value === start.kind)
                            return;
                        const keyed = (start.view.providers || []).filter(p => p.needs_key);
                        start.changed("provider", value === "chatgpt" ? start.chatgpt : value === "local" ? "Local" : keyed[0].name);
                    }
                }

                Words {
                    objectName: "aiHow"
                    visible: start.kind !== "key"
                    text: start.kind === "chatgpt" ? "Uses the ChatGPT plan you pay for already. It needs OpenAI's Codex on this computer, signed in." : start.kind === "local" ? "Free and private: nothing leaves this computer. It is slower, and needs Ollama and room for the model." : "The demo only shows how it looks. Pick one of these to do real work."
                }

                // An API key: whose, and the key.
                GlassChoice {
                    objectName: "aiProvider"
                    Layout.fillWidth: true
                    visible: start.kind === "key"
                    theme: start.theme
                    options: (start.view.providers || []).filter(p => p.needs_key).map(p => ({
                                value: p.name,
                                label: p.name
                            }))
                    current: start.view.provider || ""
                    onPicked: value => {
                        start.commit();
                        start.changed("provider", value);
                    }
                }

                KeyRow {
                    objectName: "startKey"
                    Layout.fillWidth: true
                    visible: start.kind === "key"
                    theme: start.theme
                    label: (start.view.provider || "") + " key"
                    hint: start.view.key_hint || ""
                    saved: start.view.key_saved || false
                    onKeySaved: key => {
                        start.asked = "";
                        start.keySaved(key);
                    }
                    onKeyRemoved: start.keyRemoved()
                }

                Words {
                    objectName: "modelSays"
                    visible: text !== "" && (start.checking || start.model.state !== "unknown") && !(start.kind === "key" && !start.view.key_saved)
                    text: start.checking && start.model.state !== "ready" ? "Checking." : start.modelReady ? "It works." : start.why !== "" ? start.why.charAt(0).toUpperCase() + start.why.slice(1) : start.model.text || ""
                    color: start.theme.text
                    font.weight: Font.Medium
                    Accessible.role: Accessible.StaticText
                    Accessible.name: text
                }

                Words {
                    objectName: "aiSteps"
                    visible: text !== ""
                    lineHeight: 1.2
                    text: {
                        if (!start.missing)
                            return "";
                        const back = "Come back. This page checks again by itself.";
                        const shell = start.windows ? "PowerShell, not as administrator" : "a terminal";
                        if (start.signedOut)
                            return "1. Copy this command and run it in " + shell + ":\ncodex login\n2. " + back;
                        if (start.kind === "chatgpt")
                            return "1. Copy this command and run it in " + shell + ":\n" + (start.view.codex_install || "") + "\n2. Sign in: run codex login the same way.\n3. " + back;
                        if (start.kind === "local" && start.view.pull_command)
                            return "1. Get Ollama, if it is not here yet.\n2. Copy this command and run it in " + shell + ":\n" + start.view.pull_command + "\n3. " + back;
                        return "";
                    }
                }

                Flow {
                    Layout.fillWidth: true
                    visible: !start.modelReady && start.kind !== "" && !(start.kind === "key" && !start.view.key_saved)
                    spacing: 8

                    GlassButton {
                        objectName: "codexInstall"
                        visible: start.kind === "chatgpt" && start.missing && !start.signedOut
                        theme: start.theme
                        label: "Copy install command"
                        primary: true
                        onClicked: start.copyRequested("codex-install")
                    }
                    GlassButton {
                        objectName: "codexLogin"
                        visible: start.kind === "chatgpt" && start.missing
                        theme: start.theme
                        label: "Copy sign-in command"
                        primary: start.signedOut
                        onClicked: start.copyRequested("codex-login")
                    }
                    GlassButton {
                        objectName: "getOllama"
                        visible: start.kind === "local" && link !== ""
                        readonly property string link: ((start.view.engines || {}).small || {}).ollama === false ? start.view.engines.small.link || "" : ""
                        theme: start.theme
                        label: "Get Ollama"
                        onClicked: start.linkRequested(link)
                    }
                    GlassButton {
                        objectName: "copyPull"
                        visible: start.kind === "local" && (start.view.pull_command || "") !== ""
                        theme: start.theme
                        label: "Copy command"
                        primary: true
                        onClicked: start.copyRequested("pull")
                    }
                    GlassButton {
                        objectName: "startCheck"
                        theme: start.theme
                        label: start.checking ? "Checking" : "Check again"
                        primary: start.kind === "key"
                        enabled: !start.checking
                        onClicked: start.checkRequested()
                    }
                }

            }

            // ---------------------------------------------------------- 2
            Step {
                number: 2
                name: "Connect your browser"
                done: start.browsers > 0
                note: start.browsers > 0 ? "Connected" : "Optional"

                BrowserSetup {
                    objectName: "startBrowser"
                    Layout.fillWidth: true
                    theme: start.theme
                    setup: start.view.browser || ({})
                    onSetupRequested: start.browserSetupRequested()
                    onLookRequested: start.browserLookRequested()
                    onCopyRequested: kind => start.copyRequested(kind)
                    onLinkRequested: url => start.linkRequested(url)
                    onStoreRequested: name => start.browserStoreRequested(name)
                }

                Words {
                    font.pixelSize: 12
                    text: "In the browser, open the Falling Fast panel once and press Agree and start."
                }
            }

            // ---------------------------------------------------------- 3
            Step {
                number: 3
                name: "Try a first task"

                Words {
                    objectName: "tryNote"
                    text: start.modelReady ? "Press one. The first only shows what it would do and clicks nothing." : "Finish step 1 first: it needs an AI that answers."
                }

                GlassButton {
                    objectName: "tryPractice"
                    theme: start.theme
                    label: "Practice: scroll down"
                    primary: true
                    visible: start.modelReady
                    onClicked: start.tryRequested("dry-run", "scroll down")
                }

                GlassButton {
                    objectName: "tryBrowser"
                    theme: start.theme
                    label: "Find today's weather in a browser tab"
                    visible: start.modelReady && start.browsers > 0
                    onClicked: start.tryRequested("browser", "Find today's weather where I am")
                }

                Words {
                    text: "Later: tap " + (start.view.ptt_key || "Ctrl+Space") + " and type, or hold it and speak." + (start.stopKey !== "" ? " " + start.stopKey + " stops everything." : "")
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 6
                spacing: 8

                GlassButton {
                    objectName: "skipStart"
                    theme: start.theme
                    label: "Skip for now"
                    onClicked: start.close()
                }

                GlassButton {
                    objectName: "allSettings"
                    theme: start.theme
                    label: "All settings"
                    onClicked: {
                        start.commit();
                        start.settingsRequested();
                    }
                }

                Item {
                    Layout.fillWidth: true
                }

                GlassButton {
                    objectName: "nextStep"
                    theme: start.theme
                    label: start.step < 3 ? "Next" : "Finish"
                    primary: true
                    // The browser can wait; without an AI nothing works.
                    enabled: start.step !== 1 || start.modelReady
                    onClicked: start.step < 3 ? start.open(start.step + 1) : start.close()
                }
            }
        }
    }
}
