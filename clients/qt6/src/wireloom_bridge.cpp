#include "wireloom_bridge.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QHostInfo>
#include <QProcess>
#include <QVariantMap>

#include "ipc/v1/envelope.pb.h"

using namespace wireloom::ipc::v1;

namespace {
QString toHexShort(const std::string& bytes, int chars) {
    QByteArray ba(bytes.data(), static_cast<qsizetype>(bytes.size()));
    return QString::fromLatin1(ba.toHex()).left(chars);
}

bool trySpawnViewer(const QString& socketPath) {
    const QString exeName =
#ifdef Q_OS_WIN
        QStringLiteral("wireloom-viewer.exe");
#else
        QStringLiteral("wireloom-viewer");
#endif
    const QString appDir = QCoreApplication::applicationDirPath();
    const QStringList candidates = {
        QDir(appDir).filePath(exeName),
        QStringLiteral("clients/viewer/target/release/") + exeName,
        QStringLiteral("clients/viewer/target/debug/") + exeName,
        QStringLiteral("../viewer/target/release/") + exeName,
        QStringLiteral("../viewer/target/debug/") + exeName,
        exeName,
    };
    for (const QString& cand : candidates) {
        if (cand.contains(QLatin1Char('/')) && !QFileInfo::exists(cand)) {
            continue;
        }
        if (QProcess::startDetached(cand, {QStringLiteral("--socket"), socketPath})) {
            return true;
        }
    }
    return false;
}
} // namespace

WireLoomBridge::WireLoomBridge(const QString& socketPath, QObject* parent)
    : QObject(parent), m_socketPath(socketPath), m_channel(this) {
    connect(&m_channel, &UnixDomainChannel::envelopeReceived, this, &WireLoomBridge::onEnvelopeReceived);
    connect(&m_channel, &UnixDomainChannel::disconnected, this, &WireLoomBridge::onDisconnected);
    reconnect();
}

QString WireLoomBridge::platformTag() const {
    return QStringLiteral("Qt 6 (%1)").arg(QGuiApplication::platformName());
}

void WireLoomBridge::reconnect() {
    m_connectionStatus = QStringLiteral("Connecting to %1...").arg(m_socketPath);
    Q_EMIT stateChanged();

    QString err;
    if (!m_channel.connectToPath(m_socketPath, &err)) {
        m_connectionStatus = QStringLiteral("Offline: %1").arg(err);
        Q_EMIT stateChanged();
        return;
    }

    IpcEnvelope env;
    env.set_correlation_id(1);
    auto* hello = env.mutable_hello();
    hello->set_protocol_major(1);
    hello->set_protocol_minor(0);
    hello->set_client_kind("qt6");
    hello->set_client_version("0.1.0");
    hello->add_subscriptions("all");

    std::string out;
    if (!env.SerializeToString(&out)) {
        return;
    }
    m_channel.sendRawPayload(QByteArray(out.data(), static_cast<qsizetype>(out.size())));
}

void WireLoomBridge::sendRequest(const Request& req) {
    IpcEnvelope env;
    env.set_correlation_id(m_nextCorrId++);
    *env.mutable_request() = req;
    std::string out;
    if (!env.SerializeToString(&out)) {
        return;
    }
    m_channel.sendRawPayload(QByteArray(out.data(), static_cast<qsizetype>(out.size())));
}

void WireLoomBridge::refreshAll(const QString& searchQuery) {
    m_activeSearchQuery = searchQuery;

    Request rStatus;
    rStatus.mutable_get_status();
    sendRequest(rStatus);

    Request rPeers;
    rPeers.mutable_list_peers();
    sendRequest(rPeers);

    Request rMsgs;
    auto* lm = rMsgs.mutable_list_messages();
    lm->set_channel_id("general");
    lm->set_limit(200);
    lm->set_search_query(searchQuery.toStdString());
    sendRequest(rMsgs);
}

void WireLoomBridge::sendMessage(const QString& text) {
    const QString trimmed = text.trimmed();
    if (trimmed.isEmpty()) return;

    Request req;
    auto* sm = req.mutable_send_message();
    sm->set_channel_id("general");
    sm->set_body_text(trimmed.toStdString());
    sendRequest(req);

    m_enterSendCount++;
    logImeEvent(QStringLiteral("SEND #%1: \"%2\"").arg(m_enterSendCount).arg(trimmed), false);
}

void WireLoomBridge::initCluster() {
    Request req;
    auto* ic = req.mutable_init_cluster();
    ic->set_display_name(QHostInfo::localHostName().toStdString());
    ic->set_role(NODE_ROLE_FULL);
    sendRequest(req);
}

