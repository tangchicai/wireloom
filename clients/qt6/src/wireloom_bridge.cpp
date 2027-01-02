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
#include <QSet>
#include <QStandardPaths>
#include <QTimer>
#include <QUrl>
#include <QVariantMap>

#if defined(Q_OS_LINUX)
#include <QDBusConnection>
#include <QDBusMessage>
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

#ifndef WIRELOOM_BUILD_VERSION
#define WIRELOOM_BUILD_VERSION "0.1.0"
#endif
#ifndef WIRELOOM_GIT_SHA
#define WIRELOOM_GIT_SHA "dev"
#endif

namespace {
QString toHexFull(const std::string& bytes) {
    QByteArray ba(bytes.data(), static_cast<qsizetype>(bytes.size()));
    return QString::fromLatin1(ba.toHex());
}

std::string fromHex(const QString& hex) {
    QString clean = hex.trimmed();
    if (clean.startsWith(QStringLiteral("0x"), Qt::CaseInsensitive)) {
        clean = clean.mid(2);
    }
    QByteArray ba = QByteArray::fromHex(clean.toLatin1());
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

QString highlightCodeHtml(const QString& lang, const QString& code) {
    static const QSet<QString> kKeywords = {
        QStringLiteral("fn"), QStringLiteral("let"), QStringLiteral("mut"), QStringLiteral("const"),
        QStringLiteral("static"), QStringLiteral("pub"), QStringLiteral("struct"), QStringLiteral("enum"),
        QStringLiteral("impl"), QStringLiteral("trait"), QStringLiteral("type"), QStringLiteral("where"),
        QStringLiteral("use"), QStringLiteral("mod"), QStringLiteral("crate"), QStringLiteral("super"),
        QStringLiteral("self"), QStringLiteral("Self"), QStringLiteral("async"), QStringLiteral("await"),
        QStringLiteral("move"), QStringLiteral("match"), QStringLiteral("if"), QStringLiteral("else"),
        QStringLiteral("for"), QStringLiteral("while"), QStringLiteral("loop"), QStringLiteral("in"),
        QStringLiteral("break"), QStringLiteral("continue"), QStringLiteral("return"), QStringLiteral("unsafe"),
        QStringLiteral("as"), QStringLiteral("true"), QStringLiteral("false"), QStringLiteral("null"),
        QStringLiteral("nil"), QStringLiteral("None"), QStringLiteral("Some"), QStringLiteral("Ok"),
        QStringLiteral("Err"), QStringLiteral("function"), QStringLiteral("var"), QStringLiteral("class"),
        QStringLiteral("interface"), QStringLiteral("import"), QStringLiteral("export"), QStringLiteral("from"),
        QStringLiteral("default"), QStringLiteral("new"), QStringLiteral("this"), QStringLiteral("try"),
        QStringLiteral("catch"), QStringLiteral("throw"), QStringLiteral("switch"), QStringLiteral("case"),
        QStringLiteral("void"), QStringLiteral("def"), QStringLiteral("elif"), QStringLiteral("lambda"),
        QStringLiteral("pass"), QStringLiteral("with"), QStringLiteral("not"), QStringLiteral("and"),
        QStringLiteral("or"), QStringLiteral("is"), QStringLiteral("True"), QStringLiteral("False"),
        QStringLiteral("public"), QStringLiteral("private"), QStringLiteral("protected"), QStringLiteral("internal"),
        QStringLiteral("override"), QStringLiteral("readonly"), QStringLiteral("namespace"), QStringLiteral("using"),
        QStringLiteral("package"), QStringLiteral("func"), QStringLiteral("defer"), QStringLiteral("go"),
        QStringLiteral("auto"), QStringLiteral("constexpr"), QStringLiteral("nullptr"),
        QStringLiteral("SELECT"), QStringLiteral("FROM"), QStringLiteral("WHERE"), QStringLiteral("INSERT"),
        QStringLiteral("UPDATE"), QStringLiteral("DELETE"), QStringLiteral("CREATE"), QStringLiteral("TABLE"),
        QStringLiteral("JOIN"), QStringLiteral("ORDER"), QStringLiteral("GROUP"), QStringLiteral("LIMIT"),
    };
    static const QSet<QString> kPrimitiveTypes = {
        QStringLiteral("bool"), QStringLiteral("char"), QStringLiteral("str"), QStringLiteral("i8"),
        QStringLiteral("i16"), QStringLiteral("i32"), QStringLiteral("i64"), QStringLiteral("isize"),
        QStringLiteral("u8"), QStringLiteral("u16"), QStringLiteral("u32"), QStringLiteral("u64"),
        QStringLiteral("usize"), QStringLiteral("f32"), QStringLiteral("f64"), QStringLiteral("int"),
        QStringLiteral("uint"), QStringLiteral("float"), QStringLiteral("double"), QStringLiteral("long"),
        QStringLiteral("byte"), QStringLiteral("string"), QStringLiteral("object"), QStringLiteral("size_t"),
    };

    const QString ll = lang.trimmed().toLower();
    const bool hashComments = (ll.isEmpty() || ll == QStringLiteral("py") || ll == QStringLiteral("python")
        || ll == QStringLiteral("sh") || ll == QStringLiteral("bash") || ll == QStringLiteral("zsh")
        || ll == QStringLiteral("toml") || ll == QStringLiteral("yaml") || ll == QStringLiteral("yml")
        || ll == QStringLiteral("ps1") || ll == QStringLiteral("pwsh") || ll == QStringLiteral("cmake"));
    const bool dashComments = (ll == QStringLiteral("sql") || ll == QStringLiteral("lua"));

    QString out;
    out.reserve(code.size() * 2);
    const int n = code.size();
    int i = 0;
    auto span = [&](const char* col, const QString& txt) {
        out += QStringLiteral("<span style=\"color:%1;\">%2</span>").arg(QString::fromLatin1(col), txt.toHtmlEscaped());
    };

    while (i < n) {
        const QChar c = code[i];
        if (c == QLatin1Char('/') && i + 1 < n && code[i + 1] == QLatin1Char('/')) {
            int s = i;
            while (i < n && code[i] != QLatin1Char('\n')) ++i;
            span("#8B949E", code.mid(s, i - s));
            continue;
        }
        if (c == QLatin1Char('/') && i + 1 < n && code[i + 1] == QLatin1Char('*')) {
            int s = i;
            i += 2;
            while (i + 1 < n && !(code[i] == QLatin1Char('*') && code[i + 1] == QLatin1Char('/'))) ++i;
            i = qMin(n, i + 2);
            span("#8B949E", code.mid(s, i - s));
            continue;
        }
        if (hashComments && c == QLatin1Char('#') && !(i + 1 < n && code[i + 1] == QLatin1Char('['))) {
            int s = i;
            while (i < n && code[i] != QLatin1Char('\n')) ++i;
            span("#8B949E", code.mid(s, i - s));
            continue;
        }
        if (dashComments && c == QLatin1Char('-') && i + 1 < n && code[i + 1] == QLatin1Char('-')) {
            int s = i;
            while (i < n && code[i] != QLatin1Char('\n')) ++i;
            span("#8B949E", code.mid(s, i - s));
            continue;
        }
        if (c == QLatin1Char('"') || c == QLatin1Char('\'') || c == QLatin1Char('`')) {
            const QChar q = c;
            int s = i++;
            while (i < n) {
                if (code[i] == QLatin1Char('\\') && i + 1 < n) { i += 2; continue; }
                if (code[i] == q) { ++i; break; }
                if (code[i] == QLatin1Char('\n') && q != QLatin1Char('`')) break;
                ++i;
            }
            span("#A5D6FF", code.mid(s, i - s));
            continue;
        }
        if (c.isDigit() && (i == 0 || !(code[i - 1].isLetterOrNumber() || code[i - 1] == QLatin1Char('_')))) {
            int s = i++;
            while (i < n && (code[i].isLetterOrNumber() || code[i] == QLatin1Char('_')
                   || (code[i] == QLatin1Char('.') && i + 1 < n && code[i + 1].isDigit()))) ++i;
            span("#79C0FF", code.mid(s, i - s));
            continue;
        }
        if (c.isLetter() || c == QLatin1Char('_')) {
            int s = i++;
            while (i < n && (code[i].isLetterOrNumber() || code[i] == QLatin1Char('_'))) ++i;
            const QString word = code.mid(s, i - s);
            int k = i;
            while (k < n && (code[k] == QLatin1Char(' ') || code[k] == QLatin1Char('\t'))) ++k;
            const bool isFunc = (k < n && (code[k] == QLatin1Char('(') || code[k] == QLatin1Char('!')));
            const bool isPascal = (word.size() >= 2 && word[0].isUpper() && word.mid(1).contains(QRegularExpression(QStringLiteral("[a-z]"))));
            if (kKeywords.contains(word)) {
                span("#FF7B72", word);
            } else if (kPrimitiveTypes.contains(word) || isPascal) {
                span("#FFA657", word);
            } else if (isFunc) {
                span("#D2A8FF", word);
            } else {
                out += word.toHtmlEscaped();
            }
            continue;
        }
        out += QString(c).toHtmlEscaped();
        ++i;
    }
    return out;
}

QString formatInlineMarkdownHtml(const QString& line) {
    QString s = line.toHtmlEscaped();
    static const QRegularExpression reCode(QStringLiteral("`([^`]+)`"));
    s.replace(reCode, QStringLiteral("<code style=\"background-color:#111216;color:#E6EDF3;font-family:monospace;\">&nbsp;\\1&nbsp;</code>"));
    static const QRegularExpression reBold(QStringLiteral("\\*\\*([^*]+)\\*\\*"));
    s.replace(reBold, QStringLiteral("<b>\\1</b>"));
    static const QRegularExpression reStrike(QStringLiteral("~~([^~]+)~~"));
    s.replace(reStrike, QStringLiteral("<s>\\1</s>"));
    static const QRegularExpression reItalic(QStringLiteral("(?<!\\*)\\*([^*]+)\\*(?!\\*)"));
    s.replace(reItalic, QStringLiteral("<i>\\1</i>"));
    static const QRegularExpression reLink(QStringLiteral("\\[([^\\]]+)\\]\\((https?://[^\\)]+)\\)"));
    s.replace(reLink, QStringLiteral("<a href=\"\\2\" style=\"color:#58A6FF;text-decoration:underline;\">\\1</a>"));
    static const QRegularExpression reBareUrl(QStringLiteral("(?<!href=\")(?<!>)(https?://[^\\s<>\"]+?)([.,;:!?\\)\\]]*)(?=\\s|$|<)"));
    s.replace(reBareUrl, QStringLiteral("<a href=\"\\1\" style=\"color:#58A6FF;text-decoration:underline;\">\\1</a>\\2"));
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
                    "<div style=\"background-color:#111216;border:1px solid #262830;margin:4px 0;padding:6px;\">"
                    "<div style=\"color:#8B949E;font-size:10px;\">%1</div>"
                    "<pre style=\"font-family:monospace;color:#E6EDF3;margin:2px 0;\">%2</pre></div>")
                    .arg(langHdr, highlightCodeHtml(codeLang, codeText));
                inCode = false;
                needBr = false;
            }
            continue;
        }
        if (inCode) {
            codeBuf.append(line);
            continue;
        }
        static const QRegularExpression reHeading(QStringLiteral("^(#{1,6})\\s+(.*)$"));
        const QRegularExpressionMatch hm = reHeading.match(trimmed);
        if (hm.hasMatch()) {
            const int lvl = hm.captured(1).size();
            const int px = (lvl == 1) ? 16 : (lvl == 2 ? 14 : 13);
            htmlOut += QStringLiteral("<div style=\"font-size:%1px;font-weight:700;color:#FFFFFF;margin:3px 0;\">%2</div>")
                .arg(px)
                .arg(formatInlineMarkdownHtml(hm.captured(2)));
            needBr = false;
            continue;
        }
        if (trimmed.startsWith(QStringLiteral("> "))) {
            htmlOut += QStringLiteral(
                "<div style=\"border-left:3px solid #4B5263;background-color:#141519;color:#A1A6B3;padding:3px 8px;margin:2px 0;\">%1</div>")
                .arg(formatInlineMarkdownHtml(trimmed.mid(2)));
            needBr = false;
            continue;
        }
        if (trimmed.startsWith(QStringLiteral("- ")) || trimmed.startsWith(QStringLiteral("* "))) {
            htmlOut += QStringLiteral("<div><span style=\"color:#A1A6B3;\">•</span> %1</div>")
                .arg(formatInlineMarkdownHtml(trimmed.mid(2)));
            needBr = false;
            continue;
        }
        static const QRegularExpression reOrdered(QStringLiteral("^(\\d+\\.)\\s+(.*)$"));
        const QRegularExpressionMatch om = reOrdered.match(trimmed);
        if (om.hasMatch()) {
            htmlOut += QStringLiteral("<div><span style=\"color:#A1A6B3;\">%1</span> %2</div>")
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
        htmlOut += QStringLiteral("<pre style=\"background-color:#111216;color:#E6EDF3;font-family:monospace;\">%1</pre>")
            .arg(highlightCodeHtml(codeLang, codeText));
    }
}

