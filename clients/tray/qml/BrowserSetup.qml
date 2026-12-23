// Settings, "Browser": one button connects the browser extension, then this
// shows the step only the user can do, for each browser.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

ColumnLayout {
    id: browser

    property Theme theme: Theme {}
    // {working, steps: [{browser, page, press, pick, open}], error} from the settings view.
    property var setup: ({})
    readonly property var steps: setup.steps || []

    signal setupRequested
    signal copyRequested(string kind)
    signal linkRequested(string url)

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

            Words {
                objectName: "browserHow"
                textFormat: Text.PlainText
                text: "1. Copy the page address, paste it into " + step.modelData.browser + " and open it.\n2. There, " + step.modelData.press + ".\n3. Pick this: " + step.modelData.pick
                wrapMode: Text.Wrap
            }

            Flow {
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

    Words {
        objectName: "browserUpdate"
        visible: browser.steps.length > 0
        text: "Firefox forgets the extension when it closes. After an update of Falling Fast, press Set up again, then Reload on the browser's page."
    }
}
