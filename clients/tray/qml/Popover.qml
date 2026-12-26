// The popover from the tray icon: the task field, the mode switch, the target
// app (Background and Private), and one card per assistant. It shows what the
// assistants' side (ui.rs) sends and asks it for everything through signals;
// no decision is made here.
pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes

Item {
    id: popover

    property Theme theme: Theme {}
    // Cards sorted by assistant id: {aid, number, title, status, tone,
    // detail, queued, busy, closable}. At most three are shown.
    property var cards: []
    property string mode: "dry-run"
    property bool privateMode: false
    // Background on a desktop of the assistant's own: "" where there is no
    // such thing, "ready", or what is missing.
    property bool ownDesktop: false
    property string ownDesktopOffer: ""
    readonly property bool deskInUse: ownDesktop && mode === "background"
    // What it shows now (an image URL), and whether someone looks at it.
    property string deskView: ""
    property string targetName: ""
    property bool driveConsent: false
    property bool drivePlatform: false
    // For the consent sheet: typing stops Drive here (not on Wayland).
    property bool typingStopsDrive: true
    // The consent sheet shows in place of the rest (Drive picked before
    // the person agreed to it, where Drive is unlocked).
    property bool consentAsked: false
    // A refusal to show (it is spoken too), or "".
    property string refusal: ""
    property string headline: "Ready"
    property string headlineTone: "idle"
    // The microphone is open (push to talk is held).
    property bool listening: false
    // The global keys could not be bound: said under the header, or "".
    property string keysProblem: ""
    property string stopKey: "Super+Esc"
    // Without a floating companion (Wayland without the layer shell), the
    // drops' words and the confirm pills show here, under this note. Drops
    // and pills as in ui.rs OverlayView. A question whose pill ran out
    // (`waiting`) shows here on every desktop.
    property bool companionInside: false
    property string companionNote: ""
    property var drops: []
    property var pills: []
    property real confirmSeconds: 10
    property var assistiveCheck: () => false
    // Reminders, requests for later and watches (ui.rs `ScheduledRow`), next first.
    property var scheduled: []
    // The Activity view's rows (activity.rs `Row`), newest first.
    property var activity: []
    // The Activity view shows in place of the rest.
    property bool activityShown: false
    // Its rows start open (renders).
    property bool activityExpanded: false

    // A part of the screen can be marked for a request, and one is.
    property bool canMark: false
    property bool partMarked: false

    signal submitted(string text)
    signal markRequested
    signal markForgotten
    signal modePicked(string mode)
    // Drive is locked here, or the person declined: say why.
    signal driveLockedPicked
    // The person allowed Drive on the consent sheet.
    signal driveConsentGiven
    signal privateToggled(bool on)
    signal ownDesktopToggled(bool on)
    // A click on the small picture of it: show it large.
    signal deskOpened
    signal chooseTarget
    signal stopRequested(int aid)
    signal closeRequested(int aid)
    // A card's Keep (Good) or No (Forget).
    signal offerAnswered(int aid, bool keep)
    signal answerKept(int aid, bool save)
    signal cardHovered(int aid, bool hovered)
    signal settingsRequested
    signal talkPressed
    signal talkReleased
    // A pill shown here was answered; running out answers No, or nothing
    // when the question waits.
    signal pillAnswered(int aid, string confirmId, bool approved)
    signal pillRanOut(int aid, string confirmId)
    // The keyboard answered the lowest-numbered pill, wherever it shows: Ctrl+Enter
    // approves, Esc cancels.
    signal pillApproved(int aid)
    signal pillCancelled(int aid)
    // Esc with nothing asking: close the popover.
    signal dismissed
    // The × on something scheduled.
    signal scheduledCancelled(int id)
    // The Activity view's Clear.
    signal activityCleared
    signal activityCopied(int id)

    // The lowest-numbered assistant whose pill waits for an answer, or -1.
    // Not one that another view covers here: no key answers it unseen.
    readonly property int lowestAskingAid: {
        const covered = consentAsked || activityShown;
        const asking = (pills || []).filter(p => !(covered && (p.waiting || companionInside)));
        return asking.length > 0 ? Math.min(...asking.map(p => p.aid)) : -1;
    }

    readonly property var captions: ({
            "dry-run": "Plans every click and key. Posts nothing.",
            "guide": "Points and explains. Never clicks or types.",
            "background": "Works inside the target app. Your pointer stays put.",
            "browser": "Works in its own browser tabs. You keep yours.",
            "drive": "Takes the pointer and keyboard. Asks before risky steps."
        })

    implicitWidth: 392
    implicitHeight: (consentAsked ? consentSheet.implicitHeight : (activityShown ? activityView.implicitHeight : column.implicitHeight)) + 36

    // The switch was tapped, so what is missing is worth saying.
    property bool deskAsked: false
    onOwnDesktopToggled: deskAsked = true

    onDriveConsentChanged: if (driveConsent)
        consentAsked = false
    // A sheet left open is not waiting when the popover comes back.
    onVisibleChanged: if (!visible) {
        consentAsked = false;
        activityShown = false;
    }

    // Cards keep their delegate (and its hover) while others come and go.
    onCardsChanged: {
        const list = (cards || []).slice(0, 3);
        for (let i = 0; i < list.length; ++i) {
            let at = i;
            while (at < cardModel.count && cardModel.get(at).aid !== list[i].aid)
                ++at;
            if (at === cardModel.count) {
                cardModel.insert(i, list[i]);
            } else {
                if (at !== i)
                    cardModel.move(at, i, 1);
                cardModel.set(i, list[i]);
            }
        }
        while (cardModel.count > list.length)
            cardModel.remove(list.length);
    }

    // Pills keep their delegate (and their countdown) while the view is
    // published again.
    onPillsChanged: {
        const list = (pills || []).filter(p => companionInside || p.waiting);
        for (let i = pillModel.count - 1; i >= 0; --i) {
            const id = pillModel.get(i).confirmId;
            if (!list.some(p => p.confirm_id === id))
                pillModel.remove(i);
        }
        for (const p of list) {
            let at = 0;
            while (at < pillModel.count && pillModel.get(at).confirmId !== p.confirm_id)
                ++at;
            if (at === pillModel.count)
                pillModel.append({
                    aid: p.aid,
                    number: p.number,
                    numbered: p.numbered,
                    confirmId: p.confirm_id,
                    summary: p.summary,
                    countdown: p.countdown_s,
                    waits: p.waits || false,
                    waiting: p.waiting || false
                });
            else
                pillModel.setProperty(at, "waiting", p.waiting || false);
        }
    }
    onCompanionInsideChanged: pillsChanged()

    // What each drop would say beside itself: its label or its words.
    readonly property var companionLines: (drops || []).filter(d => (d.say || d.label || "") !== "").map(d => ({
                aid: d.aid,
                number: d.number,
                numbered: d.numbered,
                text: d.say || d.label
            }))

    ListModel {
        id: cardModel
    }

    // Before the field sees the key: Ctrl+Enter must approve, not send.
    Shortcut {
        sequences: ["Ctrl+Return", "Ctrl+Enter"]
        enabled: popover.lowestAskingAid >= 0
        onActivated: popover.pillApproved(popover.lowestAskingAid)
    }

    Shortcut {
        sequence: "Escape"
        onActivated: {
            if (popover.lowestAskingAid >= 0)
                popover.pillCancelled(popover.lowestAskingAid);
            else if (popover.consentAsked)
                popover.consentAsked = false;
            else if (popover.activityShown)
                popover.activityShown = false;
            else
                popover.dismissed();
        }
    }

    ListModel {
        id: pillModel
    }

    Glass {
        id: glass
        objectName: "glass"
        anchors.fill: parent
        theme: popover.theme

        ConsentSheet {
            id: consentSheet
            objectName: "consentSheet"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 18
            visible: popover.consentAsked
            theme: popover.theme
            typingStopsDrive: popover.typingStopsDrive
            stopKey: popover.stopKey
            onAccepted: {
                popover.consentAsked = false;
                popover.driveConsentGiven();
            }
            onDeclined: popover.consentAsked = false
        }

        Activity {
            id: activityView
            objectName: "activityView"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 18
            visible: popover.activityShown && !popover.consentAsked
            theme: popover.theme
            rows: popover.activity
            expandAll: popover.activityExpanded
            onCleared: popover.activityCleared()
            onCopied: id => popover.activityCopied(id)
            onClosed: popover.activityShown = false
        }

        ColumnLayout {
            id: column
            anchors.fill: parent
            anchors.margins: 18
            spacing: 14
            visible: !popover.consentAsked && !popover.activityShown

            // Mark, name, what is happening, settings.
            RowLayout {
                spacing: 10

                // The mark: the tray icon's drop (icons/tray.svg), drawn here
                // so it takes the look's colour.
                Item {
                    implicitWidth: 24
                    implicitHeight: 24
                    Accessible.ignored: true

                    Shape {
                        width: 64
                        height: 64
                        scale: 24 / 64
                        transformOrigin: Item.TopLeft
                        preferredRendererType: Shape.CurveRenderer
                        ShapePath {
                            strokeWidth: -1
                            fillColor: popover.theme.mark
                            PathSvg {
                                path: "M32 6 C32 6 14 28 14 40 a18 18 0 0 0 36 0 C50 28 32 6 32 6 Z"
                            }
                        }
                        ShapePath {
                            strokeWidth: -1
                            fillColor: Qt.rgba(1, 1, 1, 0.45)
                            PathSvg {
                                path: "M21 38 a4 7 0 1 0 8 0 a4 7 0 1 0 -8 0 Z"
                            }
                        }
                    }
                }

                Text {
                    objectName: "title"
                    Layout.fillWidth: true
                    // Whatever the desktop's font: the state gives way, not the name.
                    Layout.minimumWidth: implicitWidth
                    text: "Falling Fast"
                    color: popover.theme.text
                    font.pixelSize: 18
                    font.weight: Font.Bold
                    Accessible.role: Accessible.Heading
                }

                Rectangle {
                    implicitWidth: 8
                    implicitHeight: 8
                    radius: 4
                    color: popover.listening ? popover.theme.accent : popover.theme.toneColor(popover.headlineTone)
                }

                Text {
                    objectName: "headline"
                    Layout.fillWidth: true
                    Layout.maximumWidth: Math.ceil(implicitWidth)
                    elide: Text.ElideRight
                    // The microphone is open: said here, in the accent, whatever else is going on.
                    text: popover.listening ? "Listening" : popover.headline
                    color: popover.listening ? popover.theme.accent : popover.theme.text
                    font.pixelSize: 13
                    font.weight: Font.Medium
                }

                Rectangle {
                    id: settingsButton
                    implicitWidth: 34
                    implicitHeight: 34
                    radius: 17
                    color: popover.theme.button
                    border.width: activeFocus ? 2 : 0
                    border.color: popover.theme.focus
                    activeFocusOnTab: true
                    Accessible.role: Accessible.Button
                    Accessible.name: "Settings"
                    Accessible.onPressAction: popover.settingsRequested()
                    Keys.onSpacePressed: popover.settingsRequested()

                    Shape {
                        anchors.centerIn: parent
                        width: 24
                        height: 24
                        scale: 0.75
                        ShapePath {
                            strokeColor: popover.theme.textSecondary
                            strokeWidth: 1.8
                            fillColor: "transparent"
                            capStyle: ShapePath.RoundCap
                            PathSvg {
                                path: "M 15 12 A 3 3 0 1 1 9 12 A 3 3 0 1 1 15 12 M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1"
                            }
                        }
                    }

                    TapHandler {
                        onTapped: popover.settingsRequested()
                    }
                }
            }

            Text {
                objectName: "keysProblem"
                Layout.fillWidth: true
                Layout.topMargin: -6
                visible: popover.keysProblem !== ""
                text: popover.keysProblem
                color: popover.theme.textSecondary
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }

            // The task field.
            Rectangle {
                Layout.fillWidth: true
                implicitHeight: 54
                radius: 27
                color: popover.theme.field
                border.width: field.activeFocus ? 2 : 1
                border.color: field.activeFocus ? popover.theme.focus : popover.theme.fieldRim

                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 7
                    anchors.rightMargin: 8
                    spacing: 8

                    Rectangle {
                        id: talk
                        implicitWidth: 38
                        implicitHeight: 38
                        radius: 19
                        objectName: "mic"
                        color: popover.listening ? popover.theme.micRing : popover.theme.mic
                        border.width: 2
                        border.color: popover.theme.micRing
                        Accessible.role: Accessible.Button
                        Accessible.name: popover.listening ? "Listening" : "Hold to talk"

                        Shape {
                            anchors.centerIn: parent
                            width: 24
                            height: 24
                            scale: 0.75
                            ShapePath {
                                strokeColor: popover.theme.micIcon
                                strokeWidth: 2
                                fillColor: "transparent"
                                capStyle: ShapePath.RoundCap
                                PathSvg {
                                    path: "M 12 3 A 3 3 0 0 1 15 6 L 15 11 A 3 3 0 0 1 9 11 L 9 6 A 3 3 0 0 1 12 3 Z M5 11a7 7 0 0 0 14 0M12 18v3"
                                }
                            }
                        }

                        TapHandler {
                            onPressedChanged: pressed ? popover.talkPressed() : popover.talkReleased()
                        }
                    }

                    Item {
                        Layout.fillWidth: true
                        implicitHeight: field.implicitHeight

                        TextInput {
                            id: field
                            objectName: "field"
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            color: popover.theme.text
                            selectionColor: popover.theme.accent
                            selectedTextColor: "#ffffff"
                            font.pixelSize: 15
                            clip: true
                            focus: true
                            Accessible.role: Accessible.EditableText
                            Accessible.name: "Ask Falling Fast"
                            onAccepted: {
                                const request = text.trim();
                                if (request === "")
                                    return;
                                popover.submitted(request);
                                clear();
                            }
                        }

                        Text {
                            objectName: "placeholder"
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            visible: field.text === "" && !field.inputMethodComposing
                            text: popover.listening ? "Listening" : popover.partMarked ? "Ask about the marked part" : "Ask Falling Fast anything"
                            color: popover.theme.placeholder
                            font.pixelSize: 15
                            elide: Text.ElideRight
                        }
                    }

                    // Mark a part of the screen; marked, it lets go of it.
                    Rectangle {
                        id: mark
                        objectName: "mark"
                        visible: popover.canMark
                        implicitWidth: 30
                        implicitHeight: 30
                        radius: 15
                        color: popover.partMarked ? popover.theme.accent : "transparent"
                        border.width: activeFocus ? 2 : 0
                        border.color: popover.theme.focus
                        activeFocusOnTab: true
                        Accessible.role: Accessible.Button
                        Accessible.name: popover.partMarked ? "Forget the marked part" : "Ask about a part of the screen"
                        Accessible.onPressAction: toggle()
                        Keys.onReturnPressed: toggle()
                        Keys.onSpacePressed: toggle()

                        function toggle() {
                            if (popover.partMarked)
                                popover.markForgotten();
                            else
                                popover.markRequested();
                        }

                        Shape {
                            anchors.centerIn: parent
                            width: 24
                            height: 24
                            scale: 0.72
                            ShapePath {
                                strokeColor: popover.partMarked ? "#ffffff" : popover.theme.textSecondary
                                strokeWidth: 2
                                fillColor: "transparent"
                                capStyle: ShapePath.RoundCap
                                PathSvg {
                                    path: popover.partMarked ? "M6 6 18 18M18 6 6 18" : "M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3"
                                }
                            }
                        }

                        TapHandler {
                            onTapped: mark.toggle()
                        }
                    }

                    Rectangle {
                        implicitWidth: keys.implicitWidth + 14
                        implicitHeight: 22
                        radius: 7
                        color: popover.theme.chip
                        border.width: 1
                        border.color: popover.theme.chipRim

                        Text {
                            id: keys
                            anchors.centerIn: parent
                            text: "Ctrl Space"
                            color: popover.theme.chipText
                            font.pixelSize: 11
                            font.weight: Font.DemiBold
                        }
                    }
                }
            }

            Text {
                objectName: "refusal"
                Layout.fillWidth: true
                visible: popover.refusal !== ""
                text: popover.refusal
                color: popover.theme.alert
                font.pixelSize: 14
                font.weight: Font.Medium
                wrapMode: Text.WordWrap
                Accessible.role: Accessible.AlertMessage
                Accessible.name: text
            }

            ModeSwitch {
                Layout.fillWidth: true
                theme: popover.theme
                mode: popover.mode
                driveConsent: popover.driveConsent
                drivePlatform: popover.drivePlatform
                onPicked: mode => popover.modePicked(mode)
                // Unlocked here but not agreed to yet: ask first.
                onLockedPicked: {
                    if (popover.drivePlatform && !popover.driveConsent)
                        popover.consentAsked = true;
                    else
                        popover.driveLockedPicked();
                }
            }

            RowLayout {
                spacing: 10
                Layout.topMargin: -4

                Text {
                    objectName: "caption"
                    Layout.fillWidth: true
                    text: popover.deskInUse ? "Opens apps on a desktop of its own. Yours stays yours. Turning it off closes them." : (popover.captions[popover.mode] || "")
                    color: popover.theme.textSecondary
                    font.pixelSize: 14
                    wrapMode: Text.WordWrap
                }

                Rectangle {
                    id: privateChip
                    objectName: "private"
                    // On its own desktop everything open is the assistant's.
                    visible: popover.mode !== "browser" && !popover.deskInUse
                    implicitWidth: privateLabel.implicitWidth + 22
                    implicitHeight: 28
                    radius: 14
                    color: popover.privateMode ? popover.theme.segment : popover.theme.chip
                    border.width: activeFocus ? 2 : 1
                    border.color: activeFocus ? popover.theme.focus : popover.theme.chipRim
                    activeFocusOnTab: true
                    Accessible.role: Accessible.CheckBox
                    Accessible.name: "Private"
                    Accessible.description: "Only the chosen app is seen"
                    Accessible.checked: popover.privateMode
                    Accessible.onToggleAction: popover.privateToggled(!popover.privateMode)
                    Keys.onSpacePressed: popover.privateToggled(!popover.privateMode)

                    Text {
                        id: privateLabel
                        anchors.centerIn: parent
                        text: "Private"
                        color: popover.privateMode ? popover.theme.segmentText : popover.theme.chipText
                        font.pixelSize: 13
                        font.weight: Font.DemiBold
                    }

                    TapHandler {
                        onTapped: popover.privateToggled(!popover.privateMode)
                    }
                }
            }

            // Which app, or a desktop where it opens its own.
            RowLayout {
                Layout.fillWidth: true
                visible: popover.mode === "background" || (popover.privateMode && popover.mode !== "browser")
                spacing: 10

                TargetPicker {
                    objectName: "targetPicker"
                    Layout.fillWidth: true
                    visible: !popover.deskInUse && parent.visible
                    theme: popover.theme
                    targetName: popover.targetName
                    onChoose: popover.chooseTarget()
                }

                Text {
                    objectName: "deskNote"
                    Layout.fillWidth: true
                    visible: popover.deskInUse
                    text: popover.deskView === "" ? "It starts with the first task." : "Click its picture to see it large."
                    color: popover.theme.textSecondary
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                }

                Rectangle {
                    id: deskChip
                    objectName: "ownDesktop"
                    visible: popover.mode === "background" && popover.ownDesktopOffer !== ""
                    implicitWidth: deskChipLabel.implicitWidth + 22
                    implicitHeight: 28
                    radius: 14
                    color: popover.ownDesktop ? popover.theme.segment : popover.theme.chip
                    border.width: activeFocus ? 2 : 1
                    border.color: activeFocus ? popover.theme.focus : popover.theme.chipRim
                    activeFocusOnTab: true
                    Accessible.role: Accessible.CheckBox
                    Accessible.name: "Own desktop"
                    Accessible.description: "Opens apps where your pointer and windows are not"
                    Accessible.checked: popover.ownDesktop
                    Accessible.onToggleAction: popover.ownDesktopToggled(!popover.ownDesktop)
                    Keys.onSpacePressed: popover.ownDesktopToggled(!popover.ownDesktop)

                    Text {
                        id: deskChipLabel
                        anchors.centerIn: parent
                        text: "Own desktop"
                        color: popover.ownDesktop ? popover.theme.segmentText : popover.theme.chipText
                        font.pixelSize: 13
                        font.weight: Font.DemiBold
                    }

                    TapHandler {
                        onTapped: popover.ownDesktopToggled(!popover.ownDesktop)
                    }
                }
            }

            Text {
                objectName: "ownDesktopMissing"
                Layout.fillWidth: true
                visible: popover.mode === "background" && popover.deskAsked && popover.ownDesktopOffer !== "ready"
                text: popover.ownDesktopOffer
                color: popover.theme.alert
                font.pixelSize: 13
                wrapMode: Text.WordWrap
                Accessible.role: Accessible.AlertMessage
                Accessible.name: text
            }

            Image {
                id: deskPicture
                objectName: "deskView"
                visible: popover.deskInUse && popover.deskView !== ""
                Layout.fillWidth: true
                Layout.preferredHeight: width * 800 / 1280
                source: visible ? popover.deskView : ""
                retainWhileLoading: true
                asynchronous: true
                mipmap: true
                fillMode: Image.PreserveAspectFit
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: "Its desktop"
                Accessible.description: "Show it large"
                Accessible.onPressAction: popover.deskOpened()
                Keys.onSpacePressed: popover.deskOpened()
                Keys.onReturnPressed: popover.deskOpened()

                Rectangle {
                    anchors.fill: parent
                    color: "transparent"
                    border.width: deskPicture.activeFocus ? 2 : 1
                    border.color: deskPicture.activeFocus ? popover.theme.focus : popover.theme.chipRim
                }

                TapHandler {
                    onTapped: popover.deskOpened()
                }
            }

            Rectangle {
                Layout.fillWidth: true
                implicitHeight: 1
                color: popover.theme.divider
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 10

                // The companion, when it cannot float.
                ColumnLayout {
                    objectName: "companion"
                    Layout.fillWidth: true
                    visible: popover.companionInside
                    spacing: 8

                    Text {
                        objectName: "companionNote"
                        Layout.fillWidth: true
                        text: popover.companionNote
                        color: popover.theme.textSecondary
                        font.pixelSize: 12
                        wrapMode: Text.WordWrap
                    }

                    Repeater {
                        model: popover.companionInside ? popover.companionLines : []

                        RowLayout {
                            id: line
                            required property var modelData
                            objectName: "companionLine-" + modelData.aid
                            Layout.fillWidth: true
                            spacing: 8

                            // The drop, small.
                            Rectangle {
                                implicitWidth: 18
                                implicitHeight: 18
                                radius: 9
                                color: popover.theme.drop
                                border.width: 1
                                border.color: popover.theme.dropRim
                                Accessible.ignored: true

                                Text {
                                    anchors.centerIn: parent
                                    visible: line.modelData.numbered
                                    text: line.modelData.number
                                    color: popover.theme.badgeText
                                    font.pixelSize: 10
                                    font.weight: Font.Bold
                                }
                            }

                            Text {
                                Layout.fillWidth: true
                                text: line.modelData.text
                                color: popover.theme.text
                                font.pixelSize: 13
                                wrapMode: Text.WordWrap
                            }
                        }
                    }
                }

                Repeater {
                    model: pillModel

                    ConfirmPill {
                        required property int aid
                        required property string confirmId
                        required property real countdown
                        required summary
                        required number
                        required numbered
                        required waits
                        required waiting
                        objectName: "pill-" + aid
                        Layout.fillWidth: true
                        stacked: true
                        theme: popover.theme
                        settingSeconds: popover.confirmSeconds
                        brainSeconds: countdown
                        assistiveCheck: popover.assistiveCheck
                        keysHint: waiting && aid === popover.lowestAskingAid ? "Ctrl+Enter approves, Esc cancels." : ""
                        onAnswered: approved => popover.pillAnswered(aid, confirmId, approved)
                        onRanOut: popover.pillRanOut(aid, confirmId)
                    }
                }

                Repeater {
                    objectName: "cards"
                    model: cardModel

                    delegate: AssistantCard {
                        Layout.fillWidth: true
                        theme: popover.theme
                        numbered: cardModel.count > 1
                        onStopRequested: popover.stopRequested(aid)
                        onCloseRequested: popover.closeRequested(aid)
                        onOfferAnswered: keep => popover.offerAnswered(aid, keep)
                        onAnswerKept: save => popover.answerKept(aid, save)
                        onHoverChanged: hovered => popover.cardHovered(aid, hovered)
                    }
                }
            }

            // What waits for its time, at most four rows of it.
            ColumnLayout {
                objectName: "scheduled"
                Layout.fillWidth: true
                visible: (popover.scheduled || []).length > 0
                spacing: 6

                Text {
                    text: "Later"
                    color: popover.theme.textSecondary
                    font.pixelSize: 13
                    font.weight: Font.DemiBold
                    Accessible.role: Accessible.Heading
                }

                Repeater {
                    model: (popover.scheduled || []).slice(0, 4)

                    RowLayout {
                        id: later
                        required property var modelData
                        objectName: "scheduled-" + modelData.id
                        Layout.fillWidth: true
                        spacing: 10

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 1

                            Text {
                                Layout.fillWidth: true
                                text: later.modelData.title
                                textFormat: Text.PlainText
                                color: popover.theme.text
                                font.pixelSize: 14
                                elide: Text.ElideRight
                            }

                            Text {
                                Layout.fillWidth: true
                                text: later.modelData.when
                                textFormat: Text.PlainText
                                color: popover.theme.textSecondary
                                font.pixelSize: 12
                                elide: Text.ElideRight
                            }
                        }

                        CardButton {
                            objectName: "cancel-" + later.modelData.id
                            theme: popover.theme
                            label: "×"
                            accessibleName: "Cancel " + later.modelData.title
                            onClicked: popover.scheduledCancelled(later.modelData.id)
                        }
                    }
                }

                Text {
                    objectName: "scheduledMore"
                    visible: (popover.scheduled || []).length > 4
                    text: "and " + ((popover.scheduled || []).length - 4) + " more. Ask \"what is scheduled\"."
                    color: popover.theme.textSecondary
                    font.pixelSize: 12
                }
            }

            GlassButton {
                objectName: "activityOpen"
                Layout.alignment: Qt.AlignRight
                theme: popover.theme
                label: "Activity"
                onClicked: popover.activityShown = true
            }
        }
    }
}
