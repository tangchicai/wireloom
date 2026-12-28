import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import WireLoom 1.0

ApplicationWindow {
    id: root
    visible: true
    width: 1340
    height: 860
    color: "#090d16"
    title: "WireLoom — Qt 6 QML"

    property string editingEventId: ""
    property string editingShortId: ""
    property string replyEventId: ""
    property string replySender: ""
    property string replyPreview: ""
    property string pendingImagePath: ""
    property int shareBitrateMbps: 50
    property int shareFps: 60
    property var expandedTimestamps: ({})
    property int unreadBelow: 0
    property bool needsChannelScrollRestore: true
    property string lastSavedChannel: "general"
    property bool pinnedToBottom: true
    property string highlightedEventId: ""
    property string pendingJumpEventId: ""
    property bool forzaMode: false
    property bool forzaControlsOpen: false

    Timer {
        id: highlightClearTimer
        interval: 2500
        repeat: false
        onTriggered: root.highlightedEventId = ""
    }

    function jumpToMessage(targetHex) {
        if (!targetHex || targetHex.length === 0) return
        var msgs = wireloom.messages
        for (var i = 0; i < msgs.length; i++) {
            if (msgs[i].eventIdHex === targetHex) {
                root.pinnedToBottom = false
                root.pendingJumpEventId = ""
                chatList.positionViewAtIndex(i, ListView.Center)
                root.highlightedEventId = targetHex
                highlightClearTimer.restart()
                return
            }
        }
        if (wireloom.hasMoreMessages) {
            root.pendingJumpEventId = targetHex
            wireloom.loadOlderMessages()
        }
    }

    onActiveChanged: {
        wireloom.setWindowReadState(root.active, root.pinnedToBottom)
    }

    function isTimestampExpanded(id) {
        return !!expandedTimestamps[id]
    }

    function toggleTimestamp(id) {
        var next = Object.assign({}, expandedTimestamps)
        next[id] = !next[id]
        expandedTimestamps = next
    }

    function saveCurrentChannelScroll() {
        var maxScroll = Math.max(0, chatList.contentHeight - chatList.height)
        var atBottom = maxScroll <= 2 || chatList.atYEnd || (chatList.contentY >= maxScroll - 16)
        var frac = maxScroll <= 2 ? 1.0 : Math.min(1.0, Math.max(0.0, chatList.contentY / maxScroll))
        wireloom.saveChannelScroll(root.lastSavedChannel, atBottom, frac)
    }

    function restoreScrollPosition() {
        var sc = wireloom.getChannelScroll(wireloom.activeChannel)
        var maxScroll = Math.max(0, chatList.contentHeight - chatList.height)
        if (sc.hasSaved && !sc.atBottom && maxScroll > 2) {
            root.pinnedToBottom = false
            chatList.contentY = sc.fraction * maxScroll
        } else {
            root.pinnedToBottom = true
            chatList.positionViewAtEnd()
            root.unreadBelow = 0
            wireloom.dismissChannelNotifications(wireloom.activeChannel)
        }
        wireloom.setWindowReadState(root.active, root.pinnedToBottom)
    }

    onClosing: {
        saveCurrentChannelScroll()
    }

    Connections {
        target: wireloom
        function onMessagesChanged() {
            if (root.pendingJumpEventId.length > 0) {
                var target = root.pendingJumpEventId
                var msgs = wireloom.messages
                for (var i = 0; i < msgs.length; i++) {
                    if (msgs[i].eventIdHex === target) {
                        root.pendingJumpEventId = ""
                        root.pinnedToBottom = false
                        Qt.callLater(function() {
                            chatList.positionViewAtIndex(i, ListView.Center)
                            root.highlightedEventId = target
                            highlightClearTimer.restart()
                        })
                        return
                    }
                }
                if (!wireloom.hasMoreMessages) {
                    root.pendingJumpEventId = ""
                }
            }
        }
        function onMessagesReset() {
            if (root.needsChannelScrollRestore) {
                root.needsChannelScrollRestore = false
                Qt.callLater(root.restoreScrollPosition)
            } else if (root.pinnedToBottom) {
                Qt.callLater(function() { chatList.positionViewAtEnd() })
            }
        }
        function onChatMessageArrived(isSelf) {
            if (root.pinnedToBottom || isSelf) {
                root.pinnedToBottom = true
                root.unreadBelow = 0
                if (root.active) wireloom.dismissChannelNotifications(wireloom.activeChannel)
                Qt.callLater(function() { chatList.positionViewAtEnd() })
            } else {
                root.unreadBelow = root.unreadBelow + 1
            }
        }
    }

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
                Button {
                    text: root.forzaMode ? "● Forza" : "Forza"
                    onClicked: {
                        root.forzaMode = !root.forzaMode
                        if (root.forzaMode) wireloom.forzaAction("get_state", 120)
                    }
                }
                Button { text: wireloom.tr.reconnect; onClicked: wireloom.reconnect() }
                Button { text: wireloom.tr.refresh; onClicked: wireloom.refreshAll(searchField.text, false) }
            }
        }

        // Main 3-Column Area
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8

            // Left: Channels + Peers + Cluster Invites (hidden in Forza Mode to maximize dashboard stage!)
            Rectangle {
                visible: !root.forzaMode
                Layout.preferredWidth: 280
                Layout.fillHeight: true
                radius: 6
                color: "#131720"
                border.color: "#283140"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 6

                    Label { text: wireloom.tr.channels; color: "#f1f5f9"; font.bold: true }
                    ListView {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 110
                        clip: true
                        spacing: 4
                        model: wireloom.channels
                        delegate: Rectangle {
                            width: ListView.view.width
                            implicitHeight: 30
                            radius: 7
                            readonly property bool isActiveCh: modelData.id === wireloom.activeChannel
                            color: isActiveCh ? "#142845" : (chMouse.containsMouse ? "#1a2436" : "#111827")
                            border.color: isActiveCh ? "#38bdf8" : "#1c2638"
                            border.width: 1
                            Label {
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.left: parent.left
                                anchors.leftMargin: 10
                                anchors.right: parent.right
                                anchors.rightMargin: 8
                                text: "# " + modelData.name
                                color: isActiveCh ? "#e0f2fe" : "#b8c5d6"
                                font.bold: isActiveCh
                                font.pixelSize: 13
                                elide: Text.ElideRight
                            }
                            MouseArea {
                                id: chMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    root.saveCurrentChannelScroll()
                                    root.lastSavedChannel = modelData.id
                                    root.editingEventId = ""
                                    root.unreadBelow = 0
                                    root.needsChannelScrollRestore = true
                                    wireloom.selectChannel(modelData.id)
                                }
                            }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        TextField {
                            id: newChannelField
                            Layout.fillWidth: true
                            placeholderText: wireloom.tr.newChannelPlaceholder
                            font.pixelSize: 12
                            onAccepted: {
                                root.saveCurrentChannelScroll()
                                root.needsChannelScrollRestore = true
                                wireloom.createChannel(text)
                                text = ""
                            }
                        }
                        Button {
                            text: "+"
                            onClicked: {
                                root.saveCurrentChannelScroll()
                                root.needsChannelScrollRestore = true
                                wireloom.createChannel(newChannelField.text)
                                newChannelField.text = ""
                            }
                        }
                    }

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }

                    RowLayout {
                        Layout.fillWidth: true
                        Label { text: wireloom.tr.peersHeader; color: "#f1f5f9"; font.bold: true; Layout.fillWidth: true }
                        Button { text: wireloom.tr.dial; onClicked: wireloom.reconnectPeers() }
                    }
                    ListView {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 6
                        model: wireloom.peers
                        delegate: Rectangle {
                            width: ListView.view.width
                            implicitHeight: peerCol.implicitHeight + 12
                            radius: 7
                            color: "#111a29"
                            border.color: modelData.online ? "#1f3649" : "#1c2536"
                            border.width: 1
                            ColumnLayout {
                                id: peerCol
                                anchors.fill: parent
                                anchors.margins: 6
                                spacing: 2
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 6
                                    Label { text: modelData.online ? "●" : "○"; color: modelData.online ? "#22c55e" : "#64748b" }
                                    Label { text: modelData.name; color: "#f8fafc"; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                                    Label { text: modelData.role; color: "#93c5fd"; font.pixelSize: 11 }
                                    Button {
                                        visible: !modelData.isSelf
                                        flat: true
                                        text: "✕"
                                        font.pixelSize: 10
                                        implicitWidth: 22
                                        implicitHeight: 20
                                        ToolTip.visible: hovered
                                        ToolTip.text: wireloom.tr.removePeer
                                        onClicked: wireloom.removePeer(modelData.nodeIdHex)
                                    }
                                }
                                Label { text: modelData.metrics; color: "#94a3b8"; font.pixelSize: 11 }
                                Label { text: modelData.endpoints; color: "#64748b"; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                            }
                        }
                    }

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }

                    RowLayout {
                        Layout.fillWidth: true
                        Button { Layout.fillWidth: true; text: wireloom.tr.initCluster; onClicked: wireloom.initCluster() }
                        Button { Layout.fillWidth: true; text: wireloom.tr.newInvite; onClicked: wireloom.createInvite() }
                    }
                    TextField {
                        Layout.fillWidth: true
                        readOnly: true
                        text: wireloom.lastInvite
                        placeholderText: wireloom.tr.inviteOutputPlaceholder
                        font.pixelSize: 11
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        TextField {
                            id: inviteField
                            Layout.fillWidth: true
                            placeholderText: wireloom.tr.invitePastePlaceholder
                            font.pixelSize: 11
                            onAccepted: {
                                wireloom.joinCluster(text)
                                text = ""
                            }
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.RightButton
                                onClicked: inviteMenu.popup()
                            }
                            Menu {
                                id: inviteMenu
                                MenuItem { text: wireloom.tr.menuCut; onTriggered: inviteField.cut() }
                                MenuItem { text: wireloom.tr.menuCopy; onTriggered: inviteField.copy() }
                                MenuItem { text: wireloom.tr.menuPaste; onTriggered: inviteField.paste() }
                                MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: inviteField.selectAll() }
                            }
                        }
                        Button {
                            text: wireloom.tr.join
                            onClicked: {
                                wireloom.joinCluster(inviteField.text)
                                inviteField.text = ""
                            }
                        }
                    }
                }
            }

            // Forza dynamic-VSync monitoring stage (Qt Scene Graph FrameAnimation — NEVER QTimer!)
            ColumnLayout {
                visible: root.forzaMode
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 6

                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 38
                    radius: 6
                    color: "#131720"
                    border.color: "#283140"
                    RowLayout {
                        anchors.fill: parent
                        anchors.margins: 6
                        spacing: 6
                        Label { text: forzaDash.carBadge; color: "#f1f5f9"; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                        Button { text: forzaDash.dualPkMode ? "Single" : "Dual PK"; onClicked: forzaDash.dualPkMode = !forzaDash.dualPkMode }
                        Label {
                            text: wireloom.forzaStreaming ? forzaDash.liveBadge : (wireloom.forzaUdpListening ? ("IDLE | UDP " + wireloom.forzaUdpPortsText) : forzaDash.liveBadge)
                            color: wireloom.forzaStreaming ? "#23e685" : "#94a3b8"
                            font.pixelSize: 11
                        }
                        Button { text: "Report"; onClicked: wireloom.forzaAction("send_report", 120) }
                        Button { text: "HUD"; onClicked: wireloom.launchForzaHud() }
                        Button { text: "Controls"; onClicked: root.forzaControlsOpen = !root.forzaControlsOpen }
                    }
                }

                RowLayout {
                    visible: root.forzaControlsOpen
                    spacing: 4
                    Button { text: wireloom.forzaUdpListening ? "Stop UDP" : "Listen UDP"; onClicked: wireloom.forzaAction(wireloom.forzaUdpListening ? "stop_udp" : "start_udp", 120) }
                    Button { text: (wireloom.forzaDemoActive && !wireloom.forzaDemoDual) ? "Stop Demo" : "Demo"; onClicked: wireloom.forzaAction((wireloom.forzaDemoActive && !wireloom.forzaDemoDual) ? "stop_demo" : "start_demo", 120) }
                    Button { text: (wireloom.forzaDemoActive && wireloom.forzaDemoDual) ? "Stop Demo" : "Demo PK"; onClicked: wireloom.forzaAction((wireloom.forzaDemoActive && wireloom.forzaDemoDual) ? "stop_demo" : "start_demo_dual", 120) }
                    Button { text: "60Hz"; onClicked: wireloom.forzaAction("start_demo", 60) }
                    Button { text: "120Hz"; onClicked: wireloom.forzaAction("start_demo", 120) }
                    Button { text: "144Hz"; onClicked: wireloom.forzaAction("start_demo", 144) }
                    Button { text: "240Hz"; onClicked: wireloom.forzaAction("start_demo", 240) }
                    Button {
                        text: wireloom.forzaGameProfile.toUpperCase()
                        onClicked: {
                            var order = ["auto", "fh6", "fh5", "fh4", "fm"]
                            var idx = order.indexOf(wireloom.forzaGameProfile.toLowerCase())
                            var next = order[(idx + 1) % order.length]
                            wireloom.forzaAction("set_options", 120, false, false, next)
                        }
                    }
                    Button { text: wireloom.forzaUseImperial ? "mph" : "km/h"; onClicked: wireloom.forzaAction("set_options", 120, true, !wireloom.forzaUseImperial) }
                    Button { text: wireloom.forzaRecording ? wireloom.tr.forzaCsvStop : wireloom.tr.forzaCsvRec; onClicked: wireloom.forzaAction("set_options", 120, false, false, "", true, !wireloom.forzaRecording) }
                    Button { text: "Reset"; onClicked: wireloom.forzaAction("reset_stats", 120) }
                }

                ForzaDashboardItem {
                    id: forzaDash
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    shmPath: wireloom.forzaShmPath
                }

                FrameAnimation {
                    running: root.forzaMode && wireloom.forzaStreaming
                    onTriggered: forzaDash.onVsyncFrame()
                }
            }

            // Center: Chat + Sticky Date + Selectable Markdown + Context Menus + Scroll FAB + Composer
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
                        Label { text: "#" + wireloom.activeChannel + " — " + wireloom.tr.chatHeaderSuffix; color: "#f1f5f9"; font.bold: true }
                        Item { Layout.fillWidth: true }
                        Button {
                            visible: wireloom.activeChannel !== "general"
                            text: wireloom.tr.deleteChannelBtn
                            onClicked: deleteChannelBar.visible = true
                        }
                        TextField {
                            id: searchField
                            Layout.preferredWidth: 195
                            placeholderText: wireloom.tr.searchPlaceholder
                            onAccepted: wireloom.refreshAll(text, false)
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.RightButton
                                onClicked: searchMenu.popup()
                            }
                            Menu {
                                id: searchMenu
                                MenuItem { text: wireloom.tr.menuCut; onTriggered: searchField.cut() }
                                MenuItem { text: wireloom.tr.menuCopy; onTriggered: searchField.copy() }
                                MenuItem { text: wireloom.tr.menuPaste; onTriggered: searchField.paste() }
                                MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: searchField.selectAll() }
                            }
                        }
                        Button { text: wireloom.tr.search; onClicked: wireloom.refreshAll(searchField.text, false) }
                    }

                    RowLayout {
                        id: deleteChannelBar
                        Layout.fillWidth: true
                        visible: false
                        Label { text: wireloom.tr.deleteChannelPrefix + " #" + wireloom.activeChannel + "?"; color: "#fbbf24"; font.pixelSize: 12; Layout.fillWidth: true }
                        Button {
                            text: wireloom.tr.keepMessagesGeneral
                            onClicked: {
                                deleteChannelBar.visible = false
                                root.lastSavedChannel = "general"
                                root.needsChannelScrollRestore = true
                                wireloom.deleteChannel(wireloom.activeChannel, true)
                            }
                        }
                        Button {
                            text: wireloom.tr.deleteMessages
                            onClicked: {
                                deleteChannelBar.visible = false
                                root.lastSavedChannel = "general"
                                root.needsChannelScrollRestore = true
                                wireloom.deleteChannel(wireloom.activeChannel, false)
                            }
                        }
                        Button { text: wireloom.tr.cancel; onClicked: deleteChannelBar.visible = false }
                    }

                    // Chat Viewport Wrapper for Top-Center Sticky Date Pill + Bottom-Right Unread Jump FAB
                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        ListView {
                            id: chatList
                            anchors.fill: parent
                            clip: true
                            spacing: 10
                            model: wireloom.messages
                            ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                            header: Item {
                                width: chatList.width
                                height: wireloom.hasMoreMessages ? 36 : 0
                                visible: wireloom.hasMoreMessages
                                Button {
                                    anchors.centerIn: parent
                                    text: "↑ " + wireloom.tr.loadOlderMessages
                                    font.pixelSize: 11
                                    onClicked: wireloom.loadOlderMessages()
                                }
                            }

                            onContentYChanged: {
                                if (moving || flicking) {
                                    var maxS = Math.max(0, contentHeight - height)
                                    root.pinnedToBottom = (maxS <= 2 || atYEnd || contentY >= maxS - 18)
                                    wireloom.setWindowReadState(root.active, root.pinnedToBottom)
                                }
                            }
                            onMovementEnded: {
                                var maxS = Math.max(0, contentHeight - height)
                                root.pinnedToBottom = (maxS <= 2 || atYEnd || contentY >= maxS - 18)
                                wireloom.setWindowReadState(root.active, root.pinnedToBottom)
                            }
                            onHeightChanged: {
                                if (root.pinnedToBottom) {
                                    Qt.callLater(function() { chatList.positionViewAtEnd() })
                                }
                            }
                            onContentHeightChanged: {
                                if (root.pinnedToBottom) {
                                    Qt.callLater(function() { chatList.positionViewAtEnd() })
                                }
                            }
                            onAtYEndChanged: {
                                if (atYEnd) {
                                    root.unreadBelow = 0
                                    root.pinnedToBottom = true
                                    if (root.active) wireloom.dismissChannelNotifications(wireloom.activeChannel)
                                }
                            }

                            readonly property string topVisibleDate: {
                                if (atYEnd || count === 0) return ""
                                var idx = indexAt(12, contentY + 10)
                                if (idx < 0) idx = 0
                                if (idx >= wireloom.messages.length) idx = wireloom.messages.length - 1
                                return wireloom.messages[idx].dateLabel || ""
                            }

                            delegate: Rectangle {
                                id: msgCard
                                width: ListView.view.width - 12
                                implicitHeight: msgDelegate.implicitHeight + 18
                                radius: 10
                                readonly property bool isHighlighted: root.highlightedEventId.length > 0 && modelData.eventIdHex === root.highlightedEventId
                                color: isHighlighted ? "#163459" : (modelData.canMutate ? "#0f213a" : "#121a29")
                                border.color: isHighlighted ? "#38bdf8" : (modelData.canMutate ? "#1e3d66" : "#1e2b3f")
                                border.width: isHighlighted ? 2 : 1

                                ColumnLayout {
                                    id: msgDelegate
                                    anchors.fill: parent
                                    anchors.leftMargin: 12
                                    anchors.rightMargin: 12
                                    anchors.topMargin: 9
                                    anchors.bottomMargin: 9
                                    spacing: 4

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 7
                                    Rectangle {
                                        width: 22
                                        height: 22
                                        radius: 11
                                        color: modelData.canMutate ? "#0369a1" : "#243247"
                                        Label {
                                            anchors.centerIn: parent
                                            text: modelData.sender && modelData.sender.length > 0 ? modelData.sender.trim().charAt(0).toUpperCase() : "?"
                                            color: "#f0f9ff"
                                            font.pixelSize: 11
                                            font.bold: true
                                        }
                                    }
                                    Label { text: modelData.sender; color: modelData.canMutate ? "#7dd3fc" : "#60a5fa"; font.bold: true }
                                    Label {
                                        text: root.isTimestampExpanded(modelData.eventIdHex) ? modelData.fullTime : modelData.shortTime
                                        color: "#94a3b8"
                                        font.pixelSize: 11
                                        MouseArea {
                                            anchors.fill: parent
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: root.toggleTimestamp(modelData.eventIdHex)
                                        }
                                    }
                                    Label { text: modelData.tag; color: "#fbbf24"; font.pixelSize: 11 }
                                    Item { Layout.fillWidth: true }
                                    Button {
                                        visible: !modelData.isDeleted
                                        flat: true
                                        text: wireloom.tr.reply
                                        font.pixelSize: 11
                                        onClicked: {
                                            root.editingEventId = ""
                                            root.replyEventId = modelData.eventIdHex
                                            root.replySender = modelData.sender
                                            root.replyPreview = modelData.body.length > 0 ? modelData.body.replace(/\n/g, " ").slice(0, 60) : ("[Image] " + modelData.attachmentFilename)
                                        }
                                    }
                                    Button {
                                        visible: modelData.firstCode && modelData.firstCode.length > 0
                                        flat: true
                                        text: wireloom.tr.menuCopyCode
                                        font.pixelSize: 11
                                        onClicked: wireloom.copyToClipboard(modelData.firstCode, true)
                                    }
                                    Button {
                                        visible: modelData.canMutate
                                        flat: true
                                        text: wireloom.tr.edit
                                        font.pixelSize: 11
                                        onClicked: {
                                            root.editingEventId = modelData.eventIdHex
                                            root.editingShortId = modelData.shortId
                                            composer.text = modelData.body
                                        }
                                    }
                                    Button {
                                        visible: modelData.canMutate
                                        flat: true
                                        text: wireloom.tr.delete
                                        font.pixelSize: 11
                                        onClicked: wireloom.deleteMessage(modelData.eventIdHex)
                                    }
                                }

                                Rectangle {
                                    visible: !modelData.isDeleted && modelData.replyToPreview && modelData.replyToPreview.length > 0
                                    Layout.fillWidth: true
                                    implicitHeight: replyQText.implicitHeight + 8
                                    radius: 4
                                    color: replyQMouse.containsMouse ? "#1b3050" : "#132035"
                                    border.color: "#38bdf8"
                                    border.width: 1
                                    Label {
                                        id: replyQText
                                        anchors.fill: parent
                                        anchors.margins: 4
                                        text: "↩ " + modelData.replyToSender + ": " + modelData.replyToPreview
                                        color: "#93c5fd"
                                        font.pixelSize: 11
                                        elide: Text.ElideRight
                                    }
                                    MouseArea {
                                        id: replyQMouse
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: modelData.replyToEventIdHex && modelData.replyToEventIdHex.length > 0 ? Qt.PointingHandCursor : Qt.ArrowCursor
                                        onClicked: root.jumpToMessage(modelData.replyToEventIdHex)
                                    }
                                }

                                Item {
                                    visible: !modelData.isDeleted && modelData.isImage && modelData.attachmentReady && modelData.attachmentLocalPath.length > 0
                                    Layout.preferredWidth: 320
                                    Layout.preferredHeight: 220
                                    Image {
                                        anchors.fill: parent
                                        source: modelData.attachmentLocalPath.length > 0 ? ("file://" + modelData.attachmentLocalPath) : ""
                                        fillMode: Image.PreserveAspectFit
                                        asynchronous: true
                                        cache: true
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: wireloom.openLocalFile(modelData.attachmentLocalPath)
                                    }
                                }

                                RowLayout {
                                    visible: !modelData.isDeleted && modelData.isImage && !modelData.attachmentReady && modelData.attachmentFileIdHex.length > 0
                                    Label { text: "🖼 " + modelData.attachmentFilename + " (" + wireloom.tr.imageLoading + ")"; color: "#94a3b8"; font.pixelSize: 11 }
                                    Button {
                                        text: wireloom.tr.fetch
                                        font.pixelSize: 10
                                        onClicked: wireloom.fetchFile(modelData.attachmentFileIdHex, modelData.attachmentFilename)
                                    }
                                }

                                TextEdit {
                                    id: msgBodyEdit
                                    visible: modelData.body.length > 0 || modelData.isDeleted
                                    Layout.fillWidth: true
                                    readOnly: true
                                    selectByMouse: true
                                    textFormat: TextEdit.RichText
                                    text: modelData.htmlBody
                                    color: "#e2e8f0"
                                    selectionColor: "#38bdf8"
                                    selectedTextColor: "#0b0f17"
                                    font.pixelSize: 14
                                    wrapMode: TextEdit.Wrap
                                    onLinkActivated: (link) => wireloom.openUrl(link)
                                    HoverHandler {
                                        cursorShape: msgBodyEdit.hoveredLink.length > 0 ? Qt.PointingHandCursor : Qt.IBeamCursor
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.RightButton
                                        onClicked: msgMenu.popup()
                                    }
                                    Menu {
                                        id: msgMenu
                                        MenuItem {
                                            text: wireloom.tr.menuCopy
                                            enabled: msgBodyEdit.selectedText.length > 0
                                            onTriggered: msgBodyEdit.copy()
                                        }
                                        MenuItem {
                                            text: wireloom.tr.menuCopyMessage
                                            onTriggered: wireloom.copyToClipboard(modelData.body, false)
                                        }
                                        MenuItem {
                                            text: wireloom.tr.menuCopyCode
                                            visible: modelData.firstCode && modelData.firstCode.length > 0
                                            height: visible ? implicitHeight : 0
                                            onTriggered: wireloom.copyToClipboard(modelData.firstCode, true)
                                        }
                                        MenuItem {
                                            text: wireloom.tr.menuSelectAll
                                            onTriggered: msgBodyEdit.selectAll()
                                        }
                                        MenuItem {
                                            text: wireloom.tr.menuToggleTimestamp
                                            onTriggered: root.toggleTimestamp(modelData.eventIdHex)
                                        }
                                        MenuItem {
                                            text: wireloom.tr.edit
                                            visible: modelData.canMutate
                                            height: visible ? implicitHeight : 0
                                            onTriggered: {
                                                root.editingEventId = modelData.eventIdHex
                                                root.editingShortId = modelData.shortId
                                                composer.text = modelData.body
                                            }
                                        }
                                        MenuItem {
                                            text: wireloom.tr.delete
                                            visible: modelData.canMutate
                                            height: visible ? implicitHeight : 0
                                            onTriggered: wireloom.deleteMessage(modelData.eventIdHex)
                                        }
                                    }
                                }
                                }
                            }
                        }

                        // Top-center sticky floating date pill when scrolling upward
                        Rectangle {
                            anchors.top: parent.top
                            anchors.topMargin: 8
                            anchors.horizontalCenter: parent.horizontalCenter
                            visible: chatList.topVisibleDate.length > 0
                            radius: 14
                            color: "#e6131d2f"
                            border.color: "#334155"
                            border.width: 1
                            implicitWidth: stickyDateText.implicitWidth + 24
                            implicitHeight: stickyDateText.implicitHeight + 8

                            Label {
                                id: stickyDateText
                                anchors.centerIn: parent
                                text: chatList.topVisibleDate
                                color: "#e2e8f0"
                                font.pixelSize: 12
                                font.bold: true
                            }
                        }

                        // Bottom-right Telegram-style Jump-to-Bottom Arrow Button with Unread Counter
                        Button {
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            anchors.margins: 14
                            visible: !chatList.atYEnd && chatList.contentHeight > chatList.height + 4
                            text: root.unreadBelow > 0 ? ("↓ " + root.unreadBelow) : "↓"
                            palette.button: root.unreadBelow > 0 ? "#2563eb" : "#334155"
                            palette.buttonText: "#ffffff"
                            onClicked: {
                                root.unreadBelow = 0
                                root.pinnedToBottom = true
                                chatList.positionViewAtEnd()
                                wireloom.dismissChannelNotifications(wireloom.activeChannel)
                                wireloom.setWindowReadState(root.active, true)
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: root.editingEventId.length > 0
                        Label { text: wireloom.tr.editingPrefix + " " + root.editingShortId; color: "#fbbf24"; font.pixelSize: 12; Layout.fillWidth: true }
                        Button {
                            text: wireloom.tr.cancelEdit
                            onClicked: {
                                root.editingEventId = ""
                                composer.text = ""
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: root.replyEventId.length > 0
                        Label { text: "↩ " + wireloom.tr.replyingTo + " " + root.replySender + ": " + root.replyPreview; color: "#38bdf8"; font.pixelSize: 12; Layout.fillWidth: true; elide: Text.ElideRight }
                        Button {
                            text: wireloom.tr.cancelReply
                            onClicked: {
                                root.replyEventId = ""
                                root.replySender = ""
                                root.replyPreview = ""
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: root.pendingImagePath.length > 0
                        Label { text: "🖼 " + wireloom.tr.imageAttachedPrefix + ": " + root.pendingImagePath; color: "#86efac"; font.pixelSize: 12; Layout.fillWidth: true; elide: Text.ElideMiddle }
                        Button { text: "✕"; onClicked: root.pendingImagePath = "" }
                    }

                    FileDialog {
                        id: imagePickerDialog
                        title: wireloom.tr.sendImage
                        nameFilters: ["Image files (*.png *.jpg *.jpeg *.webp *.gif *.bmp)"]
                        onAccepted: {
                            root.pendingImagePath = selectedFile.toString()
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 68
                        Layout.maximumHeight: 110
                        spacing: 6
                        Button {
                            text: "+"
                            font.pixelSize: 18
                            font.bold: true
                            Layout.preferredWidth: 40
                            Layout.fillHeight: true
                            ToolTip.visible: hovered
                            ToolTip.text: wireloom.tr.pasteImageHint
                            onClicked: imagePickerDialog.open()
                        }
                        ScrollView {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            TextArea {
                                id: composer
                                wrapMode: TextEdit.Wrap
                                placeholderText: wireloom.tr.composerPlaceholder
                                MouseArea {
                                    anchors.fill: parent
                                    acceptedButtons: Qt.RightButton
                                    onClicked: composerMenu.popup()
                                }
                                Menu {
                                    id: composerMenu
                                    MenuItem { text: wireloom.tr.menuUndo; enabled: composer.canUndo; onTriggered: composer.undo() }
                                    MenuItem { text: wireloom.tr.menuRedo; enabled: composer.canRedo; onTriggered: composer.redo() }
                                    MenuSeparator {}
                                    MenuItem { text: wireloom.tr.menuCut; onTriggered: composer.cut() }
                                    MenuItem { text: wireloom.tr.menuCopy; onTriggered: composer.copy() }
                                    MenuItem {
                                        text: wireloom.tr.menuPaste
                                        onTriggered: {
                                            var pasted = wireloom.pasteImageFromClipboard()
                                            if (pasted.length > 0) {
                                                root.pendingImagePath = pasted
                                            } else {
                                                composer.paste()
                                            }
                                        }
                                    }
                                    MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: composer.selectAll() }
                                }
                                Keys.onPressed: (event) => {
                                    if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_V) {
                                        var pasted = wireloom.pasteImageFromClipboard()
                                        if (pasted.length > 0) {
                                            root.pendingImagePath = pasted
                                            event.accepted = true
                                        }
                                    }
                                }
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
                                        wireloom.sendMessage(composer.text, root.replyEventId, root.pendingImagePath)
                                        root.replyEventId = ""
                                        root.replySender = ""
                                        root.replyPreview = ""
                                        root.pendingImagePath = ""
                                    }
                                    composer.text = ""
                                }
                            }
                        }
                        Button {
                            text: root.editingEventId.length > 0 ? wireloom.tr.save : wireloom.tr.send
                            Layout.preferredWidth: 80
                            Layout.fillHeight: true
                            onClicked: {
                                if (root.editingEventId.length > 0) {
                                    wireloom.editMessage(root.editingEventId, composer.text)
                                    root.editingEventId = ""
                                } else {
                                    wireloom.sendMessage(composer.text, root.replyEventId, root.pendingImagePath)
                                    root.replyEventId = ""
                                    root.replySender = ""
                                    root.replyPreview = ""
                                    root.pendingImagePath = ""
                                }
                                composer.text = ""
                            }
                        }
                    }
                }
            }

            // Right: 4-Tab Utility Panel (Files / Media / Network / Settings)
            Rectangle {
                visible: !root.forzaMode
                Layout.preferredWidth: 355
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
                        TabButton { text: wireloom.tr.tabFiles }
                        TabButton { text: wireloom.tr.tabMedia }
                        TabButton {
                            text: wireloom.tr.tabNetwork
                            onClicked: wireloom.refreshAll(searchField.text, true)
                        }
                        TabButton { text: wireloom.tr.tabSettings }
                    }

                    StackLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        currentIndex: rightTabs.currentIndex

                        // Tab 0: Files
                        ColumnLayout {
                            spacing: 6
                            Label { text: wireloom.tr.filesHeader; color: "#f1f5f9"; font.bold: true }
                            RowLayout {
                                Layout.fillWidth: true
                                TextField {
                                    id: uploadField
                                    Layout.fillWidth: true
                                    placeholderText: wireloom.tr.uploadPlaceholder
                                    font.pixelSize: 12
                                    onAccepted: {
                                        wireloom.putFile(text)
                                        text = ""
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.RightButton
                                        onClicked: uploadMenu.popup()
                                    }
                                    Menu {
                                        id: uploadMenu
                                        MenuItem { text: wireloom.tr.menuCut; onTriggered: uploadField.cut() }
                                        MenuItem { text: wireloom.tr.menuCopy; onTriggered: uploadField.copy() }
                                        MenuItem { text: wireloom.tr.menuPaste; onTriggered: uploadField.paste() }
                                        MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: uploadField.selectAll() }
                                    }
                                }
                                Button {
                                    text: wireloom.tr.upload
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
                                            text: wireloom.tr.fetch
                                            font.pixelSize: 11
                                            onClicked: wireloom.fetchFile(modelData.fileIdHex, modelData.filename)
                                        }
                                        Button {
                                            text: wireloom.tr.deleteFile
                                            font.pixelSize: 11
                                            onClicked: wireloom.deleteFile(modelData.fileIdHex)
                                        }
                                    }
                                    Label { text: modelData.meta; color: "#94a3b8"; font.pixelSize: 11 }
                                }
                            }
                        }

                        // Tab 1: Media
                        Flickable {
                            clip: true
                            contentHeight: mediaCol.implicitHeight
                            contentWidth: width
                            ColumnLayout {
                                id: mediaCol
                                width: parent.width
                                spacing: 7
                                Label { text: wireloom.tr.voiceHeader; color: "#f1f5f9"; font.bold: true }
                                Label {
                                    color: "#86efac"
                                    font.pixelSize: 12
                                    text: wireloom.tr.voiceStatePrefix + ": " + (wireloom.voiceActive ? wireloom.tr.voiceInRoom : wireloom.tr.voiceOff)
                                          + " | " + wireloom.tr.micPrefix + ": " + (wireloom.voiceMuted ? wireloom.tr.micMuted : wireloom.tr.micLive)
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Button { Layout.fillWidth: true; text: wireloom.voiceActive ? wireloom.tr.leaveVoice : wireloom.tr.joinVoice; onClicked: wireloom.voiceAction("toggle_join") }
                                    Button { Layout.fillWidth: true; text: wireloom.voiceMuted ? wireloom.tr.unmute : wireloom.tr.mute; onClicked: wireloom.voiceAction("toggle_mute") }
                                    Button { Layout.fillWidth: true; text: wireloom.voiceDeafened ? wireloom.tr.undeafen : wireloom.tr.deafen; onClicked: wireloom.voiceAction("toggle_deafen") }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Label { text: wireloom.tr.masterVolume + ": " + Math.round(wireloom.voiceMasterVolume * 100) + "%"; color: "#cbd5e1"; font.pixelSize: 11; Layout.fillWidth: true }
                                    Button { text: "-"; implicitWidth: 28; onClicked: wireloom.setVoiceMasterVolume(wireloom.voiceMasterVolume - 0.1) }
                                    Button { text: "+"; implicitWidth: 28; onClicked: wireloom.setVoiceMasterVolume(wireloom.voiceMasterVolume + 0.1) }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Label { text: wireloom.tr.vadThreshold + ": " + Math.round(wireloom.voiceVadThresholdDb) + " dB"; color: "#cbd5e1"; font.pixelSize: 11; Layout.fillWidth: true }
                                    Button { text: "-"; implicitWidth: 28; onClicked: wireloom.setVoiceVadThreshold(wireloom.voiceVadThresholdDb - 5) }
                                    Button { text: "+"; implicitWidth: 28; onClicked: wireloom.setVoiceVadThreshold(wireloom.voiceVadThresholdDb + 5) }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Button { Layout.fillWidth: true; text: (wireloom.voicePttMode ? "● " : "") + wireloom.tr.pttMode; onClicked: wireloom.voiceAction("set_ptt_mode") }
                                    Button {
                                        Layout.fillWidth: true
                                        enabled: wireloom.voicePttMode
                                        text: (wireloom.voicePttPressed ? "● " : "") + wireloom.tr.pttHold
                                        onPressed: wireloom.setVoicePttPressed(true)
                                        onReleased: wireloom.setVoicePttPressed(false)
                                    }
                                }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Repeater {
                                        model: [
                                            { code: "voip_32k", lbl: "32k" },
                                            { code: "voip_64k", lbl: "64k" },
                                            { code: "music_128k", lbl: "128k" },
                                            { code: "music_256k", lbl: "256k" },
                                            { code: "studio_510k", lbl: "510k" },
                                            { code: "pcm_16", lbl: "PCM16" },
                                            { code: "pcm_24", lbl: "PCM24" }
                                        ]
                                        Button {
                                            text: wireloom.voiceQualityPreset === modelData.code ? ("[" + modelData.lbl + "]") : modelData.lbl
                                            font.pixelSize: 11
                                            onClicked: wireloom.setVoiceQuality(modelData.code)
                                        }
                                    }
                                }
                                Label { text: wireloom.tr.peerMixHeader; color: "#94a3b8"; font.pixelSize: 11 }
                                Repeater {
                                    model: wireloom.peerMixes
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 3
                                        Label { text: modelData.name; color: "#e2e8f0"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideRight }
                                        Button { text: "-"; implicitWidth: 24; onClicked: wireloom.setPeerMix(modelData.nodeIdHex, modelData.volume - 0.1, modelData.muted) }
                                        Label { text: Math.round(modelData.volume * 100) + "%"; color: "#cbd5e1"; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; Layout.preferredWidth: 34 }
                                        Button { text: "+"; implicitWidth: 24; onClicked: wireloom.setPeerMix(modelData.nodeIdHex, modelData.volume + 0.1, modelData.muted) }
                                        Button { text: modelData.muted ? "🔇" : "🔊"; implicitWidth: 30; onClicked: wireloom.setPeerMix(modelData.nodeIdHex, modelData.volume, !modelData.muted) }
                                    }
                                }
                                Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                Label { text: wireloom.tr.screenHeader; color: "#f1f5f9"; font.bold: true }
                                Label { text: wireloom.screenInfo; color: "#a5f3fc"; font.pixelSize: 12 }
                                RowLayout {
                                    spacing: 4
                                    Label { text: wireloom.tr.bitrateLabel; color: "#cbd5e1"; font.pixelSize: 12 }
                                    Button { text: root.shareBitrateMbps === 10 ? "[10M]" : "10M"; onClicked: root.shareBitrateMbps = 10 }
                                    Button { text: root.shareBitrateMbps === 25 ? "[25M]" : "25M"; onClicked: root.shareBitrateMbps = 25 }
                                    Button { text: root.shareBitrateMbps === 50 ? "[50M]" : "50M"; onClicked: root.shareBitrateMbps = 50 }
                                    Button { text: root.shareBitrateMbps === 80 ? "[80M]" : "80M"; onClicked: root.shareBitrateMbps = 80 }
                                }
                                RowLayout {
                                    spacing: 6
                                    Label { text: wireloom.tr.fpsLabel; color: "#cbd5e1"; font.pixelSize: 12 }
                                    Button { text: root.shareFps === 60 ? "[60fps]" : "60fps"; onClicked: root.shareFps = 60 }
                                    Button { text: root.shareFps === 120 ? "[120fps]" : "120fps"; onClicked: root.shareFps = 120 }
                                }
                                Button {
                                    Layout.fillWidth: true
                                    text: wireloom.screenSharing ? wireloom.tr.stopScreenShare : wireloom.tr.startScreenShare
                                    onClicked: wireloom.screenShareAction("toggle_share", root.shareBitrateMbps, root.shareFps)
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Button { Layout.fillWidth: true; text: wireloom.tr.watchViewer; onClicked: wireloom.screenShareAction("watch", root.shareBitrateMbps, root.shareFps) }
                                    Button { Layout.fillWidth: true; text: wireloom.tr.requestPli; onClicked: wireloom.screenShareAction("pli", root.shareBitrateMbps, root.shareFps) }
                                }
                            }
                        }

                        // Tab 2: Network
                        ColumnLayout {
                            spacing: 6
                            Label { text: wireloom.tr.networkHeader; color: "#f1f5f9"; font.bold: true }
                            RowLayout {
                                Layout.fillWidth: true
                                Button { Layout.fillWidth: true; text: wireloom.tr.refresh; onClicked: wireloom.refreshAll(searchField.text, true) }
                                Button { Layout.fillWidth: true; text: wireloom.tr.autoBind; onClicked: wireloom.selectBindAdapter("") }
                                Button { Layout.fillWidth: true; text: wireloom.tr.dial; onClicked: wireloom.reconnectPeers() }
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
                                            text: wireloom.tr.bind
                                            implicitHeight: 24
                                            onClicked: wireloom.selectBindAdapter(modelData.ipv4)
                                        }
                                    }
                                }
                            }
                        }

                        // Tab 3: Settings (Display Name + Language Switcher + Route Diagnostics)
                        ColumnLayout {
                            spacing: 8
                            Label { text: wireloom.tr.settingsHeader; color: "#f1f5f9"; font.bold: true }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label { text: wireloom.tr.displayNameLabel + ": " + wireloom.localDisplayName; color: "#cbd5e1"; font.pixelSize: 12 }
                            RowLayout {
                                Layout.fillWidth: true
                                TextField {
                                    id: displayNameField
                                    Layout.fillWidth: true
                                    placeholderText: wireloom.tr.displayNamePlaceholder
                                    text: wireloom.localDisplayName
                                    font.pixelSize: 12
                                    onAccepted: wireloom.setDisplayName(text)
                                }
                                Button {
                                    text: wireloom.tr.saveDisplayName
                                    onClicked: wireloom.setDisplayName(displayNameField.text)
                                }
                            }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label { text: wireloom.tr.languageLabel; color: "#cbd5e1"; font.pixelSize: 12 }
                            Button {
                                Layout.fillWidth: true
                                text: (wireloom.languagePref === "auto" ? "● " : "  ") + wireloom.tr.langAuto
                                onClicked: wireloom.languagePref = "auto"
                            }
                            Button {
                                Layout.fillWidth: true
                                text: (wireloom.languagePref === "en-US" ? "● " : "  ") + wireloom.tr.langEnUs
                                onClicked: wireloom.languagePref = "en-US"
                            }
                            Button {
                                Layout.fillWidth: true
                                text: (wireloom.languagePref === "zh-Hans" ? "● " : "  ") + wireloom.tr.langZhHans
                                onClicked: wireloom.languagePref = "zh-Hans"
                            }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label { text: wireloom.tr.versionHeader; color: "#38bdf8"; font.bold: true; font.pixelSize: 12 }
                            Label { text: wireloom.tr.guiVersionLabel + ": " + wireloom.guiVersionText; color: "#e2e8f0"; font.pixelSize: 11 }
                            Label { text: wireloom.tr.coreVersionLabel + ": " + wireloom.coreVersionText; color: "#86efac"; font.pixelSize: 11 }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label {
                                text: "Route Health & sing-box Bypass"
                                color: wireloom.routeHasHijack ? "#f87171" : "#86efac"
                                font.bold: true
                            }
                            Button {
                                Layout.fillWidth: true
                                text: "Diagnose Routes"
                                onClicked: wireloom.diagnoseRoutes()
                            }
                            Label {
                                visible: wireloom.routeDiagSummary.length > 0
                                text: wireloom.routeDiagSummary
                                color: "#cbd5e1"
                                font.pixelSize: 10
                                wrapMode: Text.Wrap
                                Layout.fillWidth: true
                            }
                            Button {
                                visible: wireloom.routeDiagJson.length > 0
                                text: "Copy sing-box Snippet"
                                onClicked: wireloom.copyToClipboard(wireloom.routeDiagJson, false)
                            }
                            Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                            Label { text: wireloom.tr.settingsNotificationsNote; color: "#94a3b8"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                            Label { text: wireloom.tr.settingsShortcutsNote; color: "#94a3b8"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                            Item { Layout.fillHeight: true }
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
                Button { text: wireloom.voiceActive ? ("● " + wireloom.tr.leaveVoice) : wireloom.tr.joinVoice; onClicked: wireloom.voiceAction("toggle_join") }
                Button { text: wireloom.voiceMuted ? ("🔇 " + wireloom.tr.unmute) : wireloom.tr.mute; onClicked: wireloom.voiceAction("toggle_mute") }
                Button { text: wireloom.screenSharing ? ("■ " + wireloom.tr.stopShareShort) : wireloom.tr.startShareShort; onClicked: wireloom.screenShareAction("toggle_share", root.shareBitrateMbps, root.shareFps) }
                Button { text: wireloom.tr.watchViewer; onClicked: wireloom.screenShareAction("watch", root.shareBitrateMbps, root.shareFps) }
                Item { Layout.fillWidth: true }
                Label { text: wireloom.telemetrySummary; color: "#86efac"; font.pixelSize: 12 }
                Label { text: wireloom.actionBanner; color: "#fde047"; font.pixelSize: 12 }
            }
        }
    }
}