QString resolveViewerBinary() {
    const QString exeName =
#ifdef Q_OS_WIN
        QStringLiteral("wireloom-viewer.exe");
#else
        QStringLiteral("wireloom-viewer");
#endif
    const QString appDir = QCoreApplication::applicationDirPath();
    const QStringList candidates = {
        QDir(appDir).filePath(exeName),
        QDir(appDir).filePath(QStringLiteral("../") + exeName),
        QDir(appDir).filePath(QStringLiteral("../../viewer/target/release/") + exeName),
        QDir(appDir).filePath(QStringLiteral("../../viewer/target/debug/") + exeName),
        QStringLiteral("clients/viewer/target/release/") + exeName,
        QStringLiteral("clients/viewer/target/debug/") + exeName,
        QStringLiteral("../viewer/target/release/") + exeName,
        QStringLiteral("../viewer/target/debug/") + exeName,
    };
    for (const QString& cand : candidates) {
        if (QFileInfo::exists(cand)) {
            return cand;
        }
    }
    return exeName;
}

bool trySpawnViewer(const QString& socketPath, const QString& targetPeerHex) {
    QStringList args{QStringLiteral("--socket"), socketPath, QStringLiteral("--passive")};
    if (!targetPeerHex.isEmpty()) {
        args << QStringLiteral("--peer") << targetPeerHex;
    }
    return QProcess::startDetached(resolveViewerBinary(), args);
}
} // namespace

WireLoomBridge::WireLoomBridge(const QString& socketPath, QObject* parent)
    : QObject(parent), m_socketPath(socketPath), m_channel(this) {
    loadUiState();
    m_refreshCoalesceTimer.setSingleShot(true);
    m_refreshCoalesceTimer.setInterval(80);
    connect(&m_refreshCoalesceTimer, &QTimer::timeout, this, [this]() {
        refreshAll(m_activeSearchQuery, false);
    });
    m_winStateSaveTimer.setSingleShot(true);
    m_winStateSaveTimer.setInterval(400);
    connect(&m_winStateSaveTimer, &QTimer::timeout, this, [this]() {
        saveUiState();
    });
    connect(&m_channel, &UnixDomainChannel::envelopeReceived, this, &WireLoomBridge::onEnvelopeReceived);
    connect(&m_channel, &UnixDomainChannel::disconnected, this, &WireLoomBridge::onDisconnected);
    reconnect();
}

void WireLoomBridge::clampLayout() {
    m_leftPaneWidth = std::clamp(m_leftPaneWidth, 150.0, 380.0);
    m_leftChannelsHeight = std::clamp(m_leftChannelsHeight, 90.0, 360.0);
    m_rightPaneWidth = std::clamp(m_rightPaneWidth, 280.0, 480.0);
    m_forzaSplitRatio = std::clamp(m_forzaSplitRatio, 0.45, 0.80);
    m_forzaHudOpacity = std::clamp(m_forzaHudOpacity, 0.25, 1.0);
    m_voiceMasterVolume = std::clamp(m_voiceMasterVolume, 0.0, 2.0);
    m_voiceVadThresholdDb = std::clamp(m_voiceVadThresholdDb, -80.0, -10.0);
    if (m_forzaHudLayout != QStringLiteral("compact") && m_forzaHudLayout != QStringLiteral("dual")) {
        m_forzaHudLayout = QStringLiteral("standard");
    }
}

void WireLoomBridge::loadUiState() {
    QFile f(uiStateFilePath());
    if (!f.open(QIODevice::ReadOnly)) return;
    const QJsonDocument doc = QJsonDocument::fromJson(f.readAll());
    if (!doc.isObject()) return;
    m_rawUiStateJson = doc.object();
    const QJsonObject& obj = m_rawUiStateJson;
    const QString lang = obj.value(QStringLiteral("language")).toString();
    if (lang == QStringLiteral("en-US") || lang == QStringLiteral("zh-Hans") || lang == QStringLiteral("auto")) {
        m_languagePref = lang;
    }
    if (obj.value(QStringLiteral("channel_scroll")).isObject()) {
        m_channelScrollState = obj.value(QStringLiteral("channel_scroll")).toObject();
    }
    m_leftPaneWidth = obj.value(QStringLiteral("left_pane_width")).toDouble(250.0);
    m_leftChannelsHeight = obj.value(QStringLiteral("left_channels_height")).toDouble(150.0);
    m_rightPaneWidth = obj.value(QStringLiteral("right_pane_width")).toDouble(330.0);
    m_leftPaneCollapsed = obj.value(QStringLiteral("left_pane_collapsed")).toBool(false);
    m_rightPaneCollapsed = obj.value(QStringLiteral("right_pane_collapsed")).toBool(false);
    m_forzaSplitRatio = obj.value(QStringLiteral("forza_split_ratio")).toDouble(0.66);
    m_forzaChatMirrored = obj.value(QStringLiteral("forza_chat_mirrored")).toBool(false);
    m_forzaHudLayout = obj.value(QStringLiteral("forza_hud_layout")).toString(QStringLiteral("standard"));
    m_forzaHudOpacity = obj.value(QStringLiteral("forza_hud_opacity")).toDouble(0.85);
    m_forzaHudLocked = obj.value(QStringLiteral("forza_hud_locked")).toBool(false);
    m_forzaHudShowMinimap = obj.value(QStringLiteral("forza_hud_show_minimap")).toBool(true);
    m_forzaAutoReset = obj.value(QStringLiteral("forza_auto_reset")).toBool(true);
    m_voiceMasterVolume = obj.value(QStringLiteral("voice_master_volume")).toDouble(1.0);
    m_voiceVadThresholdDb = obj.value(QStringLiteral("voice_vad_threshold_db")).toDouble(-45.0);
    const QString preset = obj.value(QStringLiteral("voice_quality_preset")).toString();
    if (!preset.isEmpty()) m_voiceQualityPreset = preset;
    const QString acc = obj.value(QStringLiteral("accent_color")).toString().trimmed();
    if (acc.size() == 7 && acc.startsWith(QLatin1Char('#'))) {
        m_accentColor = acc.toUpper();
    }
    clampLayout();
}

