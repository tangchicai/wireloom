import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: root
    visible: true
    width: 1340
    height: 860
    color: "#0b0f17"
    title: "WireLoom — Qt 6 QML"

    property string editingEventId: ""
    property string editingShortId: ""
    property int shareBitrateMbps: 50
    property int shareFps: 60

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 10
        spacing: 8

        // Top Bar
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: topRow.implicitHeight + 16
            radius: 6
            color: "#161b26"
            border.color: "#2d3748"
            border.width: 1

            RowLayout {
                id: topRow
                anchors.fill: parent
                anchors.margins: 8
                spacing: 12
                Label { text: wireloom.connectionStatus; color: "#38bdf8"; font.bold: true }
                Label { text: wireloom.nodeSummary; color: "#e2e8f0"; Layout.fillWidth: true; elide: Text.ElideRight }
                Label {
                    readonly property real winDpr: root.devicePixelRatio > 0 ? root.devicePixelRatio : Screen.devicePixelRatio
                    color: "#94a3b8"
                    font.pixelSize: 11
                    text: wireloom.platformTag + " | " + winDpr.toFixed(2) + "x"
                }
                Button { text: "Reconnect"; onClicked: wireloom.reconnect() }
                Button { text: "Refresh"; onClicked: wireloom.refreshAll(searchField.text, false) }
            }
        }

        // Main 3-Column Area
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8

            // Left: Channels + Peers + Cluster Invites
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

                    Label { text: "Channels"; color: "#f1f5f9"; font.bold: true }
                    ListView {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 110
                        clip: true
                        spacing: 4
                        model: wireloom.channels
                        delegate: Button {
                            width: ListView.view.width
                            text: (modelData.id === wireloom.activeChannel ? "▸ #" : "  #") + modelData.name
                            onClicked: {
                                root.editingEventId = ""
                                wireloom.selectChannel(modelData.id)
                            }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        TextField {
                            id: newChannelField
                            Layout.fillWidth: true
                            placeholderText: "new-channel"
                            font.pixelSize: 12
                            onAccepted: {
                                wireloom.createChannel(text)
                                text = ""
                            }
                        }
                        Button {
                            text: "+"
                            onClicked: {
                                wireloom.createChannel(newChannelField.text)
                                newChannelField.text = ""
                            }
                        }
                    }

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }

                    RowLayout {
                        Layout.fillWidth: true
                        Label { text: "Peers (WG / PEX)"; color: "#f1f5f9"; font.bold: true; Layout.fillWidth: true }
                        Button { text: "Dial"; onClicked: wireloom.reconnectPeers() }
                    }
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

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }

                    RowLayout {
                        Layout.fillWidth: true
                        Button { Layout.fillWidth: true; text: "Init Cluster"; onClicked: wireloom.initCluster() }
                        Button { Layout.fillWidth: true; text: "New Invite"; onClicked: wireloom.createInvite() }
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
                            onAccepted: {
                                wireloom.joinCluster(text)
                                text = ""
                            }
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

            // Center: Chat + FTS5 Search + Edit/Delete + IME-Safe Composer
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
                        Label { text: "#" + wireloom.activeChannel + " — Local-First OpLog Chat"; color: "#f1f5f9"; font.bold: true }
                        Item { Layout.fillWidth: true }
                        Button {
                            visible: wireloom.activeChannel !== "general"
                            text: "Del #ch"
                            onClicked: deleteChannelBar.visible = true
                        }
                        TextField {
                            id: searchField
                            Layout.preferredWidth: 190
                            placeholderText: "CJK FTS5 搜索..."
                            onAccepted: wireloom.refreshAll(text, false)
                        }
                        Button { text: "Search"; onClicked: wireloom.refreshAll(searchField.text, false) }
                    }

                    RowLayout {
                        id: deleteChannelBar
                        Layout.fillWidth: true
                        visible: false
                        Label { text: "Delete #" + wireloom.activeChannel + "?"; color: "#fbbf24"; font.pixelSize: 12; Layout.fillWidth: true }
                        Button {
                            text: "Keep -> #general"
                            onClicked: {
                                deleteChannelBar.visible = false
                                wireloom.deleteChannel(wireloom.activeChannel, true)
                            }
                        }
                        Button {
                            text: "Delete Messages"
                            onClicked: {
                                deleteChannelBar.visible = false
                                wireloom.deleteChannel(wireloom.activeChannel, false)
                            }
                        }
                        Button { text: "Cancel"; onClicked: deleteChannelBar.visible = false }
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
                                Layout.fillWidth: true
                                spacing: 8
                                Label { text: modelData.sender; color: "#60a5fa"; font.bold: true }
                                Label { text: modelData.timestamp; color: "#64748b"; font.pixelSize: 11 }
                                Label { text: modelData.tag; color: "#fbbf24"; font.pixelSize: 11 }
                                Item { Layout.fillWidth: true }
                                Button {
                                    visible: modelData.canMutate
                                    text: "Edit"
                                    font.pixelSize: 10
                                    onClicked: {
                                        root.editingEventId = modelData.eventIdHex
                                        root.editingShortId = modelData.shortId
                                        composer.text = modelData.body
                                    }
                                }
                                Button {
                                    visible: modelData.canMutate
                                    text: "Del"
                                    font.pixelSize: 10
                                    onClicked: wireloom.deleteMessage(modelData.eventIdHex)
                                }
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
                        visible: root.editingEventId.length > 0
                        Label { text: "Editing message " + root.editingShortId; color: "#fbbf24"; font.pixelSize: 12; Layout.fillWidth: true }
                        Button {
                            text: "Cancel Edit"
                            onClicked: {
                                root.editingEventId = ""
                                composer.text = ""
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 64
                        Layout.maximumHeight: 64
                        ScrollView {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            TextArea {
                                id: composer
                                wrapMode: TextEdit.Wrap
                                placeholderText: "输入消息（Enter 发送 / Shift+Enter 换行 / 拼音组合态自动拦截）"
                                Keys.onReturnPressed: (event) => {
                                    if (preeditText.length > 0) {
                                        event.accepted = false
                                        return
                                    }
                                    if (event.modifiers & Qt.ShiftModifier) {
                                        event.accepted = false
                                        return
                                    }
                                    event.accepted = true
                                    if (root.editingEventId.length > 0) {
                                        wireloom.editMessage(root.editingEventId, composer.text)
                                        root.editingEventId = ""
                                    } else {
                                        wireloom.sendMessage(composer.text)
                                    }
                                    composer.text = ""
                                }
                            }
                        }
                        Button {
                            text: root.editingEventId.length > 0 ? "Save" : "Send"
                            Layout.preferredWidth: 80
                            Layout.fillHeight: true
                            onClicked: {
                                if (root.editingEventId.length > 0) {
                                    wireloom.editMessage(root.editingEventId, composer.text)
                                    root.editingEventId = ""
                                } else {
                                    wireloom.sendMessage(composer.text)
                                }
                                composer.text = ""
                            }
                        }
                    }
                }
            }

            // Right: Production 3-Tab Utility Panel (Files / Media / Network)
            Rectangle {
                Layout.preferredWidth: 345
                Layout.fillHeight: true
                radius: 6
                color: "#131720"
                border.color: "#283140"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 8

                    TabBar {
                        id: rightTabs
                        Layout.fillWidth: true
                        TabButton { text: "Files" }
                        TabButton { text: "Media" }
                        TabButton {
                            text: "Network"
                            onClicked: wireloom.refreshAll(searchField.text, true)
                        }
                    }

                    StackLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        currentIndex: rightTabs.currentIndex

                        // Tab 0: Files (Mini ChunkStore)
                        ColumnLayout {
                            spacing: 6
                            Label { text: "Mini ChunkStore (BLAKE3 / RF=2)"; color: "#f1f5f9"; font.bold: true }
                            RowLayout {
                                Layout.fillWidth: true
                                TextField {
                                    id: uploadField
                                    Layout.fillWidth: true
                                    placeholderText: "Local file path to upload..."
                                    font.pixelSize: 12
                                    onAccepted: {
                                        wireloom.putFile(text)
                                        text = ""
                                    }
                                }
                                Button {
                                    text: "Upload"
                                    onClicked: {
                                        wireloom.putFile(uploadField.text)
                                        uploadField.text = ""
                                    }
                                }
                            }
                            Label { text: wireloom.chunkProgress; color: "#86efac"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                            ListView {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                spacing: 6
                                model: wireloom.files
                                delegate: ColumnLayout {
                                    width: ListView.view.width
                                    spacing: 2
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: modelData.filename; color: "#f8fafc"; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                                        Button {
                                            text: "Fetch"
                                            font.pixelSize: 11
                                            onClicked: wireloom.fetchFile(modelData.fileIdHex, modelData.filename)
                                        }
                                    }
                                    Label { text: modelData.meta; color: "#94a3b8"; font.pixelSize: 11 }
                                }
                            }
                        }

                        // Tab 1: Media (Opus Voice + 50Mbps Screen Share)
                        ColumnLayout {
                            spacing: 8
                            Label { text: "Opus Voice (P0 DSCP EF)"; color: "#f1f5f9"; font.bold: true }
                            Label {
                                color: "#86efac"
                                font.pixelSize: 12
                                text: "State: " + (wireloom.voiceActive ? "IN ROOM" : "OFF") + " | Mic: " + (wireloom.voiceMuted ? "MUTED" : "LIVE")
                            }
                            RowLayout {
                                Layout.fillWidth: true
                                Button { Layout.fillWidth: true; text: wireloom.voiceActive ? "Leave Voice" : "Join Voice"; onClicked: wireloom.voiceAction("toggle_join") }
                                Button { Layout.fillWidth: true; text: wireloom.voiceMuted ? "Unmute" : "Mute"; onClicked: wireloom.voiceAction("toggle_mute") }
                            }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label { text: "50Mbps Screen Share (1408 MTU + RS-FEC)"; color: "#f1f5f9"; font.bold: true }
                            Label { text: wireloom.screenInfo; color: "#a5f3fc"; font.pixelSize: 12 }
                            RowLayout {
                                spacing: 4
                                Label { text: "Bitrate:"; color: "#cbd5e1"; font.pixelSize: 12 }
                                Button { text: root.shareBitrateMbps === 10 ? "[10M]" : "10M"; onClicked: root.shareBitrateMbps = 10 }
                                Button { text: root.shareBitrateMbps === 25 ? "[25M]" : "25M"; onClicked: root.shareBitrateMbps = 25 }
                                Button { text: root.shareBitrateMbps === 50 ? "[50M]" : "50M"; onClicked: root.shareBitrateMbps = 50 }
                                Button { text: root.shareBitrateMbps === 80 ? "[80M]" : "80M"; onClicked: root.shareBitrateMbps = 80 }
                            }
                            RowLayout {
                                spacing: 6
                                Label { text: "FPS:"; color: "#cbd5e1"; font.pixelSize: 12 }
                                Button { text: root.shareFps === 60 ? "[60fps]" : "60fps"; onClicked: root.shareFps = 60 }
                                Button { text: root.shareFps === 120 ? "[120fps]" : "120fps"; onClicked: root.shareFps = 120 }
                            }
                            Button {
                                Layout.fillWidth: true
                                text: wireloom.screenSharing ? "Stop Screen Share" : "Start Screen Share"
                                onClicked: wireloom.screenShareAction("toggle_share", root.shareBitrateMbps, root.shareFps)
                            }
                            RowLayout {
                                Layout.fillWidth: true
                                Button { Layout.fillWidth: true; text: "Watch (Viewer)"; onClicked: wireloom.screenShareAction("watch", root.shareBitrateMbps, root.shareFps) }
                                Button { Layout.fillWidth: true; text: "Request PLI"; onClicked: wireloom.screenShareAction("pli", root.shareBitrateMbps, root.shareFps) }
                            }
                            Item { Layout.fillHeight: true }
                        }

                        // Tab 2: Network (WireGuard & Adapters)
                        ColumnLayout {
                            spacing: 6
                            Label { text: "WireGuard & Adapter Classifier"; color: "#f1f5f9"; font.bold: true }
                            RowLayout {
                                Layout.fillWidth: true
                                Button { Layout.fillWidth: true; text: "Refresh"; onClicked: wireloom.refreshAll(searchField.text, true) }
                                Button { Layout.fillWidth: true; text: "Auto"; onClicked: wireloom.selectBindAdapter("") }
                                Button { Layout.fillWidth: true; text: "Dial"; onClicked: wireloom.reconnectPeers() }
                            }
                            ListView {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                spacing: 6
                                model: wireloom.adapters
                                delegate: ColumnLayout {
                                    width: ListView.view.width
                                    spacing: 1
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: modelData.name; color: "#f8fafc"; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                                        Label {
                                            text: modelData.kind
                                            font.pixelSize: 11
                                            color: modelData.isSelected ? "#22c55e" : (modelData.isProxy ? "#f87171" : "#94a3b8")
                                        }
                                    }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: modelData.ipMtu; color: "#94a3b8"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideRight }
                                        Button {
                                            visible: modelData.canBind
                                            text: "Bind"
                                            implicitHeight: 24
                                            onClicked: wireloom.selectBindAdapter(modelData.ipv4)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Bottom Stateful Bar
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
                Button { text: wireloom.voiceActive ? "● Leave Voice" : "Join Voice"; onClicked: wireloom.voiceAction("toggle_join") }
                Button { text: wireloom.voiceMuted ? "🔇 Unmute" : "Mute"; onClicked: wireloom.voiceAction("toggle_mute") }
                Button { text: wireloom.screenSharing ? "■ Stop Share" : "Start Share"; onClicked: wireloom.screenShareAction("toggle_share", root.shareBitrateMbps, root.shareFps) }
                Button { text: "Watch (Viewer)"; onClicked: wireloom.screenShareAction("watch", root.shareBitrateMbps, root.shareFps) }
                Item { Layout.fillWidth: true }
                Label { text: wireloom.telemetrySummary; color: "#86efac"; font.pixelSize: 12 }
                Label { text: wireloom.actionBanner; color: "#fde047"; font.pixelSize: 12 }
            }
        }
    }
}