void WireLoomBridge::joinCluster(const QString& inviteCode) {
    const QString trimmed = inviteCode.trimmed();
    if (trimmed.isEmpty()) return;
    Request req;
    auto* jc = req.mutable_join_cluster();
    jc->set_invite_code(trimmed.toStdString());
    jc->set_display_name(QHostInfo::localHostName().toStdString());
    jc->set_role(NODE_ROLE_FULL);
    sendRequest(req);
}

void WireLoomBridge::voiceAction(const QString& action) {
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action(action.toStdString());
    va->set_room_id("general");
    sendRequest(req);
}

void WireLoomBridge::screenShareAction(const QString& action) {
    Request req;
    auto* sa = req.mutable_screen_share_action();
    sa->set_action(action.toStdString());
    sa->set_target_bitrate_mbps(50);
    sa->set_target_fps(60);
    sa->set_mtu_override(0);
    sendRequest(req);
}

void WireLoomBridge::logImeEvent(const QString& text, bool isCommit) {
    if (isCommit) m_imeCommitCount++;
    const QString ts = QDateTime::currentDateTime().toString(QStringLiteral("HH:mm:ss.zzz"));
    m_imeLog.prepend(QStringLiteral("[%1] %2").arg(ts, text));
    while (m_imeLog.size() > 30) {
        m_imeLog.removeLast();
    }
    Q_EMIT imeChanged();
}

