import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import WireLoom 1.0

ApplicationWindow {
    id: root
    visible: true
    width: 1360
    height: 880
    minimumWidth: 980
    minimumHeight: 640
    flags: Qt.Window | Qt.FramelessWindowHint
    color: "#090d16"
    title: "WireLoom — Qt 6 QML"

    // 0: Chat, 1: Forza, 2: Files, 3: Settings
    property int activeWorkspace: 0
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
    property bool composerExpanded: false

    // Modal state for text prompts and 6 danger confirmations
    property string promptKind: ""
    property string promptTitle: ""
    property string promptPlaceholder: ""
    property string promptExtra: ""
    property string dangerKind: ""
    property string dangerText: ""
    property string dangerPayload: ""
    property var adapterOverrideTarget: ""
    property var forzaDriverList: []

    function switchWorkspace(ws) {
        if (root.activeWorkspace === ws) return
        if (root.activeWorkspace === 1 && ws !== 1) {
            forzaDash.resetRates()
        }
        root.activeWorkspace = ws
        reparentChatWorkspace()
        if (ws === 1) {
            wireloom.forzaAction("get_state", wireloom.forzaDemoHz)
        } else if (ws === 2) {
            wireloom.refreshFiles()
        } else if (ws === 3) {
            wireloom.refreshAdapters(true)
        }
    }

    function reparentChatWorkspace() {
        var target = (root.activeWorkspace === 1) ? forzaChatHost : dailyChatHost
        if (chatWorkspace.parent !== target) {
            chatWorkspace.parent = target
            chatWorkspace.anchors.fill = target
        }
    }

    function persistSplitSizes() {
        if (!wireloom.leftPaneCollapsed && leftPane.width >= 150) {
            wireloom.leftPaneWidth = leftPane.width
        }
        if (!wireloom.rightPaneCollapsed && rightInspector.width >= 280) {
            wireloom.rightPaneWidth = rightInspector.width
        }
        if (forzaSplit.width > 600 && forzaStageHost.width > 200) {
            wireloom.forzaSplitRatio = forzaStageHost.width / forzaSplit.width
        }
        wireloom.saveLayoutState()
    }

    function openPrompt(kind, title, placeholder, initialVal, extra) {
        root.promptKind = kind
        root.promptTitle = title
        root.promptPlaceholder = placeholder
        root.promptExtra = extra || ""
        promptInput.text = initialVal || ""
        promptDialog.open()
        promptInput.forceActiveFocus()
    }

    function openDanger(kind, text, payload) {
        root.dangerKind = kind
        root.dangerText = text
        root.dangerPayload = payload || ""
        dangerDialog.open()
    }

    function submitComposer() {
        if (composer.preeditText && composer.preeditText.length > 0) return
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
        root.composerExpanded = false
    }

    Component.onCompleted: reparentChatWorkspace()

    Shortcut { sequence: "Ctrl+1"; onActivated: root.switchWorkspace(0) }
    Shortcut { sequence: "Ctrl+2"; onActivated: root.switchWorkspace(1) }
    Shortcut { sequence: "Ctrl+3"; onActivated: root.switchWorkspace(2) }
    Shortcut { sequence: "Ctrl+,"; onActivated: root.switchWorkspace(3) }
    Shortcut { sequence: "Ctrl+B"; onActivated: wireloom.leftPaneCollapsed = !wireloom.leftPaneCollapsed }
    Shortcut { sequence: "Ctrl+Shift+B"; onActivated: wireloom.rightPaneCollapsed = !wireloom.rightPaneCollapsed }
    Shortcut { sequence: "F5"; onActivated: wireloom.refreshAll(searchField.text, false) }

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

    onActiveChanged: wireloom.setWindowReadState(root.active, root.pinnedToBottom)

    function isTimestampExpanded(id) { return !!expandedTimestamps[id] }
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
        persistSplitSizes()
    }

    Connections {
        target: wireloom
        function onForzaStreamingChanged() {
            if (!wireloom.forzaStreaming) forzaDash.resetRates()
        }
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
                if (!wireloom.hasMoreMessages) root.pendingJumpEventId = ""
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

    FileDialog {
        id: imagePickerDialog
        title: wireloom.tr.pickFile
        nameFilters: ["All Files (*)", "Images (*.png *.jpg *.jpeg *.webp *.gif *.bmp *.jxl *.heic *.heif *.avif)"]
        onAccepted: root.pendingImagePath = selectedFile.toString()
    }

    FileDialog {
        id: anyFilePickerDialog
        title: wireloom.tr.pickFile
        onAccepted: {
            uploadField.text = selectedFile.toString()
        }
    }

    // Generic text prompt dialog (neutral dark Cancel + theme-accent Create/Confirm, Enter/Esc)
    Dialog {
        id: promptDialog
        modal: true
        anchors.centerIn: parent
        width: 420
        title: root.promptTitle
        closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
        onAccepted: {
            var v = promptInput.text.trim()
            if (root.promptKind === "create_channel" && v.length > 0) {
                root.saveCurrentChannelScroll()
                root.needsChannelScrollRestore = true
                wireloom.createChannel(v)
            } else if (root.promptKind === "join_cluster" && v.length > 0) {
                wireloom.joinCluster(v)
            } else if (root.promptKind === "add_peer" && v.length > 0) {
                wireloom.addPeer(v)
            } else if (root.promptKind === "update_endpoints") {
                wireloom.updateLocalEndpoints(v)
            } else if (root.promptKind === "forza_car" && v.length > 0) {
                wireloom.forzaSetCarName(forzaDash.primaryCarOrdinal, v)
            } else if (root.promptKind === "forza_driver" && v.length > 0) {
                wireloom.forzaSetDriverAlias(forzaDash.primaryDriverId, v)
            } else if (root.promptKind === "forza_ports" && v.length > 0) {
                wireloom.forzaSetUdpPorts(v)
            }
        }
        ColumnLayout {
            width: parent.width
            spacing: 12
            TextField {
                id: promptInput
                Layout.fillWidth: true
                placeholderText: root.promptPlaceholder
                onAccepted: promptDialog.accept()
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Item { Layout.fillWidth: true }
                Button {
                    text: wireloom.tr.cancel
                    palette.button: "#1e293b"
                    palette.buttonText: "#e2e8f0"
                    onClicked: promptDialog.reject()
                }
                Button {
                    text: root.promptKind === "create_channel" ? wireloom.tr.createBtn : wireloom.tr.confirmAction
                    palette.button: wireloom.accentColor
                    palette.buttonText: "#ffffff"
                    onClicked: promptDialog.accept()
                }
            }
        }
    }

    // Adapter classification override dialog
    Dialog {
        id: adapterOverrideDialog
        modal: true
        anchors.centerIn: parent
        width: 340
        title: wireloom.tr.overrideAdapter
        standardButtons: Dialog.Cancel
        ColumnLayout {
            width: parent.width
            spacing: 6
            Button { Layout.fillWidth: true; text: wireloom.tr.adapterKindWireguard; onClicked: { wireloom.setAdapterOverride(root.adapterOverrideTarget, 2); adapterOverrideDialog.close() } }
            Button { Layout.fillWidth: true; text: wireloom.tr.adapterKindLan; onClicked: { wireloom.setAdapterOverride(root.adapterOverrideTarget, 3); adapterOverrideDialog.close() } }
            Button { Layout.fillWidth: true; text: wireloom.tr.adapterKindProxy; onClicked: { wireloom.setAdapterOverride(root.adapterOverrideTarget, 1); adapterOverrideDialog.close() } }
            Button { Layout.fillWidth: true; text: wireloom.tr.adapterKindBridge; onClicked: { wireloom.setAdapterOverride(root.adapterOverrideTarget, 4); adapterOverrideDialog.close() } }
            Button { Layout.fillWidth: true; text: wireloom.tr.clearOverride; onClicked: { wireloom.setAdapterOverride(root.adapterOverrideTarget, 0); adapterOverrideDialog.close() } }
        }
    }

    // Forza Driver Selector dialog
    Dialog {
        id: driverSelectDialog
        modal: true
        anchors.centerIn: parent
        width: 380
        title: wireloom.tr.forzaDriversSelect
        standardButtons: Dialog.Close
        ColumnLayout {
            width: parent.width
            spacing: 6
            Repeater {
                model: root.forzaDriverList
                RowLayout {
                    Layout.fillWidth: true
                    Label { text: modelData.name + " (" + modelData.id + ")"; color: "#e2e8f0"; Layout.fillWidth: true; elide: Text.ElideRight }
                    Button { text: "A"; implicitWidth: 34; onClicked: { wireloom.forzaSelectDrivers(modelData.id, forzaDash.secondaryDriverId); driverSelectDialog.close() } }
                    Button { text: "B"; implicitWidth: 34; onClicked: { wireloom.forzaSelectDrivers(forzaDash.primaryDriverId, modelData.id); driverSelectDialog.close() } }
                }
            }
        }
    }

    // Forza HUD Options dialog
    Dialog {
        id: hudConfigDialog
        modal: true
        anchors.centerIn: parent
        width: 380
        title: wireloom.tr.forzaHudConfig
        standardButtons: Dialog.Close
        ColumnLayout {
            width: parent.width
            spacing: 8
            RowLayout {
                Layout.fillWidth: true
                Label { text: wireloom.tr.forzaHudLayout; color: "#cbd5e1"; Layout.fillWidth: true }
                Button { text: wireloom.forzaHudLayout === "standard" ? "[Std]" : "Std"; onClicked: wireloom.forzaHudLayout = "standard" }
                Button { text: wireloom.forzaHudLayout === "compact" ? "[Cmp]" : "Cmp"; onClicked: wireloom.forzaHudLayout = "compact" }
                Button { text: wireloom.forzaHudLayout === "dual" ? "[Dual]" : "Dual"; onClicked: wireloom.forzaHudLayout = "dual" }
            }
            RowLayout {
                Layout.fillWidth: true
                Label { text: wireloom.tr.forzaHudOpacity + ": " + Math.round(wireloom.forzaHudOpacity * 100) + "%"; color: "#cbd5e1"; Layout.fillWidth: true }
                Button { text: "-10%"; onClicked: wireloom.forzaHudOpacity = wireloom.forzaHudOpacity - 0.1 }
                Button { text: "+10%"; onClicked: wireloom.forzaHudOpacity = wireloom.forzaHudOpacity + 0.1 }
            }
            RowLayout {
                Layout.fillWidth: true
                Button {
                    Layout.fillWidth: true
                    text: wireloom.tr.forzaHudLock + ": " + (wireloom.forzaHudLocked ? "ON" : "OFF")
                    onClicked: wireloom.forzaHudLocked = !wireloom.forzaHudLocked
                }
                Button {
                    text: wireloom.tr.forzaHud
                    onClicked: { wireloom.launchForzaHud(); hudConfigDialog.close() }
                }
            }
        }
    }

    // Unified destructive confirmation dialog (covers all 6 danger: true actions)
    Dialog {
        id: dangerDialog
        modal: true
        anchors.centerIn: parent
        width: 440
        title: wireloom.tr.confirmAction
        ColumnLayout {
            width: parent.width
            spacing: 12
            Label {
                text: root.dangerText
                color: "#fecaca"
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 6
                Button { text: wireloom.tr.cancel; onClicked: dangerDialog.close() }
                Item { Layout.fillWidth: true }
                Button {
                    visible: root.dangerKind === "delete_channel"
                    text: wireloom.tr.keepMessagesGeneral
                    onClicked: {
                        dangerDialog.close()
                        root.saveCurrentChannelScroll()
                        root.lastSavedChannel = "general"
                        root.needsChannelScrollRestore = true
                        wireloom.deleteChannel(root.dangerPayload, true)
                    }
                }
                Button {
                    text: root.dangerKind === "delete_channel" ? wireloom.tr.deleteMessages : wireloom.tr.confirmAction
                    palette.button: "#991b1b"
                    palette.buttonText: "#ffffff"
                    onClicked: {
                        dangerDialog.close()
                        if (root.dangerKind === "delete_channel") {
                            root.saveCurrentChannelScroll()
                            root.lastSavedChannel = "general"
                            root.needsChannelScrollRestore = true
                            wireloom.deleteChannel(root.dangerPayload, false)
                        } else if (root.dangerKind === "delete_message") {
                            wireloom.deleteMessage(root.dangerPayload)
                        } else if (root.dangerKind === "delete_file") {
                            wireloom.deleteFile(root.dangerPayload)
                        } else if (root.dangerKind === "remove_peer") {
                            wireloom.removePeer(root.dangerPayload)
                        } else if (root.dangerKind === "init_cluster") {
                            wireloom.initCluster()
                        } else if (root.dangerKind === "reset_forza") {
                            wireloom.forzaAction("reset_stats", wireloom.forzaDemoHz)
                        }
                    }
                }
            }
        }
    }

    // GPUI-aligned 5-zone frameless CSD shell:
    // [Full-width Custom CSD Top Bar]
    // [52px Nav Rail | Workspace Body]
    // [Full-width Bottom Status & Media Bar]
    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Zone 1: Single-row 40px Custom CSD Title & Header Bar
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            Layout.minimumHeight: 40
            Layout.maximumHeight: 40
            color: "#101624"
            border.color: "#1e293b"
            border.width: 1

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 6
                spacing: 8

                // Draggable CSD title region (double-click to maximize/restore)
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    DragHandler {
                        grabPermissions: TapHandler.CanTakeOverFromAnything
                        onActiveChanged: if (active) root.startSystemMove()
                    }
                    TapHandler {
                        onDoubleTapped: {
                            if (root.visibility === Window.Maximized) root.showNormal()
                            else root.showMaximized()
                        }
                    }
                    RowLayout {
                        anchors.fill: parent
                        spacing: 8
                        Label { text: "WireLoom — Qt 6"; color: "#f1f5f9"; font.bold: true; font.pixelSize: 13 }
                        Label { text: wireloom.connectionStatus; color: wireloom.connectionStatusColor; font.bold: true; font.pixelSize: 12 }
                        Label { text: wireloom.nodeSummary; color: "#94a3b8"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideRight }
                    }
                }

                Button {
                    text: wireloom.tr.menuChannel + " ▾"
                    font.pixelSize: 11
                    onClicked: channelMenu.popup()
                    Menu {
                        id: channelMenu
                        MenuItem { text: "+ " + wireloom.tr.newChannelPlaceholder; onTriggered: root.openPrompt("create_channel", wireloom.tr.createChannelTitle, wireloom.tr.newChannelPlaceholder, "") }
                        MenuItem { text: wireloom.tr.loadOlderMessages; onTriggered: wireloom.loadOlderMessages() }
                        MenuItem { text: wireloom.tr.refresh; onTriggered: wireloom.refreshAll(searchField.text, false) }
                        MenuSeparator { visible: wireloom.activeChannel !== "general" }
                        MenuItem {
                            visible: wireloom.activeChannel !== "general"
                            height: visible ? implicitHeight : 0
                            text: wireloom.tr.deleteChannelBtn + " #" + wireloom.activeChannel
                            onTriggered: root.openDanger("delete_channel", wireloom.tr.deleteChannelPrefix + " #" + wireloom.activeChannel + "?", wireloom.activeChannel)
                        }
                    }
                }

                Button {
                    text: wireloom.tr.menuCluster + " ▾"
                    font.pixelSize: 11
                    onClicked: clusterMenu.popup()
                    Menu {
                        id: clusterMenu
                        MenuItem { text: wireloom.tr.newInvite; onTriggered: wireloom.createInvite() }
                        MenuItem {
                            text: wireloom.tr.copyInvite
                            enabled: wireloom.lastInvite.length > 0
                            onTriggered: wireloom.copyToClipboard(wireloom.lastInvite, false)
                        }
                        MenuItem { text: wireloom.tr.join + "…"; onTriggered: root.openPrompt("join_cluster", wireloom.tr.join, wireloom.tr.invitePastePlaceholder, "") }
                        MenuItem { text: wireloom.tr.addPeer; onTriggered: root.openPrompt("add_peer", wireloom.tr.addPeer, wireloom.tr.addPeerHint, "") }
                        MenuItem { text: wireloom.tr.dial; onTriggered: wireloom.reconnectPeers() }
                        MenuItem { text: wireloom.tr.updateEndpoints; onTriggered: root.openPrompt("update_endpoints", wireloom.tr.updateEndpoints, wireloom.tr.updateEndpointsHint, "") }
                        MenuSeparator {}
                        MenuItem {
                            text: wireloom.tr.initCluster
                            onTriggered: root.openDanger("init_cluster", wireloom.tr.confirmInitCluster, "")
                        }
                    }
                }

                Button {
                    text: "◧"
                    font.pixelSize: 12
                    checked: !wireloom.leftPaneCollapsed
                    visible: root.activeWorkspace === 0
                    ToolTip.visible: hovered
                    ToolTip.text: wireloom.tr.toggleLeftPane
                    onClicked: wireloom.leftPaneCollapsed = !wireloom.leftPaneCollapsed
                }

                Button {
                    text: "◨"
                    font.pixelSize: 12
                    checked: !wireloom.rightPaneCollapsed
                    visible: root.activeWorkspace === 0
                    ToolTip.visible: hovered
                    ToolTip.text: wireloom.tr.toggleRightPane
                    onClicked: wireloom.rightPaneCollapsed = !wireloom.rightPaneCollapsed
                }

                Button {
                    text: "⋯"
                    font.pixelSize: 12
                    onClicked: moreMenu.popup()
                    Menu {
                        id: moreMenu
                        MenuItem { text: wireloom.tr.reconnect; onTriggered: wireloom.reconnect() }
                        MenuItem { text: wireloom.tr.refresh; onTriggered: wireloom.refreshAll(searchField.text, false) }
                        MenuItem { text: wireloom.tr.diagnoseRoutes; onTriggered: { root.switchWorkspace(3); wireloom.diagnoseRoutes() } }
                        MenuItem { text: wireloom.tr.resetLayout; onTriggered: wireloom.resetLayout() }
                        MenuItem { text: wireloom.tr.aboutCopyVersion; onTriggered: wireloom.copyVersionInfo() }
                    }
                }

                // Custom CSD Window Controls (neutral default, slate hover for Min/Max, danger-red hover for Close; never accent-tinted)
                Rectangle { width: 1; height: 18; color: "#283140" }
                Button {
                    id: winMinBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    background: Rectangle { radius: 5; color: winMinBtn.pressed ? "#334155" : (winMinBtn.hovered ? "#1e293b" : "transparent") }
                    contentItem: Label { text: "─"; font.pixelSize: 12; color: winMinBtn.hovered ? "#ffffff" : "#cbd5e1"; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    onClicked: root.showMinimized()
                }
                Button {
                    id: winMaxBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    background: Rectangle { radius: 5; color: winMaxBtn.pressed ? "#334155" : (winMaxBtn.hovered ? "#1e293b" : "transparent") }
                    contentItem: Label { text: root.visibility === Window.Maximized ? "❐" : "□"; font.pixelSize: 12; color: winMaxBtn.hovered ? "#ffffff" : "#cbd5e1"; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    onClicked: {
                        if (root.visibility === Window.Maximized) root.showNormal()
                        else root.showMaximized()
                    }
                }
                Button {
                    id: winCloseBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    background: Rectangle { radius: 5; color: winCloseBtn.pressed ? "#b91c1c" : (winCloseBtn.hovered ? "#dc2626" : "transparent") }
                    contentItem: Label { text: "✕"; font.pixelSize: 12; color: winCloseBtn.hovered ? "#ffffff" : "#cbd5e1"; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    onClicked: root.close()
                }
            }
        }

        // Middle Row: Fixed 52px Left Nav Rail + Workspace Stack
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            // Zone 2: Fixed 56px Left Navigation Rail (5-6px horizontal breathing room)
            Rectangle {
                Layout.preferredWidth: 56
                Layout.minimumWidth: 56
                Layout.maximumWidth: 56
                Layout.fillHeight: true
                color: "#0b101b"
                border.color: "#1e293b"
                border.width: 1

                ColumnLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 5
                    anchors.rightMargin: 6
                    anchors.topMargin: 10
                    anchors.bottomMargin: 10
                    spacing: 8

                    Repeater {
                        model: [
                            { ws: 0, icon: "💬", lbl: wireloom.tr.navChat, iconPx: 15 },
                            { ws: 1, icon: "🏎", lbl: wireloom.tr.navForza, iconPx: 17 },
                            { ws: 2, icon: "📁", lbl: wireloom.tr.navFiles, iconPx: 15 }
                        ]
                        Button {
                            Layout.fillWidth: true
                            implicitHeight: 46
                            checked: root.activeWorkspace === modelData.ws
                            palette.button: root.activeWorkspace === modelData.ws ? wireloom.accentColor : "#111827"
                            onClicked: root.switchWorkspace(modelData.ws)
                            contentItem: ColumnLayout {
                                spacing: 1
                                Label { text: modelData.icon; font.pixelSize: modelData.iconPx; Layout.alignment: Qt.AlignHCenter }
                                Label { text: modelData.lbl; font.pixelSize: 9; color: root.activeWorkspace === modelData.ws ? "#ffffff" : "#94a3b8"; Layout.alignment: Qt.AlignHCenter; elide: Text.ElideRight }
                            }
                        }
                    }

                    Item { Layout.fillHeight: true }

                    Button {
                        Layout.fillWidth: true
                        implicitHeight: 46
                        checked: root.activeWorkspace === 3
                        palette.button: root.activeWorkspace === 3 ? wireloom.accentColor : "#111827"
                        onClicked: root.switchWorkspace(3)
                        contentItem: ColumnLayout {
                            spacing: 1
                            Label { text: "⚙"; font.pixelSize: 15; Layout.alignment: Qt.AlignHCenter }
                            Label { text: wireloom.tr.navSettings; font.pixelSize: 9; color: root.activeWorkspace === 3 ? "#ffffff" : "#94a3b8"; Layout.alignment: Qt.AlignHCenter; elide: Text.ElideRight }
                        }
                    }
                }
            }

            // Main Area: StackLayout isolating Daily (index 0) and Forza (index 1)
            StackLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                currentIndex: root.activeWorkspace === 1 ? 1 : 0

                // --- Daily 3-Pane SplitView ---
                SplitView {
                    id: dailySplit
                    orientation: Qt.Horizontal
                    handle: Rectangle {
                        implicitWidth: 6
                        color: SplitHandle.pressed ? wireloom.accentColor : (SplitHandle.hovered ? "#254061" : "#1a2333")
                        Connections {
                            target: SplitHandle
                            function onPressedChanged() {
                                if (!SplitHandle.pressed) root.persistSplitSizes()
                            }
                        }
                    }

                    // Left Sidebar: Top Filter + `+` Modal, Auto-Sizing Channels (40% cap) + Peers (>=60%)
                    Rectangle {
                        id: leftPane
                        visible: !wireloom.leftPaneCollapsed && root.activeWorkspace !== 2 && root.activeWorkspace !== 3
                        SplitView.preferredWidth: wireloom.leftPaneWidth
                        SplitView.minimumWidth: 150
                        SplitView.maximumWidth: 380
                        SplitView.fillHeight: true
                        color: "#0f1420"
                        border.color: "#1e293b"

                        property var filteredChannels: {
                            var needle = sidebarFilterField.text.trim().toLowerCase()
                            var list = wireloom.channels || []
                            if (needle.length === 0) return list
                            var out = []
                            for (var i = 0; i < list.length; i++) {
                                var c = list[i]
                                if ((c.name || "").toLowerCase().indexOf(needle) >= 0 || (c.id || "").toLowerCase().indexOf(needle) >= 0) {
                                    out.push(c)
                                }
                            }
                            return out
                        }

                        property var filteredPeers: {
                            var needle = sidebarFilterField.text.trim().toLowerCase()
                            var list = wireloom.peers || []
                            if (needle.length === 0) return list
                            var out = []
                            for (var i = 0; i < list.length; i++) {
                                var p = list[i]
                                if ((p.name || "").toLowerCase().indexOf(needle) >= 0
                                    || (p.fingerprint || "").toLowerCase().indexOf(needle) >= 0
                                    || (p.endpoints || "").toLowerCase().indexOf(needle) >= 0) {
                                    out.push(p)
                                }
                            }
                            return out
                        }

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 6

                            // Top search/filter + `+` create-channel modal button
                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 5
                                TextField {
                                    id: sidebarFilterField
                                    Layout.fillWidth: true
                                    placeholderText: wireloom.tr.sidebarFilterPlaceholder
                                    font.pixelSize: 11
                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.RightButton
                                        onClicked: sidebarFilterMenu.popup()
                                    }
                                    Menu {
                                        id: sidebarFilterMenu
                                        MenuItem { text: wireloom.tr.menuCut; onTriggered: sidebarFilterField.cut() }
                                        MenuItem { text: wireloom.tr.menuCopy; onTriggered: sidebarFilterField.copy() }
                                        MenuItem { text: wireloom.tr.menuPaste; onTriggered: sidebarFilterField.paste() }
                                        MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: sidebarFilterField.selectAll() }
                                    }
                                }
                                Button {
                                    text: "+"
                                    implicitWidth: 30
                                    implicitHeight: 30
                                    ToolTip.visible: hovered
                                    ToolTip.text: wireloom.tr.createChannelTitle
                                    onClicked: root.openPrompt("create_channel", wireloom.tr.createChannelTitle, wireloom.tr.newChannelPlaceholder, "")
                                }
                            }

                            Label { text: wireloom.tr.channels; color: "#94a3b8"; font.bold: true; font.pixelSize: 11 }

                            // Auto-sizing Channels list (34px fixed row + 4px gap = 38px/item, capped at 40% of sidebar height)
                            ListView {
                                id: channelsListView
                                Layout.fillWidth: true
                                readonly property int maxCapH: Math.max(76, Math.floor(leftPane.height * 0.40) - 62)
                                readonly property int natH: leftPane.filteredChannels.length === 0 ? 34 : (leftPane.filteredChannels.length * 38 - 4)
                                Layout.preferredHeight: Math.min(natH, maxCapH)
                                Layout.maximumHeight: maxCapH
                                clip: true
                                spacing: 4
                                model: leftPane.filteredChannels
                                delegate: Rectangle {
                                    width: ListView.view.width
                                    height: 34
                                    implicitHeight: 34
                                    radius: 6
                                    readonly property bool isActiveCh: modelData.id === wireloom.activeChannel
                                    color: isActiveCh ? "#17253b" : (chMouse.containsMouse ? "#1a2436" : "#111827")
                                    border.color: isActiveCh ? "#3b4f6e" : "#1c2638"
                                    Label {
                                        anchors.verticalCenter: parent.verticalCenter
                                        anchors.left: parent.left; anchors.leftMargin: 10
                                        anchors.right: parent.right; anchors.rightMargin: 10
                                        text: "# " + modelData.name
                                        color: isActiveCh ? "#f1f5f9" : "#b8c5d6"
                                        font.bold: isActiveCh
                                        font.pixelSize: 12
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

                            Rectangle { Layout.fillWidth: true; height: 1; color: "#1e293b" }

                            // Peers header + list (guaranteed >= 60% of sidebar height)
                            RowLayout {
                                Layout.fillWidth: true
                                Label { text: wireloom.tr.peersHeader; color: "#94a3b8"; font.bold: true; font.pixelSize: 11; Layout.fillWidth: true }
                                Label { text: "" + leftPane.filteredPeers.length; color: "#64748b"; font.pixelSize: 11 }
                            }

                            ListView {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                clip: true
                                spacing: 5
                                model: leftPane.filteredPeers
                                delegate: Rectangle {
                                    width: ListView.view.width
                                    implicitHeight: peerCol.implicitHeight + 12
                                    radius: 6
                                    color: peerMouse.containsMouse ? "#162235" : "#111a29"
                                    border.color: modelData.online ? "#1f3649" : "#1c2536"
                                    MouseArea {
                                        id: peerMouse
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        cursorShape: Qt.PointingHandCursor
                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                        onClicked: peerCtxMenu.popup()
                                    }
                                    Menu {
                                        id: peerCtxMenu
                                        MenuItem {
                                            enabled: false
                                            text: modelData.name + " · " + (modelData.stateText || "")
                                        }
                                        MenuItem {
                                            enabled: false
                                            text: wireloom.tr.peerDetailLink + ": " + (modelData.linkKind || "-") + " (" + modelData.metrics + ")"
                                        }
                                        MenuItem {
                                            enabled: false
                                            text: wireloom.tr.peerDetailEndpoint + ": " + (modelData.endpoints && modelData.endpoints.length > 0 ? modelData.endpoints : "-")
                                        }
                                        MenuItem {
                                            enabled: false
                                            text: wireloom.tr.peerDetailFingerprint + ": " + (modelData.fingerprint || "-")
                                        }
                                        MenuSeparator {}
                                        MenuItem {
                                            visible: modelData.endpoints && modelData.endpoints.length > 0
                                            height: visible ? implicitHeight : 0
                                            text: wireloom.tr.copyPeerAddress
                                            onTriggered: wireloom.copyToClipboard(modelData.endpoints, false)
                                        }
                                        MenuItem {
                                            text: wireloom.tr.copyPeerInfo
                                            onTriggered: wireloom.copyToClipboard(modelData.name + " (" + modelData.fingerprint + ") " + modelData.endpoints, false)
                                        }
                                        MenuItem {
                                            visible: !modelData.isSelf
                                            height: visible ? implicitHeight : 0
                                            text: wireloom.tr.watchPeerScreen
                                            onTriggered: wireloom.watchPeerScreen(modelData.nodeIdHex, modelData.rawName, root.shareBitrateMbps, root.shareFps)
                                        }
                                        MenuItem {
                                            visible: !modelData.isSelf
                                            height: visible ? implicitHeight : 0
                                            text: wireloom.tr.peerVoiceMix
                                            onTriggered: wireloom.rightPaneCollapsed = false
                                        }
                                        MenuSeparator { visible: !modelData.isSelf }
                                        MenuItem {
                                            visible: !modelData.isSelf
                                            height: visible ? implicitHeight : 0
                                            text: wireloom.tr.removePeer
                                            onTriggered: root.openDanger("remove_peer", wireloom.tr.confirmRemovePeer + " (" + modelData.name + ")", modelData.nodeIdHex)
                                        }
                                    }
                                    ColumnLayout {
                                        id: peerCol
                                        anchors.fill: parent
                                        anchors.margins: 6
                                        spacing: 3
                                        RowLayout {
                                            Layout.fillWidth: true
                                            spacing: 5
                                            Label { text: modelData.online ? "●" : "○"; color: modelData.online ? "#22c55e" : "#64748b"; font.pixelSize: 10 }
                                            Label { text: modelData.name; color: "#f8fafc"; font.bold: true; font.pixelSize: 12; Layout.fillWidth: true; elide: Text.ElideRight }
                                            Rectangle {
                                                radius: 4
                                                color: "#17253b"
                                                implicitWidth: roleLbl.implicitWidth + 10
                                                implicitHeight: roleLbl.implicitHeight + 2
                                                Label { id: roleLbl; anchors.centerIn: parent; text: modelData.role; color: "#93c5fd"; font.pixelSize: 10 }
                                            }
                                        }
                                        Label { text: modelData.metrics; color: "#94a3b8"; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                                    }
                                }
                            }
                        }
                    }

                    // Center Workspace Stack (Chat / Files / Settings)
                    Rectangle {
                        SplitView.fillWidth: true
                        SplitView.minimumWidth: 380
                        SplitView.fillHeight: true
                        color: "#111724"
                        border.color: "#1e293b"

                        StackLayout {
                            anchors.fill: parent
                            currentIndex: root.activeWorkspace === 2 ? 1 : (root.activeWorkspace === 3 ? 2 : 0)

                            // 0: Daily Chat Host
                            Item { id: dailyChatHost }

                            // 1: Files Workspace
                            ColumnLayout {
                                anchors.margins: 10
                                spacing: 8
                                Label { text: wireloom.tr.filesHeader; color: "#f1f5f9"; font.bold: true; font.pixelSize: 14; Layout.margins: 8 }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Layout.leftMargin: 8; Layout.rightMargin: 8
                                    spacing: 6
                                    TextField {
                                        id: uploadField
                                        Layout.fillWidth: true
                                        placeholderText: wireloom.tr.uploadPlaceholder
                                        font.pixelSize: 12
                                        onAccepted: { wireloom.putFile(text); text = "" }
                                        MouseArea { anchors.fill: parent; acceptedButtons: Qt.RightButton; onClicked: uploadMenu.popup() }
                                        Menu {
                                            id: uploadMenu
                                            MenuItem { text: wireloom.tr.menuCut; onTriggered: uploadField.cut() }
                                            MenuItem { text: wireloom.tr.menuCopy; onTriggered: uploadField.copy() }
                                            MenuItem { text: wireloom.tr.menuPaste; onTriggered: uploadField.paste() }
                                            MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: uploadField.selectAll() }
                                        }
                                    }
                                    Button { text: wireloom.tr.pickFile; onClicked: anyFilePickerDialog.open() }
                                    Button { text: wireloom.tr.upload; onClicked: { wireloom.putFile(uploadField.text); uploadField.text = "" } }
                                }
                                Label { text: wireloom.chunkProgress; visible: text.length > 0; color: "#86efac"; font.pixelSize: 11; Layout.leftMargin: 8 }
                                ListView {
                                    Layout.fillWidth: true
                                    Layout.fillHeight: true
                                    Layout.margins: 8
                                    clip: true
                                    spacing: 6
                                    model: wireloom.files
                                    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                                    delegate: Rectangle {
                                        width: ListView.view.width
                                        implicitHeight: fRow.implicitHeight + 12
                                        radius: 6
                                        color: "#151d2e"
                                        border.color: "#223047"
                                        MouseArea {
                                            anchors.fill: parent
                                            acceptedButtons: Qt.RightButton
                                            onClicked: fileCtxMenu.popup()
                                        }
                                        Menu {
                                            id: fileCtxMenu
                                            MenuItem { text: wireloom.tr.fetch; onTriggered: wireloom.fetchFile(modelData.fileIdHex, modelData.filename) }
                                            MenuItem { text: wireloom.tr.inspectFileStatus; onTriggered: wireloom.getFileStatus(modelData.fileIdHex) }
                                            MenuSeparator {}
                                            MenuItem { text: wireloom.tr.deleteFile; onTriggered: root.openDanger("delete_file", wireloom.tr.confirmDeleteFile + " (" + modelData.filename + ")", modelData.fileIdHex) }
                                        }
                                        RowLayout {
                                            id: fRow
                                            anchors.fill: parent
                                            anchors.margins: 6
                                            spacing: 6
                                            ColumnLayout {
                                                Layout.fillWidth: true
                                                spacing: 2
                                                Label { text: modelData.filename; color: "#f8fafc"; font.bold: true; elide: Text.ElideRight; Layout.fillWidth: true }
                                                Label { text: modelData.meta; color: "#94a3b8"; font.pixelSize: 11 }
                                            }
                                            Button { text: wireloom.tr.fetch; font.pixelSize: 11; onClicked: wireloom.fetchFile(modelData.fileIdHex, modelData.filename) }
                                            Button { text: wireloom.tr.deleteFile; font.pixelSize: 11; onClicked: root.openDanger("delete_file", wireloom.tr.confirmDeleteFile + " (" + modelData.filename + ")", modelData.fileIdHex) }
                                        }
                                    }
                                }
                            }

                            // 2: Scrollable Settings Workspace (Profile + Language + Network Adapters + Route Diag + About)
                            ScrollView {
                                clip: true
                                ScrollBar.vertical.policy: ScrollBar.AsNeeded
                                contentWidth: availableWidth
                                ColumnLayout {
                                    width: parent.width - 20
                                    x: 10; y: 10
                                    spacing: 10

                                    Label { text: wireloom.tr.settingsHeader; color: "#f1f5f9"; font.bold: true; font.pixelSize: 15 }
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
                                            MouseArea { anchors.fill: parent; acceptedButtons: Qt.RightButton; onClicked: dnMenu.popup() }
                                            Menu {
                                                id: dnMenu
                                                MenuItem { text: wireloom.tr.menuCut; onTriggered: displayNameField.cut() }
                                                MenuItem { text: wireloom.tr.menuCopy; onTriggered: displayNameField.copy() }
                                                MenuItem { text: wireloom.tr.menuPaste; onTriggered: displayNameField.paste() }
                                                MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: displayNameField.selectAll() }
                                            }
                                        }
                                        Button { text: wireloom.tr.saveDisplayName; onClicked: wireloom.setDisplayName(displayNameField.text) }
                                    }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                    Label { text: wireloom.tr.accentColorHeader; color: "#cbd5e1"; font.pixelSize: 12 }
                                    Flow {
                                        Layout.fillWidth: true
                                        spacing: 6
                                        Repeater {
                                            model: [
                                                { hex: "#2563EB", label: "Blue" },
                                                { hex: "#0EA5E9", label: "Cyan" },
                                                { hex: "#10B981", label: "Emerald" },
                                                { hex: "#8B5CF6", label: "Violet" },
                                                { hex: "#F43F5E", label: "Rose" },
                                                { hex: "#F59E0B", label: "Amber" }
                                            ]
                                            Button {
                                                text: (wireloom.accentColor === modelData.hex ? "● " : "") + modelData.label
                                                palette.button: modelData.hex
                                                palette.buttonText: "#ffffff"
                                                font.pixelSize: 11
                                                onClicked: {
                                                    wireloom.accentColor = modelData.hex
                                                    accentHexField.text = modelData.hex
                                                }
                                            }
                                        }
                                    }
                                    RowLayout {
                                        spacing: 6
                                        TextField {
                                            id: accentHexField
                                            Layout.preferredWidth: 140
                                            placeholderText: wireloom.tr.accentCustomPlaceholder
                                            text: wireloom.accentColor
                                            font.pixelSize: 12
                                            onAccepted: wireloom.accentColor = text
                                        }
                                        Button {
                                            text: wireloom.tr.accentApply
                                            palette.button: wireloom.accentColor
                                            palette.buttonText: "#ffffff"
                                            onClicked: wireloom.accentColor = accentHexField.text
                                        }
                                    }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                    Label { text: wireloom.tr.languageLabel; color: "#cbd5e1"; font.pixelSize: 12 }
                                    RowLayout {
                                        spacing: 6
                                        Button { text: (wireloom.languagePref === "auto" ? "● " : "") + wireloom.tr.langAuto; onClicked: wireloom.languagePref = "auto" }
                                        Button { text: (wireloom.languagePref === "en-US" ? "● " : "") + wireloom.tr.langEnUs; onClicked: wireloom.languagePref = "en-US" }
                                        Button { text: (wireloom.languagePref === "zh-Hans" ? "● " : "") + wireloom.tr.langZhHans; onClicked: wireloom.languagePref = "zh-Hans" }
                                    }
                                    Label { text: wireloom.tr.settingsNotificationsNote; color: "#94a3b8"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                                    Label { text: wireloom.tr.settingsShortcutsNote; color: "#94a3b8"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: wireloom.tr.networkHeader; color: "#f1f5f9"; font.bold: true; Layout.fillWidth: true }
                                        Button { text: wireloom.tr.autoBind; font.pixelSize: 11; onClicked: wireloom.selectBindAdapter("") }
                                        Button { text: wireloom.tr.updateEndpoints; font.pixelSize: 11; onClicked: root.openPrompt("update_endpoints", wireloom.tr.updateEndpoints, wireloom.tr.updateEndpointsHint, "") }
                                        Button { text: wireloom.tr.refresh; font.pixelSize: 11; onClicked: wireloom.refreshAll(searchField.text, true) }
                                    }
                                    Repeater {
                                        model: wireloom.adapters
                                        Rectangle {
                                            Layout.fillWidth: true
                                            implicitHeight: adCol.implicitHeight + 10
                                            radius: 6
                                            color: "#151d2e"
                                            border.color: "#223047"
                                            MouseArea {
                                                anchors.fill: parent
                                                acceptedButtons: Qt.RightButton
                                                onClicked: adapterCtxMenu.popup()
                                            }
                                            Menu {
                                                id: adapterCtxMenu
                                                MenuItem {
                                                    visible: !modelData.isProxy
                                                    height: visible ? implicitHeight : 0
                                                    text: wireloom.tr.bind
                                                    onTriggered: wireloom.selectBindAdapter(modelData.ipv4)
                                                }
                                                MenuItem {
                                                    text: wireloom.tr.overrideAdapter
                                                    onTriggered: {
                                                        root.adapterOverrideTarget = modelData.rawName
                                                        adapterOverrideDialog.open()
                                                    }
                                                }
                                                MenuItem {
                                                    text: wireloom.tr.clearOverride
                                                    onTriggered: wireloom.setAdapterOverride(modelData.rawName, 0)
                                                }
                                            }
                                            ColumnLayout {
                                                id: adCol
                                                anchors.fill: parent; anchors.margins: 6; spacing: 2
                                                RowLayout {
                                                    Layout.fillWidth: true
                                                    Label { text: modelData.name; color: "#f8fafc"; font.bold: true; Layout.fillWidth: true; elide: Text.ElideRight }
                                                    Label { text: modelData.kind; font.pixelSize: 11; color: modelData.isSelected ? "#22c55e" : (modelData.isProxy ? "#f87171" : "#94a3b8") }
                                                }
                                                RowLayout {
                                                    Layout.fillWidth: true
                                                    Label { text: modelData.ipMtu; color: "#94a3b8"; font.pixelSize: 11; Layout.fillWidth: true }
                                                    Button { visible: modelData.canBind; text: wireloom.tr.bind; implicitHeight: 24; onClicked: wireloom.selectBindAdapter(modelData.ipv4) }
                                                }
                                            }
                                        }
                                    }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: wireloom.tr.routeDiagHeader; color: wireloom.routeHasHijack ? "#f87171" : "#86efac"; font.bold: true; Layout.fillWidth: true }
                                        Button { text: wireloom.tr.diagnoseRoutes; font.pixelSize: 11; onClicked: wireloom.diagnoseRoutes() }
                                        Button { visible: wireloom.routeDiagJson.length > 0; text: wireloom.tr.copySnippet; font.pixelSize: 11; onClicked: wireloom.copyToClipboard(wireloom.routeDiagJson, true) }
                                    }
                                    Label { visible: wireloom.routeDiagSummary.length > 0; text: wireloom.routeDiagSummary; color: "#cbd5e1"; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Label { text: wireloom.tr.versionHeader; color: "#38bdf8"; font.bold: true; Layout.fillWidth: true }
                                        Button { text: wireloom.tr.aboutCopyVersion; font.pixelSize: 11; onClicked: wireloom.copyVersionInfo() }
                                        Button { text: wireloom.tr.resetLayout; font.pixelSize: 11; onClicked: wireloom.resetLayout() }
                                    }
                                    Label { text: wireloom.tr.guiVersionLabel + ": " + wireloom.guiVersionText + "  |  " + wireloom.tr.coreVersionLabel + ": " + wireloom.coreVersionText; color: "#cbd5e1"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                                    Item { implicitHeight: 16 }
                                }
                            }
                        }
                    }

                    // Right Inspector Drawer (hidden in full-width Files & Settings workspaces!)
                    Rectangle {
                        id: rightInspector
                        visible: !wireloom.rightPaneCollapsed && root.activeWorkspace !== 2 && root.activeWorkspace !== 3
                        SplitView.preferredWidth: wireloom.rightPaneWidth
                        SplitView.minimumWidth: 280
                        SplitView.maximumWidth: 480
                        SplitView.fillHeight: true
                        color: "#0f1420"
                        border.color: "#1e293b"

                        ScrollView {
                            anchors.fill: parent
                            anchors.margins: 8
                            clip: true
                            ScrollBar.vertical.policy: ScrollBar.AsNeeded
                            contentWidth: availableWidth

                            ColumnLayout {
                                width: parent.width - 6
                                spacing: 8

                                Label { text: wireloom.tr.voiceHeader; color: "#38bdf8"; font.bold: true; font.pixelSize: 12 }
                                Label {
                                    color: "#86efac"
                                    font.pixelSize: 11
                                    text: wireloom.tr.voiceStatePrefix + ": " + (wireloom.voiceActive ? wireloom.tr.voiceInRoom : wireloom.tr.voiceOff)
                                          + " | " + wireloom.tr.micPrefix + ": " + (wireloom.voiceMuted ? wireloom.tr.micMuted : wireloom.tr.micLive)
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
                                        onCanceled: wireloom.setVoicePttPressed(false)
                                    }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Label { text: wireloom.tr.masterVolume + ": " + Math.round(wireloom.voiceMasterVolume * 100) + "%"; color: "#cbd5e1"; font.pixelSize: 11; Layout.fillWidth: true }
                                    Button { text: "-"; implicitWidth: 28; onClicked: wireloom.setVoiceMasterVolume(wireloom.voiceMasterVolume - 0.1) }
                                    Button { text: "+"; implicitWidth: 28; onClicked: wireloom.setVoiceMasterVolume(wireloom.voiceMasterVolume + 0.1) }
                                }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Label { text: wireloom.tr.vadThreshold + ": " + Math.round(wireloom.voiceVadThresholdDb) + " dB"; color: "#cbd5e1"; font.pixelSize: 11; Layout.fillWidth: true }
                                    Button { text: "-"; implicitWidth: 28; onClicked: wireloom.setVoiceVadThreshold(wireloom.voiceVadThresholdDb - 5) }
                                    Button { text: "+"; implicitWidth: 28; onClicked: wireloom.setVoiceVadThreshold(wireloom.voiceVadThresholdDb + 5) }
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
                                            font.pixelSize: 10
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
                                        Button { text: modelData.muted ? "🔇" : "🔊"; implicitWidth: 28; onClicked: wireloom.setPeerMix(modelData.nodeIdHex, modelData.volume, !modelData.muted) }
                                    }
                                }
                                Rectangle { Layout.fillWidth: true; height: 1; color: "#2d3748" }
                                Label { text: wireloom.tr.screenHeader; color: "#38bdf8"; font.bold: true; font.pixelSize: 12 }
                                Label { text: wireloom.screenInfo; color: "#a5f3fc"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                                RowLayout {
                                    Layout.fillWidth: true
                                    Label { text: wireloom.tr.targetPrefix + ": " + wireloom.screenTargetLabel; color: "#cbd5e1"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideRight }
                                    Button { text: wireloom.tr.switchTarget; font.pixelSize: 10; onClicked: wireloom.cycleScreenTarget() }
                                }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Label { text: wireloom.tr.bitrateLabel; color: "#cbd5e1"; font.pixelSize: 11 }
                                    Repeater {
                                        model: [20, 35, 50, 80]
                                        Button { text: root.shareBitrateMbps === modelData ? ("[" + modelData + "M]") : (modelData + "M"); font.pixelSize: 10; onClicked: root.shareBitrateMbps = modelData }
                                    }
                                }
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 4
                                    Label { text: wireloom.tr.fpsLabel; color: "#cbd5e1"; font.pixelSize: 11 }
                                    Repeater {
                                        model: [30, 60, 120]
                                        Button { text: root.shareFps === modelData ? ("[" + modelData + "]") : ("" + modelData); font.pixelSize: 10; onClicked: root.shareFps = modelData }
                                    }
                                }
                                Button {
                                    Layout.fillWidth: true
                                    text: wireloom.tr.requestPli
                                    onClicked: wireloom.screenShareAction("pli", root.shareBitrateMbps, root.shareFps)
                                }
                            }
                        }
                    }
                }

                // --- Forza 2-Pane Resizable & Mirrorable SplitView ---
                SplitView {
                    id: forzaSplit
                    orientation: Qt.Horizontal
                    LayoutMirroring.enabled: wireloom.forzaChatMirrored
                    LayoutMirroring.childrenInherit: false
                    handle: Rectangle {
                        implicitWidth: 6
                        color: SplitHandle.pressed ? wireloom.accentColor : (SplitHandle.hovered ? "#254061" : "#1a2333")
                        Connections {
                            target: SplitHandle
                            function onPressedChanged() {
                                if (!SplitHandle.pressed) root.persistSplitSizes()
                            }
                        }
                    }

                    // Forza Dashboard Stage
                    ColumnLayout {
                        id: forzaStageHost
                        SplitView.preferredWidth: forzaSplit.width * wireloom.forzaSplitRatio
                        SplitView.minimumWidth: 560
                        SplitView.fillHeight: true
                        spacing: 4

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: 38
                            color: "#0f1522"
                            border.color: "#1e293b"
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 8; anchors.rightMargin: 8
                                spacing: 5

                                Button { text: wireloom.forzaUdpListening ? wireloom.tr.forzaUdpStop : wireloom.tr.forzaUdpStart; font.pixelSize: 11; onClicked: wireloom.forzaAction(wireloom.forzaUdpListening ? "stop_udp" : "start_udp", wireloom.forzaDemoHz) }
                                Button { text: (wireloom.forzaDemoActive && !wireloom.forzaDemoDual) ? wireloom.tr.forzaDemoStop : wireloom.tr.forzaDemoSingle; font.pixelSize: 11; onClicked: wireloom.forzaAction((wireloom.forzaDemoActive && !wireloom.forzaDemoDual) ? "stop_demo" : "start_demo", wireloom.forzaDemoHz) }
                                Button { text: (wireloom.forzaDemoActive && wireloom.forzaDemoDual) ? wireloom.tr.forzaDemoStop : wireloom.tr.forzaDemoDual; font.pixelSize: 11; onClicked: wireloom.forzaAction((wireloom.forzaDemoActive && wireloom.forzaDemoDual) ? "stop_demo" : "start_demo_dual", wireloom.forzaDemoHz) }
                                Button { text: forzaDash.dualPkMode ? wireloom.tr.forzaDualPkView : wireloom.tr.forzaSingleView; font.pixelSize: 11; onClicked: forzaDash.dualPkMode = !forzaDash.dualPkMode }

                                Button { text: wireloom.tr.forzaPanelSplit; font.pixelSize: 10; checked: forzaDash.panelMode === "split"; onClicked: forzaDash.panelMode = "split" }
                                Button { text: wireloom.tr.forzaPanelMap; font.pixelSize: 10; checked: forzaDash.panelMode === "map"; onClicked: forzaDash.panelMode = "map" }
                                Button { text: wireloom.tr.forzaPanelChart; font.pixelSize: 10; checked: forzaDash.panelMode === "chart"; onClicked: forzaDash.panelMode = "chart" }
                                Button { text: wireloom.tr.forzaPanelPro; font.pixelSize: 10; checked: forzaDash.panelMode === "pro"; onClicked: forzaDash.panelMode = "pro" }

                                Label {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    font.pixelSize: 11
                                    color: wireloom.forzaStreaming ? "#23e685" : "#94a3b8"
                                    text: forzaDash.carBadge + " | " + forzaDash.liveBadge
                                }

                                Button {
                                    text: wireloom.tr.menuForza + " ▾"
                                    font.pixelSize: 11
                                    onClicked: forzaMenu.popup()
                                    Menu {
                                        id: forzaMenu
                                        MenuItem { text: "Demo 60 Hz"; onTriggered: wireloom.forzaSetDemoHz(60) }
                                        MenuItem { text: "Demo 120 Hz"; onTriggered: wireloom.forzaSetDemoHz(120) }
                                        MenuItem { text: "Demo 144 Hz"; onTriggered: wireloom.forzaSetDemoHz(144) }
                                        MenuItem { text: "Demo 240 Hz"; onTriggered: wireloom.forzaSetDemoHz(240) }
                                        MenuSeparator {}
                                        MenuItem {
                                            text: wireloom.tr.forzaProfileLabel + ": " + wireloom.forzaGameProfile.toUpperCase()
                                            onTriggered: {
                                                var order = ["auto", "fh6", "fh5", "fh4", "fm"]
                                                var idx = order.indexOf(wireloom.forzaGameProfile.toLowerCase())
                                                wireloom.forzaAction("set_options", wireloom.forzaDemoHz, false, false, order[(idx + 1) % order.length])
                                            }
                                        }
                                        MenuItem { text: wireloom.forzaUseImperial ? "mph" : "km/h"; onTriggered: wireloom.forzaAction("set_options", wireloom.forzaDemoHz, true, !wireloom.forzaUseImperial) }
                                        MenuItem { text: wireloom.forzaRecording ? wireloom.tr.forzaCsvStop : wireloom.tr.forzaCsvRec; onTriggered: wireloom.forzaAction("set_options", wireloom.forzaDemoHz, false, false, "", true, !wireloom.forzaRecording) }
                                        MenuItem { text: wireloom.tr.forzaSwapPk; onTriggered: wireloom.forzaSelectDrivers(forzaDash.secondaryDriverId, forzaDash.primaryDriverId) }
                                        MenuItem {
                                            text: wireloom.tr.forzaDriversSelect
                                            onTriggered: {
                                                root.forzaDriverList = forzaDash.activeDrivers()
                                                driverSelectDialog.open()
                                            }
                                        }
                                        MenuItem { text: wireloom.tr.forzaEditCar; onTriggered: root.openPrompt("forza_car", wireloom.tr.forzaEditCar, wireloom.tr.forzaEditCar, "") }
                                        MenuItem { text: wireloom.tr.forzaEditDriver; onTriggered: root.openPrompt("forza_driver", wireloom.tr.forzaEditDriver, wireloom.tr.forzaEditDriver, "") }
                                        MenuItem { text: wireloom.tr.forzaUdpPortsLabel; onTriggered: root.openPrompt("forza_ports", wireloom.tr.forzaUdpPortsLabel, "5300, 5555", wireloom.forzaUdpPortsText) }
                                        MenuSeparator {}
                                        MenuItem { text: wireloom.tr.forzaHud; onTriggered: wireloom.launchForzaHud() }
                                        MenuItem { text: wireloom.tr.forzaHudConfig; onTriggered: hudConfigDialog.open() }
                                        MenuItem { text: wireloom.tr.forzaSendReport; onTriggered: wireloom.forzaAction("send_report", wireloom.forzaDemoHz) }
                                        MenuItem { text: wireloom.tr.forzaMirrorChat; onTriggered: wireloom.forzaChatMirrored = !wireloom.forzaChatMirrored }
                                        MenuItem { text: wireloom.tr.forzaSyncState; onTriggered: wireloom.forzaAction("get_state", wireloom.forzaDemoHz) }
                                        MenuSeparator {}
                                        MenuItem {
                                            text: wireloom.tr.forzaResetStats
                                            onTriggered: root.openDanger("reset_forza", wireloom.tr.confirmResetForza, "")
                                        }
                                    }
                                }
                            }
                        }

                        ForzaDashboardItem {
                            id: forzaDash
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            shmPath: wireloom.forzaShmPath
                            locale: wireloom.effectiveLocale
                        }

                        FrameAnimation {
                            running: root.activeWorkspace === 1 && wireloom.forzaStreaming
                            onTriggered: forzaDash.onVsyncFrame()
                        }
                    }

                    // Forza Collaborative Chat Host (reuses full chatWorkspace!)
                    Rectangle {
                        id: forzaChatHost
                        SplitView.fillWidth: true
                        SplitView.minimumWidth: 320
                        SplitView.fillHeight: true
                        color: "#111724"
                        border.color: "#1e293b"
                    }
                }
            }
        }

        // Zone 5: Full-width 42px Bottom Media Bar (5 unique P0 toggles + Voice/Screen Menus)
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 42
            Layout.minimumHeight: 42
            Layout.maximumHeight: 42
            color: "#101624"
            border.color: "#1e293b"
            border.width: 1

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10; anchors.rightMargin: 10
                spacing: 6

                Button { text: wireloom.voiceActive ? ("● " + wireloom.tr.leaveVoice) : wireloom.tr.joinVoice; font.pixelSize: 11; onClicked: wireloom.voiceAction("toggle_join") }
                Button { text: wireloom.voiceMuted ? ("🔇 " + wireloom.tr.unmute) : wireloom.tr.mute; font.pixelSize: 11; onClicked: wireloom.voiceAction("toggle_mute") }
                Button { text: wireloom.voiceDeafened ? ("🔕 " + wireloom.tr.undeafen) : wireloom.tr.deafen; font.pixelSize: 11; onClicked: wireloom.voiceAction("toggle_deafen") }
                Button { text: wireloom.screenSharing ? ("■ " + wireloom.tr.stopShareShort) : wireloom.tr.startShareShort; font.pixelSize: 11; onClicked: wireloom.screenShareAction("toggle_share", root.shareBitrateMbps, root.shareFps) }
                Button { text: wireloom.screenWatching ? ("■ " + wireloom.tr.stopWatching) : wireloom.tr.watchViewer; font.pixelSize: 11; onClicked: wireloom.screenShareAction("toggle_watch", root.shareBitrateMbps, root.shareFps) }
                Rectangle { width: 1; height: 20; color: "#283140" }
                Button {
                    text: wireloom.tr.menuVoice + " ▾"
                    font.pixelSize: 11
                    onClicked: voiceMenu.popup()
                    Menu {
                        id: voiceMenu
                        MenuItem { text: (wireloom.voicePttMode ? "● " : "") + wireloom.tr.pttMode; onTriggered: wireloom.voiceAction("set_ptt_mode") }
                        MenuItem { text: wireloom.tr.syncVoiceState; onTriggered: wireloom.voiceAction("status") }
                        MenuItem { text: wireloom.tr.toggleRightPane; onTriggered: wireloom.rightPaneCollapsed = !wireloom.rightPaneCollapsed }
                    }
                }
                Button {
                    text: wireloom.tr.menuScreen + " ▾"
                    font.pixelSize: 11
                    onClicked: screenMenu.popup()
                    Menu {
                        id: screenMenu
                        MenuItem { text: wireloom.tr.sharePortal; onTriggered: wireloom.screenShareAction("start_share_portal", root.shareBitrateMbps, root.shareFps) }
                        MenuItem { text: wireloom.tr.shareTest; onTriggered: wireloom.screenShareAction("start_share_test", root.shareBitrateMbps, root.shareFps) }
                        MenuItem { text: wireloom.tr.requestPli; onTriggered: wireloom.screenShareAction("pli", root.shareBitrateMbps, root.shareFps) }
                        MenuItem { text: wireloom.tr.switchTarget + " (" + wireloom.screenTargetLabel + ")"; onTriggered: wireloom.cycleScreenTarget() }
                        MenuItem { text: wireloom.tr.syncScreenState; onTriggered: wireloom.screenShareAction("status", root.shareBitrateMbps, root.shareFps) }
                    }
                }

                Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignRight
                    elide: Text.ElideRight
                    font.pixelSize: 11
                    color: wireloom.actionBanner.length > 0 ? "#fde047" : "#86efac"
                    text: wireloom.actionBanner.length > 0 ? wireloom.actionBanner : wireloom.telemetrySummary
                }
            }
        }
    }

    // Frameless CSD edge resize handles (only active when not maximized)
    MouseArea {
        visible: root.visibility !== Window.Maximized
        anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom
        height: 4; cursorShape: Qt.SizeVerCursor
        onPressed: root.startSystemResize(Qt.BottomEdge)
    }
    MouseArea {
        visible: root.visibility !== Window.Maximized
        anchors.top: parent.top; anchors.bottom: parent.bottom; anchors.right: parent.right
        width: 4; cursorShape: Qt.SizeHorCursor
        onPressed: root.startSystemResize(Qt.RightEdge)
    }
    MouseArea {
        visible: root.visibility !== Window.Maximized
        anchors.right: parent.right; anchors.bottom: parent.bottom
        width: 10; height: 10; cursorShape: Qt.SizeFDiagCursor
        onPressed: root.startSystemResize(Qt.RightEdge | Qt.BottomEdge)
    }

    // Single reusable full Chat Workspace (reparented between Daily Chat and Forza Collaborative Chat)
    Item {
        id: chatWorkspace
        readonly property real chatContentHeight: Math.max(200, chatWorkspace.height - 52)
        readonly property real composerAutoMaxH: Math.max(36, Math.min(150, Math.floor(chatContentHeight * 0.25)))
        readonly property real composerExpandedH: Math.max(160, Math.floor(chatContentHeight * 0.50))
        readonly property bool composerIsMultiLine: composer.lineCount > 1 || composer.contentHeight > 28
        readonly property bool showComposerExpandBtn: composerIsMultiLine || root.composerExpanded
        readonly property real composerTargetH: root.composerExpanded
            ? composerExpandedH
            : Math.max(36, Math.min(composerAutoMaxH, Math.ceil(composer.contentHeight + 16)))
        DropArea {
            anchors.fill: parent
            onDropped: (drop) => {
                if (drop.hasUrls && drop.urls.length > 0) {
                    root.pendingImagePath = drop.urls[0].toString()
                    drop.acceptProposedAction()
                }
            }
        }
        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 8
            spacing: 6

            RowLayout {
                Layout.fillWidth: true
                Label { text: "#" + wireloom.activeChannel; color: "#f1f5f9"; font.bold: true; font.pixelSize: 14 }
                Item { Layout.fillWidth: true }
                TextField {
                    id: searchField
                    Layout.preferredWidth: 190
                    placeholderText: wireloom.tr.searchPlaceholder
                    font.pixelSize: 11
                    onAccepted: wireloom.refreshAll(text, false)
                    MouseArea { anchors.fill: parent; acceptedButtons: Qt.RightButton; onClicked: searchMenu.popup() }
                    Menu {
                        id: searchMenu
                        MenuItem { text: wireloom.tr.menuCut; onTriggered: searchField.cut() }
                        MenuItem { text: wireloom.tr.menuCopy; onTriggered: searchField.copy() }
                        MenuItem { text: wireloom.tr.menuPaste; onTriggered: searchField.paste() }
                        MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: searchField.selectAll() }
                    }
                }
                Button { text: wireloom.tr.search; font.pixelSize: 11; onClicked: wireloom.refreshAll(searchField.text, false) }
            }

            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true

                ListView {
                    id: chatList
                    anchors.fill: parent
                    clip: true
                    spacing: 8
                    model: wireloom.messages
                    ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                    header: Item {
                        width: chatList.width
                        height: wireloom.hasMoreMessages ? 34 : 0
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
                            if (wireloom.hasMoreMessages && maxS > 60 && contentY <= 36) {
                                wireloom.loadOlderMessages()
                            }
                        }
                    }
                    onMovementEnded: {
                        var maxS = Math.max(0, contentHeight - height)
                        root.pinnedToBottom = (maxS <= 2 || atYEnd || contentY >= maxS - 18)
                        wireloom.setWindowReadState(root.active, root.pinnedToBottom)
                    }
                    onHeightChanged: { if (root.pinnedToBottom) Qt.callLater(function() { chatList.positionViewAtEnd() }) }
                    onContentHeightChanged: { if (root.pinnedToBottom) Qt.callLater(function() { chatList.positionViewAtEnd() }) }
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
                        width: ListView.view.width - 10
                        implicitHeight: msgDelegate.implicitHeight + 16
                        radius: 8
                        readonly property bool isHighlighted: root.highlightedEventId.length > 0 && modelData.eventIdHex === root.highlightedEventId
                        color: isHighlighted ? "#163459" : (modelData.canMutate ? "#0f213a" : "#121a29")
                        border.color: isHighlighted ? "#38bdf8" : (modelData.canMutate ? "#1e3d66" : "#1e2b3f")
                        border.width: isHighlighted ? 2 : 1

                        // Card-level right-click menu (works on image-only messages too!)
                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: msgMenu.popup()
                        }

                        Menu {
                            id: msgMenu
                            MenuItem { text: wireloom.tr.menuCopy; enabled: msgBodyEdit.selectedText.length > 0; onTriggered: msgBodyEdit.copy() }
                            MenuItem { text: wireloom.tr.menuCopyMessage; onTriggered: wireloom.copyToClipboard(modelData.body, false) }
                            MenuItem {
                                text: wireloom.tr.menuCopyCode
                                visible: modelData.firstCode && modelData.firstCode.length > 0
                                height: visible ? implicitHeight : 0
                                onTriggered: wireloom.copyToClipboard(modelData.firstCode, true)
                            }
                            MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: msgBodyEdit.selectAll() }
                            MenuItem { text: wireloom.tr.menuToggleTimestamp; onTriggered: root.toggleTimestamp(modelData.eventIdHex) }
                            MenuItem {
                                text: wireloom.tr.reply
                                visible: !modelData.isDeleted
                                height: visible ? implicitHeight : 0
                                onTriggered: {
                                    root.editingEventId = ""
                                    root.replyEventId = modelData.eventIdHex
                                    root.replySender = modelData.sender
                                    root.replyPreview = modelData.body.length > 0 ? modelData.body.replace(/\n/g, " ").slice(0, 60) : ("[Image] " + modelData.attachmentFilename)
                                }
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
                            MenuSeparator { visible: modelData.canMutate }
                            MenuItem {
                                text: wireloom.tr.delete
                                visible: modelData.canMutate
                                height: visible ? implicitHeight : 0
                                onTriggered: root.openDanger("delete_message", wireloom.tr.confirmDeleteMessage, modelData.eventIdHex)
                            }
                        }

                        ColumnLayout {
                            id: msgDelegate
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 4

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 6
                                Label { text: modelData.sender; color: modelData.canMutate ? "#7dd3fc" : "#60a5fa"; font.bold: true; font.pixelSize: 12 }
                                Label {
                                    text: root.isTimestampExpanded(modelData.eventIdHex) ? modelData.fullTime : modelData.shortTime
                                    color: "#94a3b8"
                                    font.pixelSize: 10
                                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.toggleTimestamp(modelData.eventIdHex) }
                                }
                                Label { text: modelData.tag; color: "#fbbf24"; font.pixelSize: 10 }
                                Item { Layout.fillWidth: true }
                                Button {
                                    visible: !modelData.isDeleted
                                    flat: true; text: wireloom.tr.reply; font.pixelSize: 10
                                    onClicked: {
                                        root.editingEventId = ""
                                        root.replyEventId = modelData.eventIdHex
                                        root.replySender = modelData.sender
                                        root.replyPreview = modelData.body.length > 0 ? modelData.body.replace(/\n/g, " ").slice(0, 60) : ("[Image] " + modelData.attachmentFilename)
                                    }
                                }
                                Button {
                                    visible: modelData.firstCode && modelData.firstCode.length > 0
                                    flat: true; text: wireloom.tr.menuCopyCode; font.pixelSize: 10
                                    onClicked: wireloom.copyToClipboard(modelData.firstCode, true)
                                }
                                Button {
                                    visible: modelData.canMutate
                                    flat: true; text: wireloom.tr.edit; font.pixelSize: 10
                                    onClicked: {
                                        root.editingEventId = modelData.eventIdHex
                                        root.editingShortId = modelData.shortId
                                        composer.text = modelData.body
                                    }
                                }
                            }

                            Rectangle {
                                visible: !modelData.isDeleted && modelData.replyToPreview && modelData.replyToPreview.length > 0
                                Layout.fillWidth: true
                                implicitHeight: replyQText.implicitHeight + 8
                                radius: 4
                                color: replyQMouse.containsMouse ? "#1b3050" : "#132035"
                                border.color: "#38bdf8"
                                Label {
                                    id: replyQText
                                    anchors.fill: parent; anchors.margins: 4
                                    text: "↩ " + modelData.replyToSender + ": " + modelData.replyToPreview
                                    color: "#93c5fd"; font.pixelSize: 11; elide: Text.ElideRight
                                }
                                MouseArea {
                                    id: replyQMouse
                                    anchors.fill: parent; hoverEnabled: true
                                    cursorShape: modelData.replyToEventIdHex && modelData.replyToEventIdHex.length > 0 ? Qt.PointingHandCursor : Qt.ArrowCursor
                                    onClicked: root.jumpToMessage(modelData.replyToEventIdHex)
                                }
                            }

                            ColumnLayout {
                                visible: !modelData.isDeleted && modelData.isImage && modelData.attachmentReady && modelData.attachmentLocalPath.length > 0
                                spacing: 4
                                Item {
                                    Layout.preferredWidth: 300
                                    Layout.preferredHeight: 200
                                    Image {
                                        anchors.fill: parent
                                        source: modelData.attachmentLocalPath.length > 0 ? ("file://" + modelData.attachmentLocalPath) : ""
                                        fillMode: Image.PreserveAspectFit
                                        asynchronous: true; cache: true
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: (mouse) => {
                                            if (mouse.button === Qt.RightButton) msgMenu.popup()
                                            else wireloom.openLocalFile(modelData.attachmentLocalPath)
                                        }
                                    }
                                }
                                RowLayout {
                                    spacing: 6
                                    Label { text: modelData.attachmentFilename + " (" + modelData.attachmentSize + ")"; color: "#94a3b8"; font.pixelSize: 11 }
                                    Button {
                                        visible: modelData.attachmentFileIdHex.length > 0
                                        text: wireloom.tr.saveFile
                                        font.pixelSize: 10
                                        onClicked: wireloom.fetchFile(modelData.attachmentFileIdHex, modelData.attachmentFilename)
                                    }
                                }
                            }

                            // Smooth fallback: standard Telegram-style File Attachment Card
                            Rectangle {
                                visible: !modelData.isDeleted
                                    && (modelData.attachmentFileIdHex.length > 0 || modelData.attachmentFilename.length > 0)
                                    && !(modelData.isImage && modelData.attachmentReady && modelData.attachmentLocalPath.length > 0)
                                Layout.maximumWidth: 380
                                implicitWidth: Math.min(380, fileCardRow.implicitWidth + 20)
                                implicitHeight: fileCardRow.implicitHeight + 14
                                radius: 8
                                color: "#0f1726"
                                border.color: "#273549"
                                RowLayout {
                                    id: fileCardRow
                                    anchors.fill: parent
                                    anchors.margins: 8
                                    spacing: 10
                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 2
                                        Label {
                                            text: "📎 " + (modelData.attachmentFilename.length > 0 ? modelData.attachmentFilename : "attachment")
                                            color: "#e2e8f0"; font.pixelSize: 12; elide: Text.ElideRight; Layout.fillWidth: true
                                        }
                                        Label {
                                            text: modelData.attachmentSize
                                                + " · " + (modelData.attachmentMime.length > 0 ? modelData.attachmentMime : "file")
                                                + (modelData.isImage && !modelData.attachmentReady ? (" · " + wireloom.tr.attachmentDownloading) : "")
                                            color: "#94a3b8"; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true
                                        }
                                    }
                                    Button {
                                        visible: modelData.attachmentFileIdHex.length > 0
                                        text: wireloom.tr.saveFile
                                        font.pixelSize: 11
                                        onClicked: wireloom.fetchFile(modelData.attachmentFileIdHex, modelData.attachmentFilename)
                                    }
                                }
                            }

                            TextEdit {
                                id: msgBodyEdit
                                visible: modelData.body.length > 0 || modelData.isDeleted
                                Layout.fillWidth: true
                                readOnly: true; selectByMouse: true
                                textFormat: TextEdit.RichText
                                text: modelData.htmlBody
                                color: "#e2e8f0"
                                selectionColor: "#38bdf8"
                                selectedTextColor: "#0b0f17"
                                font.pixelSize: 13
                                wrapMode: TextEdit.Wrap
                                onLinkActivated: (link) => wireloom.openUrl(link)
                                HoverHandler { cursorShape: msgBodyEdit.hoveredLink.length > 0 ? Qt.PointingHandCursor : Qt.IBeamCursor }
                                MouseArea { anchors.fill: parent; acceptedButtons: Qt.RightButton; onClicked: msgMenu.popup() }
                            }
                        }
                    }
                }

                Rectangle {
                    anchors.top: parent.top; anchors.topMargin: 8
                    anchors.horizontalCenter: parent.horizontalCenter
                    visible: chatList.topVisibleDate.length > 0
                    radius: 14
                    color: "#e6131d2f"; border.color: "#334155"
                    implicitWidth: stickyDateText.implicitWidth + 24
                    implicitHeight: stickyDateText.implicitHeight + 8
                    Label { id: stickyDateText; anchors.centerIn: parent; text: chatList.topVisibleDate; color: "#e2e8f0"; font.pixelSize: 11; font.bold: true }
                }

                Button {
                    anchors.right: parent.right; anchors.bottom: parent.bottom; anchors.margins: 12
                    visible: !chatList.atYEnd && chatList.contentHeight > chatList.height + 4
                    text: root.unreadBelow > 0 ? ("↓ " + root.unreadBelow) : "↓"
                    palette.button: root.unreadBelow > 0 ? wireloom.accentColor : "#334155"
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
                Label { text: wireloom.tr.editingPrefix + " " + root.editingShortId; color: "#fbbf24"; font.pixelSize: 11; Layout.fillWidth: true }
                Button { text: wireloom.tr.cancelEdit; font.pixelSize: 10; onClicked: { root.editingEventId = ""; composer.text = "" } }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: root.replyEventId.length > 0
                Label { text: "↩ " + wireloom.tr.replyingTo + " " + root.replySender + ": " + root.replyPreview; color: "#38bdf8"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideRight }
                Button { text: wireloom.tr.cancelReply; font.pixelSize: 10; onClicked: { root.replyEventId = ""; root.replySender = ""; root.replyPreview = "" } }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: root.pendingImagePath.length > 0
                Label { text: "📎 " + wireloom.tr.imageAttachedPrefix + ": " + root.pendingImagePath; color: "#86efac"; font.pixelSize: 11; Layout.fillWidth: true; elide: Text.ElideMiddle }
                Button { text: "✕"; font.pixelSize: 10; onClicked: root.pendingImagePath = "" }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 6
                Button {
                    text: "+ " + wireloom.tr.attachFile
                    font.pixelSize: 12; font.bold: true
                    Layout.preferredHeight: 36
                    Layout.alignment: Qt.AlignBottom
                    ToolTip.visible: hovered; ToolTip.text: wireloom.tr.pasteImageHint
                    onClicked: imagePickerDialog.open()
                }
                Item {
                    Layout.fillWidth: true
                    Layout.preferredHeight: chatWorkspace.composerTargetH
                    Layout.alignment: Qt.AlignBottom
                    ScrollView {
                        anchors.fill: parent
                        ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                        TextArea {
                            id: composer
                            wrapMode: TextEdit.Wrap
                            font.pixelSize: 13
                            topPadding: 8
                            bottomPadding: 8
                            leftPadding: 10
                            rightPadding: chatWorkspace.showComposerExpandBtn ? 34 : 10
                            placeholderText: wireloom.tr.composerPlaceholder
                            MouseArea { anchors.fill: parent; acceptedButtons: Qt.RightButton; onClicked: composerMenu.popup() }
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
                                        if (pasted.length > 0) root.pendingImagePath = pasted
                                        else composer.paste()
                                    }
                                }
                                MenuItem { text: wireloom.tr.menuSelectAll; onTriggered: composer.selectAll() }
                            }
                            Keys.onPressed: (event) => {
                                if (event.key === Qt.Key_Escape && root.composerExpanded && preeditText.length === 0) {
                                    root.composerExpanded = false
                                    event.accepted = true
                                    return
                                }
                                if ((event.modifiers & Qt.ControlModifier) && event.key === Qt.Key_V) {
                                    var pasted = wireloom.pasteImageFromClipboard()
                                    if (pasted.length > 0) {
                                        root.pendingImagePath = pasted
                                        event.accepted = true
                                    }
                                } else if (event.key === Qt.Key_Enter) {
                                    if (preeditText.length > 0 || (event.modifiers & Qt.ShiftModifier)) {
                                        event.accepted = false
                                    } else {
                                        event.accepted = true
                                        root.submitComposer()
                                    }
                                }
                            }
                            Keys.onReturnPressed: (event) => {
                                if (preeditText.length > 0 || (event.modifiers & Qt.ShiftModifier)) {
                                    event.accepted = false
                                    return
                                }
                                event.accepted = true
                                root.submitComposer()
                            }
                        }
                    }
                    Button {
                        visible: chatWorkspace.showComposerExpandBtn
                        anchors.top: parent.top
                        anchors.right: parent.right
                        anchors.topMargin: 5
                        anchors.rightMargin: 6
                        width: 24
                        height: 22
                        padding: 0
                        flat: true
                        text: root.composerExpanded ? "⤡" : "⤢"
                        font.pixelSize: 11
                        ToolTip.visible: hovered
                        ToolTip.text: root.composerExpanded ? wireloom.tr.collapseComposer : wireloom.tr.expandComposer
                        onClicked: root.composerExpanded = !root.composerExpanded
                    }
                }
                Button {
                    text: root.editingEventId.length > 0 ? wireloom.tr.save : wireloom.tr.send
                    Layout.preferredWidth: 74
                    Layout.preferredHeight: 36
                    Layout.alignment: Qt.AlignBottom
                    onClicked: root.submitComposer()
                }
            }
        }
    }
}
