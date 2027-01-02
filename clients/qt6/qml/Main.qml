import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import WireLoom 1.0

ApplicationWindow {
    id: root
    visible: true
    property var savedWinState: wireloom.loadWindowState()
    property real normalWinWidth: savedWinState.width || 1360
    property real normalWinHeight: savedWinState.height || 880
    property bool winStateReady: false
    width: normalWinWidth
    height: normalWinHeight
    minimumWidth: 980
    minimumHeight: 640
    flags: Qt.Window | Qt.FramelessWindowHint
    color: wireloom.theme.bgL0
    title: "WireLoom — Qt 6 QML"

    Component.onCompleted: {
        reparentChatWorkspace()
        if (savedWinState.maximized) {
            root.showMaximized()
        }
        Qt.callLater(function() { root.winStateReady = true })
    }
    onWidthChanged: {
        if (!winStateReady) return
        if (visibility !== Window.Maximized && visibility !== Window.FullScreen && width >= 640) {
            normalWinWidth = width
            wireloom.scheduleWindowStateSave(normalWinWidth, normalWinHeight, false)
        }
    }
    onHeightChanged: {
        if (!winStateReady) return
        if (visibility !== Window.Maximized && visibility !== Window.FullScreen && height >= 480) {
            normalWinHeight = height
            wireloom.scheduleWindowStateSave(normalWinWidth, normalWinHeight, false)
        }
    }
    onVisibilityChanged: {
        if (!winStateReady) return
        var isMax = (visibility === Window.Maximized)
        if (!isMax && visibility !== Window.FullScreen && width >= 640 && height >= 480) {
            normalWinWidth = width
            normalWinHeight = height
        }
        wireloom.scheduleWindowStateSave(normalWinWidth, normalWinHeight, isMax)
    }

    // Unified dark Obsidian palette for Menus, Dialogs & Popups (zero color-temperature split)
    palette.window: wireloom.theme.bgL3
    palette.windowText: wireloom.theme.textPrimary
    palette.base: wireloom.theme.bgL3
    palette.text: wireloom.theme.textPrimary
    palette.button: wireloom.theme.badgeBg
    palette.buttonText: wireloom.theme.textPrimary
    palette.highlight: wireloom.theme.accentPrimary
    palette.highlightedText: wireloom.theme.accentText
    palette.mid: wireloom.theme.bgL3Hover

    // 0: Chat, 1: Forza, 2: Files, 3: Settings
    property int activeWorkspace: 0
    property string editingEventId: ""
    property string editingShortId: ""
    property string replyEventId: ""
    property string replySender: ""
    property string replyPreview: ""
    property var pendingAttachments: []
    property var lightboxImages: []
    property int lightboxIndex: 0
    property bool lightboxOpen: false
    property int shareBitrateMbps: 50
    property int shareFps: 60
    property var expandedTimestamps: ({})
    property int unreadBelow: 0
    property bool needsChannelScrollRestore: true
    property string lastSavedChannel: "general"
    property bool pinnedToBottom: true
    property bool programmaticScroll: false
    property double programmaticBottomUntilMs: 0
    property bool savedChatPinned: true
    property real savedChatFraction: 1.0
    readonly property bool chatVisibleNow: root.activeWorkspace === 0 || root.activeWorkspace === 1 || root.activeWorkspace === 4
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
    property bool deleteChannelMergeChecked: true
    property var adapterOverrideTarget: ""
    property var forzaDriverList: []

    function appendPendingAttachment(rawPath) {
        var lp = wireloom.toLocalFilePath(rawPath)
        if (!lp || lp.length === 0) return
        var cur = root.pendingAttachments.slice()
        if (cur.indexOf(lp) >= 0) return
        if (cur.length >= 20) return
        cur.push(lp)
        root.pendingAttachments = cur
    }

    function removePendingAttachment(idx) {
        var cur = root.pendingAttachments.slice()
        if (idx >= 0 && idx < cur.length) {
            cur.splice(idx, 1)
            root.pendingAttachments = cur
        }
    }

    function openLightbox(images, startIdx) {
        if (!images || images.length === 0) return
        root.lightboxImages = images
        root.lightboxIndex = Math.max(0, Math.min(startIdx || 0, images.length - 1))
        root.lightboxOpen = true
        lightboxOverlay.forceActiveFocus()
    }

    function closeLightbox() {
        root.lightboxOpen = false
    }

    function lightboxPrev() {
        if (root.lightboxImages.length <= 1) return
        root.lightboxIndex = (root.lightboxIndex + root.lightboxImages.length - 1) % root.lightboxImages.length
    }

    function lightboxNext() {
        if (root.lightboxImages.length <= 1) return
        root.lightboxIndex = (root.lightboxIndex + 1) % root.lightboxImages.length
    }

    function switchWorkspace(ws) {
        if (root.activeWorkspace === ws) return
        var prevHadChat = (root.activeWorkspace === 0 || root.activeWorkspace === 1 || root.activeWorkspace === 4)
        if (prevHadChat && chatList.height > 2) {
            root.savedChatPinned = root.pinnedToBottom
            var ms = Math.max(0, chatList.contentHeight - chatList.height)
            root.savedChatFraction = (ms > 2)
                ? Math.max(0, Math.min(1, (chatList.contentY - chatList.originY) / ms))
                : 1.0
        }
        if (root.activeWorkspace === 1 && ws !== 1) {
            forzaDash.resetRates()
        }
        root.programmaticScroll = true
        root.activeWorkspace = ws
        reparentChatWorkspace()
        var nextHasChat = (ws === 0 || ws === 1 || ws === 4)
        if (nextHasChat) {
            Qt.callLater(restoreChatScrollAfterWorkspaceSwitch)
        } else {
            Qt.callLater(function() { root.programmaticScroll = false })
        }
        if (ws === 1) {
            wireloom.forzaAction("get_state", wireloom.forzaDemoHz)
        } else if (ws === 4) {
            wireloom.gameAction("get_state")
        } else if (ws === 2) {
            wireloom.refreshFiles()
        } else if (ws === 3) {
            wireloom.refreshAdapters(true)
        }
    }

    function restoreChatScrollAfterWorkspaceSwitch() {
        root.programmaticScroll = true
        root.pinnedToBottom = root.savedChatPinned
        if (root.savedChatPinned) {
            root.programmaticBottomUntilMs = Date.now() + 280
            chatList.positionViewAtEnd()
        } else {
            var ms = Math.max(0, chatList.contentHeight - chatList.height)
            chatList.contentY = chatList.originY + root.savedChatFraction * ms
        }
        wireloom.setWindowReadState(root.active, root.pinnedToBottom, root.chatVisibleNow)
        Qt.callLater(function() {
            if (root.savedChatPinned) {
                chatList.positionViewAtEnd()
            }
            root.programmaticScroll = false
        })
    }

    function reparentChatWorkspace() {
        var target = (root.activeWorkspace === 1) ? forzaChatHost
            : ((root.activeWorkspace === 4) ? gamesWorkspaceItem.chatHost : dailyChatHost)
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
        root.deleteChannelMergeChecked = true
        dangerDialog.open()
    }

    function submitComposer() {
        if (composer.preeditText && composer.preeditText.length > 0) return
        if (root.editingEventId.length > 0) {
            wireloom.editMessage(root.editingEventId, composer.text)
            root.editingEventId = ""
        } else {
            wireloom.sendMessageMulti(composer.text, root.replyEventId, root.pendingAttachments)
            root.replyEventId = ""
            root.replySender = ""
            root.replyPreview = ""
            root.pendingAttachments = []
        }
        composer.text = ""
        root.composerExpanded = false
    }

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

    onActiveChanged: wireloom.setWindowReadState(root.active, root.pinnedToBottom, root.chatVisibleNow)
    onChatVisibleNowChanged: wireloom.setWindowReadState(root.active, root.pinnedToBottom, root.chatVisibleNow)

    function isTimestampExpanded(id) { return !!expandedTimestamps[id] }
    function toggleTimestamp(id) {
        var next = Object.assign({}, expandedTimestamps)
        next[id] = !next[id]
        expandedTimestamps = next
    }

    function chatDistFromBottom() {
        var bottomEdge = chatList.originY + chatList.contentHeight
        var viewBottom = chatList.contentY + chatList.height
        return Math.max(0, bottomEdge - viewBottom)
    }

    function scrollChatToBottomNow() {
        root.programmaticScroll = true
        root.pinnedToBottom = true
        root.unreadBelow = 0
        root.programmaticBottomUntilMs = Date.now() + 280
        chatList.positionViewAtEnd()
        wireloom.setWindowReadState(root.active, true, root.chatVisibleNow)
        if (root.active && root.chatVisibleNow) wireloom.dismissChannelNotifications(wireloom.activeChannel)
        Qt.callLater(function() {
            if (root.pinnedToBottom) chatList.positionViewAtEnd()
            root.programmaticScroll = false
        })
    }

    function saveCurrentChannelScroll() {
        var maxScroll = Math.max(0, chatList.contentHeight - chatList.height)
        var dist = chatDistFromBottom()
        var atBottom = maxScroll <= 2 || root.pinnedToBottom || dist <= 24
        var relY = chatList.contentY - chatList.originY
        var frac = maxScroll <= 2 ? 1.0 : Math.min(1.0, Math.max(0.0, relY / maxScroll))
        wireloom.saveChannelScroll(root.lastSavedChannel, atBottom, frac)
    }

    function restoreScrollPosition() {
        var sc = wireloom.getChannelScroll(wireloom.activeChannel)
        var maxScroll = Math.max(0, chatList.contentHeight - chatList.height)
        if (sc.hasSaved && !sc.atBottom && maxScroll > 2) {
            root.programmaticScroll = true
            root.pinnedToBottom = false
            chatList.contentY = chatList.originY + sc.fraction * maxScroll
            Qt.callLater(function() { root.programmaticScroll = false })
        } else {
            scrollChatToBottomNow()
            return
        }
        wireloom.setWindowReadState(root.active, root.pinnedToBottom, root.chatVisibleNow)
    }

    onClosing: {
        saveCurrentChannelScroll()
        persistSplitSizes()
        var isMax = (visibility === Window.Maximized)
        if (!isMax && visibility !== Window.FullScreen && width >= 640 && height >= 480) {
            normalWinWidth = width
            normalWinHeight = height
        }
        wireloom.flushWindowState(normalWinWidth, normalWinHeight, isMax)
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
                Qt.callLater(root.scrollChatToBottomNow)
            }
        }
        function onChatMessageArrived(isSelf) {
            if (root.pinnedToBottom || isSelf) {
                root.pinnedToBottom = true
                root.unreadBelow = 0
                if (root.active) wireloom.dismissChannelNotifications(wireloom.activeChannel)
                Qt.callLater(root.scrollChatToBottomNow)
            } else {
                root.unreadBelow = root.unreadBelow + 1
            }
        }
    }

    FileDialog {
        id: imagePickerDialog
        title: wireloom.tr.pickFile
        fileMode: FileDialog.OpenFiles
        nameFilters: ["All Files (*)", "Images (*.png *.jpg *.jpeg *.webp *.gif *.bmp *.jxl *.heic *.heif *.avif)"]
        onAccepted: {
            var files = selectedFiles
            if (files && files.length > 0) {
                for (var i = 0; i < files.length; i++) {
                    root.appendPendingAttachment(files[i].toString())
                }
            } else if (selectedFile) {
                root.appendPendingAttachment(selectedFile.toString())
            }
        }
    }

    FileDialog {
        id: saveLightboxDialog
        title: wireloom.tr.lightboxSaveOriginal
        fileMode: FileDialog.SaveFile
        onAccepted: {
            if (root.lightboxImages.length > 0 && root.lightboxIndex < root.lightboxImages.length) {
                wireloom.saveFileCopy(root.lightboxImages[root.lightboxIndex].localPath, selectedFile.toString())
            }
        }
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
        background: Rectangle {
            radius: 10
            color: wireloom.theme.bgL3
            border.color: wireloom.theme.borderHi
            border.width: 1
        }
        onAccepted: {
            var v = promptInput.text.trim()
            if (root.promptKind === "create_channel" && v.length > 0) {
                root.saveCurrentChannelScroll()
                root.needsChannelScrollRestore = true
                wireloom.createChannel(v)
            } else if (root.promptKind === "rename_channel" && v.length > 0) {
                wireloom.renameChannel(root.promptExtra, v)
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
                color: wireloom.theme.textPrimary
                background: Rectangle {
                    radius: 6
                    color: wireloom.theme.bgL2
                    border.color: promptInput.activeFocus ? wireloom.theme.focusBorder : wireloom.theme.borderHi
                }
                onAccepted: promptDialog.accept()
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Item { Layout.fillWidth: true }
                Button {
                    text: wireloom.tr.cancel
                    palette.button: wireloom.theme.badgeBg
                    palette.buttonText: wireloom.theme.badgeText
                    onClicked: promptDialog.reject()
                }
                Button {
                    text: root.promptKind === "create_channel" ? wireloom.tr.createBtn : (root.promptKind === "rename_channel" ? wireloom.tr.save : wireloom.tr.confirmAction)
                    palette.button: wireloom.theme.accentPrimary
                    palette.buttonText: wireloom.theme.accentText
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
                    text: wireloom.tr.forzaHudMinimap + ": " + (wireloom.forzaHudShowMinimap ? "ON" : "OFF")
                    onClicked: wireloom.forzaHudShowMinimap = !wireloom.forzaHudShowMinimap
                }
                Button {
                    Layout.fillWidth: true
                    text: wireloom.tr.forzaHudLock + ": " + (wireloom.forzaHudLocked ? "ON" : "OFF")
                    onClicked: wireloom.forzaHudLocked = !wireloom.forzaHudLocked
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Button {
                    text: wireloom.tr.forzaHudResetPos
                    onClicked: { wireloom.launchForzaHud(true); hudConfigDialog.close() }
                }
                Item { Layout.fillWidth: true }
                Button {
                    text: wireloom.tr.forzaHud
                    onClicked: { wireloom.launchForzaHud(false); hudConfigDialog.close() }
                }
            }
        }
    }

    // Unified destructive confirmation dialog (covers all 6 danger: true actions + default-checked merge checkbox)
    Dialog {
        id: dangerDialog
        modal: true
        anchors.centerIn: parent
        width: 460
        title: wireloom.tr.confirmAction
        background: Rectangle {
            radius: 10
            color: wireloom.theme.bgL3
            border.color: wireloom.theme.borderHi
            border.width: 1
        }
        ColumnLayout {
            width: parent.width
            spacing: 12
            Label {
                text: root.dangerText
                color: wireloom.theme.textPrimary
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            CheckBox {
                visible: root.dangerKind === "delete_channel"
                checked: root.deleteChannelMergeChecked
                onToggled: root.deleteChannelMergeChecked = checked
                text: wireloom.tr.deleteChannelMergePrefix + " (#" + wireloom.defaultChannelName + ")"
                palette.windowText: wireloom.theme.textPrimary
                Layout.fillWidth: true
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Item { Layout.fillWidth: true }
                Button {
                    text: wireloom.tr.cancel
                    palette.button: wireloom.theme.badgeBg
                    palette.buttonText: wireloom.theme.badgeText
                    onClicked: dangerDialog.close()
                }
                Button {
                    text: root.dangerKind === "delete_channel" ? wireloom.tr.confirmDeleteChannelBtn : wireloom.tr.confirmAction
                    palette.button: wireloom.theme.semDanger
                    palette.buttonText: "#ffffff"
                    onClicked: {
                        dangerDialog.close()
                        if (root.dangerKind === "delete_channel") {
                            root.saveCurrentChannelScroll()
                            if (wireloom.activeChannel === root.dangerPayload) {
                                root.lastSavedChannel = "general"
                                root.needsChannelScrollRestore = true
                            }
                            wireloom.deleteChannel(root.dangerPayload, root.deleteChannelMergeChecked)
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
    // [56px Nav Rail | Workspace Body]
    // [Full-width Bottom Status & Media Bar]
    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // Zone 1: Single-row 40px Custom CSD Title & Header Bar (optically aligned 28px controls + vector icons, no Channel menu)
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            Layout.minimumHeight: 40
            Layout.maximumHeight: 40
            color: wireloom.theme.bgL0
            border.color: wireloom.theme.borderRest
            border.width: 1

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 10
                anchors.rightMargin: 6
                spacing: 6

                // Draggable CSD title region (double-click to maximize/restore, right-click for window menu)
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
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: titlebarWinMenu.popup()
                    }
                    Menu {
                        id: titlebarWinMenu
                        MenuItem {
                            text: wireloom.tr.winMenuRestore
                            enabled: root.visibility === Window.Maximized
                            onTriggered: root.showNormal()
                        }
                        MenuItem {
                            text: wireloom.tr.winMenuMaximize
                            enabled: root.visibility !== Window.Maximized
                            onTriggered: root.showMaximized()
                        }
                        MenuItem {
                            text: wireloom.tr.winMenuMinimize
                            onTriggered: root.showMinimized()
                        }
                        MenuSeparator {}
                        MenuItem {
                            text: wireloom.tr.winMenuClose
                            onTriggered: root.close()
                        }
                    }
                    RowLayout {
                        anchors.fill: parent
                        spacing: 8
                        // 18x18 crisp vector W brand mark
                        Canvas {
                            Layout.preferredWidth: 18
                            Layout.preferredHeight: 18
                            Layout.alignment: Qt.AlignVCenter
                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                ctx.fillStyle = "#18181f"
                                ctx.strokeStyle = "#3f3f46"
                                ctx.lineWidth = 1
                                ctx.beginPath()
                                ctx.roundedRect(0.5, 0.5, 17, 17, 4, 4)
                                ctx.fill()
                                ctx.stroke()
                                ctx.strokeStyle = "#38bdf8"
                                ctx.lineWidth = 1.8
                                ctx.lineCap = "round"
                                ctx.lineJoin = "round"
                                ctx.beginPath()
                                ctx.moveTo(4, 5.5)
                                ctx.lineTo(6.3, 12.8)
                                ctx.lineTo(9, 8.2)
                                ctx.lineTo(11.7, 12.8)
                                ctx.lineTo(14, 5.5)
                                ctx.stroke()
                            }
                        }
                        Label {
                            text: "WireLoom — Qt 6"
                            color: wireloom.theme.textPrimary
                            font.weight: Font.DemiBold
                            font.pixelSize: 13
                            Layout.alignment: Qt.AlignVCenter
                        }
                        Rectangle {
                            width: 7; height: 7; radius: 4
                            color: wireloom.connectionStatusColor
                            Layout.alignment: Qt.AlignVCenter
                        }
                        Label {
                            text: wireloom.connectionStatus
                            color: wireloom.connectionStatusColor
                            font.weight: Font.DemiBold
                            font.pixelSize: 12
                            Layout.alignment: Qt.AlignVCenter
                        }
                        Label {
                            text: wireloom.nodeSummary
                            color: wireloom.theme.textSecondary
                            font.pixelSize: 12
                            Layout.fillWidth: true
                            Layout.alignment: Qt.AlignVCenter
                            elide: Text.ElideRight
                        }
                    }
                }

                Button {
                    id: clusterTopBtn
                    implicitHeight: 28
                    topPadding: 0
                    bottomPadding: 0
                    leftPadding: 10
                    rightPadding: 10
                    Layout.alignment: Qt.AlignVCenter
                    hoverEnabled: true
                    background: Rectangle {
                        radius: 6
                        color: clusterTopBtn.hovered ? wireloom.theme.bgL3Hover : wireloom.theme.badgeBg
                        border.color: wireloom.theme.borderRest
                    }
                    contentItem: Item {
                        implicitWidth: clRow.implicitWidth
                        implicitHeight: 28
                        Row {
                            id: clRow
                            spacing: 4
                            anchors.centerIn: parent
                            Label {
                                text: wireloom.tr.menuCluster
                                color: wireloom.theme.textPrimary
                                font.pixelSize: 12
                                anchors.verticalCenter: parent.verticalCenter
                            }
                            Canvas {
                                width: 10; height: 10
                                anchors.verticalCenter: parent.verticalCenter
                                onPaint: {
                                    var ctx = getContext("2d")
                                    ctx.clearRect(0, 0, width, height)
                                    ctx.strokeStyle = "#c8cbd3"
                                    ctx.lineWidth = 1.4
                                    ctx.lineCap = "round"; ctx.lineJoin = "round"
                                    ctx.beginPath()
                                    ctx.moveTo(2, 3.5); ctx.lineTo(5, 6.8); ctx.lineTo(8, 3.5)
                                    ctx.stroke()
                                }
                            }
                        }
                    }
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
                    id: leftPaneToggleBtn
                    implicitWidth: 28; implicitHeight: 28
                    padding: 0
                    Layout.alignment: Qt.AlignVCenter
                    checked: !wireloom.leftPaneCollapsed
                    visible: root.activeWorkspace === 0
                    hoverEnabled: true
                    ToolTip.visible: hovered
                    ToolTip.text: wireloom.tr.toggleLeftPane
                    background: Rectangle {
                        radius: 6
                        color: leftPaneToggleBtn.hovered ? wireloom.theme.bgL3Hover : (leftPaneToggleBtn.checked ? wireloom.theme.badgeBg : "transparent")
                        border.color: wireloom.theme.borderRest
                    }
                    contentItem: Item {
                        implicitWidth: 28; implicitHeight: 28
                        Canvas {
                            anchors.centerIn: parent; width: 14; height: 14
                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                ctx.strokeStyle = "#c8cbd3"; ctx.lineWidth = 1.2
                                ctx.strokeRect(1.5, 2.5, 11, 9)
                                ctx.fillStyle = "#c8cbd3"
                                ctx.fillRect(1.5, 2.5, 3.8, 9)
                            }
                        }
                    }
                    onClicked: wireloom.leftPaneCollapsed = !wireloom.leftPaneCollapsed
                }

                Button {
                    id: rightPaneToggleBtn
                    implicitWidth: 28; implicitHeight: 28
                    padding: 0
                    Layout.alignment: Qt.AlignVCenter
                    checked: !wireloom.rightPaneCollapsed
                    visible: root.activeWorkspace === 0
                    hoverEnabled: true
                    ToolTip.visible: hovered
                    ToolTip.text: wireloom.tr.toggleRightPane
                    background: Rectangle {
                        radius: 6
                        color: rightPaneToggleBtn.hovered ? wireloom.theme.bgL3Hover : (rightPaneToggleBtn.checked ? wireloom.theme.badgeBg : "transparent")
                        border.color: wireloom.theme.borderRest
                    }
                    contentItem: Item {
                        implicitWidth: 28; implicitHeight: 28
                        Canvas {
                            anchors.centerIn: parent; width: 14; height: 14
                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                ctx.strokeStyle = "#c8cbd3"; ctx.lineWidth = 1.2
                                ctx.strokeRect(1.5, 2.5, 11, 9)
                                ctx.fillStyle = "#c8cbd3"
                                ctx.fillRect(8.7, 2.5, 3.8, 9)
                            }
                        }
                    }
                    onClicked: wireloom.rightPaneCollapsed = !wireloom.rightPaneCollapsed
                }

                Button {
                    id: moreTopBtn
                    implicitWidth: 28; implicitHeight: 28
                    padding: 0
                    Layout.alignment: Qt.AlignVCenter
                    hoverEnabled: true
                    background: Rectangle {
                        radius: 6
                        color: moreTopBtn.hovered ? wireloom.theme.bgL3Hover : wireloom.theme.badgeBg
                        border.color: wireloom.theme.borderRest
                    }
                    contentItem: Item {
                        implicitWidth: 28; implicitHeight: 28
                        Canvas {
                            anchors.centerIn: parent; width: 14; height: 14
                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                ctx.fillStyle = "#c8cbd3"
                                var xs = [3, 7, 11]
                                for (var i = 0; i < 3; i++) {
                                    ctx.beginPath(); ctx.arc(xs[i], 7, 1.3, 0, Math.PI * 2); ctx.fill()
                                }
                            }
                        }
                    }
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

                // Custom Vector CSD Window Controls (exact centered Canvas paths, never font glyphs; neutral default, danger-red hover for Close)
                Rectangle { width: 1; height: 18; color: wireloom.theme.borderHi; Layout.alignment: Qt.AlignVCenter }
                Button {
                    id: winMinBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    Layout.alignment: Qt.AlignVCenter
                    background: Rectangle { radius: 6; color: winMinBtn.pressed ? wireloom.theme.bgL3Hover : (winMinBtn.hovered ? wireloom.theme.badgeBg : "transparent") }
                    contentItem: Canvas {
                        anchors.centerIn: parent; width: 12; height: 12
                        property bool isHov: winMinBtn.hovered
                        onIsHovChanged: requestPaint()
                        onPaint: {
                            var ctx = getContext("2d")
                            ctx.clearRect(0, 0, width, height)
                            ctx.strokeStyle = isHov ? "#ffffff" : "#c8cbd3"
                            ctx.lineWidth = 1.3; ctx.lineCap = "round"
                            ctx.beginPath(); ctx.moveTo(1.5, 6); ctx.lineTo(10.5, 6); ctx.stroke()
                        }
                    }
                    onClicked: root.showMinimized()
                }
                Button {
                    id: winMaxBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    Layout.alignment: Qt.AlignVCenter
                    background: Rectangle { radius: 6; color: winMaxBtn.pressed ? wireloom.theme.bgL3Hover : (winMaxBtn.hovered ? wireloom.theme.badgeBg : "transparent") }
                    contentItem: Canvas {
                        anchors.centerIn: parent; width: 12; height: 12
                        property bool isMax: root.visibility === Window.Maximized
                        property bool isHov: winMaxBtn.hovered
                        onIsMaxChanged: requestPaint()
                        onIsHovChanged: requestPaint()
                        onPaint: {
                            var ctx = getContext("2d")
                            ctx.clearRect(0, 0, width, height)
                            ctx.strokeStyle = isHov ? "#ffffff" : "#c8cbd3"
                            ctx.lineWidth = 1.25
                            if (isMax) {
                                ctx.strokeRect(3.5, 1.5, 7, 7)
                                ctx.fillStyle = wireloom.theme.bgL0
                                ctx.fillRect(1.5, 3.5, 7, 7)
                                ctx.strokeRect(1.5, 3.5, 7, 7)
                            } else {
                                ctx.strokeRect(2, 2, 8, 8)
                            }
                        }
                    }
                    onClicked: {
                        if (root.visibility === Window.Maximized) root.showNormal()
                        else root.showMaximized()
                    }
                }
                Button {
                    id: winCloseBtn
                    implicitWidth: 32; implicitHeight: 28; flat: true; hoverEnabled: true
                    Layout.alignment: Qt.AlignVCenter
                    background: Rectangle { radius: 6; color: winCloseBtn.pressed ? "#b91c1c" : (winCloseBtn.hovered ? wireloom.theme.semDanger : "transparent") }
                    contentItem: Canvas {
                        anchors.centerIn: parent; width: 12; height: 12
                        property bool isHov: winCloseBtn.hovered
                        onIsHovChanged: requestPaint()
                        onPaint: {
                            var ctx = getContext("2d")
                            ctx.clearRect(0, 0, width, height)
                            ctx.strokeStyle = isHov ? "#ffffff" : "#c8cbd3"
                            ctx.lineWidth = 1.35; ctx.lineCap = "round"
                            ctx.beginPath()
                            ctx.moveTo(2.2, 2.2); ctx.lineTo(9.8, 9.8)
                            ctx.moveTo(9.8, 2.2); ctx.lineTo(2.2, 9.8)
                            ctx.stroke()
                        }
                    }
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
                color: wireloom.theme.bgL0
                border.color: wireloom.theme.borderRest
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
                            { ws: 4, icon: "♟", lbl: wireloom.tr.navGames, iconPx: 16 },
                            { ws: 2, icon: "📁", lbl: wireloom.tr.navFiles, iconPx: 15 }
                        ]
                        Button {
                            id: navBtn
                            Layout.fillWidth: true
                            implicitHeight: 46
                            padding: 0
                            hoverEnabled: true
                            checked: root.activeWorkspace === modelData.ws
                            onClicked: root.switchWorkspace(modelData.ws)
                            background: Rectangle {
                                radius: 8
                                color: navBtn.checked
                                    ? wireloom.theme.accentPrimary
                                    : (navBtn.hovered ? wireloom.theme.bgL3Hover : "transparent")
                                border.width: 0
                            }
                            contentItem: Item {
                                Column {
                                    anchors.centerIn: parent
                                    spacing: 1
                                    Label {
                                        text: modelData.icon
                                        font.pixelSize: modelData.iconPx
                                        color: navBtn.checked ? wireloom.theme.accentText : wireloom.theme.textPrimary
                                        anchors.horizontalCenter: parent.horizontalCenter
                                    }
                                    Label {
                                        text: modelData.lbl
                                        font.pixelSize: 9
                                        color: navBtn.checked ? wireloom.theme.accentText : wireloom.theme.textSecondary
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        elide: Text.ElideRight
                                    }
                                }
                                Rectangle {
                                    visible: modelData.ws === 4 && wireloom.gameTurnAlert
                                    width: 7; height: 7; radius: 3.5
                                    color: "#F59E0B"
                                    anchors.top: parent.top; anchors.right: parent.right
                                    anchors.topMargin: 4; anchors.rightMargin: 5
                                }
                            }
                        }
                    }

                    Item { Layout.fillHeight: true }

                    Button {
                        id: navSettingsBtn
                        Layout.fillWidth: true
                        implicitHeight: 46
                        padding: 0
                        hoverEnabled: true
                        checked: root.activeWorkspace === 3
                        onClicked: root.switchWorkspace(3)
                        background: Rectangle {
                            radius: 8
                            color: navSettingsBtn.checked
                                ? wireloom.theme.accentPrimary
                                : (navSettingsBtn.hovered ? wireloom.theme.bgL3Hover : "transparent")
                            border.width: 0
                        }
                        contentItem: Item {
                            Column {
                                anchors.centerIn: parent
                                spacing: 1
                                Label {
                                    text: "⚙"
                                    font.pixelSize: 15
                                    color: navSettingsBtn.checked ? wireloom.theme.accentText : wireloom.theme.textPrimary
                                    anchors.horizontalCenter: parent.horizontalCenter
                                }
                                Label {
                                    text: wireloom.tr.navSettings
                                    font.pixelSize: 9
                                    color: navSettingsBtn.checked ? wireloom.theme.accentText : wireloom.theme.textSecondary
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
            }

            // Main Area: StackLayout isolating Daily (index 0), Forza (index 1), Games (index 2)
            StackLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                currentIndex: root.activeWorkspace === 1 ? 1 : (root.activeWorkspace === 4 ? 2 : 0)

                // --- Daily 3-Pane SplitView ---
                SplitView {
                    id: dailySplit
                    orientation: Qt.Horizontal
                    handle: Rectangle {
                        implicitWidth: 6
                        color: SplitHandle.pressed ? wireloom.theme.accentPrimary : (SplitHandle.hovered ? wireloom.theme.bgL3Hover : wireloom.theme.bgL0)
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
                        color: wireloom.theme.bgL1
                        border.color: wireloom.theme.borderRest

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

                            Label { text: wireloom.tr.channels; color: wireloom.theme.textSecondary; font.bold: true; font.pixelSize: 11 }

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
                                    readonly property bool isDefaultCh: modelData.id === "general"
                                    color: isActiveCh ? wireloom.theme.accentSoftBg : (chMouse.containsMouse ? wireloom.theme.bgL3Hover : wireloom.theme.bgL3)
                                    border.color: isActiveCh ? wireloom.theme.accentBorder : wireloom.theme.borderRest
                                    Label {
                                        anchors.verticalCenter: parent.verticalCenter
                                        anchors.left: parent.left; anchors.leftMargin: 10
                                        anchors.right: parent.right; anchors.rightMargin: 10
                                        text: "# " + modelData.name
                                        color: isActiveCh ? wireloom.theme.textPrimary : wireloom.theme.textSecondary
                                        font.bold: isActiveCh
                                        font.pixelSize: 12
                                        elide: Text.ElideRight
                                    }
                                    MouseArea {
                                        id: chMouse
                                        anchors.fill: parent
                                        hoverEnabled: true
                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: (mouse) => {
                                            if (mouse.button === Qt.RightButton) {
                                                chCtxMenu.popup()
                                                return
                                            }
                                            root.saveCurrentChannelScroll()
                                            root.lastSavedChannel = modelData.id
                                            root.editingEventId = ""
                                            root.unreadBelow = 0
                                            root.needsChannelScrollRestore = true
                                            wireloom.selectChannel(modelData.id)
                                        }
                                    }
                                    Menu {
                                        id: chCtxMenu
                                        MenuItem {
                                            text: wireloom.tr.loadOlderMessages
                                            onTriggered: {
                                                if (wireloom.activeChannel !== modelData.id) {
                                                    root.saveCurrentChannelScroll()
                                                    root.lastSavedChannel = modelData.id
                                                    root.needsChannelScrollRestore = true
                                                    wireloom.selectChannel(modelData.id)
                                                } else {
                                                    wireloom.loadOlderMessages()
                                                }
                                            }
                                        }
                                        MenuItem {
                                            text: wireloom.tr.refresh
                                            onTriggered: wireloom.refreshAll(searchField.text, false)
                                        }
                                        MenuItem {
                                            text: wireloom.tr.renameChannel
                                            onTriggered: root.openPrompt("rename_channel", wireloom.tr.renameChannelTitle, wireloom.tr.renameChannelPlaceholder, modelData.name, modelData.id)
                                        }
                                        MenuSeparator {}
                                        Menu {
                                            title: wireloom.tr.channelManageSubmenu
                                            MenuItem {
                                                text: isDefaultCh ? (wireloom.tr.deleteChannelBtn + " (" + wireloom.tr.defaultChannelNoDeleteTip + ")") : wireloom.tr.deleteChannelBtn
                                                enabled: !isDefaultCh
                                                onTriggered: root.openDanger("delete_channel", wireloom.tr.deleteChannelPrefix + " #" + modelData.name + "?", modelData.id)
                                            }
                                        }
                                    }
                                }
                            }

                            Rectangle { Layout.fillWidth: true; height: 1; color: wireloom.theme.borderRest }

                            // Peers header + list (guaranteed >= 60% of sidebar height)
                            RowLayout {
                                Layout.fillWidth: true
                                Label { text: wireloom.tr.peersHeader; color: wireloom.theme.textSecondary; font.bold: true; font.pixelSize: 11; Layout.fillWidth: true }
                                Label { text: "" + leftPane.filteredPeers.length; color: wireloom.theme.textMuted; font.pixelSize: 11 }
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
                                    color: peerMouse.containsMouse ? wireloom.theme.bgL3Hover : wireloom.theme.bgL3
                                    border.color: wireloom.theme.borderRest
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
                                            Label { text: modelData.online ? "●" : "○"; color: modelData.online ? wireloom.theme.semConnected : wireloom.theme.textMuted; font.pixelSize: 10 }
                                            Label { text: modelData.name; color: wireloom.theme.textPrimary; font.bold: true; font.pixelSize: 12; Layout.fillWidth: true; elide: Text.ElideRight }
                                            Rectangle {
                                                radius: 4
                                                color: wireloom.theme.badgeBg
                                                implicitWidth: roleLbl.implicitWidth + 10
                                                implicitHeight: roleLbl.implicitHeight + 2
                                                Label { id: roleLbl; anchors.centerIn: parent; text: modelData.role; color: wireloom.theme.badgeText; font.pixelSize: 10 }
                                            }
                                        }
                                        Label { text: modelData.metrics; color: wireloom.theme.textSecondary; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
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
                        color: wireloom.theme.bgL2
                        border.color: wireloom.theme.borderRest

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
                                        color: wireloom.theme.bgL3
                                        border.color: wireloom.theme.borderRest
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

                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 10
                                        Rectangle {
                                            width: 44; height: 44; radius: 22
                                            color: wireloom.selfAvatarBg
                                            border.width: 0
                                            Image {
                                                id: selfAvImg
                                                anchors.fill: parent
                                                visible: wireloom.selfAvatarPath.length > 0
                                                source: wireloom.selfAvatarPath.length > 0 ? ("image://avatar/" + encodeURIComponent(wireloom.selfAvatarPath)) : ""
                                                sourceSize: Qt.size(88, 88)
                                                cache: false
                                            }
                                            Label {
                                                anchors.centerIn: parent
                                                visible: !selfAvImg.visible || selfAvImg.status !== Image.Ready
                                                text: wireloom.localDisplayName.length > 0 ? wireloom.localDisplayName.charAt(0).toUpperCase() : "?"
                                                color: wireloom.selfAvatarFg
                                                font.pixelSize: 18
                                                font.bold: true
                                            }
                                        }
                                        Button {
                                            text: wireloom.tr.uploadAvatar
                                            font.pixelSize: 12
                                            onClicked: avatarPickerDialog.open()
                                        }
                                        Button {
                                            text: wireloom.tr.resetAvatar
                                            font.pixelSize: 12
                                            onClicked: wireloom.setAvatar("")
                                        }
                                        FileDialog {
                                            id: avatarPickerDialog
                                            title: wireloom.tr.uploadAvatar
                                            nameFilters: ["Images (*.png *.jpg *.jpeg *.webp *.gif *.bmp *.jxl *.heic *.heif *.avif)", "All files (*)"]
                                            onAccepted: wireloom.setAvatar(selectedFile)
                                        }
                                    }

                                    Rectangle { Layout.fillWidth: true; height: 1; color: wireloom.theme.borderRest }
                                    Label { text: wireloom.tr.accentColorHeader; color: wireloom.theme.textPrimary; font.pixelSize: 12 }
                                    Flow {
                                        Layout.fillWidth: true
                                        spacing: 6
                                        Repeater {
                                            model: wireloom.accentPresets
                                            Button {
                                                text: (wireloom.accentColor === modelData.hex ? "● " : "") + modelData.label
                                                palette.button: modelData.hex
                                                palette.buttonText: modelData.fg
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
                                            palette.button: wireloom.theme.accentPrimary
                                            palette.buttonText: wireloom.theme.accentText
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
                                            color: wireloom.theme.bgL3
                                            border.color: wireloom.theme.borderRest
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
                        color: wireloom.theme.bgL1
                        border.color: wireloom.theme.borderRest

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
                            color: wireloom.theme.bgL0
                            border.color: wireloom.theme.borderRest
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 8; anchors.rightMargin: 8
                                spacing: 5

                                Button { text: wireloom.forzaUdpListening ? wireloom.tr.forzaUdpStop : wireloom.tr.forzaUdpStart; font.pixelSize: 11; onClicked: wireloom.forzaAction(wireloom.forzaUdpListening ? "stop_udp" : "start_udp", wireloom.forzaDemoHz) }
                                Button {
                                    text: (wireloom.forzaAutoReset ? "● " : "") + wireloom.tr.forzaAutoReset
                                    font.pixelSize: 11
                                    checked: wireloom.forzaAutoReset
                                    onClicked: wireloom.setForzaAutoReset(!wireloom.forzaAutoReset)
                                }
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
                        color: wireloom.theme.bgL2
                        border.color: wireloom.theme.borderRest
                    }
                }

                // --- Games Workspace (index 2, FH6-aligned!) ---
                GamesWorkspace {
                    id: gamesWorkspaceItem
                }
            }
        }

        // Zone 5: Full-width 42px Bottom Media Bar (5 unique P0 toggles + Voice/Screen Menus)
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 42
            Layout.minimumHeight: 42
            Layout.maximumHeight: 42
            color: wireloom.theme.bgL0
            border.color: wireloom.theme.borderRest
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
                    for (var i = 0; i < drop.urls.length; i++) {
                        root.appendPendingAttachment(drop.urls[i].toString())
                    }
                    drop.acceptProposedAction()
                }
            }
        }
        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 0
            spacing: 6

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 8
                Layout.leftMargin: 8
                Layout.rightMargin: 8
                Label { text: "#" + wireloom.activeChannelName; color: wireloom.theme.textPrimary; font.bold: true; font.pixelSize: 14 }
                Item { Layout.fillWidth: true }
                TextField {
                    id: searchField
                    Layout.preferredWidth: 190
                    placeholderText: wireloom.tr.searchPlaceholder
                    color: wireloom.theme.textPrimary
                    font.pixelSize: 11
                    background: Rectangle {
                        radius: 6
                        color: wireloom.theme.bgL3
                        border.color: searchField.activeFocus ? wireloom.theme.focusBorder : wireloom.theme.borderRest
                    }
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
                Button {
                    text: wireloom.tr.search
                    font.pixelSize: 11
                    palette.button: wireloom.theme.badgeBg
                    palette.buttonText: wireloom.theme.badgeText
                    onClicked: wireloom.refreshAll(searchField.text, false)
                }
            }

            Item {
                Layout.fillWidth: true
                Layout.fillHeight: true

                ListView {
                    id: chatList
                    anchors.fill: parent
                    clip: true
                    spacing: 8
                    leftMargin: 8
                    rightMargin: 12
                    topMargin: 2
                    bottomMargin: 4
                    model: wireloom.messages
                    ScrollBar.vertical: ScrollBar {
                        id: chatVBar
                        policy: ScrollBar.AsNeeded
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.bottom: parent.bottom
                        onPressedChanged: {
                            if (pressed) {
                                root.programmaticBottomUntilMs = 0
                                var dist = root.chatDistFromBottom()
                                if (dist > 24) {
                                    root.pinnedToBottom = false
                                    wireloom.setWindowReadState(root.active, false, root.chatVisibleNow)
                                }
                            }
                        }
                    }
                    header: Item {
                        width: chatList.width - chatList.leftMargin - chatList.rightMargin
                        height: wireloom.hasMoreMessages ? 34 : 0
                        visible: wireloom.hasMoreMessages
                        Button {
                            anchors.centerIn: parent
                            text: "↑ " + wireloom.tr.loadOlderMessages
                            font.pixelSize: 11
                            onClicked: wireloom.loadOlderMessages()
                        }
                    }

                    // Strict Sticky-Bottom state machine:
                    // React to ALL user-driven contentY changes (wheel, trackpad, scrollbar drag, keys)
                    // without requiring `moving || flicking`, compute true distance using `originY`,
                    // and NEVER snap back on contentHeight changes while reading history!
                    onContentYChanged: {
                        if (root.programmaticScroll || !chatList.visible || chatList.height <= 2) return
                        var maxS = Math.max(0, contentHeight - height)
                        var dist = root.chatDistFromBottom()
                        if (Date.now() < root.programmaticBottomUntilMs) {
                            root.pinnedToBottom = true
                            root.unreadBelow = 0
                            if (maxS > 2 && dist > 24) {
                                root.programmaticScroll = true
                                chatList.positionViewAtEnd()
                                root.programmaticScroll = false
                            } else {
                                root.programmaticBottomUntilMs = 0
                            }
                            return
                        }
                        if (maxS <= 2) {
                            root.pinnedToBottom = true
                            root.unreadBelow = 0
                        } else if (dist > 24) {
                            if (root.pinnedToBottom) {
                                root.pinnedToBottom = false
                                wireloom.setWindowReadState(root.active, false, root.chatVisibleNow)
                            }
                        } else {
                            if (!root.pinnedToBottom) {
                                root.pinnedToBottom = true
                                root.unreadBelow = 0
                                wireloom.setWindowReadState(root.active, true, root.chatVisibleNow)
                                if (root.active && root.chatVisibleNow) wireloom.dismissChannelNotifications(wireloom.activeChannel)
                            }
                        }
                        if (wireloom.hasMoreMessages && maxS > 60 && (contentY - originY) <= 36) {
                            wireloom.loadOlderMessages()
                        }
                    }
                    onMovementEnded: {
                        if (root.programmaticScroll || Date.now() < root.programmaticBottomUntilMs) return
                        var maxS = Math.max(0, contentHeight - height)
                        var dist = root.chatDistFromBottom()
                        root.pinnedToBottom = (maxS <= 2 || dist <= 24)
                        if (root.pinnedToBottom) {
                            root.unreadBelow = 0
                            if (root.active && root.chatVisibleNow) wireloom.dismissChannelNotifications(wireloom.activeChannel)
                        }
                        wireloom.setWindowReadState(root.active, root.pinnedToBottom, root.chatVisibleNow)
                    }

                    readonly property string topVisibleDate: {
                        if (root.pinnedToBottom || count === 0) return ""
                        var idx = indexAt(12, contentY + 10)
                        if (idx < 0) idx = 0
                        if (idx >= wireloom.messages.length) idx = wireloom.messages.length - 1
                        return wireloom.messages[idx].dateLabel || ""
                    }

                    delegate: Rectangle {
                        id: msgCard
                        width: ListView.view.width - ListView.view.leftMargin - ListView.view.rightMargin
                        implicitHeight: msgDelegate.implicitHeight + 16
                        radius: 8
                        readonly property var readyImagesList: modelData.readyImages || []
                        readonly property bool albumIsSingle: readyImagesList.length === 1
                        readonly property bool isHighlighted: root.highlightedEventId.length > 0 && modelData.eventIdHex === root.highlightedEventId
                        color: isHighlighted ? wireloom.theme.accentSoftBg : (modelData.canMutate ? wireloom.theme.bubbleSelf : wireloom.theme.bubblePeer)
                        border.color: isHighlighted ? wireloom.theme.accentPrimary : (modelData.canMutate ? wireloom.theme.bubbleSelfBorder : wireloom.theme.bubblePeerBorder)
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
                                Rectangle {
                                    width: 24; height: 24; radius: 12
                                    color: modelData.senderAvatarBg || "#3B82F6"
                                    border.width: 0
                                    Image {
                                        id: msgAvImg
                                        anchors.fill: parent
                                        visible: modelData.senderAvatarPath && modelData.senderAvatarPath.length > 0
                                        source: visible ? ("image://avatar/" + encodeURIComponent(modelData.senderAvatarPath)) : ""
                                        sourceSize: Qt.size(48, 48)
                                        cache: true
                                    }
                                    Label {
                                        anchors.centerIn: parent
                                        visible: !msgAvImg.visible || msgAvImg.status !== Image.Ready
                                        text: modelData.senderInitial || "?"
                                        color: modelData.senderAvatarFg || "#FFFFFF"
                                        font.pixelSize: 11
                                        font.bold: true
                                    }
                                }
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

                            // Adaptive Telegram/Discord Media Album Grid (1..9+ tiles, borderless Cover crop, +N badge, opens Lightbox)
                            Rectangle {
                                visible: !modelData.isDeleted && modelData.albumRows && modelData.albumRows.length > 0
                                Layout.maximumWidth: 440
                                Layout.preferredWidth: Math.min(440, msgDelegate.width)
                                implicitHeight: albumCol.implicitHeight
                                radius: 10
                                color: "transparent"
                                clip: true
                                Column {
                                    id: albumCol
                                    width: parent.width
                                    spacing: 3
                                    Repeater {
                                        model: modelData.albumRows || []
                                        Row {
                                            width: albumCol.width
                                            spacing: 3
                                            readonly property int rowH: modelData.rowHeight || 160
                                            readonly property var rowItems: modelData.items || []
                                            readonly property real tileW: rowItems.length > 0 ? Math.floor((width - 3 * (rowItems.length - 1)) / rowItems.length) : width
                                            Repeater {
                                                model: rowItems
                                                Item {
                                                    width: tileW
                                                    height: rowH
                                                    clip: true
                                                    Image {
                                                        anchors.fill: parent
                                                        source: (modelData.thumbPath && modelData.thumbPath.length > 0)
                                                            ? ("file://" + modelData.thumbPath)
                                                            : (modelData.localPath && modelData.localPath.length > 0 ? ("file://" + modelData.localPath) : "")
                                                        fillMode: (msgCard.ListView.view && modelData && parent.parent.rowItems.length === 1 && (msgDelegate.parent ? true : true)) ? (msgCard.albumIsSingle ? Image.PreserveAspectFit : Image.PreserveAspectCrop) : Image.PreserveAspectCrop
                                                        asynchronous: true
                                                        cache: true
                                                        sourceSize.width: 512
                                                    }
                                                    Rectangle {
                                                        visible: modelData.overflowText && modelData.overflowText.length > 0
                                                        anchors.fill: parent
                                                        color: "#a609090b"
                                                        Label {
                                                            anchors.centerIn: parent
                                                            text: modelData.overflowText || ""
                                                            color: "#ffffff"
                                                            font.bold: true
                                                            font.pixelSize: 22
                                                        }
                                                    }
                                                    MouseArea {
                                                        anchors.fill: parent
                                                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                                                        cursorShape: Qt.PointingHandCursor
                                                        onClicked: (mouse) => {
                                                            if (mouse.button === Qt.RightButton) msgMenu.popup()
                                                            else root.openLightbox(msgCard.readyImagesList, modelData.imgIdx || 0)
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Non-image or syncing attachments rendered cleanly below the album
                            Repeater {
                                model: !modelData.isDeleted && modelData.fileCards ? modelData.fileCards : []
                                Rectangle {
                                    Layout.maximumWidth: 420
                                    implicitWidth: Math.min(420, fileCardRow.implicitWidth + 20)
                                    implicitHeight: fileCardRow.implicitHeight + 14
                                    radius: 8
                                    color: wireloom.theme.bgL1
                                    border.color: wireloom.theme.borderRest
                                    RowLayout {
                                        id: fileCardRow
                                        anchors.fill: parent
                                        anchors.margins: 8
                                        spacing: 10
                                        ColumnLayout {
                                            Layout.fillWidth: true
                                            spacing: 2
                                            Label {
                                                text: "📎 " + (modelData.filename || "attachment")
                                                color: wireloom.theme.textPrimary; font.pixelSize: 12; elide: Text.ElideRight; Layout.fillWidth: true
                                            }
                                            Label {
                                                text: (modelData.sizeLabel || "")
                                                    + " · " + (modelData.mime || "file")
                                                    + (modelData.imageTooLarge
                                                        ? (" · " + (modelData.imageWidth || 0) + "×" + (modelData.imageHeight || 0) + " · " + wireloom.tr.imageTooLargeNote)
                                                        : (modelData.isImage && !modelData.ready ? (" · " + wireloom.tr.attachmentDownloading) : ""))
                                                color: wireloom.theme.textSecondary; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true
                                            }
                                        }
                                        Button {
                                            visible: modelData.imageTooLarge && modelData.localPath && modelData.localPath.length > 0
                                            text: wireloom.tr.openFile
                                            font.pixelSize: 11
                                            palette.button: wireloom.theme.badgeBg
                                            palette.buttonText: wireloom.theme.badgeText
                                            onClicked: wireloom.openImage(modelData.localPath)
                                        }
                                        Button {
                                            visible: modelData.fileIdHex && modelData.fileIdHex.length > 0
                                            text: wireloom.tr.saveFile
                                            font.pixelSize: 11
                                            palette.button: wireloom.theme.badgeBg
                                            palette.buttonText: wireloom.theme.badgeText
                                            onClicked: wireloom.fetchFile(modelData.fileIdHex, modelData.filename)
                                        }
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
                    color: wireloom.theme.bgL3; border.color: wireloom.theme.borderHi
                    implicitWidth: stickyDateText.implicitWidth + 24
                    implicitHeight: stickyDateText.implicitHeight + 8
                    Label { id: stickyDateText; anchors.centerIn: parent; text: chatList.topVisibleDate; color: wireloom.theme.textPrimary; font.pixelSize: 11; font.bold: true }
                }

                Button {
                    anchors.right: parent.right; anchors.bottom: parent.bottom; anchors.margins: 12
                    visible: !root.pinnedToBottom && chatList.contentHeight > chatList.height + 4
                    text: root.unreadBelow > 0 ? ("↓ " + root.unreadBelow) : "↓"
                    palette.button: root.unreadBelow > 0 ? wireloom.theme.accentPrimary : wireloom.theme.badgeBg
                    palette.buttonText: root.unreadBelow > 0 ? wireloom.theme.accentText : wireloom.theme.badgeText
                    onClicked: {
                        root.scrollChatToBottomNow()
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

            // Pending Multi-Attachment Preview Strip (thumbnails with × remove + compact file chips)
            Flickable {
                Layout.fillWidth: true
                Layout.preferredHeight: root.pendingAttachments.length > 0 ? 64 : 0
                visible: root.pendingAttachments.length > 0
                contentWidth: pendingStripRow.implicitWidth
                contentHeight: 60
                clip: true
                Row {
                    id: pendingStripRow
                    spacing: 8
                    Repeater {
                        model: root.pendingAttachments
                        Item {
                            readonly property bool isImgFile: wireloom.isLikelyImagePath(modelData)
                            width: isImgFile ? 58 : Math.min(200, chipRow.implicitWidth + 16)
                            height: 58
                            Rectangle {
                                anchors.fill: parent
                                radius: 8
                                color: wireloom.theme.bgL3
                                border.color: wireloom.theme.borderHi
                                clip: true
                                Image {
                                    visible: isImgFile
                                    anchors.fill: parent
                                    source: isImgFile ? ("file://" + modelData) : ""
                                    fillMode: Image.PreserveAspectCrop
                                    asynchronous: true
                                    sourceSize.width: 120
                                    sourceSize.height: 120
                                }
                                RowLayout {
                                    id: chipRow
                                    visible: !isImgFile
                                    anchors.verticalCenter: parent.verticalCenter
                                    anchors.left: parent.left; anchors.leftMargin: 8
                                    anchors.right: parent.right; anchors.rightMargin: 24
                                    spacing: 4
                                    Label {
                                        text: "📎 " + wireloom.basenameOf(modelData)
                                        color: wireloom.theme.textPrimary
                                        font.pixelSize: 11
                                        elide: Text.ElideMiddle
                                        Layout.fillWidth: true
                                    }
                                }
                                Rectangle {
                                    anchors.top: parent.top; anchors.right: parent.right; anchors.margins: 3
                                    width: 18; height: 18; radius: 9
                                    color: "#cc09090b"
                                    Label { anchors.centerIn: parent; text: "×"; color: "#ffffff"; font.pixelSize: 12; font.bold: true }
                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: root.removePendingAttachment(index)
                                    }
                                }
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 6
                Button {
                    id: attachComposerBtn
                    text: "+ " + wireloom.tr.attachFile
                    font.pixelSize: 12; font.bold: true
                    padding: 0; leftPadding: 10; rightPadding: 10
                    Layout.preferredHeight: 36
                    Layout.alignment: Qt.AlignBottom
                    hoverEnabled: true
                    background: Rectangle {
                        radius: 8
                        color: attachComposerBtn.down ? wireloom.theme.badgeBg : (attachComposerBtn.hovered ? wireloom.theme.bgL3Hover : "transparent")
                        border.width: 0
                    }
                    contentItem: Item {
                        implicitWidth: attLbl.implicitWidth
                        implicitHeight: 36
                        Label {
                            id: attLbl
                            anchors.centerIn: parent
                            text: attachComposerBtn.text
                            color: attachComposerBtn.hovered ? wireloom.theme.textPrimary : wireloom.theme.textSecondary
                            font.pixelSize: 12; font.bold: true
                        }
                    }
                    ToolTip.visible: hovered; ToolTip.text: wireloom.tr.pasteImageHint
                    onClicked: imagePickerDialog.open()
                }
                Rectangle {
                    Layout.fillWidth: true
                    Layout.preferredHeight: chatWorkspace.composerTargetH
                    Layout.alignment: Qt.AlignBottom
                    radius: 8
                    color: wireloom.theme.bgL3
                    border.color: composer.activeFocus ? wireloom.theme.focusBorder : wireloom.theme.borderRest
                    border.width: 1
                    ScrollView {
                        anchors.fill: parent
                        ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                        TextArea {
                            id: composer
                            wrapMode: TextEdit.Wrap
                            font.pixelSize: 13
                            color: wireloom.theme.textPrimary
                            placeholderTextColor: wireloom.theme.textMuted
                            background: null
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
                                        if (pasted.length > 0) root.appendPendingAttachment(pasted)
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
                                        root.appendPendingAttachment(pasted)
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
                    id: sendComposerBtn
                    text: root.editingEventId.length > 0 ? wireloom.tr.save : wireloom.tr.send
                    padding: 0; leftPadding: 12; rightPadding: 12
                    Layout.preferredWidth: 74
                    Layout.preferredHeight: 36
                    Layout.alignment: Qt.AlignBottom
                    hoverEnabled: true
                    readonly property bool hasDraft: composer.text.trim().length > 0 || root.pendingAttachments.length > 0
                    background: Rectangle {
                        radius: 8
                        color: sendComposerBtn.down ? wireloom.theme.badgeBg : (sendComposerBtn.hovered ? wireloom.theme.bgL3Hover : "transparent")
                        border.width: 0
                    }
                    contentItem: Item {
                        implicitWidth: sendLbl.implicitWidth
                        implicitHeight: 36
                        Label {
                            id: sendLbl
                            anchors.centerIn: parent
                            text: sendComposerBtn.text
                            color: sendComposerBtn.hasDraft ? wireloom.theme.accentLabel : wireloom.theme.textSecondary
                            font.pixelSize: 12; font.bold: true
                        }
                    }
                    onClicked: root.submitComposer()
                }
            }
        }
    }

    // Full-window In-App Lightbox Gallery Overlay (← / →, Esc, 2 / 6, Save Original, Open Externally)
    Rectangle {
        id: lightboxOverlay
        anchors.fill: parent
        z: 999
        visible: root.lightboxOpen && root.lightboxImages.length > 0
        color: "#e809090b"
        focus: visible
        readonly property var curImg: (root.lightboxImages.length > 0 && root.lightboxIndex < root.lightboxImages.length)
            ? root.lightboxImages[root.lightboxIndex] : ({ localPath: "", filename: "", sizeLabel: "" })

        Keys.onEscapePressed: root.closeLightbox()
        Keys.onLeftPressed: root.lightboxPrev()
        Keys.onRightPressed: root.lightboxNext()

        MouseArea {
            anchors.fill: parent
            onClicked: root.closeLightbox()
        }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 20
            spacing: 12

            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                Label {
                    text: (root.lightboxIndex + 1) + " / " + root.lightboxImages.length
                    color: "#ffffff"
                    font.bold: true
                    font.pixelSize: 14
                }
                Label {
                    text: (lightboxOverlay.curImg.filename || "") + " (" + (lightboxOverlay.curImg.sizeLabel || "") + ")"
                    color: wireloom.theme.textSecondary
                    font.pixelSize: 12
                    Layout.fillWidth: true
                    elide: Text.ElideMiddle
                }
                Button {
                    text: wireloom.tr.lightboxSaveOriginal
                    font.pixelSize: 12
                    palette.button: wireloom.theme.badgeBg
                    palette.buttonText: wireloom.theme.textPrimary
                    onClicked: {
                        saveLightboxDialog.currentFile = lightboxOverlay.curImg.filename || "image.png"
                        saveLightboxDialog.open()
                    }
                }
                Button {
                    text: wireloom.tr.lightboxOpenExternal
                    font.pixelSize: 12
                    palette.button: wireloom.theme.badgeBg
                    palette.buttonText: wireloom.theme.textPrimary
                    onClicked: wireloom.openLocalFile(lightboxOverlay.curImg.localPath)
                }
                Button {
                    text: wireloom.tr.lightboxClose
                    font.pixelSize: 12
                    palette.button: wireloom.theme.semDanger
                    palette.buttonText: "#ffffff"
                    onClicked: root.closeLightbox()
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 12
                Button {
                    visible: root.lightboxImages.length > 1
                    text: "‹"
                    font.pixelSize: 24
                    implicitWidth: 44; implicitHeight: 64
                    palette.button: wireloom.theme.bgL3
                    palette.buttonText: "#ffffff"
                    onClicked: root.lightboxPrev()
                }
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Image {
                        anchors.fill: parent
                        source: (lightboxOverlay.curImg.previewPath && lightboxOverlay.curImg.previewPath.length > 0)
                            ? ("file://" + lightboxOverlay.curImg.previewPath)
                            : (lightboxOverlay.curImg.localPath ? ("file://" + lightboxOverlay.curImg.localPath) : "")
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        sourceSize.width: 2048
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: {} // absorb clicks on image itself
                    }
                }
                Button {
                    visible: root.lightboxImages.length > 1
                    text: "›"
                    font.pixelSize: 24
                    implicitWidth: 44; implicitHeight: 64
                    palette.button: wireloom.theme.bgL3
                    palette.buttonText: "#ffffff"
                    onClicked: root.lightboxNext()
                }
            }
        }
    }
}
