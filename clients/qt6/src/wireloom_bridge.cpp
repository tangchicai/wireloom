#include "wireloom_bridge.h"

#include <algorithm>
#include <cmath>
#include <QClipboard>
#include <QCoreApplication>
#include <QDateTime>
#include <QDesktopServices>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QGuiApplication>
#include <QHostInfo>
#include <QImage>
#include <QJsonDocument>
#include <QLocale>
#include <QMimeData>
#include <QProcess>
#include <QRegularExpression>
#include <QStandardPaths>
#include <QUrl>
#include <QVariantMap>

#if defined(Q_OS_LINUX)
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusInterface>
#include <QDBusPendingCall>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#elif defined(Q_OS_WIN)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <shellapi.h>
#endif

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

QString uiStateFilePath() {
    QString cfg = QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation);
    if (cfg.isEmpty()) cfg = QDir::homePath() + QStringLiteral("/.config");
    QDir dir(cfg);
    dir.mkpath(QStringLiteral("wireloom"));
    return dir.filePath(QStringLiteral("wireloom/ui-state.json"));
}

bool isSimplifiedChineseLocaleTag(const QString& raw) {
    QString s = raw.section(QLatin1Char('.'), 0, 0)
                    .section(QLatin1Char('@'), 0, 0)
                    .trimmed()
                    .toLower()
                    .replace(QLatin1Char('_'), QLatin1Char('-'));
    if (s.isEmpty()) return false;
    if (s.contains(QStringLiteral("hant")) || s.startsWith(QStringLiteral("zh-tw")) ||
        s.startsWith(QStringLiteral("zh-hk")) || s.startsWith(QStringLiteral("zh-mo"))) {
        return false;
    }
    return s == QStringLiteral("zh") || s.startsWith(QStringLiteral("zh-hans")) ||
           s.startsWith(QStringLiteral("zh-cn")) || s.startsWith(QStringLiteral("zh-sg"));
}

QString detectSystemLocale() {
    for (const char* envName : {"LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"}) {
        QString val = QString::fromUtf8(qgetenv(envName)).section(QLatin1Char(':'), 0, 0).trimmed();
        if (!val.isEmpty() && val.compare(QStringLiteral("C"), Qt::CaseInsensitive) != 0 &&
            val.compare(QStringLiteral("POSIX"), Qt::CaseInsensitive) != 0) {
            return isSimplifiedChineseLocaleTag(val) ? QStringLiteral("zh-Hans") : QStringLiteral("en-US");
        }
    }
    return isSimplifiedChineseLocaleTag(QLocale::system().bcp47Name()) ? QStringLiteral("zh-Hans")
                                                                       : QStringLiteral("en-US");
}

QString formatInlineMarkdownHtml(const QString& line) {
    QString s = line.toHtmlEscaped();
    static const QRegularExpression reCode(QStringLiteral("`([^`]+)`"));
    s.replace(reCode, QStringLiteral("<code style=\"background-color:#1e293b;color:#7dd3fc;\">&nbsp;\\1&nbsp;</code>"));
    static const QRegularExpression reBold(QStringLiteral("\\*\\*([^*]+)\\*\\*"));
    s.replace(reBold, QStringLiteral("<b>\\1</b>"));
    static const QRegularExpression reStrike(QStringLiteral("~~([^~]+)~~"));
    s.replace(reStrike, QStringLiteral("<s>\\1</s>"));
    static const QRegularExpression reItalic(QStringLiteral("(?<!\\*)\\*([^*]+)\\*(?!\\*)"));
    s.replace(reItalic, QStringLiteral("<i>\\1</i>"));
    static const QRegularExpression reLink(QStringLiteral("\\[([^\\]]+)\\]\\((https?://[^\\)]+)\\)"));
    s.replace(reLink, QStringLiteral("<a href=\"\\2\" style=\"color:#38bdf8;text-decoration:underline;\">\\1</a>"));
    static const QRegularExpression reBareUrl(QStringLiteral("(?<!href=\")(?<!>)(https?://[^\\s<>\"]+?)([.,;:!?\\)\\]]*)(?=\\s|$|<)"));
    s.replace(reBareUrl, QStringLiteral("<a href=\"\\1\" style=\"color:#38bdf8;text-decoration:underline;\">\\1</a>\\2"));
    return s;
}

void markdownToRichHtml(const QString& body, QString& htmlOut, QString& firstCodeOut) {
    htmlOut.clear();
    firstCodeOut.clear();
    const QStringList lines = body.split(QLatin1Char('\n'));
    bool inCode = false;
    QString codeLang;
    QStringList codeBuf;
    bool needBr = false;

    for (const QString& line : lines) {
        const QString trimmed = line.trimmed();
        if (trimmed.startsWith(QStringLiteral("```"))) {
            if (!inCode) {
                inCode = true;
                codeLang = trimmed.mid(3).trimmed();
                codeBuf.clear();
            } else {
                const QString codeText = codeBuf.join(QLatin1Char('\n'));
                if (firstCodeOut.isEmpty()) firstCodeOut = codeText;
                const QString langHdr = codeLang.isEmpty() ? QStringLiteral("code") : codeLang.toHtmlEscaped();
                htmlOut += QStringLiteral(
                    "<div style=\"background-color:#0b101b;border:1px solid #2b3850;margin:4px 0;padding:6px;\">"
                    "<div style=\"color:#94a3b8;font-size:10px;\">%1</div>"
                    "<pre style=\"font-family:monospace;color:#dbeafe;margin:2px 0;\">%2</pre></div>")
                    .arg(langHdr, codeText.toHtmlEscaped());
                inCode = false;
                needBr = false;
            }
            continue;
        }
        if (inCode) {
            codeBuf.append(line);
            continue;
        }
        if (trimmed.startsWith(QStringLiteral("> "))) {
            htmlOut += QStringLiteral(
                "<div style=\"border-left:3px solid #38bdf8;background-color:#162032;padding:2px 8px;margin:2px 0;\">%1</div>")
                .arg(formatInlineMarkdownHtml(trimmed.mid(2)));
            needBr = false;
            continue;
        }
        if (trimmed.startsWith(QStringLiteral("- ")) || trimmed.startsWith(QStringLiteral("* "))) {
            htmlOut += QStringLiteral("<div><span style=\"color:#60a5fa;\">•</span> %1</div>")
                .arg(formatInlineMarkdownHtml(trimmed.mid(2)));
            needBr = false;
            continue;
        }
        static const QRegularExpression reOrdered(QStringLiteral("^(\\d+\\.)\\s+(.*)$"));
        const QRegularExpressionMatch om = reOrdered.match(trimmed);
        if (om.hasMatch()) {
            htmlOut += QStringLiteral("<div><span style=\"color:#60a5fa;\">%1</span> %2</div>")
                .arg(om.captured(1).toHtmlEscaped(), formatInlineMarkdownHtml(om.captured(2)));
            needBr = false;
            continue;
        }
        if (needBr) htmlOut += QStringLiteral("<br/>");
        htmlOut += formatInlineMarkdownHtml(line);
        needBr = true;
    }
    if (inCode && !codeBuf.isEmpty()) {
        const QString codeText = codeBuf.join(QLatin1Char('\n'));
        if (firstCodeOut.isEmpty()) firstCodeOut = codeText;
        htmlOut += QStringLiteral("<pre style=\"background-color:#0b101b;color:#dbeafe;font-family:monospace;\">%1</pre>")
            .arg(codeText.toHtmlEscaped());
    }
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
    loadUiState();
    connect(&m_channel, &UnixDomainChannel::envelopeReceived, this, &WireLoomBridge::onEnvelopeReceived);
    connect(&m_channel, &UnixDomainChannel::disconnected, this, &WireLoomBridge::onDisconnected);
    reconnect();
}

