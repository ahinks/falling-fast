// The tray icon, the glass popover and the companion overlay. The
// assistants' side (ui.rs) holds the state and the desktop's side
// (desktop.rs) the platform; these windows only show it and pass requests on.
pragma ComponentBehavior: Bound
import QtQuick
import Qt.labs.platform as Platform
// The module's own C++ types (AssistantsModel, OverlayHost, Desktop); qmllint
// finds them in the build's module folder (make test-tray).
import org.fallingfast.tray

Window {
    id: popoverWindow
    title: "Falling Fast"
    // The glass plus the room its shadow takes around it.
    width: popover.width + popoverTheme.shadowMargins[0] + popoverTheme.shadowMargins[2]
    height: popover.implicitHeight + popoverTheme.shadowMargins[1] + popoverTheme.shadowMargins[3]
    visible: false
    color: "transparent"
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint

    // What is behind the glass: "KWin" or "TintOnly" (the
    // platform answers once the window is on screen).
    property string blurKind: "TintOnly"
    readonly property var overlayView: JSON.parse(backend.overlay || "{}")
    // Some assistant is acting: Esc twice is watched, and the popover hides
    // (when the companion floats).
    readonly property bool acting: overlayView.acting || false
    // Some assistant has a task, which quitting stops.
    readonly property bool busy: popover.cards.some(c => c.busy)
    // The practice run from Get started: its result is shown, not only its moves.
    property bool firstTry: false
    onBusyChanged: if (!busy && firstTry) {
        firstTry = false;
        open("");
    }
    // A question's pill ran out: it waits in the popover.
    readonly property bool asking: (overlayView.pills || []).some(p => p.waiting)

    // A toggle (tray icon, a tap of the push to talk key). The tray click
    // that first took the focus from an open popover closes it, so it does
    // not open again at once.
    function toggle(token: string) {
        if (visible) {
            hide();
        } else if (desktop.toggleOpens(false)) {
            open(token);
        }
    }

    function open(token: string) {
        desktop.refreshMotion();
        backend.refreshSettings();
        desktop.activate(popoverWindow, token);
    }

    function applyBlur() {
        if (visible)
            blurKind = desktop.blur(popoverWindow, Qt.rect(popover.x, popover.y, popover.width, popover.height), popoverTheme.radius);
    }

    onActiveChanged: if (!active && visible) {
        hide();
        desktop.popoverHidden(true);
    }
    onVisibleChanged: {
        backend.popoverShown(visible);
        if (visible)
            applyBlur();
        else
            // The consent sheet does not wait for the popover's next opening.
            popover.consentAsked = false;
        if (benchOn) {
            backend.benchNote(visible ? "popover-shown" : "popover-hidden");
            benchFirstFrame = visible;
        }
    }
    onHeightChanged: applyBlur()
    onActingChanged: desktop.watchEscape(acting)

    // The benchmark (fallingfast-tray --fake --bench) times a tap to the
    // popover's first frame on screen. Off otherwise: no handler runs.
    property bool benchFirstFrame: false
    readonly property bool benchOn: backend.benchOn()
    Connections {
        target: popoverWindow
        enabled: popoverWindow.benchFirstFrame
        function onFrameSwapped() {
            popoverWindow.benchFirstFrame = false;
            backend.benchNote("popover-frame");
        }
    }

    AssistantsModel {
        id: backend
        // A missing key: Settings opens with the plain message.
        onSettingsNeeded: {
            if (desktop.keysSettled)
                settingsWindow.openFirst();
            else
                settingsWindow.wanted = true;
        }
        onShowRequested: popoverWindow.open("")
        onAppsListed: json => targetMenu.offer(json)
        onBenchQuit: Qt.quit()
    }

    OverlayHost {
        id: host
    }

    // Quitting while the key is held: the microphone is let go of.
    Connections {
        target: Qt.application
        function onAboutToQuit() {
            backend.listenCancel();
            // The HTTP server for other apps goes with the app.
            backend.shutdown();
        }
    }

    Desktop {
        id: desktop
        // A tap then hands the keyboard to the lowest-numbered pill.
        pillFloating: overlay.pillShowing
        onKeysSettledChanged: if (keysSettled && settingsWindow.wanted)
            settingsWindow.openFirst()
        onTalkTapped: token => popoverWindow.toggle(token)
        onPillFocusRequested: token => {
            if (!overlay.focusLowestPill(token))
                popoverWindow.toggle(token);
        }
        // The microphone opens while the key is held, and shows in the
        // popover's header and the tray icon while it is open.
        onTalkStarted: {
            backend.listenStart();
            if (!popoverWindow.visible)
                popoverWindow.open("");
        }
        onTalkEnded: backend.listenEnd()
        onStopPressed: backend.stopAll()
    }

    // Drops, pills, bubbles and ink over every app, one window per screen.
    Overlay {
        id: overlay
        // The overlay has no blur behind it: its own theme keeps the
        // stronger floor.
        theme: overlayTheme
        view: popoverWindow.overlayView
        confirmSeconds: backend.confirmSeconds
        popover: popoverWindow
        // Wayland needs LayerShellQt and a compositor with the layer shell
        // (GNOME has none). Without it nothing floats, the popover stays
        // open and shows the drops' words and the pills.
        available: desktop.overlaySupported()
        primaryName: () => host.primaryScreen()
        assistiveCheck: () => host.accessibilityActive()
        onAnswered: (aid, confirmId, approved) => backend.answer(aid, confirmId, approved)
        onPillRanOut: (aid, confirmId) => backend.pillRanOut(aid, confirmId)
        onWindowCreated: (window, kind) => host.prepare(window, kind)
        onPillPlaced: (window, x, y) => host.place(window, x, y)
        onPillFocusRequested: (window, token) => host.focus(window, token)
        onScreensJsonChanged: backend.setScreens(screensJson, Qt.platform.pluginName)
    }

    PartPicker {
        id: picker
        theme: overlayTheme
        onWindowCreated: window => host.prepare(window, 3)
        onKeysWanted: window => host.focus(window, "")
        onPicked: (screen, x, y, w, h) => backend.markPart(screen, x, y, w, h)
        onClosed: popoverWindow.open("")
    }

    Timer {
        id: backAfterPicture
        interval: 900
        onTriggered: popoverWindow.open("")
    }

    // Only while it is on: nothing asks for the pointer otherwise.
    Timer {
        interval: 40
        repeat: true
        running: backend.shakeToOpen && !popoverWindow.visible && !popoverWindow.acting
        onTriggered: if (backend.shaken())
            popoverWindow.open("")
    }

    Theme {
        id: popoverTheme
        look: backend.look
        systemDark: Application.styleHints.colorScheme === Qt.ColorScheme.Dark
        reduceMotion: desktop.reduceMotion
        // With blur behind it the glass is clearer (a lighter floor).
        blurBehind: popoverWindow.blurKind !== "TintOnly"
        solid: !blurBehind
        onSmokedChanged: popoverWindow.applyBlur()
    }

    Theme {
        id: overlayTheme
        look: backend.look
        systemDark: popoverTheme.systemDark
        reduceMotion: desktop.reduceMotion
    }

    Theme {
        id: settingsTheme
        look: backend.look
        systemDark: popoverTheme.systemDark
        reduceMotion: desktop.reduceMotion
        // With blur behind it the glass is clearer, as the popover's.
        blurBehind: settingsWindow.blurKind !== "TintOnly"
        solid: !blurBehind
        onSmokedChanged: settingsWindow.applyBlur()
    }

    // A click on the shadow, outside the glass, closes the popover.
    MouseArea {
        anchors.fill: parent
        onClicked: popoverWindow.hide()
    }

    Popover {
        id: popover
        x: popoverTheme.shadowMargins[0]
        y: popoverTheme.shadowMargins[1]
        width: 360
        height: implicitHeight
        theme: popoverTheme
        cards: JSON.parse(backend.cards || "[]")
        mode: backend.mode
        privateMode: backend.privateMode
        ownDesktop: backend.ownDesktop
        ownDesktopOffer: backend.ownDesktopOffer
        deskView: backend.deskView
        targetName: backend.targetName
        driveConsent: backend.driveConsent
        drivePlatform: backend.drivePlatform
        typingStopsDrive: desktop.typingStopsDrive()
        refusal: backend.refusal
        headline: backend.headline
        headlineTone: backend.headlineTone
        listening: backend.listening
        keysProblem: desktop.keysProblem
        stopKey: desktop.stopKey
        companionInside: !overlay.available
        companionNote: desktop.companionNote()
        drops: popoverWindow.overlayView.drops || []
        pills: popoverWindow.overlayView.pills || []
        confirmSeconds: backend.confirmSeconds
        assistiveCheck: () => host.accessibilityActive()
        activity: JSON.parse(backend.activity || "[]")
        onActivityCleared: backend.clearActivity()
        onActivityCopied: id => backend.copyActivity(id)
        scheduled: JSON.parse(backend.scheduled || "[]")
        onScheduledCancelled: id => backend.cancelScheduled(id)
        canMark: backend.seesScreen && overlay.available
        partMarked: backend.partMarked
        onMarkRequested: {
            popoverWindow.hide();
            picker.open = true;
        }
        onMarkForgotten: backend.forgetPart()
        onSubmitted: text => backend.submit(text)
        onModePicked: mode => backend.setMode(mode)
        onDriveLockedPicked: backend.driveLocked()
        onDriveConsentGiven: backend.giveDriveConsent()
        onPrivateToggled: on => backend.setPrivate(on)
        onOwnDesktopToggled: on => backend.setOwnDesktop(on)
        onDeskOpened: deskWindow.show()
        onChooseTarget: backend.listApps()
        onStopRequested: aid => backend.stop(aid)
        onCloseRequested: aid => backend.close(aid)
        onOfferAnswered: (aid, keep) => backend.keep(aid, keep)
        onAnswerKept: (aid, save) => backend.keepAnswer(aid, save)
        onCardHovered: (aid, hovered) => backend.hover(aid, hovered)
        onSettingsRequested: settingsWindow.open()
        onQuitRequested: Qt.quit()
        onTalkPressed: desktop.talkPressed()
        onTalkReleased: desktop.talkReleased()
        onPillAnswered: (aid, confirmId, approved) => backend.answer(aid, confirmId, approved)
        onPillRanOut: (aid, confirmId) => backend.pillRanOut(aid, confirmId)
        onPillApproved: aid => backend.approve(aid)
        onPillCancelled: aid => backend.cancel(aid)
        onDismissed: popoverWindow.hide()

        // Clicks on the glass stay on the glass.
        MouseArea {
            z: -1
            anchors.fill: parent
        }
    }

    // The assistant's own desktop, to watch. It takes no input: what is
    // clicked here goes nowhere.
    Window {
        id: deskWindow
        title: "Falling Fast: its desktop"
        width: 960
        height: 600
        color: "black"

        readonly property string view: visible ? backend.deskView : ""

        Image {
            anchors.fill: parent
            source: deskWindow.view
            retainWhileLoading: true
            asynchronous: true
            mipmap: true
            fillMode: Image.PreserveAspectFit
            Accessible.role: Accessible.Graphic
            Accessible.name: "The desktop the assistant works on"
        }
    }

    // A picture of it each second, only while someone looks.
    Timer {
        interval: 1000
        repeat: true
        triggeredOnStart: true
        running: backend.ownDesktop && (deskWindow.visible || (popoverWindow.visible && backend.mode === "background"))
        onTriggered: backend.lookAtDesk()
        onRunningChanged: if (!backend.ownDesktop)
            deskWindow.close()
    }

    // Settings: the same glass as the popover, its own window. Its content
    // exists only while it is open, so a key typed in it is gone with it.
    Window {
        id: settingsWindow
        title: started ? "Get started with Falling Fast" : "Falling Fast Settings"
        visible: false
        color: "transparent"
        flags: Qt.Window | Qt.FramelessWindowHint
        property string blurKind: "TintOnly"
        // To open once the desktop's question about the keys is answered.
        property bool wanted: false
        // The Get started page is shown in place of Settings.
        property bool started: false
        readonly property real roomHigh: Math.min(700, Math.max(420, Screen.desktopAvailableHeight - settingsTheme.shadowMargins[1] - settingsTheme.shadowMargins[3] - 40))
        readonly property real panelWidth: started ? 560 : 720
        readonly property real panelHeight: Math.min(roomHigh, (settingsPage.item as GetStarted)?.implicitHeight ?? roomHigh)
        width: panelWidth + settingsTheme.shadowMargins[0] + settingsTheme.shadowMargins[2]
        height: panelHeight + settingsTheme.shadowMargins[1] + settingsTheme.shadowMargins[3]

        function open() {
            openPage(false);
        }

        // By itself: a key is missing, or this is the first start. Get
        // started, until it was seen once.
        function openFirst() {
            if (!visible)
                openPage(!backend.welcomed);
        }

        function openStart() {
            openPage(true);
        }

        function openPage(start: bool) {
            wanted = false;
            commit();
            started = start;
            popoverWindow.hide();
            desktop.activate(settingsWindow, "");
        }

        // What was typed is saved, whichever way the page goes.
        function commit() {
            (settingsPage.item as SettingsWindow)?.commit();
            (settingsPage.item as GetStarted)?.commit();
        }

        // Finished or skipped: it does not open by itself again.
        function seen() {
            if (started && !backend.welcomed)
                backend.settingsSet("welcomed", "true");
        }

        function tryTask(mode: string, text: string) {
            seen();
            backend.setMode(mode);
            // Before this one goes: a popover that loses the focus closes.
            popoverWindow.open("");
            hide();
            popoverWindow.firstTry = mode === "dry-run";
            backend.submit(text);
        }

        function applyBlur() {
            if (visible)
                blurKind = desktop.blur(settingsWindow, Qt.rect(settingsTheme.shadowMargins[0], settingsTheme.shadowMargins[1], panelWidth, panelHeight), settingsTheme.radius);
        }

        onVisibleChanged: {
            if (visible) {
                applyBlur();
                backend.settingsOpened();
            } else {
                backend.settingsClosed();
            }
        }
        onHeightChanged: applyBlur()
        onWidthChanged: applyBlur()
        onActiveChanged: if (active)
            (settingsPage.item as GetStarted)?.cameBack()
        // Closed by the window manager: what was typed is still saved.
        onClosing: {
            commit();
            seen();
        }

        Loader {
            id: settingsPage
            // The page's place is the loader's: a loader with a size of its
            // own gives that size to what it loads.
            x: settingsTheme.shadowMargins[0]
            y: settingsTheme.shadowMargins[1]
            width: settingsWindow.panelWidth
            height: settingsWindow.panelHeight
            active: settingsWindow.visible
            // Keys go to the page (Escape closes it).
            focus: true

            sourceComponent: settingsWindow.started ? startPage : allSettings
        }

        Component {
            id: startPage

            GetStarted {
                focus: true
                theme: settingsTheme
                stopKey: desktop.stopKey
                view: JSON.parse(backend.settingsView || "{}")
                onChanged: (field, value) => backend.settingsSet(field, value)
                onKeySaved: key => backend.saveKey("provider", key)
                onKeyRemoved: backend.removeKey("provider")
                onCheckRequested: backend.checkSetup()
                onCopyRequested: kind => backend.copyText(kind)
                onLinkRequested: url => Qt.openUrlExternally(url)
                onBrowserSetupRequested: backend.browserSetup()
                onBrowserLookRequested: backend.lookForBrowser()
                onBrowserStoreRequested: name => backend.addToBrowser(name)
                onTryRequested: (mode, text) => settingsWindow.tryTask(mode, text)
                onSettingsRequested: {
                    settingsWindow.seen();
                    settingsWindow.open();
                }
                onCloseRequested: {
                    settingsWindow.seen();
                    settingsWindow.hide();
                }
                onMoveRequested: settingsWindow.startSystemMove()
            }
        }

        Component {
            id: allSettings

            SettingsWindow {
                focus: true
                theme: settingsTheme
                stopKey: desktop.stopKey
                view: JSON.parse(backend.settingsView || "{}")
                onChanged: (field, value) => backend.settingsSet(field, value)
                onKeySaved: (kind, key) => backend.saveKey(kind, key)
                onKeyRemoved: kind => backend.removeKey(kind)
                onCopyRequested: kind => backend.copyText(kind)
                onTestRequested: backend.testPointer()
                onNewTokenRequested: backend.newMcpToken()
                onEngineInstallRequested: kind => backend.engineInstall(kind)
                onEngineCancelRequested: kind => backend.engineCancel(kind)
                onEngineRemoveRequested: kind => backend.engineRemove(kind)
                onLearnedEdited: (id, what, value) => backend.learnedSet(id, what, value)
                onLinkRequested: url => Qt.openUrlExternally(url)
                onSkillRequested: backend.addSkill()
                onBrowserSetupRequested: backend.browserSetup()
                onBrowserLookRequested: backend.lookForBrowser()
                onBrowserStoreRequested: name => backend.addToBrowser(name)
                onSetupCheckRequested: backend.checkSetup()
                onStartRequested: settingsWindow.openStart()
                busy: popoverWindow.busy
                onQuitRequested: Qt.quit()
                onCloseRequested: settingsWindow.hide()
                onMoveRequested: settingsWindow.startSystemMove()
            }
        }
    }

    // The apps to pick from (Background, Private), listed when asked.
    Platform.Menu {
        id: targetMenu
        property var apps: []

        function offer(json: string) {
            apps = JSON.parse(json || "[]");
            open(popover);
        }

        Instantiator {
            model: targetMenu.apps
            delegate: Platform.MenuItem {
                required property var modelData
                text: modelData.name
                onTriggered: backend.setTarget(modelData.pid, modelData.start, modelData.name)
            }
            onObjectAdded: (index, object) => targetMenu.insertItem(index, object as Platform.MenuItem)
            onObjectRemoved: (index, object) => targetMenu.removeItem(object as Platform.MenuItem)
        }

        Platform.MenuItem {
            enabled: false
            visible: targetMenu.apps.length === 0
            text: "No apps with a window"
        }
    }

    // Runs only while an extra assistant counts down to its automatic close.
    Timer {
        interval: Math.max(1, backend.nextCloseMs)
        running: backend.nextCloseMs >= 0
        repeat: true
        onTriggered: backend.tick()
    }

    Component.onCompleted: {
        // Windows: the popover stays out of Falling Fast's own screenshots too.
        // The benchmark runs on a fake desktop: its windows may be photographed
        // (scripts/check_windows_glass.py).
        if (!popoverWindow.benchOn) {
            host.prepare(popoverWindow, 2);
            host.prepare(settingsWindow, 2);
        }
        backend.setScreens(overlay.screensJson, Qt.platform.pluginName);
        backend.start();
        desktop.startHotkeys();
        // The first start. The desktop may have a question of its own first.
        if (!backend.welcomed) {
            if (desktop.keysSettled)
                settingsWindow.openFirst();
            else
                settingsWindow.wanted = true;
        }
    }

    Connections {
        target: backend
        // Falling Fast is not to be in the picture of the marked part
        // (Windows keeps it out by itself). It comes back after it.
        function onPartAsked() {
            if (Qt.platform.os === "windows" || !popoverWindow.visible)
                return;
            popoverWindow.hide();
            backAfterPicture.start();
        }
        function onNoticed(text) {
            trayIcon.showMessage("Falling Fast", text);
        }
    }

    Platform.SystemTrayIcon {
        id: trayIcon
        visible: available
        // Resolved here: this type looks a relative path up nowhere, says
        // nothing, and leaves an empty place in the tray.
        icon.source: Qt.resolvedUrl(backend.listening ? "icons/tray-listening.svg" : popoverWindow.asking ? "icons/tray-asking.svg" : "icons/tray.svg")
        tooltip: popoverWindow.asking ? "Falling Fast waits for your answer" : "Falling Fast"
        // A click on a notification.
        onMessageClicked: if (!popoverWindow.visible)
            popoverWindow.open("")
        onActivated: reason => {
            if (reason === Platform.SystemTrayIcon.Trigger)
                popoverWindow.toggle("");
        }

        menu: Platform.Menu {
            Platform.MenuItem {
                text: "Open Falling Fast"
                onTriggered: popoverWindow.open("")
            }
            Platform.MenuItem {
                text: "Activity"
                onTriggered: {
                    popoverWindow.open("");
                    popover.activityShown = true;
                }
            }
            Platform.MenuItem {
                text: "Settings"
                onTriggered: settingsWindow.open()
            }
            Platform.MenuSeparator {}
            Platform.MenuItem {
                text: popoverWindow.busy ? "Stop tasks and quit" : "Quit Falling Fast"
                onTriggered: Qt.quit()
            }
        }
    }
}
