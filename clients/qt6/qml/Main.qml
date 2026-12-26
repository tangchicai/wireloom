import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: root
    visible: true
    width: 1260
    height: 820
    color: "#0b0f17"
    title: "WireLoom — Qt 6 QML Thin Head (M3 Shootout)"

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 10
        spacing: 8

        // Top Status & Wayland wp-fractional-scale-v1 Diagnostics Strip
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: topCol.implicitHeight + 16
            radius: 6
            color: "#161b26"
            border.color: "#2d3748"
            border.width: 1

            ColumnLayout {
                id: topCol
                anchors.fill: parent
                anchors.margins: 8
                spacing: 4

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 12
                    Label { text: wireloom.connectionStatus; color: "#38bdf8"; font.bold: true }
                    Label { text: wireloom.nodeSummary; color: "#e2e8f0"; Layout.fillWidth: true; elide: Text.ElideRight }
                    Button { text: "Reconnect"; onClicked: wireloom.reconnect() }
                    Button { text: "Refresh"; onClicked: wireloom.refreshAll(searchField.text) }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        readonly property real winDpr: root.devicePixelRatio > 0 ? root.devicePixelRatio : Screen.devicePixelRatio
                        color: "#a5f3fc"
                        font.pixelSize: 12
                        text: wireloom.platformTag
                            + " | Window Scale " + winDpr.toFixed(2) + "x"
                            + " (Screen " + Screen.devicePixelRatio.toFixed(2) + "x)"
                            + " | Logical " + Math.round(root.width) + "x" + Math.round(root.height)
                            + " -> Physical " + Math.round(root.width * winDpr) + "x"
                            + Math.round(root.height * winDpr) + " px"
                    }
                    Item { Layout.fillWidth: true }
                    Label {
                        color: "#cbd5e1"
                        font.pixelSize: 12
                        text: "清晰度基准 12px/14px 超高清投屏 1408 MTU — 1px 细线零模糊检测"
                    }
                }

                Rectangle { Layout.fillWidth: true; height: 1; color: "#64748b" }
            }
        }

        // Main 3-Column Shootout Area
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8

            // Left: Online Peers + Cluster Invite
            Rectangle {
                Layout.preferredWidth: 280
                Layout.fillHeight: true
                radius: 6
                color: "#131720"
                border.color: "#283140"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 6

                    Label { text: "Online Peers (WireGuard / PEX)"; color: "#f1f5f9"; font.bold: true }

                    ListView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 6
                        model: wireloom.peers
                        delegate: ColumnLayout {
                            width: ListView.view.width
                            spacing: 1
                            RowLayout {
                                spacing: 6
                                Label { text: modelData.online ? "●" : "○"; color: modelData.online ? "#22c55e" : "#94a3b8" }
                                Label { text: modelData.name; color: "#f8fafc"; font.bold: true }
                                Label { text: modelData.role; color: "#93c5fd"; font.pixelSize: 11 }
                            }
                            Label { text: modelData.metrics; color: "#94a3b8"; font.pixelSize: 11 }
                            Label { text: modelData.endpoints; color: "#64748b"; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                        }
                    }

                    Button {
                        Layout.fillWidth: true
                        text: "Init Cluster & Generate Invite"
                        onClicked: wireloom.initCluster()
                    }
                    TextField {
                        Layout.fillWidth: true
                        readOnly: true
                        text: wireloom.lastInvite
                        placeholderText: "Generated wl1:... invite"
                        font.pixelSize: 11
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        TextField {
                            id: inviteField
                            Layout.fillWidth: true
                            placeholderText: "Paste wl1:... invite"
                            font.pixelSize: 11
                        }
                        Button {
                            text: "Join"
                            onClicked: {
                                wireloom.joinCluster(inviteField.text)
                                inviteField.text = ""
                            }
                        }
                    }
                }
            }

            // Center: Chat Timeline + FTS5 Search + Native zwp-text-input-v3 IME-Safe Composer
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                radius: 6
                color: "#131720"
                border.color: "#283140"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 8

                    RowLayout {
                        Layout.fillWidth: true
                        Label { text: "#general — Local-First OpLog Chat"; color: "#f1f5f9"; font.bold: true }
                        Item { Layout.fillWidth: true }
                        TextField {
                            id: searchField
                            Layout.preferredWidth: 220
                            placeholderText: "CJK FTS5 搜索 (如: 投屏)"
                            onAccepted: wireloom.refreshAll(text)
                        }
                        Button { text: "Search"; onClicked: wireloom.refreshAll(searchField.text) }
                    }

                    ListView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 6
                        model: wireloom.messages
                        delegate: ColumnLayout {
                            width: ListView.view.width
                            spacing: 2
                            RowLayout {
                                spacing: 8
                                Label { text: modelData.sender; color: "#60a5fa"; font.bold: true }
                                Label { text: modelData.tag; color: "#fbbf24"; font.pixelSize: 11 }
                            }
                            Label {
                                Layout.fillWidth: true
                                text: modelData.body
                                color: "#e2e8f0"
                                font.pixelSize: 14
                                wrapMode: Text.Wrap
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: false
                        Layout.preferredHeight: 68
                        Layout.maximumHeight: 68
                        ScrollView {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            TextArea {
                                id: composer
                                wrapMode: TextEdit.Wrap
                                placeholderText: "输入中文拼音: Enter 发送 / Shift+Enter 换行 / 拼音组合态 Enter 不误发"
                                Keys.onReturnPressed: (event) => {
                                    // Native Qt 6 Wayland zwp-text-input-v3 preedit guard:
                                    // Never submit while IME is actively composing Pinyin!
                                    if (preeditText.length > 0) {
                                        wireloom.logImeEvent("BLOCKED Enter during Qt preedit: " + preeditText, false)
                                        event.accepted = false
                                        return
                                    }
                                    if (event.modifiers & Qt.ShiftModifier) {
                                        event.accepted = false
                                        return
                                    }
                                    event.accepted = true
                                    wireloom.sendMessage(composer.text)
                                    composer.text = ""
                                }
                            }
                        }
                        Button {
                            text: "Send"
                            Layout.preferredWidth: 84
                            Layout.fillHeight: true
                            onClicked: {
                                wireloom.sendMessage(composer.text)
                                composer.text = ""
                            }
                        }
                    }
                }
            }

            // Right: Dedicated Simplified Chinese IME Stress Lab (Fcitx5 & IBus)
            Rectangle {
                Layout.preferredWidth: 340
                Layout.fillHeight: true
                radius: 6
                color: "#131720"
                border.color: "#283140"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 6

                    Label { text: "简中输入法专项压测 (zwp-text-input-v3)"; color: "#f1f5f9"; font.bold: true }
                    Label {
                        color: "#a5f3fc"
                        font.pixelSize: 11
                        text: "preedit=" + (composer.preeditText.length > 0 ? composer.preeditText : "<empty>")
                            + " | cursor=(" + Math.round(Qt.inputMethod.cursorRectangle.x) + ","
                            + Math.round(Qt.inputMethod.cursorRectangle.y) + ")"
                    }
                    TextField {
                        Layout.fillWidth: true
                        placeholderText: "1. 单行拼音 Preedit & 候选框跟随压测..."
                        onTextEdited: wireloom.logImeEvent("SINGLE EDIT: " + text, true)
                    }
                    TextArea {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 84
                        wrapMode: TextEdit.Wrap
                        placeholderText: "2. 多行编辑 & 150% 缩放光标锚点测试..."
                    }
                    Label {
                        color: "#cbd5e1"
                        font.pixelSize: 11
                        text: "Send: " + wireloom.enterSendCount + " | Edits/Commits: " + wireloom.imeCommitCount
                    }
                    ListView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        model: wireloom.imeLog
                        delegate: Label { text: modelData; color: "#94a3b8"; font.pixelSize: 11 }
                    }
                    Label { text: "3. 窗口右下角候选框防漂移测试:"; color: "#94a3b8"; font.pixelSize: 11 }
                    TextField {
                        Layout.fillWidth: true
                        placeholderText: "验证候选框贴紧右下角光标..."
                    }
                }
            }
        }

        // Bottom Voice / 50Mbps Screen Share Triggers & Telemetry
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: botRow.implicitHeight + 16
            radius: 6
            color: "#161b26"
            border.color: "#2d3748"

            RowLayout {
                id: botRow
                anchors.fill: parent
                anchors.margins: 8
                spacing: 8
                Button { text: "Join / Leave Voice"; onClicked: wireloom.voiceAction("toggle_join") }
                Button { text: "Mute / Unmute"; onClicked: wireloom.voiceAction("toggle_mute") }
                Button { text: "Start / Stop 50Mbps Share"; onClicked: wireloom.screenShareAction("toggle_share") }
                Button { text: "Watch Remote (Viewer)"; onClicked: wireloom.screenShareAction("watch") }
                Item { Layout.fillWidth: true }
                Label { text: wireloom.telemetrySummary; color: "#86efac"; font.pixelSize: 12 }
                Label { text: wireloom.actionBanner; color: "#fde047"; font.pixelSize: 12 }
            }
        }
    }
}