void WireLoomBridge::loadUiState() {
    QFile f(uiStateFilePath());
    if (!f.open(QIODevice::ReadOnly)) return;
    const QJsonDocument doc = QJsonDocument::fromJson(f.readAll());
    if (!doc.isObject()) return;
    const QJsonObject obj = doc.object();
    const QString lang = obj.value(QStringLiteral("language")).toString();
    if (lang == QStringLiteral("en-US") || lang == QStringLiteral("zh-Hans") || lang == QStringLiteral("auto")) {
        m_languagePref = lang;
    }
    if (obj.value(QStringLiteral("channel_scroll")).isObject()) {
        m_channelScrollState = obj.value(QStringLiteral("channel_scroll")).toObject();
    }
}

void WireLoomBridge::saveUiState() const {
    QJsonObject obj;
    obj.insert(QStringLiteral("language"), m_languagePref);
    obj.insert(QStringLiteral("channel_scroll"), m_channelScrollState);
    const QString path = uiStateFilePath();
    const QString tmp = path + QStringLiteral(".tmp");
    QFile f(tmp);
    if (f.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
        f.write(QJsonDocument(obj).toJson(QJsonDocument::Indented));
        f.close();
        QFile::remove(path);
        QFile::rename(tmp, path);
    }
}

QString WireLoomBridge::effectiveLocale() const {
    if (m_languagePref == QStringLiteral("en-US") || m_languagePref == QStringLiteral("zh-Hans")) {
        return m_languagePref;
    }
    return detectSystemLocale();
}

void WireLoomBridge::setLanguagePref(const QString& pref) {
    QString norm = QStringLiteral("auto");
    if (pref == QStringLiteral("en-US")) norm = QStringLiteral("en-US");
    else if (pref == QStringLiteral("zh-Hans")) norm = QStringLiteral("zh-Hans");
    if (m_languagePref == norm) return;
    m_languagePref = norm;
    saveUiState();
    m_actionBanner = strings().value(QStringLiteral("settingsSaved")).toString();
    Q_EMIT languageChanged();
    Q_EMIT stateChanged();
    Q_EMIT mediaStateChanged();
    refreshAll(m_activeSearchQuery, false);
}

