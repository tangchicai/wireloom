#include "wireloom_bridge.h"

#include <QCoreApplication>
#include <QDir>
#include <QFileInfo>
#include <QGuiApplication>
#include <QHostInfo>
#include <QProcess>
#include <QStandardPaths>
#include <QVariantMap>

#include "ipc/v1/envelope.pb.h"

using namespace wireloom::ipc::v1;

namespace {
QString toHexFull(const std::string& bytes) {
    QByteArray ba(bytes.data(), static_cast<qsizetype>(bytes.size()));
    return QString::fromLatin1(ba.toHex());
}

std::string fromHex(const QString& hex) {
    QByteArray ba = QByteArray::fromHex(hex.toLatin1());
    return std::string(ba.constData(), static_cast<size_t>(ba.size()));
}

QString formatBytes(uint64_t b) {
    if (b >= 1024ULL * 1024ULL) {
        return QStringLiteral("%1 MiB").arg(static_cast<double>(b) / (1024.0 * 1024.0), 0, 'f', 1);
    }
    if (b >= 1024ULL) {
        return QStringLiteral("%1 KiB").arg(static_cast<double>(b) / 1024.0, 0, 'f', 1);
    }
    return QStringLiteral("%1 B").arg(b);
}

QString defaultExportDir() {
    QString dl = QStandardPaths::writableLocation(QStandardPaths::DownloadLocation);
    if (dl.isEmpty()) dl = QDir::tempPath();
    QDir dir(dl);
    dir.mkpath(QStringLiteral("WireLoom"));
    return dir.filePath(QStringLiteral("WireLoom"));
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
    if (!env.SerializeToString(&out)) return;
    m_channel.sendRawPayload(QByteArray(out.data(), static_cast<qsizetype>(out.size())));
}

void WireLoomBridge::sendRequest(const Request& req) {
    IpcEnvelope env;
    env.set_correlation_id(m_nextCorrId++);
    *env.mutable_request() = req;
    std::string out;
    if (!env.SerializeToString(&out)) return;
    m_channel.sendRawPayload(QByteArray(out.data(), static_cast<qsizetype>(out.size())));
}

void WireLoomBridge::refreshAll(const QString& searchQuery, bool refreshAdapters) {
    m_activeSearchQuery = searchQuery;

    Request rStatus;
    rStatus.mutable_get_status();
    sendRequest(rStatus);

    Request rCh;
    rCh.mutable_list_channels();
    sendRequest(rCh);

    Request rPeers;
    rPeers.mutable_list_peers();
    sendRequest(rPeers);

    Request rMsgs;
    auto* lm = rMsgs.mutable_list_messages();
    lm->set_channel_id(m_activeChannel.toStdString());
    lm->set_limit(200);
    lm->set_search_query(searchQuery.toStdString());
    sendRequest(rMsgs);

    Request rFiles;
    rFiles.mutable_list_files();
    sendRequest(rFiles);

    Request rAd;
    rAd.mutable_list_adapters()->set_refresh(refreshAdapters);
    sendRequest(rAd);
}

void WireLoomBridge::selectChannel(const QString& channelId) {
    if (channelId.isEmpty()) return;
    m_activeChannel = channelId;
    Q_EMIT channelsChanged();
    refreshAll(m_activeSearchQuery, false);
}

void WireLoomBridge::createChannel(const QString& rawName) {
    QString clean = rawName.trimmed();
    while (clean.startsWith(QLatin1Char('#'))) clean.remove(0, 1);
    clean = clean.toLower().replace(QLatin1Char(' '), QLatin1Char('-'));
    if (clean.isEmpty()) return;

    m_activeChannel = clean;
    Request req;
    auto* cc = req.mutable_create_channel();
    cc->set_channel_id(clean.toStdString());
    cc->set_name(clean.toStdString());
    sendRequest(req);
}

void WireLoomBridge::deleteChannel(const QString& channelId, bool moveMessagesToGeneral) {
    const QString clean = channelId.trimmed();
    if (clean.isEmpty() || clean == QStringLiteral("general")) return;

    m_activeChannel = QStringLiteral("general");
    Q_EMIT channelsChanged();
    Request req;
    auto* dc = req.mutable_delete_channel();
    dc->set_channel_id(clean.toStdString());
    dc->set_move_messages_to_general(moveMessagesToGeneral);
    sendRequest(req);
}

void WireLoomBridge::sendMessage(const QString& text) {
    const QString trimmed = text.trimmed();
    if (trimmed.isEmpty()) return;

    Request req;
    auto* sm = req.mutable_send_message();
    sm->set_channel_id(m_activeChannel.toStdString());
    sm->set_body_text(trimmed.toStdString());
    sendRequest(req);
}

void WireLoomBridge::editMessage(const QString& eventIdHex, const QString& newBody) {
    const QString trimmed = newBody.trimmed();
    if (eventIdHex.isEmpty() || trimmed.isEmpty()) return;

    Request req;
    auto* em = req.mutable_edit_message();
    em->set_target_event_id(fromHex(eventIdHex));
    em->set_new_body_text(trimmed.toStdString());
    sendRequest(req);
}

void WireLoomBridge::deleteMessage(const QString& eventIdHex) {
    if (eventIdHex.isEmpty()) return;
    Request req;
    req.mutable_delete_message()->set_target_event_id(fromHex(eventIdHex));
    sendRequest(req);
}

void WireLoomBridge::putFile(const QString& localPath) {
    QString p = localPath.trimmed();
    if (p.startsWith(QLatin1Char('"')) && p.endsWith(QLatin1Char('"')) && p.size() >= 2) {
        p = p.mid(1, p.size() - 2);
    }
    if (p.isEmpty()) return;
    Request req;
    auto* pf = req.mutable_put_file();
    pf->set_local_path(p.toStdString());
    pf->set_channel_id(m_activeChannel.toStdString());
    sendRequest(req);
}

void WireLoomBridge::fetchFile(const QString& fileIdHex, const QString& filename) {
    if (fileIdHex.isEmpty()) return;
    const QString exportPath = QDir(defaultExportDir()).filePath(filename);
    Request req;
    auto* ff = req.mutable_fetch_file();
    ff->set_file_id(fromHex(fileIdHex));
    ff->set_export_path(exportPath.toStdString());
    ff->set_pin(true);
    sendRequest(req);
}

void WireLoomBridge::initCluster() {
    Request req;
    auto* ic = req.mutable_init_cluster();
    ic->set_display_name(QHostInfo::localHostName().toStdString());
    ic->set_role(NODE_ROLE_FULL);
    sendRequest(req);
}

void WireLoomBridge::createInvite() {
    Request req;
    req.mutable_create_invite()->set_ttl_seconds(0);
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

void WireLoomBridge::reconnectPeers() {
    Request req;
    req.mutable_reconnect_peers();
    sendRequest(req);
}

void WireLoomBridge::selectBindAdapter(const QString& adapterIdOrIp) {
    Request req;
    req.mutable_select_bind_adapter()->set_adapter_id_or_ip(adapterIdOrIp.trimmed().toStdString());
    sendRequest(req);
}

void WireLoomBridge::voiceAction(const QString& action) {
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action(action.toStdString());
    va->set_room_id(m_activeChannel.toStdString());
    sendRequest(req);
}

void WireLoomBridge::screenShareAction(const QString& action, int bitrateMbps, int fps) {
    Request req;
    auto* sa = req.mutable_screen_share_action();
    sa->set_action(action.toStdString());
    sa->set_target_bitrate_mbps(static_cast<uint32_t>(bitrateMbps));
    sa->set_target_fps(static_cast<uint32_t>(fps));
    sa->set_mtu_override(0);
    sendRequest(req);
}

void WireLoomBridge::onEnvelopeReceived(QByteArray raw) {
    IpcEnvelope env;
    if (!env.ParseFromArray(raw.constData(), raw.size())) return;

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
        refreshAll(m_activeSearchQuery, true);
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
    case Response::kListChannels: {
        m_channels.clear();
        for (const auto& c : resp.list_channels().channels()) {
            QVariantMap row;
            row.insert(QStringLiteral("id"), QString::fromStdString(c.channel_id()));
            row.insert(QStringLiteral("name"), QString::fromStdString(c.name()));
            m_channels.append(row);
        }
        Q_EMIT channelsChanged();
        break;
    }
    case Response::kCreateChannel:
    case Response::kEditMessage:
    case Response::kDeleteMessage:
        refreshAll(m_activeSearchQuery, false);
        break;
    case Response::kListPeers: {
        m_peers.clear();
        for (const auto& p : resp.list_peers().peers()) {
            QVariantMap row;
            QString name = QString::fromStdString(p.display_name());
            if (p.is_self()) name += QStringLiteral(" (self)");
            row.insert(QStringLiteral("name"), name);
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
    case Response::kListFiles: {
        m_files.clear();
        for (const auto& f : resp.list_files().files()) {
            QVariantMap row;
            const QString fidHex = toHexFull(f.file_id());
            row.insert(QStringLiteral("fileIdHex"), fidHex);
            row.insert(QStringLiteral("shortId"), fidHex.left(8));
            row.insert(QStringLiteral("filename"), QString::fromStdString(f.filename()));
            row.insert(QStringLiteral("meta"),
                QStringLiteral("%1 | %2 | %3/%4 chunks | RF=%5")
                    .arg(fidHex.left(8), formatBytes(f.total_bytes()))
                    .arg(f.chunks_present_locally())
                    .arg(f.total_chunks())
                    .arg(f.complete_cluster_replicas()));
            m_files.append(row);
        }
        Q_EMIT filesChanged();
        break;
    }
    case Response::kPutFile: {
        m_actionBanner = QStringLiteral("Uploaded %1 to ChunkStore")
            .arg(QString::fromStdString(resp.put_file().manifest().filename()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kFetchFile: {
        const auto& ff = resp.fetch_file();
        m_actionBanner = QStringLiteral("Fetched %1 chunks -> %2")
            .arg(ff.chunks_fetched())
            .arg(QString::fromStdString(ff.exported_path()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kListAdapters: {
        m_adapters.clear();
        for (const auto& a : resp.list_adapters().adapters()) {
            QString kind = QStringLiteral("Other");
            bool isProxy = false;
            switch (a.kind()) {
            case ADAPTER_KIND_WIREGUARD_TUN: kind = QStringLiteral("WireGuardTun"); break;
            case ADAPTER_KIND_PHYSICAL_LAN: kind = QStringLiteral("PhysicalLan"); break;
            case ADAPTER_KIND_PROXY_TUN: kind = QStringLiteral("ProxyTun (EXCLUDED)"); isProxy = true; break;
            case ADAPTER_KIND_VIRTUAL_BRIDGE: kind = QStringLiteral("VirtualBridge"); break;
            case ADAPTER_KIND_LOOPBACK: kind = QStringLiteral("Loopback"); break;
            default: break;
            }
            QVariantMap row;
            QString name = QString::fromStdString(a.name());
            if (a.is_selected_bind()) name = QStringLiteral("★ %1 [BIND]").arg(name);
            row.insert(QStringLiteral("ipv4"), QString::fromStdString(a.ipv4_address()));
            row.insert(QStringLiteral("name"), name);
            row.insert(QStringLiteral("kind"), kind);
            row.insert(QStringLiteral("isSelected"), a.is_selected_bind());
            row.insert(QStringLiteral("isProxy"), isProxy);
            row.insert(QStringLiteral("canBind"), a.is_up() && !isProxy && !a.is_selected_bind());
            row.insert(QStringLiteral("ipMtu"),
                QStringLiteral("%1/%2 | MTU %3 | %4")
                    .arg(QString::fromStdString(a.ipv4_address()))
                    .arg(a.prefix_len())
                    .arg(a.mtu())
                    .arg(a.is_up() ? QStringLiteral("UP") : QStringLiteral("DOWN")));
            m_adapters.append(row);
        }
        Q_EMIT adaptersChanged();
        break;
    }
    case Response::kSelectBindAdapter: {
        const auto& sb = resp.select_bind_adapter();
        m_actionBanner = QStringLiteral("Bound %1 (MTU %2)")
            .arg(QString::fromStdString(sb.bound_listen_addr()))
            .arg(sb.effective_mtu());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, true);
        break;
    }
    case Response::kDeleteChannel: {
        const auto& dc = resp.delete_channel();
        m_actionBanner = QStringLiteral("Channel deleted (%1 msgs affected)").arg(dc.affected_messages());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kInitCluster: {
        m_lastInvite = QString::fromStdString(resp.init_cluster().invite_code());
        m_actionBanner = QStringLiteral("Cluster initialized: %1").arg(QString::fromStdString(resp.init_cluster().cluster_id_hex()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kCreateInvite: {
        m_lastInvite = QString::fromStdString(resp.create_invite().invite_code());
        m_actionBanner = QStringLiteral("Generated new wl1: invite");
        Q_EMIT stateChanged();
        break;
    }
    case Response::kJoinCluster: {
        m_actionBanner = QStringLiteral("Joined cluster %1").arg(QString::fromStdString(resp.join_cluster().cluster_id_hex()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kReconnectPeers: {
        m_actionBanner = QStringLiteral("Dialed %1 peers").arg(resp.reconnect_peers().triggered_peers());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kVoiceAction: {
        const auto& v = resp.voice_action();
        m_voiceActive = v.active();
        m_voiceMuted = v.muted();
        m_actionBanner = QStringLiteral("Voice: %1 | %2")
            .arg(v.active() ? QStringLiteral("ACTIVE") : QStringLiteral("OFF"))
            .arg(v.muted() ? QStringLiteral("MUTED") : QStringLiteral("LIVE"));
        Q_EMIT mediaStateChanged();
        Q_EMIT stateChanged();
        break;
    }
    case Response::kScreenShareAction: {
        const auto& s = resp.screen_share_action();
        m_screenSharing = s.sharing();
        QString viewerNote;
        if (s.watching() && trySpawnViewer(m_socketPath)) {
            viewerNote = QStringLiteral(" (Viewer launched)");
        }
        const QString mode = s.sharing() ? QStringLiteral("SHARING")
            : (s.watching() ? QStringLiteral("WATCHING") : QStringLiteral("IDLE"));
        m_screenInfo = QStringLiteral("%1 | %2 | MTU %3 | ZC:%4")
            .arg(mode)
            .arg(QString::fromStdString(s.codec()))
            .arg(s.negotiated_mtu())
            .arg(s.zero_copy_active() ? QStringLiteral("ON") : QStringLiteral("OFF"));
        m_actionBanner = QStringLiteral("Screen: %1%2").arg(m_screenInfo, viewerNote);
        Q_EMIT mediaStateChanged();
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
    case Event::kAdaptersChanged:
        refreshAll(m_activeSearchQuery, false);
        break;
    case Event::kChatMessageReceived: {
        const auto& msg = ev.chat_message_received().message();
        if (QString::fromStdString(msg.channel_id()) != m_activeChannel) break;
        if (!m_activeSearchQuery.trimmed().isEmpty()) {
            refreshAll(m_activeSearchQuery, false);
            break;
        }
        const QVariantMap row = messageToVariant(msg);
        const QString id = row.value(QStringLiteral("eventIdHex")).toString();
        bool replaced = false;
        for (int i = 0; i < m_messages.size(); ++i) {
            if (m_messages[i].toMap().value(QStringLiteral("eventIdHex")).toString() == id) {
                m_messages[i] = row;
                replaced = true;
                break;
            }
        }
        if (!replaced) m_messages.append(row);
        Q_EMIT messagesChanged();
        break;
    }
    case Event::kChunkTransferProgress: {
        const auto& p = ev.chunk_transfer_progress();
        m_chunkProgress = QStringLiteral("Transfer %1: %2/%3 chunks (%4 KB/s, %5 src)")
            .arg(toHexFull(p.file_id()).left(8))
            .arg(p.completed_chunks())
            .arg(p.total_chunks())
            .arg(p.bytes_per_sec() / 1024)
            .arg(p.active_sources());
        Q_EMIT stateChanged();
        break;
    }
    case Event::kMediaTelemetry: {
        const auto& t = ev.media_telemetry();
        m_telemetrySummary = QStringLiteral(
            "Voice %1 dBFS | RTT %2ms | MTU %3 | Loss %4% | Video %5 Mbps@%6fps | FEC %7% | ZC %8")
            .arg(t.voice_level_db(), 0, 'f', 1)
            .arg(t.rtt_ms())
            .arg(t.effective_mtu())
            .arg(t.packet_loss_percent(), 0, 'f', 2)
            .arg(static_cast<double>(t.video_bitrate_kbps()) / 1000.0, 0, 'f', 1)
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
    const QString hex = toHexFull(m.event_id());
    row.insert(QStringLiteral("eventIdHex"), hex);
    row.insert(QStringLiteral("shortId"), hex.left(12));
    row.insert(QStringLiteral("sender"), QString::fromStdString(m.sender_name()));
    row.insert(QStringLiteral("timestamp"), QString::fromStdString(m.display_time()));
    row.insert(QStringLiteral("body"), m.is_deleted() ? QStringLiteral("<deleted>") : QString::fromStdString(m.body_text()));
    row.insert(QStringLiteral("isDeleted"), m.is_deleted());
    row.insert(QStringLiteral("canMutate"), m.is_self() && !m.is_deleted());
    QString tag;
    if (m.is_deleted()) tag = QStringLiteral("[tombstone]");
    else if (m.is_edited()) tag = QStringLiteral("(edited)");
    row.insert(QStringLiteral("tag"), tag);
    return row;
}
