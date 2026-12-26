// Settings, "Browser": one button connects the browser extension, then this
// shows the step only the user can do, for each browser.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

ColumnLayout {
    id: browser

    property Theme theme: Theme {}
    // {working, steps: [{browser, page, press, pick, open, installed, store}],
    // error, connected} from the settings view.
    property var setup: ({})
    // The browsers not found on this computer show too.
    property bool others: false
    readonly property var all: setup.steps || []
    readonly property var found: all.filter(s => s.installed ?? true)
    readonly property var steps: others || found.length === 0 ? all : found
    readonly property int connected: setup.connected || 0
    // Those with no store page yet: the user adds the extension by hand.
    readonly property var byHand: steps.filter(s => !s.store)

    signal setupRequested
    // Is a browser connected by now?
    signal lookRequested
    signal copyRequested(string kind)
    signal linkRequested(string url)
    signal storeRequested(string name)

    spacing: 10

    component Words: Text {
        Layout.fillWidth: true
        color: browser.theme.textSecondary
        font.pixelSize: 13
        wrapMode: Text.WordWrap
    }

    Words {
        text: "With its extension, Falling Fast works in tabs of its own while you keep using your computer. Add it once in each browser you want."
    }

    GlassButton {
        objectName: "setUpBrowser"
        theme: browser.theme
        label: browser.setup.working ? "Setting up" : browser.steps.length > 0 ? "Set up again" : "Set up"
        enabled: !(browser.setup.working || false)
        onClicked: browser.setupRequested()
    }

    Words {
        objectName: "browserError"
        visible: (browser.setup.error || "") !== ""
        text: browser.setup.error || ""
        color: browser.theme.alert
    }

    // Adding the extension happens in the browser: look whether it is there
    // while someone has the steps before them.
    Timer {
        objectName: "browserLook"
        interval: browser.connected > 0 ? 30000 : 4000
        repeat: true
        triggeredOnStart: true
        running: browser.all.length > 0 && browser.visible && browser.Window.visibility !== Window.Hidden && browser.Window.visibility !== Window.Minimized
        onTriggered: browser.lookRequested()
    }

    Words {
        objectName: "browserConnected"
        visible: browser.all.length > 0
        text: browser.connected > 1 ? "Connected: " + browser.connected + " browsers." : browser.connected === 1 ? "Connected." : "Not connected yet. This changes by itself once the extension is added."
        color: browser.connected > 0 ? browser.theme.text : browser.theme.textSecondary
        font.weight: browser.connected > 0 ? Font.DemiBold : Font.Normal
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }

    Repeater {
        model: browser.steps

        ColumnLayout {
            id: step
            required property var modelData
            objectName: "browserStep-" + modelData.browser
            Layout.fillWidth: true
            spacing: 6

            Text {
                Layout.fillWidth: true
                text: step.modelData.browser
                color: browser.theme.text
                font.pixelSize: 14
                font.weight: Font.Medium
            }

            GlassButton {
                objectName: "addTo-" + step.modelData.browser
                visible: (step.modelData.store || "") !== ""
                theme: browser.theme
                label: "Add to " + step.modelData.browser
                onClicked: browser.storeRequested(step.modelData.browser)
            }

            Words {
                objectName: "browserHow"
                visible: !step.modelData.store
                textFormat: Text.PlainText
                text: "1. Copy the page address, paste it into " + step.modelData.browser + " and open it.\n2. There, " + step.modelData.press + ".\n3. Pick this: " + step.modelData.pick
                wrapMode: Text.Wrap
            }

            Flow {
                visible: !step.modelData.store
                Layout.fillWidth: true
                spacing: 8

                GlassButton {
                    objectName: "copyPage-" + step.modelData.browser
                    theme: browser.theme
                    label: "Copy page address"
                    onClicked: browser.copyRequested("page:" + step.modelData.browser)
                }
                GlassButton {
                    objectName: "copyPick-" + step.modelData.browser
                    theme: browser.theme
                    label: "Copy what to pick"
                    onClicked: browser.copyRequested("pick:" + step.modelData.browser)
                }
                GlassButton {
                    objectName: "openFolder-" + step.modelData.browser
                    theme: browser.theme
                    label: "Show the folder"
                    onClicked: browser.linkRequested(step.modelData.open)
                }
            }
        }
    }

    GlassButton {
        objectName: "otherBrowsers"
        visible: browser.found.length > 0 && browser.found.length < browser.all.length
        theme: browser.theme
        label: browser.others ? "Hide the other browsers" : "Show the other browsers"
        onClicked: browser.others = !browser.others
    }

    Words {
        objectName: "browserUpdate"
        visible: browser.byHand.length > 0
        text: (browser.byHand.some(s => s.browser === "Firefox") || browser.byHand.length === browser.steps.length ? "Firefox forgets the extension when it closes. " : "") + "After an update of Falling Fast, press Set up again, then Reload on the browser's page."
    }
}