QVariantMap WireLoomBridge::strings() const {
    const bool zh = (effectiveLocale() == QStringLiteral("zh-Hans"));
    QVariantMap m;
    auto put = [&](const char* k, const char* en, const char* zhStr) {
        m.insert(QString::fromLatin1(k), zh ? QString::fromUtf8(zhStr) : QString::fromUtf8(en));
    };
    put("connectingDaemon", "Connecting to wireloomd...", "正在连接 wireloomd...");
    put("connected", "Connected", "已连接");
    put("offline", "Offline", "离线");
    put("notConnected", "Not connected", "未连接");
    put("reconnect", "Reconnect", "重连");
    put("refresh", "Refresh", "刷新");
    put("channels", "Channels", "频道");
    put("newChannelPlaceholder", "new-channel", "新建频道名");
    put("peersHeader", "Peers (WireGuard / PEX)", "节点 (WireGuard / PEX)");
    put("dial", "Dial", "拨号重连");
    put("selfSuffix", "(self)", "（本机）");
    put("roleFull", "FULL", "完整节点");
    put("roleLight", "LIGHT", "轻节点");
    put("initCluster", "Init Cluster", "初始化集群");
    put("newInvite", "New Invite", "生成邀请码");
    put("inviteOutputPlaceholder", "Generated wl1:... invite", "生成的 wl1:... 邀请码");
    put("invitePastePlaceholder", "Paste wl1:... invite", "粘贴 wl1:... 邀请码");
    put("join", "Join", "加入");
    put("chatHeaderSuffix", "Local-First OpLog Chat", "本地优先 OpLog 聊天");
    put("deleteChannelBtn", "Delete #ch", "删除频道");
    put("deleteChannelPrefix", "Delete", "确认删除频道");
    put("keepMessagesGeneral", "Keep -> #general", "保留消息到 #general");
    put("deleteMessages", "Delete Messages", "同时删除消息");
    put("cancel", "Cancel", "取消");
    put("searchPlaceholder", "Search messages (FTS5)...", "全文检索消息 (FTS5)...");
    put("search", "Search", "搜索");
    put("composerPlaceholder", "Write a message (Enter to send, Shift+Enter for newline, Markdown supported)...", "输入消息（Enter 发送，Shift+Enter 换行，支持 Markdown 代码块）...");
    put("send", "Send", "发送");
    put("save", "Save", "保存");
    put("edit", "Edit", "编辑");
    put("delete", "Delete", "删除");
    put("cancelEdit", "Cancel Edit", "取消编辑");
    put("editingPrefix", "Editing message", "正在编辑消息");
    put("msgDeleted", "<deleted>", "<已删除>");
    put("tagDeleted", "[deleted]", "[已删除]");
    put("tagEdited", "(edited)", "（已编辑）");
    put("menuCopy", "Copy", "复制");
    put("menuCopyMessage", "Copy Message", "复制消息");
    put("menuCopyCode", "Copy Code", "复制代码");
    put("menuCut", "Cut", "剪切");
    put("menuPaste", "Paste", "粘贴");
    put("menuSelectAll", "Select All", "全选");
    put("menuUndo", "Undo", "撤销");
    put("menuRedo", "Redo", "重做");
    put("menuToggleTimestamp", "Toggle Full Timestamp", "切换完整时间");
    put("codeCopied", "Code copied to clipboard", "代码已复制到剪贴板");
    put("textCopied", "Copied to clipboard", "已复制到剪贴板");
    put("tabFiles", "Files", "文件");
    put("deleteFile", "Delete", "删除");
    put("removePeer", "Remove", "删除节点");
    put("pasteImageHint", "Image / Ctrl+V", "图片 / Ctrl+V");
    put("tabMedia", "Media", "音视频");
    put("tabNetwork", "Network", "网络");
    put("tabSettings", "Settings", "设置");
    put("filesHeader", "Mini ChunkStore (BLAKE3 / RF=2)", "分布式分块存储 (BLAKE3 / RF=2)");
    put("uploadPlaceholder", "Local file path to upload...", "输入本地文件路径上传...");
    put("upload", "Upload", "上传");
    put("fetch", "Fetch", "拉取");
    put("voiceHeader", "Opus Voice (P0 DSCP EF)", "Opus 语音 (P0 DSCP EF)");
    put("voiceStatePrefix", "State", "状态");
    put("voiceInRoom", "IN ROOM", "通话中");
    put("voiceOff", "OFF", "未加入");
    put("micPrefix", "Mic", "麦克风");
    put("micMuted", "MUTED", "已静音");
    put("micLive", "LIVE", "已开启");
    put("joinVoice", "Join Voice", "加入语音");
    put("leaveVoice", "Leave Voice", "退出语音");
    put("mute", "Mute", "静音");
    put("unmute", "Unmute", "取消静音");
    put("screenHeader", "50 Mbps Screen Share (1408 MTU + RS-FEC)", "50 Mbps 屏幕共享 (1408 MTU + RS-FEC)");
    put("screenIdle", "IDLE", "空闲");
    put("screenSharing", "SHARING", "共享中");
    put("screenWatching", "WATCHING", "观看中");
    put("bitrateLabel", "Bitrate:", "码率：");
    put("fpsLabel", "FPS:", "帧率：");
    put("startScreenShare", "Start Screen Share", "开始屏幕共享");
    put("stopScreenShare", "Stop Screen Share", "停止屏幕共享");
    put("startShareShort", "Start Share", "开始共享");
    put("stopShareShort", "Stop Share", "停止共享");
    put("watchViewer", "Watch (Viewer)", "观看画面");
    put("requestPli", "Request PLI", "请求关键帧");
    put("networkHeader", "WireGuard & Adapter Classifier", "WireGuard 与网卡分类");
    put("autoBind", "Auto", "自动");
    put("bind", "Bind", "绑定");
    put("adapterProxyExcluded", "ProxyTun (EXCLUDED)", "代理虚拟网卡（已排除）");
    put("adapterUp", "UP", "启用");
    put("adapterDown", "DOWN", "未启用");
    put("settingsHeader", "Settings", "设置");
    put("languageLabel", "Interface Language", "界面语言");
    put("langAuto", "Follow System (Auto)", "跟随系统（自动）");
    put("langEnUs", "English (en-US)", "English (en-US)");
    put("langZhHans", "简体中文 (zh-Hans)", "简体中文 (zh-Hans)");
    put("settingsSaved", "Settings saved", "设置已保存");
    put("settingsNotificationsNote", "Notifications use native OS APIs only (system sounds & focus mode apply).", "消息通知仅通过系统原生通知接口推送（遵循系统提示音与勿扰设置）。");
    put("settingsShortcutsNote", "Chat: Enter sends, Shift+Enter inserts newline, click timestamp to toggle full date/time.", "聊天快捷键：Enter 发送，Shift+Enter 换行，点击消息时间切换完整时间戳。");
    put("telemetryIdle", "Telemetry: Idle", "遥测：空闲");
    put("reply", "Reply", "回复");
    put("replyingTo", "Replying to", "正在回复");
    put("cancelReply", "Cancel Reply", "取消回复");
    put("loadOlderMessages", "Load older messages", "加载更早消息");
    put("sendImage", "Image", "发图片");
    put("imageAttachedPrefix", "Image attached", "已附加图片");
    put("imageLoading", "Loading image...", "正在同步图片...");
    put("displayNameLabel", "Display Name", "节点昵称");
    put("displayNamePlaceholder", "Enter new display name...", "输入新的显示名称...");
    put("saveDisplayName", "Save Name", "修改名字");
    put("deafen", "Deafen", "关闭听筒");
    put("undeafen", "Undeafen", "开启听筒");
    put("pttMode", "PTT Mode", "按键说话");
    put("pttHold", "Hold to Talk", "按住说话");
    put("masterVolume", "Master Volume", "总音量");
    put("vadThreshold", "VAD Threshold", "VAD 门限");
    put("voiceQuality", "Voice Quality", "音质档位");
    put("peerMixHeader", "Per-Peer Volume Mix", "成员独立混音");
    put("versionHeader", "About & Versions", "关于与版本");
    put("guiVersionLabel", "GUI", "客户端");
    put("coreVersionLabel", "Core", "核心服务");
    put("forzaCsvRec", "CSV Rec", "CSV 录制");
    put("forzaCsvStop", "Stop CSV", "停止录制");
    return m;
}

QString WireLoomBridge::guiVersionText() const {
#ifndef WIRELOOM_BUILD_VERSION
#define WIRELOOM_BUILD_VERSION "0.1.0"
#endif
#ifndef WIRELOOM_GIT_SHA
#define WIRELOOM_GIT_SHA "dev"
#endif
    return QStringLiteral("Qt6 QML · v%1 (%2)").arg(QStringLiteral(WIRELOOM_BUILD_VERSION), QStringLiteral(WIRELOOM_GIT_SHA));
}

QString WireLoomBridge::coreVersionText() const {
    if (!m_connectedVersion.isEmpty()) {
        return QStringLiteral("wireloomd v%1").arg(m_connectedVersion);
    }
    return strings().value(QStringLiteral("notConnected")).toString();
}

QString WireLoomBridge::connectionStatus() const {
    const QVariantMap t = strings();
    if (!m_connectedVersion.isEmpty()) {
        return QStringLiteral("%1 (v%2)").arg(t.value(QStringLiteral("connected")).toString(), m_connectedVersion);
    }
    if (!m_offlineReason.isEmpty()) {
        return QStringLiteral("%1: %2").arg(t.value(QStringLiteral("offline")).toString(), m_offlineReason);
    }
    return t.value(QStringLiteral("connectingDaemon")).toString();
}

QString WireLoomBridge::nodeSummary() const {
    if (m_nodeSummary.isEmpty()) {
        return strings().value(QStringLiteral("notConnected")).toString();
    }
    return m_nodeSummary;
}

QString WireLoomBridge::telemetrySummary() const {
    if (m_telemetrySummary.isEmpty()) {
        return strings().value(QStringLiteral("telemetryIdle")).toString();
    }
    return m_telemetrySummary;
}