void WireLoomBridge::onEnvelopeReceived(QByteArray raw) {
    IpcEnvelope env;
    if (!env.ParseFromArray(raw.constData(), raw.size())) {
        return;
    }

    switch (env.body_case()) {
    case IpcEnvelope::kHelloAck: {
        const auto& ack = env.hello_ack();
        if (!ack.accepted()) {
            m_connectionStatus = QStringLiteral("Rejected: %1").arg(QString::fromStdString(ack.reject_reason()));
            Q_EMIT stateChanged();
            return;
        }
        m_connectionStatus = QStringLiteral("Connected (v%1)").arg(QString::fromStdString(ack.daemon_version()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery);
        break;
    }
    case IpcEnvelope::kResponse:
        handleResponse(env.response());
        break;
    case IpcEnvelope::kEvent:
        handleEvent(env.event());
        break;
    default:
        break;
    }
}

void WireLoomBridge::onDisconnected(QString reason) {
    m_connectionStatus = QStringLiteral("Offline: %1").arg(reason);
    Q_EMIT stateChanged();
}

void WireLoomBridge::handleResponse(const Response& resp) {
    if (!resp.ok()) {
        m_actionBanner = QStringLiteral("[%1] %2")
            .arg(QString::fromStdString(resp.error().code()))
            .arg(QString::fromStdString(resp.error().message()));
        Q_EMIT stateChanged();
        return;
    }

    switch (resp.payload_case()) {
    case Response::kGetStatus: {
        const auto& st = resp.get_status();
        const QString role = (st.role() == NODE_ROLE_LIGHT) ? QStringLiteral("LIGHT") : QStringLiteral("FULL");
        m_nodeSummary = QStringLiteral("%1 (%2) | %3 | MTU %4 | Peers %5/%6 | IPC Heads: %7")
            .arg(QString::fromStdString(st.display_name()))
            .arg(QString::fromStdString(st.fingerprint()))
            .arg(role)
            .arg(st.effective_mtu())
            .arg(st.online_peer_count())
            .arg(st.total_peer_count())
            .arg(st.connected_ipc_clients());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kListPeers: {
        m_peers.clear();
        for (const auto& p : resp.list_peers().peers()) {
            QVariantMap row;
            QString name = QString::fromStdString(p.display_name());
            if (p.is_self()) name += QStringLiteral(" (self)");
            row.insert(QStringLiteral("name"), name);
            row.insert(QStringLiteral("fingerprint"), QString::fromStdString(p.fingerprint()));
            row.insert(QStringLiteral("role"), p.role() == NODE_ROLE_LIGHT ? QStringLiteral("LIGHT") : QStringLiteral("FULL"));
            row.insert(QStringLiteral("online"), p.state() == PEER_CONNECTION_STATE_ONLINE);
            row.insert(QStringLiteral("metrics"), QStringLiteral("%1ms | MTU %2").arg(p.rtt_ms()).arg(p.effective_mtu()));
            QStringList eps;
            for (const auto& ep : p.endpoints()) eps.append(QString::fromStdString(ep));
            row.insert(QStringLiteral("endpoints"), eps.join(QStringLiteral(", ")));
            m_peers.append(row);
        }
        Q_EMIT peersChanged();
        break;
    }
    case Response::kListMessages: {
        m_messages.clear();
        for (const auto& m : resp.list_messages().messages()) {
            m_messages.append(messageToVariant(m));
        }
        Q_EMIT messagesChanged();
        break;
    }
    case Response::kInitCluster: {
        m_lastInvite = QString::fromStdString(resp.init_cluster().invite_code());
        m_actionBanner = QStringLiteral("Cluster initialized: %1").arg(QString::fromStdString(resp.init_cluster().cluster_id_hex()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery);
        break;
    }
    case Response::kJoinCluster: {
        m_actionBanner = QStringLiteral("Joined cluster %1").arg(QString::fromStdString(resp.join_cluster().cluster_id_hex()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery);
        break;
    }
    case Response::kVoiceAction: {
        const auto& v = resp.voice_action();
        m_actionBanner = QStringLiteral("Voice: %1 | %2")
            .arg(v.active() ? QStringLiteral("ACTIVE") : QStringLiteral("OFF"))
            .arg(v.muted() ? QStringLiteral("MUTED") : QStringLiteral("LIVE"));
        Q_EMIT stateChanged();
        break;
    }
    case Response::kScreenShareAction: {
        const auto& s = resp.screen_share_action();
        QString viewerNote;
        if (s.watching() && trySpawnViewer(m_socketPath)) {
            viewerNote = QStringLiteral(" (Viewer launched)");
        }
        const QString mode = s.sharing() ? QStringLiteral("SHARING")
            : (s.watching() ? QStringLiteral("WATCHING") : QStringLiteral("IDLE"));
        m_actionBanner = QStringLiteral("Screen: %1%2 | MTU %3 | %4 | ZC:%5")
            .arg(mode, viewerNote)
            .arg(s.negotiated_mtu())
            .arg(QString::fromStdString(s.codec()))
            .arg(s.zero_copy_active() ? QStringLiteral("ON") : QStringLiteral("OFF"));
        Q_EMIT stateChanged();
        break;
    }
    default:
        break;
    }
}

void WireLoomBridge::handleEvent(const Event& ev) {
    switch (ev.payload_case()) {
    case Event::kPeerPresenceChanged:
    case Event::kPeerBookUpdated:
    case Event::kClusterStateChanged:
        refreshAll(m_activeSearchQuery);
        break;
    case Event::kChatMessageReceived: {
        if (!m_activeSearchQuery.trimmed().isEmpty()) {
            refreshAll(m_activeSearchQuery);
            break;
        }
        const QVariantMap row = messageToVariant(ev.chat_message_received().message());
        const QString id = row.value(QStringLiteral("shortId")).toString();
        bool replaced = false;
        for (int i = 0; i < m_messages.size(); ++i) {
            if (m_messages[i].toMap().value(QStringLiteral("shortId")).toString() == id) {
                m_messages[i] = row;
                replaced = true;
                break;
            }
        }
        if (!replaced) m_messages.append(row);
        Q_EMIT messagesChanged();
        break;
    }
    case Event::kMediaTelemetry: {
        const auto& t = ev.media_telemetry();
        m_telemetrySummary = QStringLiteral("Voice %1 dBFS | RTT %2ms | MTU %3 | Loss %4% | Video %5 Mbps@%6fps | FEC %7% | ZC %8")
            .arg(t.voice_level_db(), 0, 'f', 1)
            .arg(t.rtt_ms())
            .arg(t.effective_mtu())
            .arg(t.packet_loss_percent(), 0, 'f', 2)
            .arg(t.video_bitrate_kbps() / 1000.0, 0, 'f', 1)
            .arg(t.video_fps(), 0, 'f', 0)
            .arg(t.fec_overhead_percent(), 0, 'f', 1)
            .arg(t.zero_copy_active() ? QStringLiteral("ON") : QStringLiteral("OFF"));
        Q_EMIT stateChanged();
        break;
    }
    default:
        break;
    }
}

QVariantMap WireLoomBridge::messageToVariant(const ChatMessage& m) const {
    QVariantMap row;
    row.insert(QStringLiteral("shortId"), toHexShort(m.event_id(), 12));
    row.insert(QStringLiteral("sender"), QString::fromStdString(m.sender_name()));
    row.insert(QStringLiteral("body"), m.is_deleted() ? QStringLiteral("<deleted>") : QString::fromStdString(m.body_text()));
    QString tag = m.is_deleted() ? QStringLiteral("[tombstone]") : (m.is_edited() ? QStringLiteral("(edited)") : QString());
    if (!m.attachment_file_id().empty()) {
        const QString f = QStringLiteral("[file:%1]").arg(toHexShort(m.attachment_file_id(), 8));
        tag = tag.isEmpty() ? f : (tag + QStringLiteral(" ") + f);
    }
    row.insert(QStringLiteral("tag"), tag);
    return row;
}
