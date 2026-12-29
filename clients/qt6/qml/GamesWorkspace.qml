import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: gamesRoot
    property alias chatHost: gamesChatHost
    property int selectedSq: -1
    property int panelTab: 0
    property bool panelOpen: true
    property bool chatOpen: true

    readonly property var gs: wireloom.gameState
    readonly property bool isGomoku: (gs.activeGame || "xiangqi") === "gomoku"
    readonly property bool narrow: width < 1120

    onGsChanged: {
        selectedSq = -1
        boardCanvas.requestPaint()
        sparkCanvas.requestPaint()
    }

    function xqPieceChar(pc) {
        var mag = Math.abs(pc)
        if (mag < 10) return "暗"
        var typ = mag - 10
        var red = ["", "帅", "仕", "相", "马", "车", "炮", "兵"]
        var blk = ["", "将", "士", "象", "马", "车", "炮", "卒"]
        return (pc > 0 ? red[typ] : blk[typ]) || ""
    }

    function xqSlotCorner(sq, isRed) {
        var back = [5, 4, 3, 2, 1, 2, 3, 4, 5]
        var typ = 0
        if (sq < 9) typ = back[sq]
        else if (sq >= 81) typ = back[sq - 81]
        else if (sq === 19 || sq === 25 || sq === 64 || sq === 70) typ = 6
        else if ((sq >= 27 && sq <= 35 && (sq - 27) % 2 === 0) || (sq >= 54 && sq <= 62 && (sq - 54) % 2 === 0)) typ = 7
        var red = ["", "帅", "仕", "相", "马", "车", "炮", "兵"]
        var blk = ["", "将", "士", "象", "马", "车", "炮", "卒"]
        return (isRed ? red[typ] : blk[typ]) || ""
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        // Left Main Game Stage
        Rectangle {
            Layout.fillWidth: true
            Layout.fillHeight: true
            color: wireloom.theme.bgL2

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                // 1. Compact Top Control Bar
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 42
                    color: wireloom.theme.bgL1

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 10; anchors.rightMargin: 10
                        spacing: 5

                        Button {
                            text: wireloom.tr.gameXiangqi; font.pixelSize: 11
                            highlighted: !gamesRoot.isGomoku
                            onClicked: wireloom.gameAction("select_game", "xiangqi")
                        }
                        Button {
                            text: wireloom.tr.gameGomoku; font.pixelSize: 11
                            highlighted: gamesRoot.isGomoku
                            onClicked: wireloom.gameAction("select_game", "gomoku")
                        }
                        Button {
                            text: wireloom.tr.gameModeAi; font.pixelSize: 11
                            highlighted: (gamesRoot.gs.playMode || 0) === 0
                            onClicked: wireloom.gameAction("set_mode", "", 0, 0, 0)
                        }
                        Button {
                            text: wireloom.tr.gameModeLocal; font.pixelSize: 11
                            highlighted: (gamesRoot.gs.playMode || 0) === 1
                            onClicked: wireloom.gameAction("set_mode", "", 0, 0, 1)
                        }
                        Button {
                            text: wireloom.tr.gameModeOnline; font.pixelSize: 11
                            highlighted: (gamesRoot.gs.playMode || 0) === 2
                            onClicked: wireloom.gameAction("set_mode", "", 0, 0, 2)
                        }
                        Button {
                            text: gamesRoot.isGomoku ? wireloom.tr.gmFreestyle : wireloom.tr.xqNormal
                            font.pixelSize: 11
                            highlighted: (gamesRoot.gs.variant || 0) === 0
                            onClicked: wireloom.gameAction("set_variant", "", 0, 0, 0)
                        }
                        Button {
                            text: gamesRoot.isGomoku ? wireloom.tr.gmRenju : wireloom.tr.xqSemiBlind
                            font.pixelSize: 11
                            highlighted: (gamesRoot.gs.variant || 0) === 1
                            onClicked: wireloom.gameAction("set_variant", "", 0, 0, 1)
                        }
                        Button {
                            visible: !gamesRoot.isGomoku
                            text: wireloom.tr.xqFullBlind; font.pixelSize: 11
                            highlighted: (gamesRoot.gs.variant || 0) === 2
                            onClicked: wireloom.gameAction("set_variant", "", 0, 0, 2)
                        }
                        Button {
                            text: gamesRoot.isGomoku
                                ? ((gamesRoot.gs.humanSide || 1) >= 0 ? wireloom.tr.gameSideBlack : wireloom.tr.gameSideWhite)
                                : ((gamesRoot.gs.humanSide || 1) >= 0 ? wireloom.tr.gameSideRed : wireloom.tr.gameSideBlack)
                            font.pixelSize: 11
                            onClicked: wireloom.gameAction("set_human_side", "", 0, 0, (gamesRoot.gs.humanSide || 1) >= 0 ? -1 : 1)
                        }
                        Button {
                            text: "-"; font.pixelSize: 11; implicitWidth: 26
                            onClicked: wireloom.gameAction("set_ai_level", "", 0, 0, Math.max(1, (gamesRoot.gs.aiLevel || 5) - 1))
                        }
                        Label {
                            text: "Lv." + (gamesRoot.gs.aiLevel || 5)
                            color: wireloom.theme.textPrimary; font.pixelSize: 11
                        }
                        Button {
                            text: "+"; font.pixelSize: 11; implicitWidth: 26
                            onClicked: wireloom.gameAction("set_ai_level", "", 0, 0, Math.min(10, (gamesRoot.gs.aiLevel || 5) + 1))
                        }
                        Button {
                            text: wireloom.tr.gameAutoAssist; font.pixelSize: 11
                            enabled: !!gamesRoot.gs.assistAllowed
                            highlighted: !!gamesRoot.gs.autoAssist && !!gamesRoot.gs.assistAllowed
                            onClicked: wireloom.gameAction("set_auto_assist", "", 0, 0, 0, !gamesRoot.gs.autoAssist)
                        }
                        Item { Layout.fillWidth: true }
                        Label {
                            text: gamesRoot.gs.isOver ? ("⚑ " + (gamesRoot.gs.reason || ""))
                                : (gamesRoot.gs.thinking ? "⏳ 思考中..."
                                : (gamesRoot.gs.inCheck ? "⚡ 将军!"
                                : (gamesRoot.isGomoku ? ((gamesRoot.gs.sideToMove || 1) > 0 ? "● 黑方落子" : "○ 白方落子")
                                : ((gamesRoot.gs.sideToMove || 1) > 0 ? "红方走棋" : "黑方走棋"))))
                            color: (gamesRoot.gs.isOver || gamesRoot.gs.inCheck) ? "#F59E0B" : wireloom.theme.accentText
                            font.pixelSize: 11; font.bold: true
                        }
                        Button {
                            text: wireloom.tr.gameTogglePanel; font.pixelSize: 11
                            highlighted: gamesRoot.panelOpen && (!gamesRoot.narrow || !gamesRoot.chatOpen)
                            onClicked: {
                                if (gamesRoot.narrow) {
                                    gamesRoot.panelOpen = !gamesRoot.panelOpen
                                    if (gamesRoot.panelOpen) gamesRoot.chatOpen = false
                                } else {
                                    gamesRoot.panelOpen = !gamesRoot.panelOpen
                                }
                            }
                        }
                        Button {
                            text: wireloom.tr.gameToggleChat; font.pixelSize: 11
                            highlighted: gamesRoot.chatOpen
                            onClicked: {
                                if (gamesRoot.narrow) {
                                    gamesRoot.chatOpen = !gamesRoot.chatOpen
                                    if (gamesRoot.chatOpen) gamesRoot.panelOpen = false
                                } else {
                                    gamesRoot.chatOpen = !gamesRoot.chatOpen
                                }
                            }
                        }
                    }
                }

                // 2. Online Room / Invite Bar
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 36
                    visible: (gamesRoot.gs.playMode || 0) === 2 || ((gamesRoot.gs.channelRooms || []).length > 0)
                    color: wireloom.theme.bgL1

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 10; anchors.rightMargin: 10
                        spacing: 6
                        Button {
                            text: wireloom.tr.gameOnlineInvite; font.pixelSize: 11; highlighted: true
                            onClicked: wireloom.gameAction("create_online_room", "", 0, 0, gamesRoot.gs.humanSide || 1)
                        }
                        Button {
                            text: wireloom.tr.gameSendToChat; font.pixelSize: 11
                            onClicked: wireloom.gameAction("send_summary_to_chat")
                        }
                        Button {
                            visible: (gamesRoot.gs.activeRoomId || "").length > 0
                            text: wireloom.tr.gameOnlineLeave; font.pixelSize: 11
                            onClicked: wireloom.gameAction("leave_online_room", "", 0, 0, 0, false, gamesRoot.gs.activeRoomId || "")
                        }
                        Repeater {
                            model: gamesRoot.gs.channelRooms || []
                            RowLayout {
                                spacing: 4
                                Label {
                                    text: (modelData.gameId === "gomoku" ? "五子棋 " : "象棋 ") + (modelData.first || "?") + " vs " + (modelData.second || "?")
                                    color: wireloom.theme.textPrimary; font.pixelSize: 10
                                }
                                Button {
                                    text: wireloom.tr.gameOnlineJoin; font.pixelSize: 10
                                    onClicked: wireloom.gameAction("join_online_room", "", 0, 0, 1, false, modelData.roomId)
                                }
                                Button {
                                    text: wireloom.tr.gameOnlineWatch; font.pixelSize: 10
                                    onClicked: wireloom.gameAction("join_online_room", "", 0, 0, 0, false, modelData.roomId)
                                }
                            }
                        }
                        Item { Layout.fillWidth: true }
                    }
                }

                // 2b. Pending Undo / Draw Offer Banner (Online)
                Rectangle {
                    Layout.fillWidth: true
                    implicitHeight: 34
                    visible: !!gamesRoot.gs.pendingUndoFrom || !!gamesRoot.gs.pendingDrawFrom
                    color: wireloom.theme.bgL3

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 10; anchors.rightMargin: 10
                        spacing: 8
                        Label {
                            text: !!gamesRoot.gs.pendingUndoFrom
                                ? ((gamesRoot.gs.pendingUndoFrom > 0 ? (gamesRoot.gs.firstPlayerName || "P1") : (gamesRoot.gs.secondPlayerName || "P2")) + " · " + wireloom.tr.gameUndo + "?")
                                : ((gamesRoot.gs.pendingDrawFrom > 0 ? (gamesRoot.gs.firstPlayerName || "P1") : (gamesRoot.gs.secondPlayerName || "P2")) + " · " + wireloom.tr.gameDraw + "?")
                            color: "#F59E0B"; font.pixelSize: 11; font.bold: true
                        }
                        Button {
                            text: wireloom.tr.confirmAction; font.pixelSize: 10; highlighted: true
                            onClicked: wireloom.gameAction(!!gamesRoot.gs.pendingUndoFrom ? "respond_undo" : "respond_draw", "", 0, 0, 0, true)
                        }
                        Button {
                            text: wireloom.tr.cancel; font.pixelSize: 10
                            onClicked: wireloom.gameAction(!!gamesRoot.gs.pendingUndoFrom ? "respond_undo" : "respond_draw", "", 0, 0, 0, false)
                        }
                        Item { Layout.fillWidth: true }
                    }
                }

                // 3. Play Area: Board + Collapsible 4-Tab Panel
                RowLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 0

                    // Board Column
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        Layout.margins: 8
                        spacing: 6

                        RowLayout {
                            Layout.fillWidth: true
                            Label {
                                text: gamesRoot.isGomoku
                                    ? ("○ " + (gamesRoot.gs.secondPlayerName || "白方") + " (" + (gamesRoot.gs.gmWhiteCount || 0) + ")")
                                    : ("黑方 " + (gamesRoot.gs.secondPlayerName || "") + " · 明 " + (gamesRoot.gs.xqBlackRevealed || 0) + " / 暗 " + (gamesRoot.gs.xqBlackHidden || 0))
                                color: wireloom.theme.textSecondary; font.pixelSize: 11
                            }
                            Item { Layout.fillWidth: true }
                            Label {
                                text: gamesRoot.gs.notice || ""
                                color: "#F59E0B"; font.pixelSize: 11
                            }
                        }

                        // Vector Canvas Board
                        Canvas {
                            id: boardCanvas
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            renderTarget: Canvas.FramebufferObject

                            onWidthChanged: requestPaint()
                            onHeightChanged: requestPaint()

                            onPaint: {
                                var ctx = getContext("2d")
                                ctx.clearRect(0, 0, width, height)
                                var st = gamesRoot.gs
                                var flipped = !!st.flipped

                                if (gamesRoot.isGomoku) {
                                    var side = Math.max(80, Math.min(width, height))
                                    var ox = (width - side) * 0.5
                                    var oy = (height - side) * 0.5
                                    var pad = side * 0.055
                                    var cell = (side - pad * 2) / 14.0
                                    var gx0 = ox + pad
                                    var gy0 = oy + pad
                                    var span = cell * 14.0

                                    ctx.fillStyle = "#CFAF7E"
                                    ctx.fillRect(ox, oy, side, side)
                                    ctx.strokeStyle = "#4A3720"
                                    ctx.lineWidth = 1.1
                                    ctx.beginPath()
                                    for (var i = 0; i < 15; i++) {
                                        var d = i * cell
                                        ctx.moveTo(gx0, gy0 + d); ctx.lineTo(gx0 + span, gy0 + d)
                                        ctx.moveTo(gx0 + d, gy0); ctx.lineTo(gx0 + d, gy0 + span)
                                    }
                                    ctx.stroke()

                                    var stars = [[3,3],[3,11],[7,7],[11,3],[11,11]]
                                    ctx.fillStyle = "#3A2A17"
                                    for (var s = 0; s < stars.length; s++) {
                                        ctx.beginPath()
                                        ctx.arc(gx0 + stars[s][0]*cell, gy0 + stars[s][1]*cell, Math.max(2.5, cell*0.12), 0, Math.PI*2)
                                        ctx.fill()
                                    }

                                    var forb = st.gomokuForbidden || []
                                    ctx.strokeStyle = "rgba(220,38,38,0.75)"; ctx.lineWidth = 1.6
                                    for (var fi = 0; fi < forb.length; fi++) {
                                        var fc = forb[fi]; var fr = Math.floor(fc/15); var fcol = fc%15
                                        var vc = flipped ? 14 - fcol : fcol; var vr = flipped ? 14 - fr : fr
                                        var fx = gx0 + vc*cell; var fy = gy0 + vr*cell; var fz = cell*0.2
                                        ctx.beginPath()
                                        ctx.moveTo(fx-fz, fy-fz); ctx.lineTo(fx+fz, fy+fz)
                                        ctx.moveTo(fx+fz, fy-fz); ctx.lineTo(fx-fz, fy+fz)
                                        ctx.stroke()
                                    }

                                    var gb = st.gomokuBoard || []
                                    var sr = cell * 0.44
                                    for (var idx = 0; idx < gb.length && idx < 225; idx++) {
                                        var v = gb[idx]; if (!v) continue
                                        var r = Math.floor(idx/15); var c = idx%15
                                        var vx = gx0 + (flipped ? 14 - c : c)*cell
                                        var vy = gy0 + (flipped ? 14 - r : r)*cell
                                        ctx.fillStyle = "rgba(0,0,0,0.34)"
                                        ctx.beginPath(); ctx.arc(vx+1.4, vy+1.8, sr, 0, Math.PI*2); ctx.fill()
                                        ctx.fillStyle = v > 0 ? "#161619" : "#F4F4F6"
                                        ctx.beginPath(); ctx.arc(vx, vy, sr, 0, Math.PI*2); ctx.fill()
                                        ctx.strokeStyle = v > 0 ? "rgba(255,255,255,0.20)" : "rgba(0,0,0,0.28)"
                                        ctx.lineWidth = 1.1; ctx.stroke()
                                    }

                                    var gmoves = st.gomokuMoves || []
                                    if (gmoves.length > 0) {
                                        var lc = gmoves[gmoves.length - 1].cell
                                        var lr = Math.floor(lc/15); var lcol = lc%15
                                        ctx.fillStyle = "#D97706"
                                        ctx.beginPath()
                                        ctx.arc(gx0 + (flipped ? 14-lcol : lcol)*cell, gy0 + (flipped ? 14-lr : lr)*cell, Math.max(3, cell*0.14), 0, Math.PI*2)
                                        ctx.fill()
                                    }

                                    var wl = st.gomokuWinningLine || []
                                    if (wl.length >= 2) {
                                        var w0 = wl[0]; var w1 = wl[wl.length - 1]
                                        ctx.strokeStyle = "#EF4444"; ctx.lineWidth = Math.max(3, cell*0.13)
                                        ctx.beginPath()
                                        ctx.moveTo(gx0 + (flipped ? 14-(w0%15) : (w0%15))*cell, gy0 + (flipped ? 14-Math.floor(w0/15) : Math.floor(w0/15))*cell)
                                        ctx.lineTo(gx0 + (flipped ? 14-(w1%15) : (w1%15))*cell, gy0 + (flipped ? 14-Math.floor(w1/15) : Math.floor(w1/15))*cell)
                                        ctx.stroke()
                                    }
                                } else {
                                    var xcell = Math.max(16, Math.min(width / 9.4, height / 10.4))
                                    var bw = xcell * 8.0; var bh = xcell * 9.0
                                    var xox = (width - bw) * 0.5; var xoy = (height - bh) * 0.5
                                    var mgn = xcell * 0.58

                                    ctx.fillStyle = "#262626"
                                    ctx.fillRect(xox - mgn - 4, xoy - mgn - 4, bw + (mgn+4)*2, bh + (mgn+4)*2)
                                    ctx.fillStyle = "#D8C39E"
                                    ctx.fillRect(xox - mgn, xoy - mgn, bw + mgn*2, bh + mgn*2)

                                    ctx.strokeStyle = "#5C4428"; ctx.lineWidth = 1.2
                                    ctx.strokeRect(xox, xoy, bw, bh)
                                    ctx.beginPath()
                                    for (var r2 = 0; r2 < 10; r2++) {
                                        ctx.moveTo(xox, xoy + r2*xcell); ctx.lineTo(xox + bw, xoy + r2*xcell)
                                    }
                                    for (var c2 = 0; c2 < 9; c2++) {
                                        var xx = xox + c2*xcell
                                        if (c2 === 0 || c2 === 8) {
                                            ctx.moveTo(xx, xoy); ctx.lineTo(xx, xoy + bh)
                                        } else {
                                            ctx.moveTo(xx, xoy); ctx.lineTo(xx, xoy + 4*xcell)
                                            ctx.moveTo(xx, xoy + 5*xcell); ctx.lineTo(xx, xoy + bh)
                                        }
                                    }
                                    ctx.moveTo(xox+3*xcell, xoy); ctx.lineTo(xox+5*xcell, xoy+2*xcell)
                                    ctx.moveTo(xox+5*xcell, xoy); ctx.lineTo(xox+3*xcell, xoy+2*xcell)
                                    ctx.moveTo(xox+3*xcell, xoy+7*xcell); ctx.lineTo(xox+5*xcell, xoy+9*xcell)
                                    ctx.moveTo(xox+5*xcell, xoy+7*xcell); ctx.lineTo(xox+3*xcell, xoy+9*xcell)
                                    ctx.stroke()

                                    ctx.fillStyle = "#6E5333"
                                    ctx.font = "bold " + Math.round(xcell*0.40) + "px sans-serif"
                                    ctx.textAlign = "center"; ctx.textBaseline = "middle"
                                    ctx.fillText(flipped ? "汉 界" : "楚 河", xox + 2*xcell, xoy + 4.5*xcell)
                                    ctx.fillText(flipped ? "楚 河" : "汉 界", xox + 6*xcell, xoy + 4.5*xcell)

                                    if (gamesRoot.selectedSq >= 0) {
                                        var sc = flipped ? 8 - (gamesRoot.selectedSq%9) : (gamesRoot.selectedSq%9)
                                        var sr2 = flipped ? 9 - Math.floor(gamesRoot.selectedSq/9) : Math.floor(gamesRoot.selectedSq/9)
                                        ctx.strokeStyle = "#22C55E"; ctx.lineWidth = 2.8
                                        ctx.beginPath(); ctx.arc(xox + sc*xcell, xoy + sr2*xcell, xcell*0.47, 0, Math.PI*2); ctx.stroke()
                                    }

                                    var xb = st.xiangqiBoard || []
                                    var pr = xcell * 0.42
                                    for (var sq = 0; sq < xb.length && sq < 90; sq++) {
                                        var pc = xb[sq]; if (!pc) continue
                                        var pr2 = Math.floor(sq/9); var pc2 = sq%9
                                        var cx = xox + (flipped ? 8-pc2 : pc2)*xcell
                                        var cy = xoy + (flipped ? 9-pr2 : pr2)*xcell
                                        var isRed = pc > 0; var isHid = Math.abs(pc) < 10

                                        ctx.fillStyle = "rgba(0,0,0,0.30)"
                                        ctx.beginPath(); ctx.arc(cx+1.2, cy+1.8, pr, 0, Math.PI*2); ctx.fill()
                                        ctx.fillStyle = isHid ? (isRed ? "#5A2323" : "#25282E") : "#F5EBD6"
                                        ctx.beginPath(); ctx.arc(cx, cy, pr, 0, Math.PI*2); ctx.fill()
                                        var ink = isHid ? "#F5EBD6" : (isRed ? "#B91C1C" : "#18181B")
                                        ctx.strokeStyle = ink; ctx.lineWidth = 1.8; ctx.stroke()
                                        ctx.fillStyle = ink
                                        ctx.font = "bold " + Math.round(xcell*0.45) + "px sans-serif"
                                        ctx.fillText(gamesRoot.xqPieceChar(pc), cx, cy + 1)

                                        if (isHid) {
                                            var corner = gamesRoot.xqSlotCorner(sq, isRed)
                                            if (corner.length > 0) {
                                                ctx.fillStyle = "#FDE68A"
                                                ctx.font = "bold " + Math.max(8, Math.round(xcell*0.21)) + "px sans-serif"
                                                ctx.fillText(corner, cx + pr*0.48, cy - pr*0.46)
                                            }
                                        }
                                    }

                                    var cands = st.candidates || []
                                    if (st.assistAllowed && cands.length > 0) {
                                        var f0 = cands[0].from; var t0 = cands[0].to
                                        if (f0 >= 0 && t0 >= 0) {
                                            var fx0 = xox + (flipped ? 8-(f0%9) : (f0%9))*xcell
                                            var fy0 = xoy + (flipped ? 9-Math.floor(f0/9) : Math.floor(f0/9))*xcell
                                            var tx0 = xox + (flipped ? 8-(t0%9) : (t0%9))*xcell
                                            var ty0 = xoy + (flipped ? 9-Math.floor(t0/9) : Math.floor(t0/9))*xcell
                                            ctx.strokeStyle = wireloom.theme.accentPrimary; ctx.lineWidth = 4
                                            ctx.beginPath(); ctx.moveTo(fx0, fy0); ctx.lineTo(tx0, ty0); ctx.stroke()
                                            ctx.fillStyle = wireloom.theme.accentPrimary
                                            ctx.beginPath(); ctx.arc(tx0, ty0, 6, 0, Math.PI*2); ctx.fill()
                                        }
                                    }
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                onClicked: function(mouse) {
                                    var st = gamesRoot.gs
                                    if (st.isOver || st.thinking) return
                                    var flipped = !!st.flipped
                                    if (gamesRoot.isGomoku) {
                                        var side = Math.max(80, Math.min(boardCanvas.width, boardCanvas.height))
                                        var ox = (boardCanvas.width - side) * 0.5
                                        var oy = (boardCanvas.height - side) * 0.5
                                        var pad = side * 0.055
                                        var cell = (side - pad * 2) / 14.0
                                        var col = Math.round((mouse.x - (ox + pad)) / cell)
                                        var row = Math.round((mouse.y - (oy + pad)) / cell)
                                        if (col >= 0 && col < 15 && row >= 0 && row < 15) {
                                            var c = flipped ? 14 - col : col
                                            var r = flipped ? 14 - row : row
                                            var idx = r * 15 + c
                                            if ((st.gomokuBoard || [])[idx] === 0) {
                                                wireloom.gameAction("make_move", "", idx, idx)
                                            }
                                        }
                                    } else {
                                        var xcell = Math.max(16, Math.min(boardCanvas.width / 9.4, boardCanvas.height / 10.4))
                                        var bw = xcell * 8.0; var bh = xcell * 9.0
                                        var xox = (boardCanvas.width - bw) * 0.5; var xoy = (boardCanvas.height - bh) * 0.5
                                        var col2 = Math.round((mouse.x - xox) / xcell)
                                        var row2 = Math.round((mouse.y - xoy) / xcell)
                                        if (col2 >= 0 && col2 < 9 && row2 >= 0 && row2 < 10) {
                                            var c2 = flipped ? 8 - col2 : col2
                                            var r2 = flipped ? 9 - row2 : row2
                                            var sq = r2 * 9 + c2
                                            var pc = (st.xiangqiBoard || [])[sq] || 0
                                            var turn = st.sideToMove || 1
                                            if (gamesRoot.selectedSq >= 0) {
                                                if (gamesRoot.selectedSq === sq) {
                                                    gamesRoot.selectedSq = -1
                                                } else if (pc !== 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0))) {
                                                    gamesRoot.selectedSq = sq
                                                } else {
                                                    var from = gamesRoot.selectedSq
                                                    gamesRoot.selectedSq = -1
                                                    wireloom.gameAction("make_move", "", from, sq)
                                                }
                                            } else if (pc !== 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0))) {
                                                gamesRoot.selectedSq = sq
                                            }
                                            boardCanvas.requestPaint()
                                        }
                                    }
                                }
                            }
                        }

                        // Bottom Self Strip & Actions
                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 5
                            Label {
                                text: gamesRoot.isGomoku
                                    ? ("● " + (gamesRoot.gs.firstPlayerName || "黑方") + " (" + (gamesRoot.gs.gmBlackCount || 0) + ")")
                                    : ("红方 " + (gamesRoot.gs.firstPlayerName || "") + " · 明 " + (gamesRoot.gs.xqRedRevealed || 0) + " / 暗 " + (gamesRoot.gs.xqRedHidden || 0))
                                color: wireloom.theme.textPrimary; font.pixelSize: 11
                            }
                            Item { Layout.fillWidth: true }
                            Button { text: wireloom.tr.gameNew; font.pixelSize: 11; onClicked: wireloom.gameAction("new_game") }
                            Button { text: wireloom.tr.gameFlip; font.pixelSize: 11; onClicked: wireloom.gameAction("flip_board") }
                            Button { text: wireloom.tr.gameUndo; font.pixelSize: 11; onClicked: wireloom.gameAction("undo") }
                            Button { text: wireloom.tr.gameHint; font.pixelSize: 11; highlighted: !!gamesRoot.gs.assistAllowed; enabled: !!gamesRoot.gs.assistAllowed; onClicked: wireloom.gameAction("request_hint") }
                            Button { text: wireloom.tr.gameSave; font.pixelSize: 11; onClicked: wireloom.gameAction("save_game") }
                            Button { text: wireloom.tr.gameDraw; font.pixelSize: 11; onClicked: wireloom.gameAction("offer_draw") }
                            Button { text: wireloom.tr.gameResign; font.pixelSize: 11; palette.buttonText: "#FCA5A5"; onClicked: wireloom.gameAction("resign") }
                        }
                    }

                    // Collapsible 4-Tab Functional Side Panel
                    Rectangle {
                        visible: gamesRoot.panelOpen && (!gamesRoot.narrow || !gamesRoot.chatOpen)
                        Layout.preferredWidth: 280
                        Layout.fillHeight: true
                        color: wireloom.theme.bgL1

                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 6

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 3
                                Button { text: wireloom.tr.gameTabAssist; font.pixelSize: 10; highlighted: gamesRoot.panelTab === 0; onClicked: gamesRoot.panelTab = 0 }
                                Button { text: wireloom.tr.gameTabMoves; font.pixelSize: 10; highlighted: gamesRoot.panelTab === 1; onClicked: gamesRoot.panelTab = 1 }
                                Button { text: wireloom.tr.gameTabReview; font.pixelSize: 10; highlighted: gamesRoot.panelTab === 2; onClicked: gamesRoot.panelTab = 2 }
                                Button { text: wireloom.tr.gameTabSaves; font.pixelSize: 10; highlighted: gamesRoot.panelTab === 3; onClicked: gamesRoot.panelTab = 3 }
                            }

                            StackLayout {
                                Layout.fillWidth: true
                                Layout.fillHeight: true
                                currentIndex: gamesRoot.panelTab

                                // Tab 0: AI Assist
                                ScrollView {
                                    clip: true
                                    ColumnLayout {
                                        width: parent.width - 10
                                        spacing: 6
                                        Label {
                                            visible: !gamesRoot.gs.assistAllowed
                                            text: wireloom.tr.gameAntiCheat
                                            color: "#F59E0B"; font.pixelSize: 11; wrapMode: Text.WordWrap; Layout.fillWidth: true
                                        }
                                        Label {
                                            visible: !!gamesRoot.gs.assistAllowed
                                            text: (gamesRoot.isGomoku ? "黑方胜率 " : "红方胜率 ") + Math.round((gamesRoot.gs.firstWinRate || 0.5) * 100) + "%  " + (gamesRoot.gs.advantageText || "")
                                            color: wireloom.theme.textPrimary; font.pixelSize: 12; font.bold: true
                                        }
                                        ProgressBar {
                                            visible: !!gamesRoot.gs.assistAllowed
                                            Layout.fillWidth: true
                                            value: gamesRoot.gs.firstWinRate || 0.5
                                        }
                                        RowLayout {
                                            visible: !!gamesRoot.gs.assistAllowed
                                            Button { text: wireloom.tr.gameHint; font.pixelSize: 11; highlighted: true; onClicked: wireloom.gameAction("request_hint") }
                                            Button { text: wireloom.tr.gamePlayBest; font.pixelSize: 11; onClicked: wireloom.gameAction("play_best_move") }
                                        }
                                        Repeater {
                                            model: gamesRoot.gs.assistAllowed ? (gamesRoot.gs.candidates || []) : []
                                            Button {
                                                Layout.fillWidth: true
                                                text: "#" + (index + 1) + " " + modelData.label + "  (" + Math.round((modelData.winRate || 0.5) * 100) + "%)"
                                                font.pixelSize: 11
                                                onClicked: wireloom.gameAction("make_move", "", modelData.from, modelData.to)
                                            }
                                        }
                                        Label {
                                            visible: !!gamesRoot.gs.assistAllowed && (gamesRoot.gs.pvText || "").length > 0
                                            text: "后续推演（盲棋防剧透）：\n" + (gamesRoot.gs.pvText || "")
                                            color: wireloom.theme.textSecondary; font.pixelSize: 11; wrapMode: Text.WordWrap; Layout.fillWidth: true
                                        }
                                    }
                                }

                                // Tab 1: Moves
                                ScrollView {
                                    clip: true
                                    ColumnLayout {
                                        width: parent.width - 10
                                        spacing: 4
                                        Button {
                                            visible: (gamesRoot.gs.reviewCursor !== undefined ? gamesRoot.gs.reviewCursor : -1) >= 0
                                            text: wireloom.tr.gameLiveBoard; font.pixelSize: 11; highlighted: true
                                            onClicked: wireloom.gameAction("set_review_cursor", "", 0, 0, -1)
                                        }
                                        Repeater {
                                            model: gamesRoot.isGomoku ? (gamesRoot.gs.gomokuMoves || []) : (gamesRoot.gs.xiangqiMoves || [])
                                            Button {
                                                Layout.fillWidth: true
                                                text: gamesRoot.isGomoku
                                                    ? ((index + 1) + ". " + (modelData.side > 0 ? "● " : "○ ") + modelData.coord)
                                                    : ((index + 1) + ". " + (modelData.side > 0 ? "红 " : "黑 ") + modelData.cn)
                                                font.pixelSize: 11
                                                onClicked: wireloom.gameAction("set_review_cursor", "", 0, 0, index + 1)
                                            }
                                        }
                                    }
                                }

                                // Tab 2: Review
                                ColumnLayout {
                                    spacing: 6
                                    Button {
                                        text: gamesRoot.gs.reviewRunning ? wireloom.tr.gameCancelReview : wireloom.tr.gameStartReview
                                        font.pixelSize: 11; highlighted: true
                                        onClicked: wireloom.gameAction(gamesRoot.gs.reviewRunning ? "cancel_review" : "start_review")
                                    }
                                    Canvas {
                                        id: sparkCanvas
                                        Layout.fillWidth: true
                                        implicitHeight: 60
                                        onPaint: {
                                            var ctx = getContext("2d")
                                            ctx.fillStyle = "#121212"; ctx.fillRect(0, 0, width, height)
                                            ctx.strokeStyle = "rgba(255,255,255,0.14)"; ctx.lineWidth = 1
                                            ctx.beginPath(); ctx.moveTo(0, height*0.5); ctx.lineTo(width, height*0.5); ctx.stroke()
                                            var cv = gamesRoot.gs.winRateCurve || []
                                            if (cv.length >= 2) {
                                                ctx.strokeStyle = wireloom.theme.accentPrimary; ctx.lineWidth = 2
                                                ctx.beginPath()
                                                for (var i = 0; i < cv.length; i++) {
                                                    var x = (i / (cv.length - 1)) * width
                                                    var y = (1.0 - Math.max(0, Math.min(1, cv[i]))) * (height - 6) + 3
                                                    if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y)
                                                }
                                                ctx.stroke()
                                            }
                                        }
                                    }
                                    Label {
                                        text: gamesRoot.gs.reviewRunning
                                            ? ("分析进度：" + (gamesRoot.gs.reviewDone || 0) + "/" + (gamesRoot.gs.reviewTotal || 0))
                                            : (gamesRoot.gs.reviewSummaryText || "")
                                        color: wireloom.theme.textPrimary; font.pixelSize: 11; wrapMode: Text.WordWrap; Layout.fillWidth: true
                                    }
                                    ScrollView {
                                        Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                                        ColumnLayout {
                                            width: parent.width - 10; spacing: 3
                                            Repeater {
                                                model: gamesRoot.gs.reviewPlies || []
                                                Button {
                                                    Layout.fillWidth: true
                                                    text: modelData.ply + ". " + modelData.label + " [" + (["好手","稳健","缓手","失误"][modelData.grade] || "") + "]"
                                                    font.pixelSize: 11
                                                    onClicked: wireloom.gameAction("set_review_cursor", "", 0, 0, modelData.ply)
                                                }
                                            }
                                        }
                                    }
                                }

                                // Tab 3: Saves
                                ScrollView {
                                    clip: true
                                    ColumnLayout {
                                        width: parent.width - 10; spacing: 5
                                        Button {
                                            Layout.fillWidth: true; text: wireloom.tr.gameSave; font.pixelSize: 11; highlighted: true
                                            onClicked: wireloom.gameAction("save_game")
                                        }
                                        Repeater {
                                            model: gamesRoot.gs.saves || []
                                            RowLayout {
                                                Layout.fillWidth: true; spacing: 4
                                                Label { text: modelData.title; color: wireloom.theme.textPrimary; font.pixelSize: 11; elide: Text.ElideRight; Layout.fillWidth: true }
                                                Button { text: wireloom.tr.gameLoad; font.pixelSize: 10; onClicked: wireloom.gameAction("load_save", "", 0, 0, 0, false, modelData.id) }
                                                Button { text: wireloom.tr.delete; font.pixelSize: 10; onClicked: wireloom.gameAction("delete_save", "", 0, 0, 0, false, modelData.id) }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Right Collapsible FH6 Chat Host (collapses smoothly on narrow widths without squeezing board)
        Rectangle {
            id: gamesChatHost
            visible: gamesRoot.chatOpen
            Layout.preferredWidth: gamesRoot.narrow ? 280 : 330
            Layout.fillHeight: true
            color: wireloom.theme.bgL2
        }
    }
}