QString WireLoomBridge::screenInfo() const {
    const QVariantMap t = strings();
    const QString mode = m_screenSharing ? t.value(QStringLiteral("screenSharing")).toString()
        : (m_screenWatching ? t.value(QStringLiteral("screenWatching")).toString()
                            : t.value(QStringLiteral("screenIdle")).toString());
    if (m_screenCodec.isEmpty()) return mode;
    return QStringLiteral("%1 | %2 | MTU %3 | ZC:%4")
        .arg(mode, m_screenCodec)
        .arg(m_screenMtu)
        .arg(m_screenZeroCopy ? QStringLiteral("ON") : QStringLiteral("OFF"));
}

QString WireLoomBridge::platformTag() const {
    return QStringLiteral("Qt 6 (%1)").arg(QGuiApplication::platformName());
}

void WireLoomBridge::copyToClipboard(const QString& text, bool isCode) {
    if (auto* cb = QGuiApplication::clipboard()) {
        cb->setText(text);
    }
    m_actionBanner = strings().value(isCode ? QStringLiteral("codeCopied") : QStringLiteral("textCopied")).toString();
    Q_EMIT stateChanged();
}

QString WireLoomBridge::clipboardText() const {
    if (auto* cb = QGuiApplication::clipboard()) {
        return cb->text();
    }
    return QString();
}

QVariantMap WireLoomBridge::getChannelScroll(const QString& channelId) const {
    QVariantMap out;
    if (m_channelScrollState.contains(channelId) && m_channelScrollState.value(channelId).isObject()) {
        const QJsonObject sc = m_channelScrollState.value(channelId).toObject();
        out.insert(QStringLiteral("hasSaved"), true);
        out.insert(QStringLiteral("atBottom"), sc.value(QStringLiteral("at_bottom")).toBool(true));
        out.insert(QStringLiteral("fraction"), sc.value(QStringLiteral("fraction")).toDouble(1.0));
    } else {
        out.insert(QStringLiteral("hasSaved"), false);
        out.insert(QStringLiteral("atBottom"), true);
        out.insert(QStringLiteral("fraction"), 1.0);
    }
    return out;
}

void WireLoomBridge::saveChannelScroll(const QString& channelId, bool atBottom, double fraction) {
    if (channelId.isEmpty()) return;
    QJsonObject next;
    next.insert(QStringLiteral("at_bottom"), atBottom);
    next.insert(QStringLiteral("fraction"), std::clamp(fraction, 0.0, 1.0));
    next.insert(QStringLiteral("anchor_event_id"), QString());
    if (m_channelScrollState.value(channelId).toObject() == next) {
        return;
    }
    m_channelScrollState.insert(channelId, next);
    saveUiState();
}

void WireLoomBridge::setWindowReadState(bool active, bool atBottom) {
    m_windowActive = active;
    m_chatAtBottom = atBottom;
    if (active && atBottom) {
        dismissChannelNotifications(m_activeChannel);
    }
}

void WireLoomBridge::dismissChannelNotifications(const QString& channelId) {
    const QString ch = channelId.isEmpty() ? m_activeChannel : channelId;
#if defined(Q_OS_LINUX)
    const QList<uint> ids = m_activeNotifIds.take(ch);
    if (!ids.isEmpty() && QDBusConnection::sessionBus().isConnected()) {
        for (uint id : ids) {
            if (id == 0) continue;
            QDBusMessage closeMsg = QDBusMessage::createMethodCall(
                QStringLiteral("org.freedesktop.Notifications"),
                QStringLiteral("/org/freedesktop/Notifications"),
                QStringLiteral("org.freedesktop.Notifications"),
                QStringLiteral("CloseNotification"));
            closeMsg << id;
            QDBusConnection::sessionBus().asyncCall(closeMsg);
        }
    }
#elif defined(Q_OS_WIN)
    Q_UNUSED(ch);
    // Clear active balloon tip if present
    static HWND s_dummy = nullptr;
    Q_UNUSED(s_dummy);
#else
    Q_UNUSED(ch);
#endif
}

