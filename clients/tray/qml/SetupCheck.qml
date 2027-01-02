// Settings, "Is it ready?": one row for each part (setup_check.rs decides
// what it says), with a button to the section that fixes it.
pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts

Rectangle {
    id: check

    property Theme theme: Theme {}
    // {working, error, rows: [{id, title, state, text, go}]}
    property var setup: ({})

    signal checkRequested
    signal startRequested
    // The section that fixes a row: "models", "engines", "browser" or "ais".
    signal showRequested(string section)

    readonly property var words: ({
            "ready": "Ready",
            "todo": "To do",
            "optional": "Optional",
            "unknown": "Not checked"
        })

    implicitHeight: rows.implicitHeight + 28
    radius: 14
    color: theme.card
    border.width: 1
    border.color: theme.cardRim

    ColumnLayout {
        id: rows
        x: 14
        y: 14
        width: check.width - 28
        spacing: 10

        Repeater {
            // By number: a row stays in place while its words change.
            model: (check.setup.rows || []).length

            RowLayout {
                id: row
                required property int index
                readonly property var modelData: (check.setup.rows || [])[index] || ({})
                objectName: "setupRow-" + (modelData.id || "")
                Layout.fillWidth: true
                spacing: 10

                Rectangle {
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: 5
                    implicitWidth: 9
                    implicitHeight: 9
                    radius: 4.5
                    // Its state is also said in words: colour alone is no sign.
                    color: check.theme.toneColor(row.modelData.state === "ready" ? "done" : row.modelData.state === "todo" ? "failed" : "")
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 1

                    Text {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        text: row.modelData.title + ": " + (check.words[row.modelData.state] || "").toLowerCase()
                        color: check.theme.text
                        font.pixelSize: 14
                        font.weight: Font.Medium
                        elide: Text.ElideRight
                    }

                    Text {
                        objectName: "setupText"
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        text: row.modelData.text || ""
                        color: check.theme.textSecondary
                        font.pixelSize: 13
                        wrapMode: Text.Wrap
                    }
                }

                GlassButton {
                    objectName: "setupShow-" + (row.modelData.id || "")
                    visible: (row.modelData.go || "") !== ""
                    theme: check.theme
                    label: "Show"
                    Accessible.name: "Show how to set up: " + row.modelData.title
                    onClicked: check.showRequested(row.modelData.go)
                }
            }
        }

        Text {
            objectName: "setupError"
            Layout.fillWidth: true
            visible: text !== ""
            textFormat: Text.PlainText
            text: check.setup.error || ""
            color: check.theme.alert
            font.pixelSize: 13
            wrapMode: Text.Wrap
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            GlassButton {
                objectName: "checkSetup"
                theme: check.theme
                label: check.setup.working ? "Checking" : "Check now"
                enabled: !(check.setup.working || false)
                onClicked: check.checkRequested()
            }

            GlassButton {
                objectName: "showStart"
                theme: check.theme
                label: "Get started"
                Accessible.name: "Open the Get started page"
                onClicked: check.startRequested()
            }

            Text {
                Layout.fillWidth: true
                text: "Asks your model for one word, to see that it answers."
                color: check.theme.textSecondary
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }
        }
    }
}