void WireLoomBridge::saveUiState() const {
    QJsonObject obj = m_rawUiStateJson;
    obj.insert(QStringLiteral("language"), m_languagePref);
    obj.insert(QStringLiteral("channel_scroll"), m_channelScrollState);
    obj.insert(QStringLiteral("left_pane_width"), m_leftPaneWidth);
    obj.insert(QStringLiteral("left_channels_height"), m_leftChannelsHeight);
    obj.insert(QStringLiteral("right_pane_width"), m_rightPaneWidth);
    obj.insert(QStringLiteral("left_pane_collapsed"), m_leftPaneCollapsed);
    obj.insert(QStringLiteral("right_pane_collapsed"), m_rightPaneCollapsed);
    obj.insert(QStringLiteral("forza_split_ratio"), m_forzaSplitRatio);
    obj.insert(QStringLiteral("forza_chat_mirrored"), m_forzaChatMirrored);
    obj.insert(QStringLiteral("forza_hud_layout"), m_forzaHudLayout);
    obj.insert(QStringLiteral("forza_hud_opacity"), m_forzaHudOpacity);
    obj.insert(QStringLiteral("forza_hud_locked"), m_forzaHudLocked);
    obj.insert(QStringLiteral("forza_hud_show_minimap"), m_forzaHudShowMinimap);
    obj.insert(QStringLiteral("forza_auto_reset"), m_forzaAutoReset);
    obj.insert(QStringLiteral("voice_master_volume"), m_voiceMasterVolume);
    obj.insert(QStringLiteral("voice_vad_threshold_db"), m_voiceVadThresholdDb);
    obj.insert(QStringLiteral("voice_quality_preset"), m_voiceQualityPreset);
    obj.insert(QStringLiteral("accent_color"), m_accentColor);
    m_rawUiStateJson = obj;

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

void WireLoomBridge::setLeftPaneWidth(double w) {
    const double clamped = std::clamp(w, 150.0, 380.0);
    if (std::abs(m_leftPaneWidth - clamped) < 0.5) return;
    m_leftPaneWidth = clamped;
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setLeftChannelsHeight(double h) {
    const double clamped = std::clamp(h, 90.0, 360.0);
    if (std::abs(m_leftChannelsHeight - clamped) < 0.5) return;
    m_leftChannelsHeight = clamped;
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setRightPaneWidth(double w) {
    const double clamped = std::clamp(w, 280.0, 480.0);
    if (std::abs(m_rightPaneWidth - clamped) < 0.5) return;
    m_rightPaneWidth = clamped;
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setLeftPaneCollapsed(bool c) {
    if (m_leftPaneCollapsed == c) return;
    m_leftPaneCollapsed = c;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setRightPaneCollapsed(bool c) {
    if (m_rightPaneCollapsed == c) return;
    m_rightPaneCollapsed = c;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaSplitRatio(double r) {
    const double clamped = std::clamp(r, 0.45, 0.80);
    if (std::abs(m_forzaSplitRatio - clamped) < 0.002) return;
    m_forzaSplitRatio = clamped;
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaChatMirrored(bool m) {
    if (m_forzaChatMirrored == m) return;
    m_forzaChatMirrored = m;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaHudLayout(const QString& l) {
    QString norm = QStringLiteral("standard");
    if (l == QStringLiteral("compact") || l == QStringLiteral("dual")) norm = l;
    if (m_forzaHudLayout == norm) return;
    m_forzaHudLayout = norm;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaHudOpacity(double o) {
    const double clamped = std::clamp(o, 0.25, 1.0);
    if (std::abs(m_forzaHudOpacity - clamped) < 0.01) return;
    m_forzaHudOpacity = clamped;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaHudLocked(bool l) {
    if (m_forzaHudLocked == l) return;
    m_forzaHudLocked = l;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setForzaHudShowMinimap(bool m) {
    if (m_forzaHudShowMinimap == m) return;
    m_forzaHudShowMinimap = m;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::setAccentColor(const QString& hex) {
    QString raw = hex.trimmed();
    if (raw.startsWith(QLatin1Char('#'))) raw = raw.mid(1);
    QString norm = QStringLiteral("#52525B");
    if (raw.size() == 6) {
        bool ok = false;
        raw.toUInt(&ok, 16);
        if (ok) norm = QStringLiteral("#") + raw.toUpper();
    }
    if (m_accentColor == norm) return;
    m_accentColor = norm;
    saveUiState();
    Q_EMIT layoutChanged();
}

namespace {
struct Rgb8 { uint8_t r, g, b; };

Rgb8 parseHexRgb(const QString& hex) {
    QString s = hex.trimmed();
    if (s.startsWith(QLatin1Char('#'))) s = s.mid(1);
    if (s.size() != 6) return {0x52, 0x52, 0x5B};
    bool ok = false;
    const uint32_t v = s.toUInt(&ok, 16);
    if (!ok) return {0x52, 0x52, 0x5B};
    return {
        static_cast<uint8_t>((v >> 16) & 0xFF),
        static_cast<uint8_t>((v >> 8) & 0xFF),
        static_cast<uint8_t>(v & 0xFF)
    };
}

double srgbToLinear(uint8_t c) {
    const double v = static_cast<double>(c) / 255.0;
    return v <= 0.04045 ? v / 12.92 : std::pow((v + 0.055) / 1.055, 2.4);
}

uint8_t linearToSrgb(double l) {
    const double c = std::clamp(l, 0.0, 1.0);
    const double s = c <= 0.0031308 ? c * 12.92 : 1.055 * std::pow(c, 1.0 / 2.4) - 0.055;
    return static_cast<uint8_t>(std::round(std::clamp(s, 0.0, 1.0) * 255.0));
}

Rgb8 mixLinearRgb(Rgb8 a, Rgb8 b, double t) {
    const double k = std::clamp(t, 0.0, 1.0);
    const double lr = srgbToLinear(a.r) * (1.0 - k) + srgbToLinear(b.r) * k;
    const double lg = srgbToLinear(a.g) * (1.0 - k) + srgbToLinear(b.g) * k;
    const double lb = srgbToLinear(a.b) * (1.0 - k) + srgbToLinear(b.b) * k;
    return {linearToSrgb(lr), linearToSrgb(lg), linearToSrgb(lb)};
}

double relLuminance(Rgb8 c) {
    return 0.2126 * srgbToLinear(c.r) + 0.7152 * srgbToLinear(c.g) + 0.0722 * srgbToLinear(c.b);
}

Rgb8 calibrateAccentForWhiteText(Rgb8 acc) {
    // Ensure WCAG contrast ratio >= 4.5:1 against white (#FFFFFF, L=1.0) => L <= 0.183
    if (relLuminance(acc) <= 0.183) return acc;
    Rgb8 cur = acc;
    for (int i = 0; i < 16 && relLuminance(cur) > 0.183; ++i) {
        cur = mixLinearRgb(cur, {0, 0, 0}, 0.12);
    }
    return cur;
}

QString rgbHex(Rgb8 c) {
    return QStringLiteral("#%1%2%3")
        .arg(c.r, 2, 16, QLatin1Char('0'))
        .arg(c.g, 2, 16, QLatin1Char('0'))
        .arg(c.b, 2, 16, QLatin1Char('0'))
        .toUpper();
}

QString rgbaStr(Rgb8 c, double a) {
    return QStringLiteral("rgba(%1,%2,%3,%4)")
        .arg(c.r)
        .arg(c.g)
        .arg(c.b)
        .arg(std::clamp(a, 0.0, 1.0), 0, 'f', 3);
}

bool isNeutralAccent(Rgb8 c) {
    const int mx = std::max({c.r, c.g, c.b});
    const int mn = std::min({c.r, c.g, c.b});
    return (mx - mn) <= 18;
}

bool isImageFileNameOrMime(const QString& filename, const QString& mime) {
    const QString ml = mime.toLower();
    if (ml.startsWith(QStringLiteral("image/")) && ml != QStringLiteral("image/svg+xml")) {
        return true;
    }
    const QString nl = filename.toLower();
    return nl.endsWith(QStringLiteral(".png")) || nl.endsWith(QStringLiteral(".jpg"))
        || nl.endsWith(QStringLiteral(".jpeg")) || nl.endsWith(QStringLiteral(".webp"))
        || nl.endsWith(QStringLiteral(".gif")) || nl.endsWith(QStringLiteral(".bmp"))
        || nl.endsWith(QStringLiteral(".jxl")) || nl.endsWith(QStringLiteral(".heic"))
        || nl.endsWith(QStringLiteral(".heif")) || nl.endsWith(QStringLiteral(".avif"));
}
} // namespace

double perceivedLuma(Rgb8 c) {
    return 0.299 * (c.r / 255.0) + 0.587 * (c.g / 255.0) + 0.114 * (c.b / 255.0);
}

bool isLightBg(Rgb8 c) {
    return perceivedLuma(c) >= 0.58;
}

QString contrastFgHex(Rgb8 c) {
    return isLightBg(c) ? QStringLiteral("#000000") : QStringLiteral("#FFFFFF");
}

QString contrastSecondaryFgHex(Rgb8 c) {
    return isLightBg(c) ? QStringLiteral("#2E2E34") : QStringLiteral("#A1A6B3");
}

Rgb8 avatarBgForSeedRgb(const QString& seed) {
    static constexpr Rgb8 kPalette[12] = {
        {0x3B, 0x82, 0xF6}, {0x10, 0xB9, 0x81}, {0xF5, 0x9E, 0x0B}, {0xEF, 0x44, 0x44},
        {0x8B, 0x5C, 0xF6}, {0xEC, 0x48, 0x99}, {0x06, 0xB6, 0xD4}, {0xF9, 0x73, 0x16},
        {0x14, 0xB8, 0xA6}, {0x63, 0x66, 0xF1}, {0x84, 0xCC, 0x16}, {0xEA, 0xB3, 0x08},
    };
    const QByteArray bytes = seed.toUtf8();
    uint64_t h = 0xcbf29ce484222325ULL;
    for (unsigned char b : bytes) {
        h ^= b;
        h *= 0x00000100000001B3ULL;
    }
    return kPalette[h % 12];
}

QVariantMap WireLoomBridge::themeTokens() const {
    const Rgb8 l0Base{0x0D, 0x0D, 0x0F};
    const Rgb8 l1Base{0x12, 0x12, 0x15};
    const Rgb8 l2Base{0x17, 0x17, 0x1B};
    const Rgb8 l3Base{0x1E, 0x1E, 0x24};
    const Rgb8 l3HovBase{0x25, 0x25, 0x2D};

    const Rgb8 rawAcc = parseHexRgb(m_accentColor);
    const bool neutral = isNeutralAccent(rawAcc);
    const Rgb8 primary = (neutral && perceivedLuma(rawAcc) < 0.20) ? Rgb8{0x52, 0x52, 0x5B} : rawAcc;
    const bool lightAcc = isLightBg(primary);
    const Rgb8 hoverAcc = lightAcc
        ? mixLinearRgb(primary, {0, 0, 0}, 0.10)
        : mixLinearRgb(primary, {255, 255, 255}, 0.12);

    const double lightScale = lightAcc ? 0.65 : 1.0;
    const double k0 = neutral ? 0.0 : 0.065 * lightScale;
    const double k1 = neutral ? 0.0 : 0.075 * lightScale;
    const double k2 = neutral ? 0.0 : 0.025 * lightScale;
    const double k3 = neutral ? 0.0 : 0.035 * lightScale;
    const double k3h = neutral ? 0.0 : 0.055 * lightScale;

    const Rgb8 bgL0 = mixLinearRgb(l0Base, primary, k0);
    const Rgb8 bgL1 = mixLinearRgb(l1Base, primary, k1);
    const Rgb8 bgL2 = mixLinearRgb(l2Base, primary, k2);
    const Rgb8 bgL3 = mixLinearRgb(l3Base, primary, k3);
    const Rgb8 bgL3Hover = mixLinearRgb(l3HovBase, primary, k3h);
    const Rgb8 accentSoft = neutral ? Rgb8{0x27, 0x27, 0x2F} : mixLinearRgb(l1Base, primary, 0.16 * lightScale);
    const Rgb8 bubbleSelf = neutral ? Rgb8{0x23, 0x23, 0x2A} : mixLinearRgb(l3Base, primary, 0.08 * lightScale);
    const Rgb8 focusRgb = neutral ? (lightAcc ? primary : Rgb8{0x71, 0x71, 0x7A}) : mixLinearRgb(bgL3, primary, 0.50);
    const Rgb8 accentBorder = neutral ? (lightAcc ? Rgb8{0xA1, 0xA1, 0xAA} : Rgb8{0x52, 0x52, 0x5B}) : mixLinearRgb(bgL3, primary, 0.42);
    const Rgb8 accentLabel = lightAcc ? primary : mixLinearRgb(primary, {255, 255, 255}, 0.42);

    QVariantMap m;
    m.insert(QStringLiteral("bgL0"), rgbHex(bgL0));
    m.insert(QStringLiteral("bgL1"), rgbHex(bgL1));
    m.insert(QStringLiteral("bgL2"), rgbHex(bgL2));
    m.insert(QStringLiteral("bgL3"), rgbHex(bgL3));
    m.insert(QStringLiteral("bgL3Hover"), rgbHex(bgL3Hover));
    m.insert(QStringLiteral("badgeBg"), QStringLiteral("#26262E"));
    m.insert(QStringLiteral("badgeText"), QStringLiteral("#C8CBD3"));
    m.insert(QStringLiteral("borderRest"), QStringLiteral("rgba(255,255,255,0.07)"));
    m.insert(QStringLiteral("borderHi"), QStringLiteral("rgba(255,255,255,0.14)"));
    m.insert(QStringLiteral("focusBorder"), rgbHex(focusRgb));
    m.insert(QStringLiteral("accentPrimary"), rgbHex(primary));
    m.insert(QStringLiteral("accentHover"), rgbHex(hoverAcc));
    m.insert(QStringLiteral("accentSoftBg"), rgbHex(accentSoft));
    m.insert(QStringLiteral("accentSoftText"), contrastFgHex(accentSoft));
    m.insert(QStringLiteral("accentBorder"), rgbHex(accentBorder));
    m.insert(QStringLiteral("accentText"), contrastFgHex(primary));
    m.insert(QStringLiteral("accentFgSecondary"), contrastSecondaryFgHex(primary));
    m.insert(QStringLiteral("accentLabel"), rgbHex(accentLabel));
    m.insert(QStringLiteral("bubbleSelf"), rgbHex(bubbleSelf));
    m.insert(QStringLiteral("bubbleSelfBorder"), neutral ? QStringLiteral("rgba(255,255,255,0.10)") : rgbaStr(primary, 0.28));
    m.insert(QStringLiteral("bubblePeer"), rgbHex(bgL3));
    m.insert(QStringLiteral("bubblePeerBorder"), QStringLiteral("rgba(255,255,255,0.07)"));
    m.insert(QStringLiteral("textPrimary"), QStringLiteral("#FFFFFF"));
    m.insert(QStringLiteral("textSecondary"), QStringLiteral("#A1A6B3"));
    m.insert(QStringLiteral("textMuted"), QStringLiteral("#6B707C"));
    m.insert(QStringLiteral("semConnected"), QStringLiteral("#22C55E"));
    m.insert(QStringLiteral("semDisconnected"), QStringLiteral("#EF4444"));
    m.insert(QStringLiteral("semWarning"), QStringLiteral("#F59E0B"));
    m.insert(QStringLiteral("semDanger"), QStringLiteral("#DC2626"));
    m.insert(QStringLiteral("semDangerHover"), QStringLiteral("#EF4444"));
    m.insert(QStringLiteral("codeBg"), QStringLiteral("#111216"));
    m.insert(QStringLiteral("codeBorder"), QStringLiteral("#262830"));
    return m;
}

QVariantList WireLoomBridge::accentPresets() const {
    const bool zh = (effectiveLocale() == QStringLiteral("zh-Hans"));
    QVariantList out;
    auto add = [&](const char* hex, const char* en, const char* zhLabel) {
        const QString h = QString::fromLatin1(hex);
        const Rgb8 c = parseHexRgb(h);
        QVariantMap item;
        item.insert(QStringLiteral("hex"), h);
        item.insert(QStringLiteral("fg"), contrastFgHex(c));
        item.insert(QStringLiteral("label"), zh ? QString::fromUtf8(zhLabel) : QString::fromUtf8(en));
        out.append(item);
    };
    add("#52525B", "Graphite", "极简黑灰");
    add("#4F46E5", "Indigo", "电光靛");
    add("#DC2626", "Crimson", "绯红");
    add("#059669", "Emerald", "翡翠绿");
    add("#7C3AED", "Violet", "丁香紫");
    add("#FACC15", "Amber", "琥珀金");
    add("#38BDF8", "Cyan", "晴空青");
    add("#E11D48", "Rose", "玫瑰红");
    add("#F4F4F5", "Frost", "霜白");
    return out;
}

QString WireLoomBridge::selfAvatarBg() const {
    return rgbHex(avatarBgForSeedRgb(m_selfNodeIdHex.isEmpty() ? m_localDisplayName : m_selfNodeIdHex));
}

QString WireLoomBridge::selfAvatarFg() const {
    return contrastFgHex(avatarBgForSeedRgb(m_selfNodeIdHex.isEmpty() ? m_localDisplayName : m_selfNodeIdHex));
}

QString WireLoomBridge::activeChannelName() const {
    for (const auto& item : m_channels) {
        const QVariantMap m = item.toMap();
        if (m.value(QStringLiteral("id")).toString() == m_activeChannel) {
            const QString n = m.value(QStringLiteral("name")).toString();
            if (!n.isEmpty()) return n;
        }
    }
    return m_activeChannel;
}

QString WireLoomBridge::defaultChannelName() const {
    for (const auto& item : m_channels) {
        const QVariantMap m = item.toMap();
        if (m.value(QStringLiteral("id")).toString() == QStringLiteral("general")) {
            const QString n = m.value(QStringLiteral("name")).toString();
            if (!n.isEmpty()) return n;
        }
    }
    return QStringLiteral("general");
}

void WireLoomBridge::saveLayoutState() const {
    saveUiState();
}

void WireLoomBridge::resetLayout() {
    m_leftPaneWidth = 250.0;
    m_leftChannelsHeight = 150.0;
    m_rightPaneWidth = 330.0;
    m_leftPaneCollapsed = false;
    m_rightPaneCollapsed = false;
    m_forzaSplitRatio = 0.66;
    m_forzaChatMirrored = false;
    saveUiState();
    Q_EMIT layoutChanged();
}

void WireLoomBridge::copyVersionInfo() {
    const QString txt = QStringLiteral("%1 | %2").arg(guiVersionText(), coreVersionText());
    if (auto* cb = QGuiApplication::clipboard()) {
        cb->setText(txt);
    }
    m_actionBanner = strings().value(QStringLiteral("versionCopied")).toString();
    Q_EMIT stateChanged();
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
    put("copyInvite", "Copy Latest Invite Code", "复制最新邀请码");
    put("invitePastePlaceholder", "Paste wl1:... invite", "粘贴 wl1:... 邀请码");
    put("join", "Join", "加入集群");
    put("chatHeaderSuffix", "Local-First OpLog Chat", "本地优先 OpLog 聊天");
    put("deleteChannelBtn", "Delete Channel", "删除频道");
    put("deleteChannelPrefix", "Delete", "确认删除频道");
    put("keepMessagesGeneral", "Keep -> #general", "保留消息到 #general");
    put("deleteMessages", "Delete Messages", "同时删除消息");
    put("cancel", "Cancel", "取消");
    put("confirmAction", "Confirm", "确认");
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
    put("navChat", "Chat", "聊天");
    put("navForza", "Forza", "Forza");
    put("navGames", "Games", "对弈");
    put("gameXiangqi", "Yijie Xiangqi", "弈界象棋");
    put("gameGomoku", "Gomoku 15×15", "五子棋 15×15");
    put("gameModeAi", "Single AI", "单机人机");
    put("gameModeLocal", "Local 2P", "本地双人");
    put("gameModeOnline", "Channel Online", "频道联机");
    put("xqNormal", "Normal", "普通象棋");
    put("xqSemiBlind", "Semi-Blind", "半盲揭棋");
    put("xqFullBlind", "Full-Blind", "全随机盲棋");
    put("gmFreestyle", "Freestyle", "无禁手");
    put("gmRenju", "Pro Renju", "专业禁手");
    put("gameSideRed", "Red 1st", "执红先手");
    put("gameSideBlack", "Black", "执黑");
    put("gameSideWhite", "White 2nd", "执白后手");
    put("gameAutoAssist", "Auto Assist", "自动辅助");
    put("gameNew", "New", "新局");
    put("gameFlip", "Flip", "翻转");
    put("gameUndo", "Undo", "悔棋");
    put("gameHint", "Hint +1", "高一档提示");
    put("gamePlayBest", "Play Best", "一键走子");
    put("gameSave", "Save", "存档");
    put("gameDraw", "Draw", "求和");
    put("gameResign", "Resign", "认输");
    put("gameTabAssist", "AI Assist", "AI 辅助");
    put("gameTabMoves", "Moves", "着法记录");
    put("gameTabReview", "Review", "整局复盘");
    put("gameTabSaves", "Saves", "棋局存档");
    put("gameStartReview", "Analyze Game", "开始整局复盘");
    put("gameCancelReview", "Stop", "停止分析");
    put("gameLiveBoard", "Live", "回到实时");
    put("gameOnlineInvite", "Create Invite", "发起联机邀请");
    put("gameSendToChat", "Post to Chat", "发战报/邀请");
    put("gameOnlineJoin", "Play", "应战");
    put("gameOnlineWatch", "Watch", "观战");
    put("gameOnlineLeave", "Leave", "退出房间");
    put("gameAccept", "Accept", "同意");
    put("gameDecline", "Decline", "拒绝");
    put("gameAntiCheat", "AI Assist locked during live online play (anti-cheat)", "联机对战进行中已由核心禁用 AI 辅助（防作弊）");
    put("gameLoad", "Load", "读档");
    put("gameTogglePanel", "Panel", "面板");
    put("gameToggleChat", "Chat", "聊天");
    put("navFiles", "Files", "文件");
    put("navSettings", "Settings", "设置");
    put("menuChannel", "Channel", "频道");
    put("menuCluster", "Cluster", "集群");
    put("menuVoice", "Voice", "语音");
    put("menuScreen", "Screen", "投屏");
    put("menuForza", "Forza", "遥测");
    put("menuMore", "More", "更多");
    put("toggleLeftPane", "Toggle Left Sidebar", "显示/隐藏左侧栏");
    put("toggleRightPane", "Toggle Inspector Drawer", "显示/隐藏右侧抽屉");
    put("resetLayout", "Reset Layout Sizes", "重置布局尺寸");
    put("aboutCopyVersion", "About & Copy Version", "关于与复制版本");
    put("versionCopied", "Version info copied", "版本信息已复制");
    put("filesHeader", "Mini ChunkStore (BLAKE3 / RF=2)", "分布式分块存储 (BLAKE3 / RF=2)");
    put("uploadPlaceholder", "Local file path to upload...", "输入本地文件路径上传...");
    put("pickFile", "Browse…", "选择文件…");
    put("upload", "Upload", "上传");
    put("fetch", "Fetch", "拉取");
    put("inspectFileStatus", "Inspect Chunk Status", "查看分块与副本状态");
    put("deleteFile", "Delete", "删除");
    put("removePeer", "Remove Peer", "删除节点");
    put("addPeer", "Add Peer Manually…", "手动添加节点…");
    put("addPeerHint", "Node ID (64 hex) | Name | host:port", "节点ID(64位十六进制) | 名称 | host:port");
    put("copyPeerInfo", "Copy Fingerprint & Endpoints", "复制指纹与端点");
    put("watchPeerScreen", "Watch Peer Screen", "观看该节点屏幕");
    put("peerVoiceMix", "Peer Voice Mix…", "调整节点音量/静音…");
    put("updateEndpoints", "Update Endpoints…", "更新对外端点…");
    put("updateEndpointsHint", "Comma-separated host:port endpoints", "逗号分隔的 host:port 端点");
    put("overrideAdapter", "Override Classification…", "强制覆盖网卡类型…");
    put("clearOverride", "Clear Override (Auto)", "清除覆盖（自动识别）");
    put("adapterKindWireguard", "WireGuard", "WireGuard");
    put("adapterKindLan", "Physical LAN", "物理局域网");
    put("adapterKindProxy", "Proxy TUN", "代理 TUN");
    put("adapterKindBridge", "Virtual Bridge", "虚拟网桥");
    put("adapterKindLoopback", "Loopback", "本机回环");
    put("adapterKindOther", "Other", "其他网卡");
    put("peerStateOnline", "ONLINE", "在线");
    put("peerStateConnecting", "CONNECTING", "连接中");
    put("peerStateOffline", "OFFLINE", "离线");
    put("pasteImageHint", "Image / Ctrl+V", "图片 / Ctrl+V");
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
    put("deafen", "Deafen", "关闭听筒");
    put("undeafen", "Undeafen", "开启听筒");
    put("syncVoiceState", "Refresh Voice State", "刷新语音状态");
    put("screenHeader", "50 Mbps Screen Share (1408 MTU + RS-FEC)", "50 Mbps 屏幕共享 (1408 MTU + RS-FEC)");
    put("screenIdle", "IDLE", "空闲");
    put("screenSharing", "SHARING", "共享中");
    put("screenWatching", "WATCHING", "观看中");
    put("targetPrefix", "Target", "目标");
    put("targetAllPeers", "All Peers", "所有节点");
    put("switchTarget", "Switch Target", "切换目标");
    put("bitrateLabel", "Bitrate:", "码率：");
    put("fpsLabel", "FPS:", "帧率：");
    put("startShareShort", "Share", "开始共享");
    put("stopShareShort", "Stop Share", "停止共享");
    put("watchViewer", "Watch", "观看画面");
    put("stopWatching", "Stop Watch", "停止观看");
    put("sharePortal", "Share via Native Portal", "原生 Portal 共享");
    put("shareTest", "Share Test Pattern", "发送诊断测试画面");
    put("requestPli", "Request PLI", "请求关键帧");
    put("syncScreenState", "Refresh Screen State", "刷新投屏状态");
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
    put("sendImage", "Attach", "附件");
    put("attachFile", "Attach", "附件");
    put("imageAttachedPrefix", "Attached", "已附加文件");
    put("accentColorHeader", "Theme Accent Color", "应用主题色");
    put("accentCustomPlaceholder", "Custom #RRGGBB", "自定义 #RRGGBB");
    put("accentApply", "Apply", "应用");
    put("saveFile", "Save", "保存");
    put("openFile", "Open", "打开");
    put("attachmentDownloading", "Syncing attachment...", "正在同步附件...");
    put("imageTooLargeNote", "Image resolution too large — click to open externally", "图片分辨率过大，点击用外部程序打开");
    put("expandComposer", "Expand input", "展开输入");
    put("collapseComposer", "Collapse input", "收起输入");
    put("sidebarFilterPlaceholder", "Filter channels & peers...", "筛选频道与节点...");
    put("createChannelTitle", "New Channel", "新建频道");
    put("createBtn", "Create", "创建");
    put("peerDetailLink", "Link", "连接方式");
    put("peerDetailEndpoint", "Endpoint", "节点地址");
    put("peerDetailFingerprint", "Fingerprint", "节点指纹");
    put("copyPeerAddress", "Copy Address", "复制地址");
    put("renameChannel", "Rename Channel", "重命名频道");
    put("renameChannelTitle", "Rename Channel", "重命名频道");
    put("renameChannelPlaceholder", "New display name...", "输入新的频道显示名称...");
    put("channelManageSubmenu", "Manage", "管理");
    put("defaultChannelNoDeleteTip", "Default channel cannot be deleted; rename only", "默认频道不可删除，仅支持重命名");
    put("deleteChannelMergePrefix", "Before deleting, merge chat history into default channel", "删除前将该频道的聊天记录合并导入到默认频道");
    put("confirmDeleteChannelBtn", "Confirm Delete", "确认删除");
    put("lightboxSaveOriginal", "Save Original", "保存原图");
    put("lightboxOpenExternal", "Open Externally", "外部打开");
    put("lightboxClose", "Close", "关闭");
    put("lightboxSavedPrefix", "Saved to", "已保存至");
    put("maxAttachmentsReached", "Up to 20 attachments per message", "单条消息最多附加 20 个文件");
    put("imageLoading", "Loading image...", "正在同步图片...");
    put("displayNameLabel", "Display Name", "节点昵称");
    put("displayNamePlaceholder", "Enter new display name...", "输入新的显示名称...");
    put("saveDisplayName", "Save Name", "修改名字");
    put("avatarHeader", "Avatar", "头像");
    put("uploadAvatar", "Upload Avatar", "上传头像");
    put("resetAvatar", "Reset Default", "恢复默认字母头像");
    put("winMenuRestore", "Restore", "还原");
    put("winMenuMaximize", "Maximize", "最大化");
    put("winMenuMinimize", "Minimize", "最小化");
    put("winMenuClose", "Close", "关闭");
    put("pttMode", "PTT Mode", "按键说话");
    put("pttHold", "Hold to Talk", "按住说话");
    put("masterVolume", "Master Volume", "总音量");
    put("vadThreshold", "VAD Threshold", "VAD 门限");
    put("voiceQuality", "Voice Quality", "音质档位");
    put("peerMixHeader", "Per-Peer Volume Mix", "成员独立混音");
    put("versionHeader", "About & Versions", "关于与版本");
    put("guiVersionLabel", "GUI", "客户端");
    put("coreVersionLabel", "Core", "核心服务");
    put("routeDiagHeader", "Route Health & sing-box Bypass", "路由健康诊断与 sing-box 旁路规则");
    put("diagnoseRoutes", "Diagnose Routes", "诊断路由");
    put("copySnippet", "Copy sing-box Snippet", "复制 sing-box 片段");
    // Forza
    put("forzaUdpStart", "Listen UDP", "监听 UDP");
    put("forzaUdpStop", "Stop UDP", "停止 UDP");
    put("forzaDemoSingle", "Demo", "单人演示");
    put("forzaDemoDual", "Demo PK", "双人 PK");
    put("forzaDemoStop", "Stop Demo", "停止演示");
    put("forzaSingleView", "Single", "单人视图");
    put("forzaDualPkView", "Dual PK", "双人 PK");
    put("forzaPanelSplit", "Split", "分屏");
    put("forzaPanelMap", "Map", "赛道");
    put("forzaPanelChart", "Chart", "曲线");
    put("forzaPanelPro", "Pro", "专业");
    put("forzaSendReport", "Send Report", "发战报");
    put("forzaHud", "Launch HUD", "启动 HUD");
    put("forzaHudConfig", "HUD Options…", "HUD 参数…");
    put("forzaHudLayout", "Layout", "布局");
    put("forzaHudOpacity", "Opacity", "透明度");
    put("forzaHudLock", "Click-through Lock", "鼠标穿透锁定");
    put("forzaHudMinimap", "Track Mini-Map", "赛道小地图");
    put("forzaHudResetPos", "Reset Position", "重置位置");
    put("forzaMirrorChat", "Mirror Chat", "左右镜像");
    put("forzaResetStats", "Reset Stats", "重置统计");
    put("forzaAutoReset", "Auto Reset", "自动重置");
    put("forzaAutoResetTriggered", "Track auto-reset", "已自动重置轨迹");
    put("forzaProfileLabel", "Profile", "游戏配置");
    put("forzaCsvRec", "CSV Rec", "CSV 录制");
    put("forzaCsvStop", "Stop CSV", "停止录制");
    put("forzaEditCar", "Edit Car Name…", "自定义车名…");
    put("forzaEditDriver", "Edit Driver Alias…", "车手备注名…");
    put("forzaUdpPortsLabel", "UDP Ports…", "UDP 端口…");
    put("forzaDriversSelect", "Select Drivers…", "选择车手…");
    put("forzaSwapPk", "Swap A/B", "互换 A/B");
    put("forzaSyncState", "Sync Forza State", "同步遥测状态");
    // 6 Danger confirmations
    put("confirmDeleteMessage", "Delete this message permanently?", "确认永久删除该消息？");
    put("confirmDeleteFile", "Delete this file from local ChunkStore?", "确认从本地 ChunkStore 删除该文件？");
    put("confirmRemovePeer", "Remove this peer from local peer book?", "确认从本地节点簿移除该节点？");
    put("confirmInitCluster", "Initialize a new cluster? Existing cluster state may be replaced.", "确认初始化新集群？现有集群状态可能被替换。");
    put("confirmResetForza", "Reset Forza session stats and track trajectory?", "确认重置 Forza 统计数据与赛道轨迹？");
    return m;
}

QString WireLoomBridge::guiVersionText() const {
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

QString WireLoomBridge::connectionStatusColor() const {
    if (!m_connectedVersion.isEmpty()) return QStringLiteral("#22C55E");
    if (!m_offlineReason.isEmpty()) return QStringLiteral("#EF4444");
    return QStringLiteral("#F59E0B");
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

QString WireLoomBridge::screenTargetLabel() const {
    if (m_screenTargetLabel.isEmpty()) {
        return strings().value(QStringLiteral("targetAllPeers")).toString();
    }
    return m_screenTargetLabel;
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

void WireLoomBridge::setWindowReadState(bool active, bool atBottom, bool chatVisible) {
    m_windowActive = active;
    m_chatAtBottom = atBottom;
    m_chatVisible = chatVisible;
    if (active && chatVisible && atBottom) {
        dismissChannelNotifications(m_activeChannel);
    }
}

QVariantMap WireLoomBridge::loadWindowState() const {
    QVariantMap out;
    out.insert(QStringLiteral("width"), 1360.0);
    out.insert(QStringLiteral("height"), 880.0);
    out.insert(QStringLiteral("maximized"), false);
    const QJsonObject wsMap = m_rawUiStateJson.value(QStringLiteral("window_state")).toObject();
#if defined(Q_OS_WIN)
    const QString key = QStringLiteral("qt6-windows");
#elif defined(Q_OS_MACOS)
    const QString key = QStringLiteral("qt6-macos");
#else
    const QString key = QStringLiteral("qt6-linux");
#endif
    const QJsonObject st = wsMap.value(key).toObject();
    if (!st.isEmpty()) {
        const double w = std::clamp(st.value(QStringLiteral("width")).toDouble(1360.0), 640.0, 7680.0);
        const double h = std::clamp(st.value(QStringLiteral("height")).toDouble(880.0), 480.0, 4320.0);
        out.insert(QStringLiteral("width"), w);
        out.insert(QStringLiteral("height"), h);
        out.insert(QStringLiteral("maximized"), st.value(QStringLiteral("maximized")).toBool(false));
    }
    return out;
}

void WireLoomBridge::scheduleWindowStateSave(double width, double height, bool maximized) {
    const double w = std::clamp(width, 640.0, 7680.0);
    const double h = std::clamp(height, 480.0, 4320.0);
    QJsonObject wsMap = m_rawUiStateJson.value(QStringLiteral("window_state")).toObject();
#if defined(Q_OS_WIN)
    const QString key = QStringLiteral("qt6-windows");
#elif defined(Q_OS_MACOS)
    const QString key = QStringLiteral("qt6-macos");
#else
    const QString key = QStringLiteral("qt6-linux");
#endif
    QJsonObject prev = wsMap.value(key).toObject();
    if (!prev.isEmpty()
        && std::abs(prev.value(QStringLiteral("width")).toDouble() - w) < 0.5
        && std::abs(prev.value(QStringLiteral("height")).toDouble() - h) < 0.5
        && prev.value(QStringLiteral("maximized")).toBool() == maximized) {
        return;
    }
    QJsonObject next;
    next.insert(QStringLiteral("width"), w);
    next.insert(QStringLiteral("height"), h);
    next.insert(QStringLiteral("maximized"), maximized);
    wsMap.insert(key, next);
    m_rawUiStateJson.insert(QStringLiteral("window_state"), wsMap);
    m_winStateSaveTimer.start();
}

void WireLoomBridge::flushWindowState(double width, double height, bool maximized) {
    m_winStateSaveTimer.stop();
    const double w = std::clamp(width, 640.0, 7680.0);
    const double h = std::clamp(height, 480.0, 4320.0);
    QJsonObject wsMap = m_rawUiStateJson.value(QStringLiteral("window_state")).toObject();
#if defined(Q_OS_WIN)
    const QString key = QStringLiteral("qt6-windows");
#elif defined(Q_OS_MACOS)
    const QString key = QStringLiteral("qt6-macos");
#else
    const QString key = QStringLiteral("qt6-linux");
#endif
    QJsonObject next;
    next.insert(QStringLiteral("width"), w);
    next.insert(QStringLiteral("height"), h);
    next.insert(QStringLiteral("maximized"), maximized);
    wsMap.insert(key, next);
    m_rawUiStateJson.insert(QStringLiteral("window_state"), wsMap);
    saveUiState();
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
#else
    Q_UNUSED(ch);
#endif
}

void WireLoomBridge::sendNativeNotification(const QString& sender, const QString& channelId, const QString& body) {
    if (m_windowActive && m_chatVisible && m_chatAtBottom && channelId == m_activeChannel) {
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
    hello->set_client_version(WIRELOOM_BUILD_VERSION);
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
    lm->set_limit(40);
    lm->set_search_query(searchQuery.toStdString());
    sendRequest(rMsgs);

    Request rFiles;
    rFiles.mutable_list_files();
    sendRequest(rFiles);

    Request rAd;
    rAd.mutable_list_adapters()->set_refresh(refreshAdapters);
    sendRequest(rAd);
}

void WireLoomBridge::refreshAdapters(bool refresh) {
    Request rAd;
    rAd.mutable_list_adapters()->set_refresh(refresh);
    sendRequest(rAd);
}

void WireLoomBridge::refreshFiles() {
    Request rFiles;
    rFiles.mutable_list_files();
    sendRequest(rFiles);
}

void WireLoomBridge::selectChannel(const QString& channelId) {
    if (channelId.isEmpty() || channelId == m_activeChannel) return;
    m_activeChannel = channelId;
    m_actionBanner.clear();
    Q_EMIT stateChanged();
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

void WireLoomBridge::renameChannel(const QString& channelId, const QString& newName) {
    const QString cid = channelId.trimmed();
    const QString clean = newName.trimmed();
    if (cid.isEmpty() || clean.isEmpty()) return;
    Request req;
    auto* rc = req.mutable_rename_channel();
    rc->set_channel_id(cid.toStdString());
    rc->set_name(clean.toStdString());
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
    QStringList list;
    if (!localImagePath.trimmed().isEmpty()) {
        list.append(localImagePath);
    }
    sendMessageMulti(text, replyToEventIdHex, list);
}

void WireLoomBridge::sendMessageMulti(const QString& text, const QString& replyToEventIdHex, const QStringList& localAttachmentPaths) {
    const QString trimmed = text.trimmed();
    QStringList cleaned;
    for (const QString& raw : localAttachmentPaths) {
        QString p = toLocalFilePath(raw);
        if (!p.isEmpty() && !cleaned.contains(p)) {
            cleaned.append(p);
            if (cleaned.size() >= 20) break;
        }
    }
    if (trimmed.isEmpty() && cleaned.isEmpty()) return;

    Request req;
    auto* sm = req.mutable_send_message();
    sm->set_channel_id(m_activeChannel.toStdString());
    sm->set_body_text(trimmed.toStdString());
    if (!replyToEventIdHex.isEmpty()) {
        sm->set_reply_to_event_id(fromHex(replyToEventIdHex));
    }
    if (!cleaned.isEmpty()) {
        sm->set_local_image_path(cleaned.first().toStdString());
        for (const QString& p : cleaned) {
            sm->add_local_attachment_paths(p.toStdString());
        }
    }
    sendRequest(req);
}

bool WireLoomBridge::saveFileCopy(const QString& srcPath, const QString& destUrlOrPath) {
    const QString src = toLocalFilePath(srcPath);
    const QString dst = toLocalFilePath(destUrlOrPath);
    if (src.isEmpty() || dst.isEmpty() || !QFileInfo::exists(src)) return false;
    if (QFile::exists(dst)) QFile::remove(dst);
    if (QFile::copy(src, dst)) {
        m_actionBanner = QStringLiteral("%1 %2")
            .arg(strings().value(QStringLiteral("lightboxSavedPrefix")).toString(), dst);
        Q_EMIT stateChanged();
        return true;
    }
    return false;
}

bool WireLoomBridge::isLikelyImagePath(const QString& path) const {
    return isImageFileNameOrMime(toLocalFilePath(path), QString());
}

QString WireLoomBridge::basenameOf(const QString& path) const {
    return QFileInfo(toLocalFilePath(path)).fileName();
}

QString WireLoomBridge::toLocalFilePath(const QString& urlOrPath) const {
    QString p = urlOrPath.trimmed();
    if (p.startsWith(QStringLiteral("file://"))) {
        p = QUrl(p).toLocalFile();
    }
    return p;
}

void WireLoomBridge::loadOlderMessages() {
    if (m_loadingOlder || m_messages.isEmpty()) return;
    const QVariantMap oldest = m_messages.first().toMap();
    const uint64_t bp = oldest.value(QStringLiteral("hlcPhysicalMs")).toULongLong();
    const uint32_t bl = oldest.value(QStringLiteral("hlcLogical")).toUInt();
    const QString beid = oldest.value(QStringLiteral("eventIdHex")).toString();
    if (bp == 0) return;

    m_loadingOlder = true;
    Request req;
    auto* lm = req.mutable_list_messages();
    lm->set_channel_id(m_activeChannel.toStdString());
    lm->set_limit(40);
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

void WireLoomBridge::setAvatar(const QString& localPath) {
    Request req;
    req.mutable_set_avatar()->set_local_image_path(toLocalFilePath(localPath).toStdString());
    sendRequest(req);
}

void WireLoomBridge::spawnTrackedViewer(const QString& targetPeerHex) {
    QStringList args{QStringLiteral("--socket"), m_socketPath, QStringLiteral("--passive")};
    if (!targetPeerHex.isEmpty()) {
        args << QStringLiteral("--peer") << targetPeerHex;
    }
    auto* proc = new QProcess(this);
    connect(proc, QOverload<int, QProcess::ExitStatus>::of(&QProcess::finished), this, [this, proc](int, QProcess::ExitStatus) {
        proc->deleteLater();
        if (m_screenWatching) {
            screenShareAction(QStringLiteral("stop_watch"));
        }
    });
    proc->start(resolveViewerBinary(), args);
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

void WireLoomBridge::addPeer(const QString& rawSpec) {
    const QStringList parts = rawSpec.split(QLatin1Char('|'));
    if (parts.isEmpty()) return;
    const std::string rawId = fromHex(parts[0].trimmed());
    if (rawId.empty()) {
        m_actionBanner = strings().value(QStringLiteral("addPeerHint")).toString();
        Q_EMIT stateChanged();
        return;
    }
    const QString name = (parts.size() >= 2 && !parts[1].trimmed().isEmpty())
        ? parts[1].trimmed() : QStringLiteral("Peer");
    Request req;
    auto* ap = req.mutable_add_peer();
    ap->set_node_id(rawId);
    ap->set_display_name(name.toStdString());
    ap->set_role(NODE_ROLE_FULL);
    if (parts.size() >= 3) {
        const QStringList eps = parts[2].split(QLatin1Char(','), Qt::SkipEmptyParts);
        for (const QString& ep : eps) {
            const QString t = ep.trimmed();
            if (!t.isEmpty()) ap->add_endpoints(t.toStdString());
        }
    }
    sendRequest(req);
}

void WireLoomBridge::updateLocalEndpoints(const QString& csvEndpoints) {
    Request req;
    auto* ue = req.mutable_update_local_endpoints();
    static const QRegularExpression sep(QStringLiteral("[,;\\n]+"));
    const QStringList eps = csvEndpoints.split(sep, Qt::SkipEmptyParts);
    for (const QString& ep : eps) {
        const QString t = ep.trimmed();
        if (!t.isEmpty()) ue->add_endpoints(t.toStdString());
    }
    sendRequest(req);
}

void WireLoomBridge::setAdapterOverride(const QString& adapterIdOrName, int kindEnum) {
    if (adapterIdOrName.trimmed().isEmpty()) return;
    Request req;
    auto* ao = req.mutable_set_adapter_override();
    ao->set_adapter_id_or_name(adapterIdOrName.trimmed().toStdString());
    ao->set_kind(static_cast<AdapterKind>(kindEnum));
    sendRequest(req);
}

void WireLoomBridge::getFileStatus(const QString& fileIdHex) {
    if (fileIdHex.isEmpty()) return;
    Request req;
    req.mutable_get_file_status()->set_file_id(fromHex(fileIdHex));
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
    if (p.startsWith(QStringLiteral("file://"))) {
        p = QUrl(p).toLocalFile();
    }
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

void WireLoomBridge::gameAction(const QString& action, const QString& gameId, int fromSq, int toSq, int intArg, bool boolArg, const QString& textArg, const QString& targetHex) {
    Request req;
    auto* g = req.mutable_game_action();
    g->set_action(action.toStdString());
    g->set_game_id(gameId.toStdString());
    g->set_channel_id(m_activeChannel.toStdString());
    g->set_from_sq(fromSq);
    g->set_to_sq(toSq);
    g->set_int_arg(intArg);
    g->set_bool_arg(boolArg);
    g->set_text_arg(textArg.toStdString());
    if (!targetHex.isEmpty()) {
        const QByteArray raw = QByteArray::fromHex(targetHex.toUtf8());
        if (raw.size() == 32) g->set_target_node_id(raw.constData(), raw.size());
    }
    sendRequest(req);
}

void WireLoomBridge::applyGameStateSnapshot(const wireloom::ipc::v1::GameStateSnapshot& s) {
    QVariantMap m;
    m[QStringLiteral("activeGame")] = QString::fromStdString(s.active_game());
    m[QStringLiteral("playMode")] = s.play_mode();
    m[QStringLiteral("variant")] = s.variant();
    m[QStringLiteral("humanSide")] = s.human_side();
    m[QStringLiteral("aiLevel")] = s.ai_level();
    m[QStringLiteral("assistLevel")] = s.assist_level();
    m[QStringLiteral("autoAssist")] = s.auto_assist();
    m[QStringLiteral("assistAllowed")] = s.assist_allowed();
    m[QStringLiteral("flipped")] = s.flipped();
    m[QStringLiteral("sideToMove")] = s.side_to_move();
    m[QStringLiteral("isOver")] = s.is_over();
    m[QStringLiteral("winner")] = s.winner();
    m[QStringLiteral("reason")] = QString::fromStdString(s.reason());
    m[QStringLiteral("inCheck")] = s.in_check();
    m[QStringLiteral("selfExposed")] = s.self_exposed();
    m[QStringLiteral("thinking")] = s.thinking();
    m[QStringLiteral("assistThinking")] = s.assist_thinking();
    m[QStringLiteral("reviewRunning")] = s.review_running();
    m[QStringLiteral("reviewDone")] = static_cast<int>(s.review_done_plies());
    m[QStringLiteral("reviewTotal")] = static_cast<int>(s.review_total_plies());
    m[QStringLiteral("reviewCursor")] = s.review_cursor();
    m[QStringLiteral("notice")] = QString::fromStdString(s.notice());

    QVariantList xqBoard;
    xqBoard.reserve(s.xiangqi_board_size());
    for (int i = 0; i < s.xiangqi_board_size(); ++i) xqBoard.append(s.xiangqi_board(i));
    m[QStringLiteral("xiangqiBoard")] = xqBoard;
    m[QStringLiteral("xqRedHidden")] = s.xiangqi_red_hidden();
    m[QStringLiteral("xqRedRevealed")] = s.xiangqi_red_revealed();
    m[QStringLiteral("xqBlackHidden")] = s.xiangqi_black_hidden();
    m[QStringLiteral("xqBlackRevealed")] = s.xiangqi_black_revealed();

    QVariantList xqMoves;
    for (const auto& mv : s.xiangqi_moves()) {
        QVariantMap mm;
        mm[QStringLiteral("from")] = mv.from_sq();
        mm[QStringLiteral("to")] = mv.to_sq();
        mm[QStringLiteral("side")] = mv.side();
        mm[QStringLiteral("cn")] = QString::fromStdString(mv.chinese_notation());
        xqMoves.append(mm);
    }
    m[QStringLiteral("xiangqiMoves")] = xqMoves;

    QVariantList gmBoard;
    gmBoard.reserve(s.gomoku_board_size());
    for (int i = 0; i < s.gomoku_board_size(); ++i) gmBoard.append(s.gomoku_board(i));
    m[QStringLiteral("gomokuBoard")] = gmBoard;
    QVariantList gmWin;
    for (int i = 0; i < s.gomoku_winning_line_size(); ++i) gmWin.append(s.gomoku_winning_line(i));
    m[QStringLiteral("gomokuWinningLine")] = gmWin;
    QVariantList gmForb;
    for (int i = 0; i < s.gomoku_forbidden_cells_size(); ++i) gmForb.append(s.gomoku_forbidden_cells(i));
    m[QStringLiteral("gomokuForbidden")] = gmForb;
    QVariantList gmMoves;
    for (const auto& mv : s.gomoku_moves()) {
        QVariantMap mm;
        mm[QStringLiteral("cell")] = mv.cell();
        mm[QStringLiteral("side")] = mv.side();
        mm[QStringLiteral("coord")] = QString::fromStdString(mv.coord());
        gmMoves.append(mm);
    }
    m[QStringLiteral("gomokuMoves")] = gmMoves;
    m[QStringLiteral("gmBlackCount")] = s.gomoku_black_count();
    m[QStringLiteral("gmWhiteCount")] = s.gomoku_white_count();

    m[QStringLiteral("firstWinRate")] = s.first_win_rate();
    m[QStringLiteral("advantageText")] = QString::fromStdString(s.advantage_text());
    m[QStringLiteral("evalDepth")] = s.eval_depth();
    m[QStringLiteral("evalSamples")] = static_cast<int>(s.eval_samples());
    m[QStringLiteral("evalElapsedMs")] = static_cast<qulonglong>(s.eval_elapsed_ms());

    QVariantList cands;
    for (const auto& c : s.candidates()) {
        QVariantMap cm;
        cm[QStringLiteral("from")] = c.from_sq();
        cm[QStringLiteral("to")] = c.to_sq();
        cm[QStringLiteral("label")] = QString::fromStdString(c.label());
        cm[QStringLiteral("winRate")] = c.win_rate();
        cands.append(cm);
    }
    m[QStringLiteral("candidates")] = cands;

    QStringList pvParts;
    for (const auto& p : s.principal_variation()) {
        QString lbl = QString::fromStdString(p.label());
        if (p.is_check()) lbl += QStringLiteral("⚡");
        pvParts.append(lbl);
    }
    m[QStringLiteral("pvText")] = pvParts.join(QStringLiteral(" → "));

    QVariantList curve;
    if (s.has_review_summary() && s.review_summary().first_win_rate_curve_size() > 0) {
        for (int i = 0; i < s.review_summary().first_win_rate_curve_size(); ++i)
            curve.append(s.review_summary().first_win_rate_curve(i));
    } else {
        for (int i = 0; i < s.win_rate_history_size(); ++i)
            curve.append(s.win_rate_history(i));
    }
    m[QStringLiteral("winRateCurve")] = curve;

    if (s.has_review_summary()) {
        const auto& r = s.review_summary();
        m[QStringLiteral("reviewSummaryText")] = QStringLiteral("准确度 %1% · 好手 %2 / 稳健 %3 / 缓手 %4 / 失误 %5")
            .arg(r.accuracy_percent()).arg(r.good_count()).arg(r.ok_count()).arg(r.inaccuracy_count()).arg(r.blunder_count());
        QVariantList rplies;
        for (const auto& p : r.plies()) {
            QVariantMap pm;
            pm[QStringLiteral("ply")] = p.ply_index();
            pm[QStringLiteral("label")] = QString::fromStdString(p.move_label());
            pm[QStringLiteral("grade")] = p.grade();
            rplies.append(pm);
        }
        m[QStringLiteral("reviewPlies")] = rplies;
    } else {
        m[QStringLiteral("reviewSummaryText")] = QString();
        m[QStringLiteral("reviewPlies")] = QVariantList();
    }

    m[QStringLiteral("activeRoomId")] = QString::fromStdString(s.active_room_id());
    m[QStringLiteral("yourRole")] = s.your_role();
    m[QStringLiteral("firstPlayerName")] = QString::fromStdString(s.first_player_name());
    m[QStringLiteral("secondPlayerName")] = QString::fromStdString(s.second_player_name());
    m[QStringLiteral("pendingUndoFrom")] = s.pending_undo_from();
    m[QStringLiteral("pendingDrawFrom")] = s.pending_draw_from();

    QVariantList rooms;
    for (const auto& rm : s.channel_rooms()) {
        QVariantMap rmv;
        rmv[QStringLiteral("roomId")] = QString::fromStdString(rm.room_id());
        rmv[QStringLiteral("gameId")] = QString::fromStdString(rm.game_id());
        rmv[QStringLiteral("first")] = QString::fromStdString(rm.first_player_name());
        rmv[QStringLiteral("second")] = QString::fromStdString(rm.second_player_name());
        rmv[QStringLiteral("status")] = QString::fromStdString(rm.status_text());
        rooms.append(rmv);
    }
    m[QStringLiteral("channelRooms")] = rooms;

    QVariantList saves;
    for (const auto& sv : s.saves()) {
        QVariantMap sm;
        sm[QStringLiteral("id")] = QString::fromStdString(sv.id());
        sm[QStringLiteral("title")] = QString::fromStdString(sv.title());
        sm[QStringLiteral("aiLevel")] = sv.ai_level();
        sm[QStringLiteral("moveCount")] = sv.move_count();
        saves.append(sm);
    }
    m[QStringLiteral("saves")] = saves;

    m_gameState = m;
    m_gameTurnAlert = s.your_turn_alert();
    Q_EMIT gameStateChanged();
}

void WireLoomBridge::setForzaAutoReset(bool enabled) {
    if (m_forzaAutoReset != enabled) {
        m_forzaAutoReset = enabled;
        saveUiState();
        Q_EMIT forzaStateChanged();
    }
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action("set_options");
    fz->set_demo_hz(static_cast<uint32_t>(std::max(0, m_forzaDemoHz)));
    fz->set_auto_reset(enabled);
    fz->set_channel_id(m_activeChannel.toStdString());
    sendRequest(req);
}

void WireLoomBridge::forzaSetDemoHz(int demoHz) {
    const QString act = m_forzaDemoDual ? QStringLiteral("start_demo_dual") : QStringLiteral("start_demo");
    forzaAction(act, demoHz);
}

void WireLoomBridge::forzaSelectDrivers(const QString& primaryId, const QString& secondaryId) {
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action("select_drivers");
    fz->set_primary_driver_id(primaryId.toStdString());
    fz->set_secondary_driver_id(secondaryId.toStdString());
    sendRequest(req);
}

void WireLoomBridge::forzaSetCarName(int carOrdinal, const QString& customName) {
    if (customName.trimmed().isEmpty()) return;
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action("set_car_name");
    fz->set_car_ordinal(carOrdinal);
    fz->set_custom_name(customName.trimmed().toStdString());
    sendRequest(req);
}

void WireLoomBridge::forzaSetDriverAlias(const QString& driverId, const QString& customName) {
    if (driverId.trimmed().isEmpty() || customName.trimmed().isEmpty()) return;
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action("set_driver_alias");
    fz->set_primary_driver_id(driverId.trimmed().toStdString());
    fz->set_custom_name(customName.trimmed().toStdString());
    sendRequest(req);
}

void WireLoomBridge::forzaSetUdpPorts(const QString& csvPorts) {
    Request req;
    auto* fz = req.mutable_forza_action();
    fz->set_action("set_udp_ports");
    static const QRegularExpression sep(QStringLiteral("[,;\\s]+"));
    const QStringList parts = csvPorts.split(sep, Qt::SkipEmptyParts);
    for (const QString& p : parts) {
        bool ok = false;
        int val = p.toInt(&ok);
        if (ok && val >= 1 && val <= 65535) {
            fz->add_udp_ports(static_cast<uint32_t>(val));
        }
    }
    if (fz->udp_ports_size() > 0) {
        sendRequest(req);
    }
}

void WireLoomBridge::launchForzaHud(bool resetPos) {
    QStringList args{QStringLiteral("--mode"), QStringLiteral("hud")};
    if (!m_forzaShmPath.isEmpty()) {
        args << QStringLiteral("--forza-shm") << m_forzaShmPath;
    }
    args << QStringLiteral("--hud-layout") << m_forzaHudLayout;
    args << QStringLiteral("--hud-opacity") << QString::number(std::clamp(m_forzaHudOpacity, 0.25, 1.0), 'f', 2);
    if (m_forzaHudLocked) {
        args << QStringLiteral("--hud-locked");
    }
    args << QStringLiteral("--hud-minimap") << (m_forzaHudShowMinimap ? QStringLiteral("true") : QStringLiteral("false"));
    if (resetPos) {
        args << QStringLiteral("--hud-reset-pos");
    }
    QProcess::startDetached(resolveViewerBinary(), args);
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
    va->set_room_id(m_activeChannel.toStdString());
    if (action == QStringLiteral("set_ptt_mode")) {
        va->set_flag(!m_voicePttMode);
    }
    sendRequest(req);
}

void WireLoomBridge::setVoiceMasterVolume(double volume) {
    m_voiceMasterVolume = std::clamp(std::round(volume * 20.0) / 20.0, 0.0, 2.0);
    saveUiState();
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_master_volume");
    va->set_room_id(m_activeChannel.toStdString());
    va->set_volume(static_cast<float>(m_voiceMasterVolume));
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoiceVadThreshold(double db) {
    m_voiceVadThresholdDb = std::clamp(db, -80.0, -10.0);
    saveUiState();
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_vad_threshold");
    va->set_room_id(m_activeChannel.toStdString());
    va->set_vad_threshold_db(static_cast<float>(m_voiceVadThresholdDb));
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoiceQuality(const QString& preset) {
    m_voiceQualityPreset = preset;
    saveUiState();
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_quality");
    va->set_room_id(m_activeChannel.toStdString());
    va->set_quality_preset(preset.toStdString());
    sendRequest(req);
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::setVoicePttPressed(bool pressed) {
    if (m_voicePttPressed == pressed) return;
    m_voicePttPressed = pressed;
    Request req;
    auto* va = req.mutable_voice_action();
    va->set_action("set_ptt_pressed");
    va->set_room_id(m_activeChannel.toStdString());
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
    va->set_room_id(m_activeChannel.toStdString());
    const QByteArray rawId = QByteArray::fromHex(nodeIdHex.toLatin1());
    va->set_target_node_id(rawId.constData(), static_cast<size_t>(rawId.size()));
    va->set_volume(static_cast<float>(clamped));
    va->set_flag(localMuted);
    sendRequest(req);
    Q_EMIT peersChanged();
}

void WireLoomBridge::cycleScreenTarget() {
    QList<QPair<QString, QString>> remotes;
    for (const auto& item : m_peers) {
        const QVariantMap m = item.toMap();
        if (!m.value(QStringLiteral("isSelf")).toBool()) {
            remotes.append(qMakePair(
                m.value(QStringLiteral("nodeIdHex")).toString(),
                m.value(QStringLiteral("rawName")).toString()));
        }
    }
    if (remotes.isEmpty()) {
        m_screenTargetNodeIdHex.clear();
        m_screenTargetLabel.clear();
    } else if (m_screenTargetNodeIdHex.isEmpty()) {
        m_screenTargetNodeIdHex = remotes[0].first;
        m_screenTargetLabel = remotes[0].second;
    } else {
        int found = -1;
        for (int i = 0; i < remotes.size(); ++i) {
            if (remotes[i].first == m_screenTargetNodeIdHex) {
                found = i;
                break;
            }
        }
        if (found >= 0 && found + 1 < remotes.size()) {
            m_screenTargetNodeIdHex = remotes[found + 1].first;
            m_screenTargetLabel = remotes[found + 1].second;
        } else {
            m_screenTargetNodeIdHex.clear();
            m_screenTargetLabel.clear();
        }
    }
    Q_EMIT mediaStateChanged();
}

void WireLoomBridge::watchPeerScreen(const QString& nodeIdHex, const QString& label, int bitrateMbps, int fps) {
    m_screenTargetNodeIdHex = nodeIdHex;
    m_screenTargetLabel = label;
    Q_EMIT mediaStateChanged();
    screenShareAction(QStringLiteral("watch"), bitrateMbps, fps);
}

void WireLoomBridge::screenShareAction(const QString& action, int bitrateMbps, int fps) {
    Request req;
    auto* sa = req.mutable_screen_share_action();
    sa->set_action(action.toStdString());
    if (!m_screenTargetNodeIdHex.isEmpty()) {
        sa->set_target_node_id(fromHex(m_screenTargetNodeIdHex));
    }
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
        screenShareAction(QStringLiteral("status"));
        {
            Request fzReq;
            auto* fz = fzReq.mutable_forza_action();
            fz->set_action("set_options");
            fz->set_demo_hz(static_cast<uint32_t>(std::max(0, m_forzaDemoHz)));
            fz->set_auto_reset(m_forzaAutoReset);
            fz->set_channel_id(m_activeChannel.toStdString());
            sendRequest(fzReq);
        }
        forzaAction(QStringLiteral("get_state"), m_forzaDemoHz);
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
    auto adapterKindStr = [&](AdapterKind k) -> QString {
        switch (k) {
        case ADAPTER_KIND_WIREGUARD_TUN: return t.value(QStringLiteral("adapterKindWireguard")).toString();
        case ADAPTER_KIND_PHYSICAL_LAN: return t.value(QStringLiteral("adapterKindLan")).toString();
        case ADAPTER_KIND_PROXY_TUN: return t.value(QStringLiteral("adapterProxyExcluded")).toString();
        case ADAPTER_KIND_VIRTUAL_BRIDGE: return t.value(QStringLiteral("adapterKindBridge")).toString();
        case ADAPTER_KIND_LOOPBACK: return t.value(QStringLiteral("adapterKindLoopback")).toString();
        default: return t.value(QStringLiteral("adapterKindOther")).toString();
        }
    };
    auto peerStateStr = [&](PeerConnectionState st) -> QString {
        switch (st) {
        case PEER_CONNECTION_STATE_ONLINE: return t.value(QStringLiteral("peerStateOnline")).toString();
        case PEER_CONNECTION_STATE_CONNECTING: return t.value(QStringLiteral("peerStateConnecting")).toString();
        default: return t.value(QStringLiteral("peerStateOffline")).toString();
        }
    };

    switch (resp.payload_case()) {
    case Response::kGetStatus: {
        const auto& st = resp.get_status();
        m_localDisplayName = QString::fromStdString(st.display_name());
        m_selfNodeIdHex = toHexFull(st.node_id());
        m_selfAvatarPath = QString::fromStdString(st.avatar_local_path());
        if (!m_selfNodeIdHex.isEmpty()) {
            if (m_selfAvatarPath.isEmpty()) m_peerAvatarMap.remove(m_selfNodeIdHex);
            else m_peerAvatarMap.insert(m_selfNodeIdHex, m_selfAvatarPath);
        }
        const QString role = (st.role() == NODE_ROLE_LIGHT)
            ? QStringLiteral("LIGHT")
            : QStringLiteral("FULL");
        m_nodeSummary = QStringLiteral("%1 (%2) · %3 · MTU %4 · %5/%6 · IPC: %7")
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
    case Response::kSetAvatar: {
        m_selfAvatarPath = QString::fromStdString(resp.set_avatar().avatar_local_path());
        if (!m_selfNodeIdHex.isEmpty()) {
            if (m_selfAvatarPath.isEmpty()) m_peerAvatarMap.remove(m_selfNodeIdHex);
            else m_peerAvatarMap.insert(m_selfNodeIdHex, m_selfAvatarPath);
        }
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
    case Response::kRenameChannel:
        m_actionBanner.clear();
        Q_EMIT stateChanged();
        refreshAll(m_activeSearchQuery, false);
        break;
    case Response::kEditMessage:
    case Response::kDeleteMessage:
    case Response::kAddPeer:
        refreshAll(m_activeSearchQuery, false);
        break;
    case Response::kUpdateLocalEndpoints: {
        const auto& u = resp.update_local_endpoints();
        QStringList eps;
        for (const auto& e : u.endpoints()) eps.append(QString::fromStdString(e));
        m_actionBanner = QStringLiteral("Endpoints #%1: %2").arg(u.new_endpoint_seq()).arg(eps.join(QStringLiteral(", ")));
        Q_EMIT stateChanged();
        break;
    }
    case Response::kSetAdapterOverride:
        refreshAll(m_activeSearchQuery, true);
        break;
    case Response::kGetFileStatus: {
        const auto& m = resp.get_file_status().manifest();
        m_actionBanner = QStringLiteral("%1 (%2): %3/%4 chunks · RF=%5")
            .arg(QString::fromStdString(m.filename()), formatBytes(m.total_bytes()))
            .arg(m.chunks_present_locally())
            .arg(m.total_chunks())
            .arg(m.complete_cluster_replicas());
        Q_EMIT stateChanged();
        break;
    }
    case Response::kListPeers: {
        m_peers.clear();
        m_peerMixes.clear();
        const QHash<QString, QString> prevAvatars = m_peerAvatarMap;
        m_peerAvatarMap.clear();
        for (const auto& p : resp.list_peers().peers()) {
            QVariantMap row;
            const QString nodeHex = toHexFull(p.node_id());
            const QString rawName = QString::fromStdString(p.display_name());
            const QString avPath = QString::fromStdString(p.avatar_local_path());
            if (!nodeHex.isEmpty() && !avPath.isEmpty()) {
                m_peerAvatarMap.insert(nodeHex, avPath);
            }
            if (p.is_self()) {
                m_selfNodeIdHex = nodeHex;
                m_selfAvatarPath = avPath;
            }
            QString name = rawName;
            if (p.is_self()) name += QStringLiteral(" ") + t.value(QStringLiteral("selfSuffix")).toString();
            row.insert(QStringLiteral("nodeIdHex"), nodeHex);
            row.insert(QStringLiteral("fingerprint"), QString::fromStdString(p.fingerprint()));
            row.insert(QStringLiteral("isSelf"), p.is_self());
            row.insert(QStringLiteral("rawName"), rawName);
            row.insert(QStringLiteral("name"), name);
            row.insert(QStringLiteral("role"), p.role() == NODE_ROLE_LIGHT
                ? t.value(QStringLiteral("roleLight")).toString()
                : t.value(QStringLiteral("roleFull")).toString());
            row.insert(QStringLiteral("online"), p.state() == PEER_CONNECTION_STATE_ONLINE);
            row.insert(QStringLiteral("stateText"), peerStateStr(p.state()));
            row.insert(QStringLiteral("linkKind"), adapterKindStr(p.link_kind()));
            row.insert(QStringLiteral("metrics"), QStringLiteral("%1ms | MTU %2")
                .arg(p.rtt_ms())
                .arg(p.effective_mtu()));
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
        if (m_peerAvatarMap != prevAvatars) {
            Q_EMIT stateChanged();
            for (auto& item : m_messages) {
                QVariantMap mm = item.toMap();
                const QString sid = mm.value(QStringLiteral("senderNodeIdHex")).toString();
                mm.insert(QStringLiteral("senderAvatarPath"), m_peerAvatarMap.value(sid));
                item = mm;
            }
            Q_EMIT messagesChanged();
        }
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
            QVariantList incoming;
            incoming.reserve(lm.messages_size());
            for (const auto& m : lm.messages()) {
                incoming.append(messageToVariant(m));
            }
            bool identical = (incoming.size() == m_messages.size());
            if (identical) {
                for (int i = 0; i < incoming.size(); ++i) {
                    const QVariantMap a = incoming[i].toMap();
                    const QVariantMap b = m_messages[i].toMap();
                    if (a.value(QStringLiteral("eventIdHex")) != b.value(QStringLiteral("eventIdHex"))
                        || a.value(QStringLiteral("body")) != b.value(QStringLiteral("body"))
                        || a.value(QStringLiteral("isDeleted")) != b.value(QStringLiteral("isDeleted"))
                        || a.value(QStringLiteral("tag")) != b.value(QStringLiteral("tag"))
                        || a.value(QStringLiteral("sender")) != b.value(QStringLiteral("sender"))
                        || a.value(QStringLiteral("attachmentLocalPath")) != b.value(QStringLiteral("attachmentLocalPath"))
                        || a.value(QStringLiteral("attachmentReady")) != b.value(QStringLiteral("attachmentReady"))
                        || a.value(QStringLiteral("readyImages")) != b.value(QStringLiteral("readyImages"))
                        || a.value(QStringLiteral("fileCards")) != b.value(QStringLiteral("fileCards"))) {
                        identical = false;
                        break;
                    }
                }
            }
            if (!identical) {
                m_messages = incoming;
                Q_EMIT messagesChanged();
                Q_EMIT messagesReset();
            }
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
            const bool isProxy = (a.kind() == ADAPTER_KIND_PROXY_TUN);
            const QString rawName = QString::fromStdString(a.name());
            QString name = rawName;
            if (a.is_selected_bind()) name = QStringLiteral("★ %1 [BIND]").arg(rawName);
            QVariantMap row;
            row.insert(QStringLiteral("ipv4"), QString::fromStdString(a.ipv4_address()));
            row.insert(QStringLiteral("rawName"), rawName);
            row.insert(QStringLiteral("name"), name);
            row.insert(QStringLiteral("kind"), adapterKindStr(a.kind()));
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
        m_actionBanner.clear();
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
        m_actionBanner = t.value(QStringLiteral("copyInvite")).toString();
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
    case Response::kGameAction: {
        const auto& ga = resp.game_action();
        if (ga.has_state()) {
            applyGameStateSnapshot(ga.state());
        }
        if (!ga.message().empty()) {
            m_actionBanner = QString::fromStdString(ga.message());
            Q_EMIT stateChanged();
        }
        break;
    }
    case Response::kForzaAction: {
        const auto& fz = resp.forza_action();
        m_forzaStreaming = fz.active();
        m_forzaUdpListening = fz.udp_listening();
        m_forzaDemoActive = fz.demo_active();
        m_forzaDemoDual = fz.demo_dual();
        if (fz.demo_hz() > 0) m_forzaDemoHz = static_cast<int>(fz.demo_hz());
        m_forzaDriverCount = static_cast<int>(fz.driver_count());
        m_forzaPacketsTotal = static_cast<qulonglong>(fz.udp_packets_total());
        m_forzaUseImperial = fz.use_imperial();
        m_forzaRecording = fz.recording();
        m_forzaAutoReset = fz.auto_reset();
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
        const bool wasWatching = m_screenWatching;
        m_screenSharing = s.sharing();
        m_screenWatching = s.watching();
        m_screenCodec = QString::fromStdString(s.codec());
        m_screenMtu = s.negotiated_mtu();
        m_screenZeroCopy = s.zero_copy_active();
        if (!wasWatching && s.watching()) {
            spawnTrackedViewer(m_screenTargetNodeIdHex);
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
        if (!m_refreshCoalesceTimer.isActive()) {
            m_refreshCoalesceTimer.start();
        }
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
    case Event::kGameStateChanged: {
        const auto& gs = ev.game_state_changed();
        if (gs.has_state()) {
            applyGameStateSnapshot(gs.state());
        }
        break;
    }
    case Event::kForzaStateChanged: {
        const auto& fz = ev.forza_state_changed();
        m_forzaStreaming = fz.active();
        m_forzaUdpListening = fz.udp_listening();
        m_forzaDemoActive = fz.demo_active();
        m_forzaDemoDual = fz.demo_dual();
        if (fz.demo_hz() > 0) m_forzaDemoHz = static_cast<int>(fz.demo_hz());
        m_forzaDriverCount = static_cast<int>(fz.driver_count());
        m_forzaPacketsTotal = static_cast<qulonglong>(fz.udp_packets_total());
        m_forzaUseImperial = fz.use_imperial();
        m_forzaRecording = fz.recording();
        m_forzaAutoReset = fz.auto_reset();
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
    const QString senderIdHex = toHexFull(m.sender_node_id());
    const QString senderName = QString::fromStdString(m.sender_name());
    const Rgb8 avBg = avatarBgForSeedRgb(senderIdHex.isEmpty() ? senderName : senderIdHex);
    row.insert(QStringLiteral("eventIdHex"), hex);
    row.insert(QStringLiteral("shortId"), hex.left(12));
    row.insert(QStringLiteral("senderNodeIdHex"), senderIdHex);
    row.insert(QStringLiteral("sender"), senderName);
    row.insert(QStringLiteral("senderInitial"), senderName.trimmed().isEmpty() ? QStringLiteral("?") : senderName.trimmed().left(1).toUpper());
    row.insert(QStringLiteral("senderAvatarBg"), rgbHex(avBg));
    row.insert(QStringLiteral("senderAvatarFg"), contrastFgHex(avBg));
    row.insert(QStringLiteral("senderAvatarPath"), m_peerAvatarMap.value(senderIdHex));
    row.insert(QStringLiteral("hlcPhysicalMs"), static_cast<qulonglong>(m.hlc_physical_ms()));
    row.insert(QStringLiteral("hlcLogical"), static_cast<uint>(m.hlc_logical()));
    row.insert(QStringLiteral("replyToEventIdHex"), toHexFull(m.reply_to_event_id()));
    row.insert(QStringLiteral("replyToSender"), QString::fromStdString(m.reply_to_sender()));
    row.insert(QStringLiteral("replyToPreview"), QString::fromStdString(m.reply_to_preview()));
    const QString attMime = QString::fromStdString(m.attachment_mime());
    const QString attName = QString::fromStdString(m.attachment_filename());
    const QString attLower = attName.toLower();
    const bool isImg = (attMime.toLower().startsWith(QStringLiteral("image/"))
            && attMime.toLower() != QStringLiteral("image/svg+xml"))
        || attLower.endsWith(QStringLiteral(".png"))
        || attLower.endsWith(QStringLiteral(".jpg"))
        || attLower.endsWith(QStringLiteral(".jpeg"))
        || attLower.endsWith(QStringLiteral(".webp"))
        || attLower.endsWith(QStringLiteral(".gif"))
        || attLower.endsWith(QStringLiteral(".bmp"))
        || attLower.endsWith(QStringLiteral(".jxl"))
        || attLower.endsWith(QStringLiteral(".heic"))
        || attLower.endsWith(QStringLiteral(".heif"))
        || attLower.endsWith(QStringLiteral(".avif"));
    row.insert(QStringLiteral("isImage"), isImg);
    row.insert(QStringLiteral("attachmentFileIdHex"), toHexFull(m.attachment_file_id()));
    row.insert(QStringLiteral("attachmentFilename"), attName);
    row.insert(QStringLiteral("attachmentMime"), attMime);
    const quint64 attBytes = m.attachment_bytes();
    QString sizeLabel = attBytes >= 1024ULL * 1024ULL
        ? QStringLiteral("%1 MiB").arg(double(attBytes) / (1024.0 * 1024.0), 0, 'f', 1)
        : (attBytes >= 1024ULL
            ? QStringLiteral("%1 KiB").arg(double(attBytes) / 1024.0, 0, 'f', 1)
            : QStringLiteral("%1 B").arg(attBytes));
    row.insert(QStringLiteral("attachmentSize"), sizeLabel);
    row.insert(QStringLiteral("attachmentLocalPath"), QString::fromStdString(m.attachment_local_path()));
    row.insert(QStringLiteral("attachmentReady"), m.attachment_ready());

    // Multi-attachment album & file card projection (two-tier: thumb_path <=1024px in bubble, preview_path <=4096px in lightbox)
    QVariantList readyImages;
    QVariantList fileCards;
    auto pushAtt = [&](const QString& fidHex, const QString& fname, const QString& mime, quint64 bytes,
                       const QString& lpath, const QString& thumbPath, const QString& previewPath,
                       quint32 imgW, quint32 imgH, bool tooLarge, bool ready, bool isImgHint) {
        const bool isI = isImgHint || isImageFileNameOrMime(fname, mime);
        const QString sz = formatBytes(bytes);
        const QString safeThumb = !thumbPath.isEmpty() ? thumbPath : QString();
        const QString safePrev = !previewPath.isEmpty() ? previewPath : safeThumb;
        if (isI && ready && !tooLarge && !safeThumb.isEmpty() && QFileInfo::exists(safeThumb)) {
            QVariantMap im;
            im.insert(QStringLiteral("fileIdHex"), fidHex);
            im.insert(QStringLiteral("filename"), fname.isEmpty() ? QStringLiteral("image") : fname);
            im.insert(QStringLiteral("mime"), mime);
            im.insert(QStringLiteral("sizeLabel"), sz);
            im.insert(QStringLiteral("localPath"), lpath.isEmpty() ? safeThumb : lpath);
            im.insert(QStringLiteral("thumbPath"), safeThumb);
            im.insert(QStringLiteral("previewPath"), safePrev.isEmpty() ? safeThumb : safePrev);
            im.insert(QStringLiteral("imageWidth"), imgW);
            im.insert(QStringLiteral("imageHeight"), imgH);
            readyImages.append(im);
        } else {
            QVariantMap fc;
            fc.insert(QStringLiteral("fileIdHex"), fidHex);
            fc.insert(QStringLiteral("filename"), fname.isEmpty() ? QStringLiteral("attachment") : fname);
            fc.insert(QStringLiteral("mime"), mime.isEmpty() ? QStringLiteral("file") : mime);
            fc.insert(QStringLiteral("sizeLabel"), sz);
            fc.insert(QStringLiteral("localPath"), lpath);
            fc.insert(QStringLiteral("imageWidth"), imgW);
            fc.insert(QStringLiteral("imageHeight"), imgH);
            fc.insert(QStringLiteral("imageTooLarge"), tooLarge);
            fc.insert(QStringLiteral("isImage"), isI);
            fc.insert(QStringLiteral("ready"), ready);
            fileCards.append(fc);
        }
    };
    if (m.attachments_size() > 0) {
        for (const auto& a : m.attachments()) {
            pushAtt(
                toHexFull(a.file_id()),
                QString::fromStdString(a.filename()),
                QString::fromStdString(a.mime()),
                a.bytes(),
                QString::fromStdString(a.local_path()),
                QString::fromStdString(a.thumb_path()),
                QString::fromStdString(a.preview_path()),
                a.image_width(),
                a.image_height(),
                a.image_too_large(),
                a.ready(),
                a.is_image());
        }
    } else if (!m.attachment_file_id().empty() || !m.attachment_local_path().empty() || !m.attachment_filename().empty()) {
        const QString lp = QString::fromStdString(m.attachment_local_path());
        pushAtt(
            toHexFull(m.attachment_file_id()),
            attName,
            attMime,
            attBytes,
            lp,
            lp,
            lp,
            0,
            0,
            false,
            m.attachment_ready(),
            isImg);
    }

    QVariantList albumRows;
    const int totalImgs = readyImages.size();
    if (totalImgs > 0) {
        const int vis = std::min(totalImgs, 9);
        const int overflow = std::max(0, totalImgs - 9);
        struct RowSpec { int start; int cols; int h; };
        QList<RowSpec> specs;
        switch (vis) {
        case 1: specs = {{0, 1, 280}}; break;
        case 2: specs = {{0, 2, 200}}; break;
        case 3: specs = {{0, 1, 210}, {1, 2, 150}}; break;
        case 4: specs = {{0, 2, 160}, {2, 2, 160}}; break;
        case 5: specs = {{0, 2, 160}, {2, 3, 126}}; break;
        case 6: specs = {{0, 3, 134}, {3, 3, 134}}; break;
        case 7: specs = {{0, 2, 148}, {2, 2, 148}, {4, 3, 120}}; break;
        case 8: specs = {{0, 2, 148}, {2, 3, 120}, {5, 3, 120}}; break;
        default: specs = {{0, 3, 128}, {3, 3, 128}, {6, 3, 128}}; break;
        }
        for (const auto& sp : specs) {
            QVariantMap rm;
            rm.insert(QStringLiteral("rowHeight"), sp.h);
            QVariantList items;
            for (int c = 0; c < sp.cols; ++c) {
                const int idx = sp.start + c;
                QVariantMap cell = readyImages[idx].toMap();
                cell.insert(QStringLiteral("imgIdx"), idx);
                cell.insert(QStringLiteral("overflowText"),
                    (idx == 8 && overflow > 0) ? QStringLiteral("+%1").arg(overflow) : QString());
                items.append(cell);
            }
            rm.insert(QStringLiteral("items"), items);
            albumRows.append(rm);
        }
    }
    row.insert(QStringLiteral("readyImages"), readyImages);
    row.insert(QStringLiteral("albumRows"), albumRows);
    row.insert(QStringLiteral("fileCards"), fileCards);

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