void WireLoomBridge::sendNativeNotification(const QString& sender, const QString& channelId, const QString& body) {
    if (m_windowActive && m_chatAtBottom && channelId == m_activeChannel) {
        return;
    }
    const QString title = QStringLiteral("%1 · #%2").arg(sender, channelId);
    QString preview = body;
    preview.replace(QLatin1Char('\r'), QString());
    preview.replace(QLatin1Char('\n'), QLatin1Char(' '));
    preview = preview.trimmed();
    if (preview.isEmpty()) preview = QStringLiteral("[Image]");
    if (preview.size() > 160) preview = preview.left(159) + QStringLiteral("…");

#if defined(Q_OS_LINUX)
    // Non-blocking direct FreeDesktop D-Bus call (exact signature `susssasa{sv}i`, NO blocking Introspect)
    if (QDBusConnection::sessionBus().isConnected()) {
        QDBusMessage msg = QDBusMessage::createMethodCall(
            QStringLiteral("org.freedesktop.Notifications"),
            QStringLiteral("/org/freedesktop/Notifications"),
            QStringLiteral("org.freedesktop.Notifications"),
            QStringLiteral("Notify"));
        QVariantMap hints;
        hints.insert(QStringLiteral("category"), QStringLiteral("im.received"));
        hints.insert(QStringLiteral("desktop-entry"), QStringLiteral("org.wireloom.ui.qt6"));
        hints.insert(QStringLiteral("urgency"), QVariant::fromValue(static_cast<uchar>(1)));
        msg << QStringLiteral("WireLoom")
            << static_cast<uint>(0)
            << QStringLiteral("wireloom")
            << title
            << preview
            << QStringList{}
            << hints
            << static_cast<int>(5000);
        QDBusPendingCall pcall = QDBusConnection::sessionBus().asyncCall(msg);
        auto* watcher = new QDBusPendingCallWatcher(pcall, this);
        connect(watcher, &QDBusPendingCallWatcher::finished, this, [this, channelId](QDBusPendingCallWatcher* w) {
            QDBusPendingReply<uint> reply = *w;
            if (reply.isValid()) {
                const uint id = reply.value();
                if (id > 0) {
                    auto& list = m_activeNotifIds[channelId];
                    list.append(id);
                    if (list.size() > 32) list.removeFirst();
                }
            }
            w->deleteLater();
        });
        return;
    }
    QProcess::startDetached(
        QStringLiteral("notify-send"),
        QStringList{
            QStringLiteral("--app-name=WireLoom"),
            QStringLiteral("--icon=wireloom"),
            QStringLiteral("--category=im.received"),
            QStringLiteral("--hint=string:desktop-entry:org.wireloom.ui.qt6"),
            QStringLiteral("--expire-time=5000"),
            QStringLiteral("--"),
            title,
            preview,
        });
#elif defined(Q_OS_WIN)
    // Native Windows Shell notification with process-owned message-only HWND and valid icon
    static HWND s_notifyHwnd = nullptr;
    static bool s_iconAdded = false;
    if (!s_notifyHwnd) {
        s_notifyHwnd = CreateWindowExW(0, L"STATIC", L"WireLoomNotify", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    }
    if (s_notifyHwnd) {
        NOTIFYICONDATAW nid{};
        nid.cbSize = sizeof(nid);
        nid.hWnd = s_notifyHwnd;
        nid.uID = 0x574C5154;
        nid.hIcon = LoadIconW(nullptr, IDI_APPLICATION);
        nid.uFlags = NIF_ICON | NIF_INFO | NIF_TIP;
        nid.dwInfoFlags = NIIF_INFO;
        wcsncpy_s(nid.szTip, L"WireLoom", _TRUNCATE);
        wcsncpy_s(nid.szInfoTitle, title.toStdWString().c_str(), _TRUNCATE);
        wcsncpy_s(nid.szInfo, preview.toStdWString().c_str(), _TRUNCATE);
        if (!s_iconAdded) {
            s_iconAdded = Shell_NotifyIconW(NIM_ADD, &nid) != FALSE;
        } else {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
#else
    Q_UNUSED(title);
    Q_UNUSED(preview);
#endif
}

void WireLoomBridge::reconnect() {
    m_connectedVersion.clear();
    m_offlineReason.clear();
    Q_EMIT stateChanged();

    QString err;
    if (!m_channel.connectToPath(m_socketPath, &err)) {
        m_offlineReason = err;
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
    if (channelId.isEmpty() || channelId == m_activeChannel) return;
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

void WireLoomBridge::sendMessage(const QString& text, const QString& replyToEventIdHex, const QString& localImagePath) {
    const QString trimmed = text.trimmed();
    QString cleanImg = localImagePath.trimmed();
    if (cleanImg.startsWith(QStringLiteral("file://"))) {
        cleanImg = QUrl(cleanImg).toLocalFile();
    }
    if (trimmed.isEmpty() && cleanImg.isEmpty()) return;

    Request req;
    auto* sm = req.mutable_send_message();
    sm->set_channel_id(m_activeChannel.toStdString());
    sm->set_body_text(trimmed.toStdString());
    if (!replyToEventIdHex.isEmpty()) {
        sm->set_reply_to_event_id(fromHex(replyToEventIdHex));
    }
    if (!cleanImg.isEmpty()) {
        sm->set_local_image_path(cleanImg.toStdString());
    }
    sendRequest(req);
}

void WireLoomBridge::loadOlderMessages() {
    if (m_messages.isEmpty()) return;
    const QVariantMap oldest = m_messages.first().toMap();
    const uint64_t bp = oldest.value(QStringLiteral("hlcPhysicalMs")).toULongLong();
    const uint32_t bl = oldest.value(QStringLiteral("hlcLogical")).toUInt();
    const QString beid = oldest.value(QStringLiteral("eventIdHex")).toString();
    if (bp == 0) return;

    m_loadingOlder = true;
    Request req;
    auto* lm = req.mutable_list_messages();
    lm->set_channel_id(m_activeChannel.toStdString());
    lm->set_limit(200);
    lm->set_before_hlc_physical_ms(bp);
    lm->set_before_hlc_logical(bl);
    lm->set_before_event_id(fromHex(beid));
    sendRequest(req);
}

void WireLoomBridge::setDisplayName(const QString& displayName) {
    const QString trimmed = displayName.trimmed();
    if (trimmed.isEmpty()) return;
    Request req;
    req.mutable_set_display_name()->set_display_name(trimmed.toStdString());
    sendRequest(req);
}

void WireLoomBridge::openLocalFile(const QString& path) const {
    if (path.trimmed().isEmpty()) return;
#if defined(Q_OS_LINUX)
    QProcess::startDetached(QStringLiteral("xdg-open"), QStringList{path});
#elif defined(Q_OS_WIN)
    QProcess::startDetached(QStringLiteral("cmd"), QStringList{QStringLiteral("/C"), QStringLiteral("start"), QString(), path});
#endif
}

void WireLoomBridge::openUrl(const QString& url) const {
    const QString trimmed = url.trimmed();
    if (!trimmed.startsWith(QStringLiteral("https://")) && !trimmed.startsWith(QStringLiteral("http://"))) {
        return;
    }
    if (!QDesktopServices::openUrl(QUrl(trimmed))) {
        openLocalFile(trimmed);
    }
}

QString WireLoomBridge::pasteImageFromClipboard() const {
    const QClipboard* cb = QGuiApplication::clipboard();
    if (!cb) return QString();
    const QMimeData* mime = cb->mimeData();
    if (!mime) return QString();
    if (mime->hasImage()) {
        const QImage img = cb->image();
        if (!img.isNull()) {
            QString cacheBase = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
            if (cacheBase.isEmpty()) cacheBase = QDir::tempPath();
            QDir dir(cacheBase);
            dir.mkpath(QStringLiteral("wireloom/clipboard-images"));
            const QString dest = dir.filePath(
                QStringLiteral("wireloom/clipboard-images/clip-%1.png")
                    .arg(QDateTime::currentMSecsSinceEpoch()));
            if (img.save(dest, "PNG")) {
                return dest;
            }
        }
    }
    if (mime->hasUrls()) {
        static const QStringList exts = {
            QStringLiteral("png"), QStringLiteral("jpg"), QStringLiteral("jpeg"),
            QStringLiteral("webp"), QStringLiteral("gif"), QStringLiteral("bmp")
        };
        for (const QUrl& u : mime->urls()) {
            if (u.isLocalFile()) {
                const QString lp = u.toLocalFile();
                const QFileInfo fi(lp);
                if (fi.isFile() && exts.contains(fi.suffix().toLower())) {
                    return lp;
                }
            }
        }
    }
    return QString();
}

void WireLoomBridge::deleteFile(const QString& fileIdHex) {
    if (fileIdHex.isEmpty()) return;
    Request req;
    req.mutable_delete_file()->set_file_id(fromHex(fileIdHex));
    sendRequest(req);
}

void WireLoomBridge::removePeer(const QString& nodeIdHex) {
    if (nodeIdHex.isEmpty()) return;
    Request req;
    req.mutable_remove_peer()->set_node_id(fromHex(nodeIdHex));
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

void WireLoomBridge::forzaAction(const QString& action, int demoHz, bool hasImperial, bool useImperial, const QString& gameProfile, bool hasRecording, bool recording) {
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action(action.toStdString());
    fz->set_demo_hz(static_cast<uint32_t>(std::max(0, demoHz)));
    if (hasImperial) fz->set_use_imperial(useImperial);
    if (!gameProfile.isEmpty()) fz->set_game_profile(gameProfile.toStdString());
    if (hasRecording) fz->set_recording(recording);
    fz->set_channel_id(m_activeChannel.toStdString());
    sendRequest(req);
}

void WireLoomBridge::launchForzaHud() {
    QStringList args{QStringLiteral("--mode"), QStringLiteral("hud")};
    if (!m_forzaShmPath.isEmpty()) {
        args << QStringLiteral("--forza-shm") << m_forzaShmPath;
    }
    QProcess::startDetached(QStringLiteral("wireloom-viewer"), args);
}

void WireLoomBridge::diagnoseRoutes() {
    Request req;
    req.mutable_diagnose_routes();
    sendRequest(req);
}

void WireLoomBridge::voiceAction(const QString& action) {
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action(action.toStdString());
    va->set_room_id("general");
    if (action == QStringLiteral("set_ptt_mode")) {
        va->set_flag(!m_voicePttMode);
    }
    sendRequest(req);
}

void WireLoomBridge::setVoiceMasterVolume(double volume) {
    m_voiceMasterVolume = std::clamp(std::round(volume * 20.0) / 20.0, 0.0, 2.0);
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_master_volume");
    va->set_room_id("general");
    va->set_volume(static_cast<float>(m_voiceMasterVolume));
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoiceVadThreshold(double db) {
    m_voiceVadThresholdDb = std::clamp(db, -80.0, -10.0);
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_vad_threshold");
    va->set_room_id("general");
    va->set_vad_threshold_db(static_cast<float>(m_voiceVadThresholdDb));
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoiceQuality(const QString& preset) {
    m_voiceQualityPreset = preset;
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_quality");
    va->set_room_id("general");
    va->set_quality_preset(preset.toStdString());
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoicePttPressed(bool pressed) {
    m_voicePttPressed = pressed;
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_ptt_pressed");
    va->set_room_id("general");
    va->set_flag(pressed);
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setPeerMix(const QString& nodeIdHex, double volume, bool localMuted) {
    const double clamped = std::clamp(std::round(volume * 20.0) / 20.0, 0.0, 2.0);
    m_peerMixCache[nodeIdHex] = qMakePair(clamped, localMuted);
    for (auto& item : m_peerMixes) {
        QVariantMap map = item.toMap();
        if (map.value(QStringLiteral("nodeIdHex")).toString() == nodeIdHex) {
            map[QStringLiteral("volume")] = clamped;
            map[QStringLiteral("muted")] = localMuted;
            item = map;
            break;
        }
    }
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_peer_mix");
    va->set_room_id("general");
    const QByteArray rawId = QByteArray::fromHex(nodeIdHex.toLatin1());
    va->set_target_node_id(rawId.constData(), static_cast<size_t>(rawId.size()));
    va->set_volume(static_cast<float>(clamped));
    va->set_flag(localMuted);
    sendRequest(req);
    Q_EMIT peersChanged();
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
            m_offlineReason = QString::fromStdString(ack.reject_reason());
            Q_EMIT stateChanged();
            return;
        }
        m_connectedVersion = QString::fromStdString(ack.daemon_version());
        m_offlineReason.clear();
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, true);
        voiceAction(QStringLiteral("status"));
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
    m_connectedVersion.clear();
    m_offlineReason = reason;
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

    const QVariantMap t = strings();
    switch (resp.payload_case()) {
    case Response::kGetStatus: {
        const auto& st = resp.get_status();
        m_localDisplayName = QString::fromStdString(st.display_name());
        const QString role = (st.role() == NODE_ROLE_LIGHT) ? QStringLiteral("LIGHT") : QStringLiteral("FULL");
        m_nodeSummary = QStringLiteral("%1 (%2) | %3 | MTU %4 | %5/%6 | IPC: %7")
            .arg(m_localDisplayName)
            .arg(QString::fromStdString(st.fingerprint()))
            .arg(role)
            .arg(st.effective_mtu())
            .arg(st.online_peer_count())
            .arg(st.total_peer_count())
            .arg(st.connected_ipc_clients());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kSetDisplayName: {
        m_localDisplayName = QString::fromStdString(resp.set_display_name().display_name());
        m_actionBanner = QStringLiteral("✓ %1").arg(m_localDisplayName);
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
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
        m_peerMixes.clear();
        for (const auto& p : resp.list_peers().peers()) {
            QVariantMap row;
            const QString nodeHex = toHexFull(p.node_id());
            const QString rawName = QString::fromStdString(p.display_name());
            QString name = rawName;
            if (p.is_self()) name += QStringLiteral(" ") + t.value(QStringLiteral("selfSuffix")).toString();
            row.insert(QStringLiteral("nodeIdHex"), nodeHex);
            row.insert(QStringLiteral("isSelf"), p.is_self());
            row.insert(QStringLiteral("name"), name);
            row.insert(QStringLiteral("role"), p.role() == NODE_ROLE_LIGHT
                ? t.value(QStringLiteral("roleLight")).toString()
                : t.value(QStringLiteral("roleFull")).toString());
            row.insert(QStringLiteral("online"), p.state() == PEER_CONNECTION_STATE_ONLINE);
            row.insert(QStringLiteral("metrics"), QStringLiteral("%1ms | MTU %2").arg(p.rtt_ms()).arg(p.effective_mtu()));
            QStringList eps;
            for (const auto& ep : p.endpoints()) eps.append(QString::fromStdString(ep));
            row.insert(QStringLiteral("endpoints"), eps.join(QStringLiteral(", ")));
            m_peers.append(row);
            if (!p.is_self()) {
                const auto cached = m_peerMixCache.value(nodeHex, qMakePair(1.0, false));
                QVariantMap mrow;
                mrow.insert(QStringLiteral("nodeIdHex"), nodeHex);
                mrow.insert(QStringLiteral("name"), rawName);
                mrow.insert(QStringLiteral("volume"), cached.first);
                mrow.insert(QStringLiteral("muted"), cached.second);
                m_peerMixes.append(mrow);
            }
        }
        Q_EMIT peersChanged();
        break;
    }
    case Response::kListMessages: {
        const auto& lm = resp.list_messages();
        m_hasMoreMessages = lm.has_more();
        if (m_loadingOlder) {
            m_loadingOlder = false;
            QSet<QString> existing;
            for (const auto& item : m_messages) {
                existing.insert(item.toMap().value(QStringLiteral("eventIdHex")).toString());
            }
            QVariantList prepended;
            for (const auto& m : lm.messages()) {
                const QVariantMap row = messageToVariant(m);
                const QString id = row.value(QStringLiteral("eventIdHex")).toString();
                if (!existing.contains(id)) {
                    prepended.append(row);
                }
            }
            for (const auto& item : m_messages) {
                prepended.append(item);
            }
            m_messages = prepended;
            Q_EMIT messagesChanged();
        } else {
            m_messages.clear();
            for (const auto& m : lm.messages()) {
                m_messages.append(messageToVariant(m));
            }
            Q_EMIT messagesChanged();
            Q_EMIT messagesReset();
        }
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
                QStringLiteral("%1 | %2 | %3/%4 | RF=%5")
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
        m_actionBanner = QStringLiteral("+ %1")
            .arg(QString::fromStdString(resp.put_file().manifest().filename()));
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kFetchFile: {
        const auto& ff = resp.fetch_file();
        m_actionBanner = QStringLiteral("%1 -> %2")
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
            case ADAPTER_KIND_PROXY_TUN:
                kind = t.value(QStringLiteral("adapterProxyExcluded")).toString();
                isProxy = true;
                break;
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
                    .arg(a.is_up() ? t.value(QStringLiteral("adapterUp")).toString()
                                   : t.value(QStringLiteral("adapterDown")).toString()));
            m_adapters.append(row);
        }
        Q_EMIT adaptersChanged();
        break;
    }
    case Response::kSelectBindAdapter: {
        const auto& sb = resp.select_bind_adapter();
        m_actionBanner = QStringLiteral("%1 (MTU %2)")
            .arg(QString::fromStdString(sb.bound_listen_addr()))
            .arg(sb.effective_mtu());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, true);
        break;
    }
    case Response::kDeleteChannel: {
        const auto& dc = resp.delete_channel();
        m_actionBanner = QStringLiteral("-%1").arg(dc.affected_messages());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kDeleteFile:
    case Response::kRemovePeer:
        refreshAll(m_activeSearchQuery, false);
        break;
    case Response::kInitCluster: {
        m_lastInvite = QString::fromStdString(resp.init_cluster().invite_code());
        m_actionBanner = QString::fromStdString(resp.init_cluster().cluster_id_hex());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kCreateInvite: {
        m_lastInvite = QString::fromStdString(resp.create_invite().invite_code());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kJoinCluster: {
        m_actionBanner = QString::fromStdString(resp.join_cluster().cluster_id_hex());
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    }
    case Response::kReconnectPeers: {
        m_actionBanner = QStringLiteral("Dial: %1").arg(resp.reconnect_peers().triggered_peers());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kVoiceAction: {
        const auto& v = resp.voice_action();
        m_voiceActive = v.active();
        m_voiceMuted = v.muted();
        m_voiceDeafened = v.deafened();
        m_voicePttMode = v.ptt_mode();
        if (v.master_volume() > 0.001f || m_voiceMasterVolume != 0.0) {
            m_voiceMasterVolume = std::clamp(static_cast<double>(v.master_volume()), 0.0, 2.0);
        }
        if (v.vad_threshold_db() < -1.0f) {
            m_voiceVadThresholdDb = std::clamp(static_cast<double>(v.vad_threshold_db()), -80.0, -10.0);
        }
        if (!v.quality_preset().empty()) {
            m_voiceQualityPreset = QString::fromStdString(v.quality_preset());
        }
        Q_EMIT mediaStateChanged();
        Q_EMIT stateChanged();
        break;
    }
    case Response::kForzaAction: {
        const auto& fz = resp.forza_action();
        m_forzaStreaming = fz.active();
        m_forzaUdpListening = fz.udp_listening();
        m_forzaDemoActive = fz.demo_active();
        m_forzaDemoDual = fz.demo_dual();
        m_forzaUseImperial = fz.use_imperial();
        m_forzaRecording = fz.recording();
        if (!fz.game_profile().empty()) m_forzaGameProfile = QString::fromStdString(fz.game_profile());
        if (!fz.shm_path().empty()) m_forzaShmPath = QString::fromStdString(fz.shm_path());
        if (fz.udp_ports_size() > 0) {
            QStringList ps;
            for (int i = 0; i < fz.udp_ports_size(); ++i) ps.append(QString::number(fz.udp_ports(i)));
            m_forzaUdpPortsText = ps.join(QStringLiteral(","));
        }
        Q_EMIT forzaStateChanged();
        break;
    }
    case Response::kDiagnoseRoutes: {
        const auto& dr = resp.diagnose_routes();
        QStringList lines;
        for (const auto& e : dr.results()) {
            lines.append(QStringLiteral("[%1] %2 (%3) -> %4 : %5")
                .arg(QString::fromStdString(e.status()),
                     QString::fromStdString(e.target_label()),
                     QString::fromStdString(e.target_ip()),
                     QString::fromStdString(e.actual_interface_name()),
                     QString::fromStdString(e.message())));
        }
        for (const auto& w : dr.warnings()) lines.append(QString::fromStdString(w));
        m_routeDiagSummary = lines.join(QChar('\n'));
        m_routeDiagJson = QString::fromStdString(dr.sing_box_exclude_json());
        m_routeHasHijack = dr.has_hijack();
        Q_EMIT routeDiagChanged();
        break;
    }
    case Response::kScreenShareAction: {
        const auto& s = resp.screen_share_action();
        m_screenSharing = s.sharing();
        m_screenWatching = s.watching();
        m_screenCodec = QString::fromStdString(s.codec());
        m_screenMtu = s.negotiated_mtu();
        m_screenZeroCopy = s.zero_copy_active();
        if (s.watching()) {
            trySpawnViewer(m_socketPath);
        }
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
        const QVariantMap row = messageToVariant(msg);
        const QString id = row.value(QStringLiteral("eventIdHex")).toString();
        bool alreadySeen = false;
        for (int i = 0; i < m_messages.size(); ++i) {
            if (m_messages[i].toMap().value(QStringLiteral("eventIdHex")).toString() == id) {
                alreadySeen = true;
                break;
            }
        }
        if (!msg.is_self() && !msg.is_deleted() && !msg.is_edited() && !alreadySeen) {
            QString bodyStr = QString::fromStdString(msg.body_text());
            if (bodyStr.trimmed().isEmpty() && !msg.attachment_filename().empty()) {
                bodyStr = QStringLiteral("[Image] %1").arg(QString::fromStdString(msg.attachment_filename()));
            }
            sendNativeNotification(
                QString::fromStdString(msg.sender_name()),
                QString::fromStdString(msg.channel_id()),
                bodyStr);
        }
        if (QString::fromStdString(msg.channel_id()) != m_activeChannel) break;
        if (!m_activeSearchQuery.trimmed().isEmpty()) {
            refreshAll(m_activeSearchQuery, false);
            break;
        }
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
        if (!replaced) {
            Q_EMIT chatMessageArrived(msg.is_self());
        }
        break;
    }
    case Event::kChunkTransferProgress: {
        const auto& p = ev.chunk_transfer_progress();
        m_chunkProgress = QStringLiteral("%1: %2/%3 (%4 KB/s, %5 src)")
            .arg(toHexFull(p.file_id()).left(8))
            .arg(p.completed_chunks())
            .arg(p.total_chunks())
            .arg(p.bytes_per_sec() / 1024)
            .arg(p.active_sources());
        Q_EMIT stateChanged();
        break;
    }
    case Event::kForzaStateChanged: {
        const auto& fz = ev.forza_state_changed();
        m_forzaStreaming = fz.active();
        m_forzaUdpListening = fz.udp_listening();
        m_forzaDemoActive = fz.demo_active();
        m_forzaDemoDual = fz.demo_dual();
        m_forzaUseImperial = fz.use_imperial();
        m_forzaRecording = fz.recording();
        if (!fz.game_profile().empty()) m_forzaGameProfile = QString::fromStdString(fz.game_profile());
        if (!fz.shm_path().empty()) m_forzaShmPath = QString::fromStdString(fz.shm_path());
        if (fz.udp_ports_size() > 0) {
            QStringList ps;
            for (int i = 0; i < fz.udp_ports_size(); ++i) ps.append(QString::number(fz.udp_ports(i)));
            m_forzaUdpPortsText = ps.join(QStringLiteral(","));
        }
        Q_EMIT forzaStateChanged();
        break;
    }
    case Event::kMediaTelemetry: {
        const auto& t = ev.media_telemetry();
        const bool mediaChanged = (m_voiceActive != t.voice_active())
            || (m_screenSharing != t.screen_sharing())
            || (m_screenWatching != t.screen_watching());
        m_voiceActive = t.voice_active();
        m_screenSharing = t.screen_sharing();
        m_screenWatching = t.screen_watching();
        if (!t.voice_active() && !t.screen_sharing() && !t.screen_watching()
            && t.video_bitrate_kbps() == 0 && t.video_fps() <= 0.01f && t.voice_level_db() <= -89.5f) {
            m_telemetrySummary.clear();
        } else {
            m_telemetrySummary = QStringLiteral(
                "%1 dBFS | RTT %2ms | MTU %3 | Loss %4% | %5 Mbps@%6fps | FEC %7% | ZC %8")
                .arg(t.voice_level_db(), 0, 'f', 1)
                .arg(t.rtt_ms())
                .arg(t.effective_mtu())
                .arg(t.packet_loss_percent(), 0, 'f', 2)
                .arg(static_cast<double>(t.video_bitrate_kbps()) / 1000.0, 0, 'f', 1)
                .arg(t.video_fps(), 0, 'f', 0)
                .arg(t.fec_overhead_percent(), 0, 'f', 1)
                .arg(t.zero_copy_active() ? QStringLiteral("ON") : QStringLiteral("OFF"));
        }
        if (mediaChanged) {
            Q_EMIT mediaStateChanged();
        }
        Q_EMIT stateChanged();
        break;
    }
    default:
        break;
    }
}

QVariantMap WireLoomBridge::messageToVariant(const ChatMessage& m) const {
    const QVariantMap t = strings();
    const bool zh = (effectiveLocale() == QStringLiteral("zh-Hans"));
    QVariantMap row;
    const QString hex = toHexFull(m.event_id());
    row.insert(QStringLiteral("eventIdHex"), hex);
    row.insert(QStringLiteral("shortId"), hex.left(12));
    row.insert(QStringLiteral("sender"), QString::fromStdString(m.sender_name()));
    row.insert(QStringLiteral("hlcPhysicalMs"), static_cast<qulonglong>(m.hlc_physical_ms()));
    row.insert(QStringLiteral("hlcLogical"), static_cast<uint>(m.hlc_logical()));
    row.insert(QStringLiteral("replyToEventIdHex"), toHexFull(m.reply_to_event_id()));
    row.insert(QStringLiteral("replyToSender"), QString::fromStdString(m.reply_to_sender()));
    row.insert(QStringLiteral("replyToPreview"), QString::fromStdString(m.reply_to_preview()));
    const QString attMime = QString::fromStdString(m.attachment_mime());
    const QString attName = QString::fromStdString(m.attachment_filename());
    const QString attLower = attName.toLower();
    const bool isImg = attMime.toLower().startsWith(QStringLiteral("image/"))
        || attLower.endsWith(QStringLiteral(".png"))
        || attLower.endsWith(QStringLiteral(".jpg"))
        || attLower.endsWith(QStringLiteral(".jpeg"))
        || attLower.endsWith(QStringLiteral(".webp"))
        || attLower.endsWith(QStringLiteral(".gif"));
    row.insert(QStringLiteral("isImage"), isImg);
    row.insert(QStringLiteral("attachmentFileIdHex"), toHexFull(m.attachment_file_id()));
    row.insert(QStringLiteral("attachmentFilename"), attName);
    row.insert(QStringLiteral("attachmentLocalPath"), QString::fromStdString(m.attachment_local_path()));
    row.insert(QStringLiteral("attachmentReady"), m.attachment_ready());

    const QDateTime dt = QDateTime::fromMSecsSinceEpoch(static_cast<qint64>(m.hlc_physical_ms())).toLocalTime();
    row.insert(QStringLiteral("shortTime"), m.hlc_physical_ms() > 0 ? dt.toString(QStringLiteral("HH:mm")) : QString());
    row.insert(QStringLiteral("fullTime"), m.hlc_physical_ms() > 0 ? dt.toString(QStringLiteral("yyyy-MM-dd HH:mm:ss")) : QString());
    row.insert(QStringLiteral("dateLabel"), m.hlc_physical_ms() > 0
        ? dt.toString(zh ? QStringLiteral("yyyy年MM月dd日") : QStringLiteral("yyyy-MM-dd"))
        : QString());

    const QString plainBody = m.is_deleted()
        ? t.value(QStringLiteral("msgDeleted")).toString()
        : QString::fromStdString(m.body_text());
    QString htmlBody;
    QString firstCode;
    if (m.is_deleted()) {
        htmlBody = QStringLiteral("<span style=\"color:#64748b;\">%1</span>").arg(plainBody.toHtmlEscaped());
    } else {
        markdownToRichHtml(plainBody, htmlBody, firstCode);
    }
    row.insert(QStringLiteral("body"), plainBody);
    row.insert(QStringLiteral("htmlBody"), htmlBody);
    row.insert(QStringLiteral("firstCode"), firstCode);
    row.insert(QStringLiteral("isDeleted"), m.is_deleted());
    row.insert(QStringLiteral("canMutate"), m.is_self() && !m.is_deleted());

    QString tag;
    if (m.is_deleted()) tag = t.value(QStringLiteral("tagDeleted")).toString();
    else if (m.is_edited()) tag = t.value(QStringLiteral("tagEdited")).toString();
    row.insert(QStringLiteral("tag"), tag);
    return row;
}
