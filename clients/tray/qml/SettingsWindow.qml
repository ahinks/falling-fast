// The Settings window's content, on the same glass as the popover: models,
// the pointer model, other AIs, voice, look, privacy and Drive. It shows the
// settings view the app sends (settings_edit.rs, never a secret) and asks
// for every change through signals; nothing is decided here. Keys are typed
// into fields that clear at once, and the window is destroyed when it closes.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts

Item {
    id: settings

    property Theme theme: Theme {}
    // The view, as settings_edit.rs sends it.
    property var view: ({})
    // The stop key that is bound, or "" without one.
    property string stopKey: "Super+Esc"
    // False lays everything out at its full height (the contrast renders).
    property bool scrolling: true

    // One edit: the field and its value as settings_edit.rs reads them.
    signal changed(string field, string value)
    signal keySaved(string kind, string key)
    signal keyRemoved(string kind)
    signal copyRequested(string kind)
    signal testRequested
    signal newTokenRequested
    // Local engines: kind is "dexter" or "small".
    signal engineInstallRequested(string kind)
    signal engineCancelRequested(string kind)
    signal engineRemoveRequested(string kind)
    signal linkRequested(string url)
    signal skillRequested
    signal browserSetupRequested
    signal browserLookRequested
    signal browserStoreRequested(string name)
    signal setupCheckRequested
    signal startRequested
    // What it learned: `what` is "on", "auto", "name" or "remove"; `id` is
    // empty for all of it.
    signal learnedEdited(string id, string what, string value)
    signal closeRequested
    // The title was dragged: the window manager moves the window.
    signal moveRequested

    readonly property var local: view.local || ({})
    readonly property var backup: view.backup || ({})
    readonly property var pointer: view.pointer || ({})
    readonly property var learned: view.learned || null
    readonly property var servers: pointer.servers || []
    readonly property var vendorNames: ({
            "ollama": "Ollama",
            "lmstudio": "LM Studio",
            "vllm": "vLLM",
            "openai-compatible": "OpenAI-compatible"
        })

    function count(n: real, one: string): string {
        return Number(n).toLocaleString(Qt.locale("en_US"), "f", 0) + " " + one + (n === 1 ? "" : "s");
    }

    implicitWidth: 720
    implicitHeight: scrolling ? 700 : header.height + Math.max(column.implicitHeight, places.implicitHeight + 50) + 62

    Accessible.role: Accessible.Pane
    Accessible.name: "Settings"

    Glass {
        anchors.fill: parent
        theme: settings.theme
    }

    // Taps take no focus, so a field being typed in is left here: that ends
    // its edit before the window goes or the field is hidden.
    function commit() {
        settings.forceActiveFocus();
    }

    function close() {
        settings.commit();
        settings.closeRequested();
    }

    // Some assistant has a task: Quit says so first.
    property bool busy: false
    signal quitRequested

    // The sections, in the page's order, by the name "Is it ready?" uses.
    readonly property var headings: ({
            "ready": readyHeading,
            "models": modelsHeading,
            "pointer": pointerHeading,
            "engines": enginesHeading,
            "browser": browserHeading,
            "ais": aisHeading,
            "voice": voiceHeading,
            "look": lookHeading,
            "safety": safetyHeading,
            "learned": learnedHeading,
            "privacy": privacyHeading
        })
    // The one picked at the side, until the page is scrolled on. The last
    // ones never reach the top, so where the page stands does not tell them apart.
    property string picked: ""
    property real pickedAt: 0
    readonly property string current: {
        if (picked !== "" && scroll.contentY === pickedAt)
            return picked;
        let last = "ready";
        for (const id in headings)
            if (headings[id].visible && headings[id].y <= scroll.contentY + 40)
                last = id;
        return last;
    }

    // Scrolls to a section.
    function show(section: string) {
        const heading = headings[section];
        if (!heading)
            return;
        scroll.cancelFlick();
        scroll.contentY = section === "ready" ? 0 : Math.max(0, Math.min(heading.y - 4, scroll.contentHeight - scroll.height));
        pickedAt = scroll.contentY;
        picked = section;
    }

    Keys.onEscapePressed: settings.close()

    // The title and Done stay in place while the page scrolls.
    ColumnLayout {
        id: header
        x: 24
        y: 20
        width: settings.width - 48
        spacing: 8

        RowLayout {
            Layout.fillWidth: true

            Text {
                objectName: "settingsTitle"
                Layout.fillWidth: true
                text: "Settings"
                color: settings.theme.text
                font.pixelSize: 22
                font.weight: Font.Bold
                Accessible.role: Accessible.Heading

                DragHandler {
                    target: null
                    onActiveChanged: if (active)
                        settings.moveRequested()
                }
            }

            GlassButton {
                objectName: "closeSettings"
                theme: settings.theme
                label: "Done"
                primary: true
                onClicked: settings.close()
            }
        }

        Text {
            objectName: "settingsMessage"
            Layout.fillWidth: true
            visible: text !== ""
            text: [settings.view.banner || "", settings.view.message || "", settings.view.keyring_error || ""].filter(t => t !== "").join(" ")
            color: settings.theme.alert
            font.pixelSize: 13
            wrapMode: Text.WordWrap
        }
    }

    // Every section, one click away.
    Flickable {
        id: side
        x: 14
        anchors.top: header.bottom
        anchors.topMargin: 14
        anchors.bottom: quitButton.top
        anchors.bottomMargin: 10
        width: 166
        contentHeight: places.implicitHeight
        interactive: settings.scrolling && contentHeight > height
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        Column {
            id: places
            width: side.width

            Repeater {
                model: Object.keys(settings.headings)

                Rectangle {
                    id: place
                    required property string modelData
                    readonly property bool chosen: settings.current === modelData
                    objectName: "section-" + modelData
                    visible: settings.headings[modelData].visible
                    width: places.width
                    height: 32
                    radius: 10
                    color: chosen ? settings.theme.segment : "transparent"
                    border.width: activeFocus ? 2 : 0
                    border.color: settings.theme.focus
                    activeFocusOnTab: true
                    Accessible.role: Accessible.Button
                    Accessible.name: placeName.text
                    Accessible.description: chosen ? "Shown now" : "Go to this section"
                    Accessible.onPressAction: clicked()
                    Keys.onReturnPressed: clicked()
                    Keys.onSpacePressed: clicked()

                    function clicked() {
                        settings.commit();
                        settings.show(modelData);
                    }

                    Text {
                        id: placeName
                        anchors.verticalCenter: parent.verticalCenter
                        x: 10
                        width: parent.width - 20
                        text: settings.headings[place.modelData].text
                        color: place.chosen ? settings.theme.segmentText : settings.theme.segmentIdleText
                        font.pixelSize: 14
                        font.weight: place.chosen ? Font.DemiBold : Font.Medium
                        elide: Text.ElideRight
                    }

                    TapHandler {
                        onTapped: place.clicked()
                    }
                }
            }
        }
    }

    QuitButton {
        id: quitButton
        objectName: "quitFromSettings"
        x: 18
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 18
        theme: settings.theme
        idleLabel: "Quit Falling Fast"
        busy: settings.busy
        onQuitRequested: {
            settings.commit();
            settings.quitRequested();
        }
    }

    Flickable {
        id: scroll
        objectName: "settingsScroll"
        anchors.top: header.bottom
        anchors.topMargin: 14
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 1
        anchors.left: side.right
        anchors.leftMargin: 20
        anchors.right: parent.right
        anchors.rightMargin: 1
        contentWidth: width
        contentHeight: column.implicitHeight + 24
        interactive: settings.scrolling
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        ColumnLayout {
            id: column
            width: scroll.width - 23
            spacing: 14

            // ---------------------------------------------------------- Is it ready
            Heading {
                id: readyHeading
                Layout.topMargin: 0
                text: "Is it ready?"
            }

            SetupCheck {
                objectName: "setupCheck"
                Layout.fillWidth: true
                theme: settings.theme
                setup: settings.view.setup || ({})
                onCheckRequested: {
                    settings.commit();
                    settings.setupCheckRequested();
                }
                onShowRequested: section => settings.show(section)
                onStartRequested: {
                    settings.commit();
                    settings.startRequested();
                }
            }

            // ---------------------------------------------------------- Models
            Heading {
                id: modelsHeading
                text: "Models"
            }

            GlassChoice {
                objectName: "providerChoice"
                Layout.fillWidth: true
                theme: settings.theme
                options: (settings.view.providers || []).map(p => ({
                            value: p.name,
                            label: p.name
                        }))
                current: settings.view.provider || ""
                onPicked: value => {
                    settings.commit();
                    settings.changed("provider", value);
                }
            }

            Note {
                text: settings.view.key_hint || ""
            }

            GlassField {
                objectName: "modelField"
                Layout.fillWidth: true
                theme: settings.theme
                placeholder: "Model: " + (settings.view.default_model || "")
                accessibleName: "Model"
                value: settings.view.model || ""
                onCommitted: text => settings.changed("model", text)
            }

            KeyRow {
                objectName: "providerKey"
                Layout.fillWidth: true
                visible: settings.view.needs_key || false
                theme: settings.theme
                label: (settings.view.provider || "") + " key"
                saved: settings.view.key_saved || false
                onKeySaved: key => settings.keySaved("provider", key)
                onKeyRemoved: settings.keyRemoved("provider")
            }

            ColumnLayout {
                objectName: "localServer"
                Layout.fillWidth: true
                visible: settings.view.provider === "Local"
                spacing: 8

                Text {
                    text: "Where the model runs"
                    color: settings.theme.text
                    font.pixelSize: 14
                    font.weight: Font.Medium
                }

                GlassChoice {
                    objectName: "vendorChoice"
                    Layout.fillWidth: true
                    theme: settings.theme
                    options: (settings.local.vendors || []).map(v => ({
                                value: v,
                                label: settings.vendorNames[v] || v
                            }))
                    current: settings.local.vendor || ""
                    onPicked: value => {
                        settings.commit();
                        settings.changed("local.vendor", value);
                    }
                }

                GlassField {
                    objectName: "localAddress"
                    Layout.fillWidth: true
                    theme: settings.theme
                    placeholder: "Address (empty uses the usual one)"
                    accessibleName: "Server address"
                    value: settings.local.address || ""
                    onCommitted: text => settings.changed("local.address", text)
                }

                Text {
                    objectName: "localWarning"
                    Layout.fillWidth: true
                    visible: (settings.local.warning || "") !== ""
                    text: settings.local.warning || ""
                    color: settings.theme.alert
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                }

                GlassToggle {
                    objectName: "localCleartext"
                    Layout.fillWidth: true
                    visible: settings.local.cleartext || false
                    theme: settings.theme
                    label: "Allow unencrypted on my network"
                    checked: settings.local.allow_cleartext || false
                    onToggled: on => settings.changed("local.allow_cleartext", on ? "true" : "false")
                }
            }

            Text {
                text: "When it gets stuck, ask"
                color: settings.theme.text
                font.pixelSize: 14
                font.weight: Font.Medium
            }

            GlassChoice {
                objectName: "backupChoice"
                Layout.fillWidth: true
                theme: settings.theme
                options: [
                    {
                        value: "",
                        label: "Nobody"
                    }
                ].concat((settings.backup.options || []).map(p => ({
                            value: p,
                            label: p
                        })))
                current: settings.backup.provider || ""
                onPicked: value => {
                    settings.commit();
                    settings.changed("backup", value);
                }
            }

            GlassField {
                objectName: "backupModel"
                Layout.fillWidth: true
                visible: (settings.backup.provider || "") !== ""
                theme: settings.theme
                placeholder: "Model: " + (settings.backup.default_model || "")
                accessibleName: "Model that takes over"
                value: settings.backup.model || ""
                onCommitted: text => settings.changed("backup_model", text)
            }

            KeyRow {
                objectName: "backupKey"
                Layout.fillWidth: true
                visible: settings.backup.needs_key || false
                theme: settings.theme
                label: (settings.backup.provider || "") + " key"
                saved: settings.backup.key_saved || false
                onKeySaved: key => settings.keySaved("backup", key)
                onKeyRemoved: settings.keyRemoved("backup")
            }

            Note {
                objectName: "backupNote"
                text: settings.backup.same ? "That is the same model. Name a stronger one above, or it does nothing." : settings.backup.provider ? "Your model works first. Only when it gets stuck or cannot answer, " + settings.backup.provider + " gets the screen and finishes the task, once per task." : "Your model works alone. With a stronger one here, a small or local model does most of the work, and the stronger one is only paid for when it is needed."
            }

            GlassToggle {
                id: codexFast
                objectName: "codexFast"
                Layout.fillWidth: true
                visible: settings.view.provider === "ChatGPT plan" || settings.backup.provider === "ChatGPT plan"
                theme: settings.theme
                label: "Fast mode on the ChatGPT plan"
                checked: settings.view.codex_fast || false
                onToggled: on => settings.changed("codex_fast", on ? "true" : "false")
            }

            Note {
                visible: codexFast.visible
                text: "Answers sooner and uses more of your plan."
            }

            KeyRow {
                objectName: "openaiKey"
                Layout.fillWidth: true
                visible: settings.view.openai_key_extra || false
                theme: settings.theme
                label: "OpenAI key for voice and safety checks"
                hint: "Optional. Speaking to Falling Fast and checking risky steps use it."
                saved: settings.view.openai_key_saved || false
                onKeySaved: key => settings.keySaved("openai", key)
                onKeyRemoved: settings.keyRemoved("openai")
            }

            // ---------------------------------------------------------- Pointer model
            Heading {
                id: pointerHeading
                text: "Pointer model"
            }

            GlassChoice {
                objectName: "pointerChoice"
                Layout.fillWidth: true
                theme: settings.theme
                options: [
                    {
                        value: "auto",
                        label: "Auto"
                    },
                    {
                        value: "off",
                        label: "Off"
                    }
                ].concat(settings.servers.map((d, i) => ({
                            value: "server:" + i,
                            label: d.name
                        })))
                current: settings.pointer.mode === "fixed" ? "server:" + settings.pointer.fixed : (settings.pointer.mode || "auto")
                onPicked: value => {
                    settings.commit();
                    settings.changed("pointer", value);
                }
            }

            Text {
                objectName: "pointerStatus"
                Layout.fillWidth: true
                text: settings.pointer.status || ""
                color: settings.theme.text
                font.pixelSize: 14
                font.weight: Font.Medium
                wrapMode: Text.WordWrap
            }

            Repeater {
                model: settings.pointer.results || []

                Text {
                    required property var modelData
                    objectName: "pointerResult"
                    Layout.fillWidth: true
                    text: modelData.name + ": " + modelData.text
                    color: settings.theme.textSecondary
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                }
            }

            RowLayout {
                spacing: 8

                GlassButton {
                    objectName: "testPointer"
                    theme: settings.theme
                    label: "Test now"
                    enabled: !(settings.pointer.testing || false)
                    onClicked: settings.testRequested()
                }
            }

            Note {
                objectName: "pointerNote"
                text: settings.pointer.note || ""
            }

            Repeater {
                // One block per server; blocks stay while their fields change.
                model: settings.servers.length

                ColumnLayout {
                    id: serverBlock
                    required property int index
                    readonly property var server: settings.servers[index] || ({})
                    objectName: "server" + index
                    Layout.fillWidth: true
                    spacing: 6

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        GlassField {
                            objectName: "serverName"
                            Layout.preferredWidth: 150
                            theme: settings.theme
                            placeholder: "Name"
                            accessibleName: "Server name"
                            value: serverBlock.server.name || ""
                            onCommitted: text => settings.changed("server." + serverBlock.index + ".name", text)
                        }

                        GlassField {
                            objectName: "serverUrl"
                            Layout.fillWidth: true
                            theme: settings.theme
                            placeholder: "ws://host:8770/ws"
                            accessibleName: "Server address"
                            value: serverBlock.server.url || ""
                            onCommitted: text => settings.changed("server." + serverBlock.index + ".url", text)
                        }

                        GlassButton {
                            objectName: "serverRemove"
                            theme: settings.theme
                            label: "Remove"
                            onClicked: settings.changed("server.remove", String(serverBlock.index))
                        }
                    }

                    Text {
                        Layout.fillWidth: true
                        visible: (serverBlock.server.warning || "") !== ""
                        text: serverBlock.server.warning || ""
                        color: settings.theme.alert
                        font.pixelSize: 13
                        wrapMode: Text.WordWrap
                    }

                    GlassToggle {
                        objectName: "serverCleartext"
                        Layout.fillWidth: true
                        visible: serverBlock.server.cleartext || false
                        theme: settings.theme
                        label: "Allow unencrypted on my network"
                        checked: serverBlock.server.allow_cleartext || false
                        onToggled: on => settings.changed("server." + serverBlock.index + ".allow_cleartext", on ? "true" : "false")
                    }

                    KeyRow {
                        objectName: "serverKey"
                        Layout.fillWidth: true
                        theme: settings.theme
                        label: "Key for " + (serverBlock.server.name || "")
                        saved: serverBlock.server.key_saved || false
                        onKeySaved: key => settings.keySaved("dexter:" + serverBlock.index, key)
                        onKeyRemoved: settings.keyRemoved("dexter:" + serverBlock.index)
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                GlassField {
                    id: newName
                    objectName: "newServerName"
                    Layout.preferredWidth: 150
                    theme: settings.theme
                    bound: false
                    placeholder: "New server name"
                    accessibleName: "New server name"
                }

                GlassField {
                    id: newUrl
                    objectName: "newServerUrl"
                    Layout.fillWidth: true
                    theme: settings.theme
                    bound: false
                    placeholder: "ws://host:8770/ws"
                    accessibleName: "New server address"
                }

                GlassButton {
                    objectName: "addServer"
                    theme: settings.theme
                    label: "Add"
                    onClicked: {
                        // Refused, what was typed stays, to be put right.
                        const before = settings.servers.length;
                        settings.changed("server.add", newName.text + "\t" + newUrl.text);
                        if (settings.servers.length > before) {
                            newName.text = "";
                            newUrl.text = "";
                        }
                    }
                }
            }

            // ---------------------------------------------------------- Local engines
            Heading {
                id: enginesHeading
                text: "Local engines"
            }

            LocalEngines {
                objectName: "localEngines"
                Layout.fillWidth: true
                theme: settings.theme
                view: settings.view.engines || ({})
                onInstallRequested: kind => settings.engineInstallRequested(kind)
                onCancelRequested: kind => settings.engineCancelRequested(kind)
                onRemoveRequested: kind => settings.engineRemoveRequested(kind)
                onLinkOpened: url => settings.linkRequested(url)
            }

            // ---------------------------------------------------------- Browser
            Heading {
                id: browserHeading
                text: "Browser"
            }

            BrowserSetup {
                objectName: "browserSetup"
                Layout.fillWidth: true
                theme: settings.theme
                setup: settings.view.browser || ({})
                onSetupRequested: settings.browserSetupRequested()
                onLookRequested: settings.browserLookRequested()
                onStoreRequested: name => settings.browserStoreRequested(name)
                onCopyRequested: kind => settings.copyRequested(kind)
                onLinkRequested: url => settings.linkRequested(url)
            }

            // ---------------------------------------------------------- Other AIs
            Heading {
                id: aisHeading
                text: "Other AIs"
            }

            OtherAis {
                objectName: "otherAis"
                Layout.fillWidth: true
                theme: settings.theme
                mcp: settings.view.mcp || ({})
                onCopyRequested: kind => settings.copyRequested(kind)
                onChanged: (field, value) => settings.changed(field, value)
                onNewTokenRequested: settings.newTokenRequested()
                onLinkRequested: url => settings.linkRequested(url)
                onSkillRequested: settings.skillRequested()
            }

            // ---------------------------------------------------------- Voice
            Heading {
                id: voiceHeading
                text: "Voice"
            }

            GlassToggle {
                objectName: "speakReplies"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Speak replies aloud"
                checked: settings.view.speak_replies || false
                onToggled: on => settings.changed("speak_replies", on ? "true" : "false")
            }

            GlassToggle {
                objectName: "wakePhrase"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Listen for \"hey falling fast\""
                checked: settings.view.wake?.on || false
                onToggled: on => settings.changed("wake_phrase", on ? "true" : "false")
            }

            Note {
                objectName: "wakeNote"
                text: settings.view.wake?.note || ""
            }

            GlassButton {
                objectName: "wakeRemove"
                visible: settings.view.wake?.removable || false
                theme: settings.theme
                label: "Remove the download"
                onClicked: settings.engineRemoveRequested("wake")
            }

            Note {
                text: "Push to talk: hold " + (settings.view.ptt_key || "Ctrl+Space") + " and speak. A tap opens the popover."
            }

            // ---------------------------------------------------------- Look
            Heading {
                id: lookHeading
                text: "Look"
            }

            GlassChoice {
                objectName: "lookChoice"
                Layout.fillWidth: true
                theme: settings.theme
                options: [
                    {
                        value: "FollowSystem",
                        label: "Follow system"
                    },
                    {
                        value: "LiquidGlass",
                        label: "Liquid Glass"
                    },
                    {
                        value: "SmokedGlass",
                        label: "Smoked glass"
                    }
                ]
                current: settings.view.look || "FollowSystem"
                onPicked: value => {
                    settings.commit();
                    settings.changed("look", value);
                }
            }

            GlassToggle {
                objectName: "startAtLogin"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Start Falling Fast when I sign in"
                checked: settings.view.start_at_login || false
                onToggled: on => settings.changed("start_at_login", on ? "true" : "false")
            }

            GlassToggle {
                objectName: "tellMe"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Tell me when a task ends or needs me"
                checked: settings.view.tell_me ?? true
                onToggled: on => settings.changed("tell_me", on ? "true" : "false")
            }

            GlassToggle {
                objectName: "shakeToOpen"
                Layout.fillWidth: true
                visible: settings.view.can_shake || false
                theme: settings.theme
                label: "Shake the mouse to open"
                checked: settings.view.shake_to_open || false
                onToggled: on => settings.changed("shake_to_open", on ? "true" : "false")
            }

            // ---------------------------------------------------------- Safety
            Heading {
                id: safetyHeading
                text: "Safety"
            }

            GlassToggle {
                objectName: "confirmations"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Ask before risky steps"
                checked: settings.view.confirmations ?? true
                onToggled: on => settings.changed("confirmations", on ? "true" : "false")
            }

            Note {
                objectName: "confirmationsWarning"
                visible: !(settings.view.confirmations ?? true)
                font.weight: Font.DemiBold
                text: "Falling Fast now sends, deletes, pays and enters passwords without asking you. You may not be able to undo a mistake. Quitting an app, closing a window and requests from other AIs still ask."
            }

            RowLayout {
                objectName: "confirmSecondsRow"
                visible: settings.view.confirmations ?? true
                Layout.fillWidth: true
                spacing: 8

                Text {
                    Layout.fillWidth: true
                    text: "The question floats this many seconds. Then it waits in the popover, or answers No when the task cannot wait."
                    color: settings.theme.text
                    font.pixelSize: 14
                    wrapMode: Text.WordWrap
                }

                GlassField {
                    objectName: "confirmSeconds"
                    Layout.preferredWidth: 70
                    theme: settings.theme
                    accessibleName: "Seconds a question floats"
                    value: String(settings.view.confirm_countdown_s || 10)
                    onCommitted: text => settings.changed("confirm_countdown_s", text)
                }
            }

            GlassToggle {
                objectName: "hardBlocks"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Block dangerous commands"
                checked: settings.view.hard_blocks ?? true
                onToggled: on => settings.changed("hard_blocks", on ? "true" : "false")
            }

            Note {
                objectName: "hardBlocksNote"
                readonly property bool asks: settings.view.confirmations ?? true
                readonly property bool blocks: settings.view.hard_blocks ?? true
                font.weight: blocks ? Font.Normal : Font.DemiBold
                text: blocks ? "Refuses terminal commands that can wipe or break this computer, even if you ask for them." : asks ? "Commands that can wipe or break this computer now ask first instead of being refused. Other AIs are still blocked." : "Nothing stops a command that can wipe or break this computer, and nothing asks. Text on a web page could trick the model into typing one. Other AIs are still blocked."
            }

            Note {
                objectName: "stopNote"
                text: settings.stopKey !== "" ? "The stop key always works: " + settings.stopKey + "." : "No stop key is set on this desktop. To stop a task, close its card with the X."
            }

            GlassToggle {
                objectName: "offlineCheck"
                Layout.fillWidth: true
                theme: settings.theme
                label: "Check for risk on this computer only"
                checked: settings.view.offline_check || false
                onToggled: on => settings.changed("offline_check", on ? "true" : "false")
            }

            Note {
                objectName: "offlineCheckNote"
                text: settings.view.offline_check ? "The safety check uses no tokens and sends no screenshot. It goes by words and cannot see the screen, so it can miss more." : "With an OpenAI key saved, OpenAI gets a screenshot to check each click, press and typed line. Turn this on to save those tokens."
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Text {
                    Layout.fillWidth: true
                    text: "Daily limit for model costs, in dollars"
                    color: settings.theme.text
                    font.pixelSize: 14
                    wrapMode: Text.WordWrap
                }

                GlassField {
                    objectName: "dailyCap"
                    Layout.preferredWidth: 90
                    theme: settings.theme
                    accessibleName: "Daily limit for model costs, in dollars"
                    placeholder: "None"
                    value: settings.view.daily_cap_usd ? String(settings.view.daily_cap_usd) : ""
                    onCommitted: text => settings.changed("daily_cap_usd", text)
                }
            }

            Note {
                objectName: "dailyCapNote"
                text: settings.view.daily_cap_usd ? "At the limit, a task pauses and asks before it spends more. Only costs the provider reports count: OpenRouter reports them, and calls without a price are named in the question." : "No limit. With one, a task pauses and asks before it spends more."
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 10

                Text {
                    Layout.fillWidth: true
                    text: "Longest a job may run, in minutes"
                    color: settings.theme.text
                    font.pixelSize: 14
                    wrapMode: Text.WordWrap
                }

                GlassField {
                    objectName: "longJob"
                    Layout.preferredWidth: 90
                    theme: settings.theme
                    accessibleName: "Longest a job may run, in minutes"
                    value: String(settings.view.long_job_minutes ?? 30)
                    onCommitted: text => settings.changed("long_job_minutes", text)
                }
            }

            Note {
                objectName: "longJobNote"
                text: (settings.view.long_job_minutes ?? 30) > 0 ? "A job goes on past 2 minutes only while it gets somewhere." : "Every job ends after 2 minutes or 10 turns."
            }

            // ---------------------------------------------------------- Learned
            Heading {
                id: learnedHeading
                objectName: "learnedHeading"
                visible: settings.learned !== null
                text: "What it learned"
            }

            GlassToggle {
                objectName: "learnedOn"
                Layout.fillWidth: true
                visible: settings.learned !== null
                theme: settings.theme
                label: "Repeat what you keep, without the model"
                checked: settings.learned ? settings.learned.on : false
                onToggled: on => settings.learnedEdited("", "on", String(on))
            }

            GlassToggle {
                objectName: "learnedAuto"
                Layout.fillWidth: true
                visible: settings.learned !== null && settings.learned.on
                theme: settings.theme
                label: "Keep what works without asking"
                checked: settings.learned ? settings.learned.auto : false
                onToggled: on => settings.learnedEdited("", "auto", String(on))
            }

            Note {
                objectName: "learnedNote"
                visible: settings.learned !== null
                text: "Kept on this computer only. It still asks before it sends, pays or deletes."
            }

            Repeater {
                // By number: a new view must not rebuild a name being typed.
                model: settings.learned ? settings.learned.learned.length : 0

                ColumnLayout {
                    id: row
                    required property int index
                    readonly property var modelData: (settings.learned && settings.learned.learned[index]) || ({
                            steps: []
                        })
                    objectName: "learned-" + index
                    Layout.fillWidth: true
                    spacing: 6

                    GlassField {
                        id: learnedName
                        // The entry whose name is being typed: the list may
                        // get another order meanwhile.
                        property var held: ({})
                        Connections {
                            target: learnedName.inputItem
                            function onActiveFocusChanged() {
                                if (learnedName.inputItem.activeFocus)
                                    learnedName.held = row.modelData;
                            }
                        }
                        objectName: "learnedName-" + row.index
                        Layout.fillWidth: true
                        theme: settings.theme
                        accessibleName: "Name for: " + row.modelData.request
                        value: row.modelData.name || row.modelData.request
                        onCommitted: text => settings.learnedEdited(held.id, "name", text.trim() === held.request ? "" : text.trim())
                    }

                    Note {
                        objectName: "learnedSteps-" + row.index
                        textFormat: Text.PlainText
                        text: row.modelData.steps.join(", then ") + ".\n" + [settings.count(row.modelData.uses, "replay"), row.modelData.saved_tokens > 0 ? "about " + settings.count(row.modelData.saved_tokens, "token") + " saved" : ""].filter(t => t !== "").join(", ")
                    }

                    RowLayout {
                        Layout.fillWidth: true

                        GlassToggle {
                            objectName: "learnedUse-" + row.index
                            Layout.fillWidth: true
                            theme: settings.theme
                            label: "Use it"
                            checked: row.modelData.on
                            onToggled: on => settings.learnedEdited(row.modelData.id, "on", String(on))
                        }

                        GlassButton {
                            objectName: "learnedForget-" + row.index
                            theme: settings.theme
                            label: "Forget"
                            onClicked: settings.learnedEdited(row.modelData.id, "remove", "")
                        }
                    }
                }
            }

            // ---------------------------------------------------------- Privacy and Drive
            Heading {
                id: privacyHeading
                text: "Privacy and Drive"
            }

            Note {
                text: "Keys and the token for other apps live in your system's secret store. They are never written to Falling Fast's files or logs."
            }

            Text {
                Layout.fillWidth: true
                text: "Never show these apps to the model"
                color: settings.theme.text
                font.pixelSize: 14
                wrapMode: Text.WordWrap
            }

            GlassField {
                objectName: "hiddenApps"
                Layout.fillWidth: true
                theme: settings.theme
                accessibleName: "Never show these apps to the model, names with commas"
                placeholder: "None"
                value: settings.view.hidden_apps || ""
                onCommitted: text => settings.changed("hidden_apps", text)
            }

            Note {
                objectName: "hiddenAppsNote"
                text: settings.view.hidden_apps_note || ""
            }

            Text {
                objectName: "driveState"
                Layout.fillWidth: true
                text: settings.view.drive_consent ? "Drive is allowed. It moves your pointer and types for you." : "Drive is off until you allow it from the popover."
                color: settings.theme.text
                font.pixelSize: 14
                wrapMode: Text.WordWrap
            }

            GlassButton {
                objectName: "revokeDrive"
                visible: settings.view.drive_consent || false
                theme: settings.theme
                label: "Take back Drive consent"
                onClicked: settings.changed("drive_consent", "false")
            }
        }
    }

    component Heading: Text {
        Layout.fillWidth: true
        Layout.topMargin: 10
        color: settings.theme.text
        font.pixelSize: 17
        font.weight: Font.Bold
        Accessible.role: Accessible.Heading
    }

    component Note: Text {
        Layout.fillWidth: true
        visible: text !== ""
        color: settings.theme.textSecondary
        font.pixelSize: 12
        wrapMode: Text.WordWrap
    }
}
