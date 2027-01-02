#include "forza_item.h"

#include <QDateTime>
#include <QPainter>
#include <QPainterPath>
#include <QVariantMap>
#include <algorithm>
#include <cmath>

namespace {
constexpr uint32_t FLAG_ABS_LOCK = 1u << 1;
constexpr uint32_t FLAG_WHEEL_SPIN = 1u << 2;
constexpr uint32_t FLAG_AIRBORNE = 1u << 3;

QString gearText(uint32_t gearRaw, bool raceOn) {
    if (!raceOn || gearRaw == 11) return QStringLiteral("N");
    if (gearRaw == 0) return QStringLiteral("R");
    return (gearRaw <= 10) ? QString::number(gearRaw) : QStringLiteral("-");
}

QString carClassStr(int32_t clsRaw, uint32_t gameId, int32_t pi) {
    switch (clsRaw) {
    case 0: return QStringLiteral("D");
    case 1: return QStringLiteral("C");
    case 2: return QStringLiteral("B");
    case 3: return QStringLiteral("A");
    case 4: return QStringLiteral("S1");
    case 5: return QStringLiteral("S2");
    case 6:
        if (gameId == 5) return QStringLiteral("R");
        if (gameId == 4 || gameId == 3) return QStringLiteral("X");
        return (pi > 0 && pi < 999) ? QStringLiteral("R") : QStringLiteral("X");
    case 7: return QStringLiteral("X");
    default: return QStringLiteral("-");
    }
}

QString formatLapTime(float s) {
    if (!(s > 0.001f) || !std::isfinite(s)) return QStringLiteral("--:--.---");
    const int mins = static_cast<int>(s) / 60;
    const float rem = s - static_cast<float>(mins * 60);
    return QStringLiteral("%1:%2").arg(mins, 2, 10, QLatin1Char('0')).arg(rem, 6, 'f', 3, QLatin1Char('0'));
}

QColor tireTempColor(float c) {
    if (c < 60.0f) return QColor(72, 143, 245);
    if (c < 85.0f) return QColor(46, 204, 158);
    if (c < 105.0f) return QColor(242, 173, 46);
    return QColor(242, 71, 82);
}

void drawCard(QPainter* p, double x, double y, double w, double h) {
    p->setPen(QPen(QColor(36, 51, 74), 1.0));
    p->setBrush(QColor(16, 22, 34));
    p->drawRoundedRect(QRectF(x, y, std::max(1.0, w), std::max(1.0, h)), 8, 8);
}

QFont pxFont(const QString& family, int pixelSize, QFont::Weight weight = QFont::Normal) {
    QFont f(family);
    f.setPixelSize(std::max(8, pixelSize));
    f.setWeight(weight);
    return f;
}
} // namespace

ForzaDashboardItem::ForzaDashboardItem(QQuickItem* parent)
    : QQuickPaintedItem(parent),
      m_trackA(WL_FORZA_TRACK_POINTS),
      m_trackB(WL_FORZA_TRACK_POINTS),
      m_trace(WL_FORZA_TRACE_POINTS),
      m_gTrail(WL_FORZA_G_TRAIL_POINTS) {
    setRenderTarget(QQuickPaintedItem::Image);
    setAntialiasing(true);
    m_rateTimer.start();
}

void ForzaDashboardItem::setShmPath(const QString& path) {
    if (m_shmPath == path) return;
    m_shmPath = path;
    m_lastGen = 0;
    if (!m_shmPath.isEmpty()) {
        m_reader.open(m_shmPath.toStdString());
    }
    onVsyncFrame();
    Q_EMIT stateChanged();
}

void ForzaDashboardItem::setDualPkMode(bool on) {
    if (m_dualPkMode == on) return;
    m_dualPkMode = on;
    update();
    Q_EMIT stateChanged();
}

void ForzaDashboardItem::setPanelMode(const QString& mode) {
    if (m_panelMode == mode) return;
    m_panelMode = mode;
    update();
    Q_EMIT stateChanged();
}

void ForzaDashboardItem::setLocale(const QString& loc) {
    if (m_locale == loc) return;
    m_locale = loc;
    update();
    Q_EMIT stateChanged();
}

QString ForzaDashboardItem::primaryDriverId() const {
    if (!m_hasPrimary) return QString();
    return QString::fromUtf8(m_primary.id_utf8, std::min<int>(m_primary.id_len, 64));
}

QString ForzaDashboardItem::secondaryDriverId() const {
    if (!m_hasSecondary) return QString();
    return QString::fromUtf8(m_secondary.id_utf8, std::min<int>(m_secondary.id_len, 64));
}

QVariantList ForzaDashboardItem::activeDrivers() {
    QVariantList out;
    if (!m_reader.isOpen() && !m_shmPath.isEmpty()) {
        m_reader.open(m_shmPath.toStdString());
    }
    if (!m_reader.isOpen()) return out;
    for (size_t i = 0; i < WL_FORZA_MAX_DRIVERS; ++i) {
        if (m_reader.readDriver(i, m_scratch) && m_scratch.active != 0) {
            const QString id = QString::fromUtf8(m_scratch.id_utf8, std::min<int>(m_scratch.id_len, 64));
            const QString name = QString::fromUtf8(m_scratch.name_utf8, std::min<int>(m_scratch.name_len, 64));
            if (!id.isEmpty()) {
                QVariantMap row;
                row.insert(QStringLiteral("id"), id);
                row.insert(QStringLiteral("name"), name);
                out.append(row);
            }
        }
    }
    return out;
}

void ForzaDashboardItem::resetRates() {
    m_vsyncCount = 0;
    m_drawCount = 0;
    m_vsyncHz = 0.0;
    m_drawHz = 0.0;
    m_rateTimer.restart();
    m_liveBadge = L("IDLE", "空闲");
    Q_EMIT stateChanged();
}

void ForzaDashboardItem::onVsyncFrame() {
    if (!m_reader.isOpen() && !m_shmPath.isEmpty()) {
        m_reader.open(m_shmPath.toStdString());
    }
    bool drew = false;
    if (m_reader.isOpen()) {
        uint64_t gen = m_reader.currentGeneration();
        bool autoResetJustFired = false;
        if (gen != m_lastGen || m_lastGen == 0) {
            m_lastGen = gen;
            m_hdr = m_reader.readHeader();
            if (m_hdr.auto_reset_seq != m_lastAutoResetSeq) {
                if (m_hdr.auto_reset_seq > 0) {
                    m_autoResetHintUntilMs = QDateTime::currentMSecsSinceEpoch() + 4000;
                    autoResetJustFired = true;
                }
                m_lastAutoResetSeq = m_hdr.auto_reset_seq;
            }
            m_hasPrimary = m_reader.readDriver(m_hdr.primary_idx, m_primary);
            m_hasSecondary = (m_hdr.secondary_idx != UINT32_MAX) && m_reader.readDriver(m_hdr.secondary_idx, m_secondary);
            if (m_hasPrimary) {
                m_trackALen = m_reader.readTrack(false, m_trackA.data(), m_trackA.size(), m_minXa, m_maxXa, m_minZa, m_maxZa, m_boundsAValid);
                m_traceLen = m_reader.readTrace(m_trace.data(), m_trace.size());
                m_gTrailLen = m_reader.readGTrail(m_gTrail.data(), m_gTrail.size());
                const QString carName = QString::fromUtf8(m_primary.car_name_utf8, std::min<int>(m_primary.car_name_len, 96));
                const QString cls = carClassStr(m_primary.curr.car_class_raw, m_primary.game_id, m_primary.curr.car_pi);
                m_carBadge = QStringLiteral("%1 %2 · %3").arg(cls).arg(m_primary.curr.car_pi)
                    .arg(carName.isEmpty() ? QStringLiteral("#%1").arg(m_primary.curr.car_ordinal) : carName);
            } else {
                m_trackALen = 0;
                m_traceLen = 0;
                m_gTrailLen = 0;
                m_carBadge = QStringLiteral("—");
            }
            if (m_hasSecondary) {
                m_trackBLen = m_reader.readTrack(true, m_trackB.data(), m_trackB.size(), m_minXb, m_maxXb, m_minZb, m_maxZb, m_boundsBValid);
            } else {
                m_trackBLen = 0;
            }
            drew = true;
            update();
        }
    }

    ++m_vsyncCount;
    if (drew) ++m_drawCount;
    const double elapsed = m_rateTimer.elapsed() / 1000.0;
    const qint64 nowMs = QDateTime::currentMSecsSinceEpoch();
    const bool hintActive = m_autoResetHintUntilMs > nowMs;
    if (!hintActive) m_autoResetHintUntilMs = 0;
    if (elapsed >= 0.5 || (drew && hintActive && !m_liveBadge.contains(L("Track auto-reset", "已自动重置轨迹")))) {
        if (elapsed >= 0.5) {
            const double vh = m_vsyncCount / elapsed;
            const double dh = m_drawCount / elapsed;
            m_vsyncHz = (m_vsyncHz < 0.1) ? vh : (m_vsyncHz * 0.35 + vh * 0.65);
            m_drawHz = (m_drawHz < 0.1) ? dh : (m_drawHz * 0.35 + dh * 0.65);
            m_vsyncCount = 0;
            m_drawCount = 0;
            m_rateTimer.restart();
        }
        if (m_hdr.isStreaming()) {
            const QString base = QStringLiteral("%1 | VSync %2 | Draw %3 | UDP %4 Hz")
                .arg(L("LIVE", "实时")).arg(qRound(m_vsyncHz)).arg(qRound(m_drawHz)).arg(qRound(m_hdr.udpHz()));
            m_liveBadge = hintActive
                ? QStringLiteral("%1 · %2").arg(base, L("Track auto-reset", "已自动重置轨迹"))
                : base;
        } else {
            m_liveBadge = L("IDLE", "空闲");
        }
        Q_EMIT stateChanged();
    }
}

void ForzaDashboardItem::paint(QPainter* p) {
    const double w = width();
    const double h = height();
    p->setRenderHint(QPainter::Antialiasing, true);
    p->fillRect(QRectF(0, 0, w, h), QColor(9, 12, 19));

    if (!m_hasPrimary) {
        drawCard(p, 16, 16, w - 32, h - 32);
        p->setPen(QColor(0, 217, 245));
        p->setFont(pxFont(QStringLiteral("sans-serif"), 18, QFont::Bold));
        p->drawText(QRectF(24, h * 0.5 - 32, w - 48, 28), Qt::AlignCenter,
            L("Forza Telemetry Idle (0% CPU)", "Forza 遥测空闲（0% CPU）"));
        p->setPen(QColor(143, 168, 199));
        p->setFont(pxFont(QStringLiteral("sans-serif"), 12));
        p->drawText(QRectF(24, h * 0.5 + 4, w - 48, 28), Qt::AlignCenter,
            L("Start UDP listener (5300/5555) or launch a 60/120/144/240 Hz Demo.",
              "启动 UDP 监听 (5300/5555) 或开启 60/120/144/240 Hz 演示以激活原生 VSync。"));
        return;
    }

    const double pad = 10.0;
    const double shiftH = 16.0;
    drawShiftBar(p, pad, pad, w - pad * 2, shiftH, m_primary.curr);
    const double stripY = pad + shiftH + 6.0;
    const double stripH = 26.0;
    drawSessionStrip(p, pad, stripY, w - pad * 2, stripH);

    const double topY = stripY + stripH + 8.0;
    const double bodyH = std::max(140.0, h - topY - pad);
    const double gap = 10.0;

    if (m_dualPkMode && m_hasSecondary) {
        const double bh = 52.0;
        drawCard(p, pad, topY, w - pad * 2, bh);
        const bool imp = m_hdr.use_imperial;
        const float sa = imp ? m_primary.curr.speed_mph : m_primary.curr.speed_kph;
        const float sb = imp ? m_secondary.curr.speed_mph : m_secondary.curr.speed_kph;
        const QString unit = imp ? QStringLiteral("mph") : QStringLiteral("km/h");
        const float diff = sa - sb;
        const float dx = m_primary.curr.pos_x - m_secondary.curr.pos_x;
        const float dz = m_primary.curr.pos_z - m_secondary.curr.pos_z;
        const float distM = std::sqrt(dx * dx + dz * dz);
        const double ratio = std::clamp<double>((diff / 60.0) * 0.5 + 0.5, 0.05, 0.95);
        const double usableW = std::max(60.0, w - pad * 2 - 24);
        const QString nameA = QString::fromUtf8(m_primary.name_utf8, std::min<int>(m_primary.name_len, 64));
        const QString nameB = QString::fromUtf8(m_secondary.name_utf8, std::min<int>(m_secondary.name_len, 64));

        p->setFont(pxFont(QStringLiteral("sans-serif"), 12, QFont::Bold));
        p->setPen(QColor(56, 158, 255));
        p->drawText(QRectF(pad + 12, topY + 6, usableW * 0.36, 20), Qt::AlignLeft | Qt::AlignVCenter,
            QStringLiteral("A: %1 (%2 %3)").arg(nameA).arg(qRound(sa)).arg(unit));
        p->setPen(QColor(255, 184, 36));
        p->drawText(QRectF(pad + 12 + usableW * 0.32, topY + 6, usableW * 0.36, 20), Qt::AlignCenter,
            QStringLiteral("%1: %2 m | Δ%3%4").arg(L("Gap", "间距")).arg(distM, 0, 'f', 1)
                .arg(diff >= 0 ? QStringLiteral("+") : QString()).arg(diff, 0, 'f', 1));
        p->setPen(QColor(255, 76, 92));
        p->drawText(QRectF(pad + 12 + usableW * 0.64, topY + 6, usableW * 0.36, 20), Qt::AlignRight | Qt::AlignVCenter,
            QStringLiteral("B: %1 (%2 %3)").arg(nameB).arg(qRound(sb)).arg(unit));
        p->fillRect(QRectF(pad + 12, topY + 32, usableW * ratio, 10), QColor(56, 158, 255));
        p->fillRect(QRectF(pad + 12 + usableW * ratio, topY + 32, usableW * (1.0 - ratio), 10), QColor(255, 76, 92));

        const double y2 = topY + bh + gap;
        const double ch = (bodyH - bh - gap * 2) * 0.52;
        const double hw = (w - pad * 2 - gap) * 0.5;
        drawGauge(p, pad, y2, hw, ch, m_primary, imp, QColor(56, 158, 255));
        drawGauge(p, pad + hw + gap, y2, hw, ch, m_secondary, imp, QColor(255, 76, 92));
        const double y3 = y2 + ch + gap;
        const double botH = bodyH - bh - ch - gap * 2;
        drawTrack(p, pad, y3, (w - pad * 2) * 0.52, botH, true);
        drawTrace(p, pad + (w - pad * 2) * 0.52 + gap, y3, (w - pad * 2) * 0.48 - gap, botH, imp);
        return;
    }

    const double r1h = bodyH * 0.57;
    const double r2h = bodyH - r1h - gap;
    const double r2y = topY + r1h + gap;
    const double c1w = (w - pad * 2) * 0.34;
    const double c2w = (w - pad * 2) * 0.34;
    const double c3w = (w - pad * 2) - c1w - c2w - gap * 2;

    drawGauge(p, pad, topY, c1w, r1h, m_primary, m_hdr.use_imperial, QColor(0, 217, 245));
    drawTiresAndDynamics(p, pad + c1w + gap, topY, c2w, r1h, m_primary, m_hdr.use_imperial);
    const double rt = r1h * 0.58;
    drawGMeter(p, pad + c1w + c2w + gap * 2, topY, c3w, rt, m_primary.curr, m_primary.peak_g);
    drawPedalsAndSteer(p, pad + c1w + c2w + gap * 2, topY + rt + gap * 0.6, c3w, r1h - rt - gap * 0.6, m_primary.curr);

    if (m_panelMode == QStringLiteral("map")) {
        drawTrack(p, pad, r2y, w - pad * 2, r2h, false);
    } else if (m_panelMode == QStringLiteral("chart")) {
        drawTrace(p, pad, r2y, w - pad * 2, r2h, m_hdr.use_imperial);
    } else if (m_panelMode == QStringLiteral("pro")) {
        const double lw = (w - pad * 2) * 0.44;
        drawAttitude(p, pad, r2y, lw, r2h, m_primary.curr);
        drawProLab(p, pad + lw + gap, r2y, (w - pad * 2) - lw - gap, r2h, m_primary);
    } else {
        const double mw = (w - pad * 2) * 0.36;
        const double tw = (w - pad * 2) * 0.42;
        const double aw = (w - pad * 2) - mw - tw - gap * 2;
        drawTrack(p, pad, r2y, mw, r2h, false);
        drawTrace(p, pad + mw + gap, r2y, tw, r2h, m_hdr.use_imperial);
        drawAttitude(p, pad + mw + tw + gap * 2, r2y, aw, r2h, m_primary.curr);
    }
}

void ForzaDashboardItem::drawShiftBar(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    const float rpmNorm = (f.max_rpm > 1.0f) ? std::clamp(f.rpm / f.max_rpm, 0.0f, 1.05f) : 0.0f;
    const double gap = 4.0;
    const double cw = std::max(2.0, (w - gap * 23.0) / 24.0);
    for (int i = 0; i < 24; ++i) {
        const float frac = (i + 0.5f) / 24.0f;
        QColor col(28, 36, 51);
        if (rpmNorm >= frac && (f.flags & WL_FORZA_FLAG_RACE_ON)) {
            if (frac < 0.65f) col = QColor(36, 230, 133);
            else if (frac < 0.86f) col = QColor(255, 184, 36);
            else col = QColor(255, 66, 77);
        }
        p->fillRect(QRectF(x + i * (cw + gap), y, cw, h), col);
    }
}

void ForzaDashboardItem::drawSessionStrip(QPainter* p, double x, double y, double w, double h) {
    drawCard(p, x, y, w, h);
    const auto& f = m_primary.curr;
    const bool raceOn = (f.flags & WL_FORZA_FLAG_RACE_ON) != 0;
    const bool isDemo = (m_hdr.active_flags & WL_FORZA_ACTIVE_DEMO) != 0;
    const QString stText = isDemo ? L("DEMO", "演示") : (raceOn ? L("LIVE", "实时") : L("PAUSED", "已暂停"));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11, QFont::Bold));
    p->setPen(raceOn ? QColor(36, 230, 133) : QColor(255, 184, 36));
    p->drawText(QRectF(x + 10, y, 90, h), Qt::AlignLeft | Qt::AlignVCenter, QStringLiteral("● %1").arg(stText));

    p->setPen(QColor(235, 244, 255));
    p->setFont(pxFont(QStringLiteral("monospace"), 11));
    const QString mid = QStringLiteral("%1:%2  |  %3:%4  |  %5:%6%  |  %7:%8 km  |  %9:%10  |  %11:%12")
        .arg(L("POS", "排名")).arg(f.race_position)
        .arg(L("LAP", "圈数")).arg(f.lap_number)
        .arg(L("Fuel", "油量")).arg(qRound(f.fuel * 100.0f))
        .arg(L("DIST", "里程")).arg(f.distance_m / 1000.0f, 0, 'f', 2)
        .arg(L("Cur", "当前")).arg(formatLapTime(f.current_lap_s))
        .arg(L("Best", "最佳")).arg(formatLapTime(f.best_lap_s));
    p->drawText(QRectF(x + 95, y, std::max(20.0, w - 210), h), Qt::AlignCenter, mid);

    QStringList alerts;
    if (f.flags & FLAG_ABS_LOCK) alerts << QStringLiteral("ABS");
    if (f.flags & FLAG_WHEEL_SPIN) alerts << QStringLiteral("SPIN");
    if (f.flags & FLAG_AIRBORNE) alerts << QStringLiteral("AIR");
    if (m_primary.impact_active != 0) alerts << QStringLiteral("HIT");
    if (!alerts.isEmpty()) {
        p->setPen(QColor(255, 76, 92));
        p->setFont(pxFont(QStringLiteral("sans-serif"), 11, QFont::Bold));
        p->drawText(QRectF(x + w - 120, y, 110, h), Qt::AlignRight | Qt::AlignVCenter, alerts.join(QLatin1Char(' ')));
    }
}

void ForzaDashboardItem::drawGauge(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial, const QColor& accent) {
    drawCard(p, x, y, w, h);
    const auto& f = slot.curr;
    const double cx = x + w * 0.5;
    const double cy = y + h * 0.48;
    const double r = std::clamp(std::min(w, h) * 0.34, 28.0, 120.0);
    const float rpmNorm = (f.max_rpm > 1.0f) ? std::clamp(f.rpm / f.max_rpm, 0.0f, 1.0f) : 0.0f;
    const QRectF arcRect(cx - r, cy - r, r * 2, r * 2);
    const double arcW = std::clamp(r * 0.12, 5.0, 10.0);

    p->setPen(QPen(QColor(36, 46, 64), arcW, Qt::SolidLine, Qt::RoundCap));
    p->drawArc(arcRect, 210 * 16, -240 * 16);
    QColor arcCol = (rpmNorm > 0.88f) ? QColor(255, 76, 92) : (rpmNorm > 0.72f ? QColor(255, 184, 36) : accent);
    p->setPen(QPen(arcCol, arcW, Qt::SolidLine, Qt::RoundCap));
    p->drawArc(arcRect, 210 * 16, static_cast<int>(-240 * 16 * rpmNorm));

    const float spd = imperial ? f.speed_mph : f.speed_kph;
    const float topSpd = imperial ? slot.top_speed_kph * 0.621371f : slot.top_speed_kph;
    const QString driverName = QString::fromUtf8(slot.name_utf8, std::min<int>(slot.name_len, 64));
    const QString cls = carClassStr(f.car_class_raw, slot.game_id, f.car_pi);

    const int spdPx = std::clamp(static_cast<int>(r * 0.46), 18, 40);
    const int unitPx = std::clamp(static_cast<int>(r * 0.16), 10, 13);
    const int gearPx = std::clamp(static_cast<int>(r * 0.30), 14, 26);

    p->setPen(QColor(225, 238, 250));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11, QFont::Bold));
    p->drawText(QRectF(x + 10, y + 6, w * 0.62, 18), Qt::AlignLeft | Qt::AlignVCenter, driverName);
    p->setPen(QColor(0, 217, 245));
    p->drawText(QRectF(x + w * 0.62, y + 6, w * 0.38 - 10, 18), Qt::AlignRight | Qt::AlignVCenter, QStringLiteral("%1 %2").arg(cls).arg(f.car_pi));

    p->setPen(QColor(242, 250, 255));
    p->setFont(pxFont(QStringLiteral("monospace"), spdPx, QFont::Bold));
    p->drawText(QRectF(x, cy - spdPx * 0.85, w, spdPx * 1.25), Qt::AlignCenter, QString::number(qRound(spd)));
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), unitPx));
    p->drawText(QRectF(x, cy + spdPx * 0.35, w, unitPx + 6), Qt::AlignCenter, imperial ? QStringLiteral("mph") : QStringLiteral("km/h"));
    p->setPen(accent);
    p->setFont(pxFont(QStringLiteral("monospace"), gearPx, QFont::Bold));
    p->drawText(QRectF(x, cy + spdPx * 0.35 + unitPx + 6, w, gearPx + 8), Qt::AlignCenter, gearText(f.gear_raw, (f.flags & WL_FORZA_FLAG_RACE_ON) != 0));

    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("monospace"), 10));
    p->drawText(QRectF(x + 10, y + h - 22, w * 0.55, 18), Qt::AlignLeft | Qt::AlignVCenter,
        QStringLiteral("RPM %1/%2").arg(qRound(f.rpm)).arg(qRound(f.max_rpm)));
    p->setPen(QColor(255, 184, 36));
    p->drawText(QRectF(x + w * 0.55, y + h - 22, w * 0.45 - 10, 18), Qt::AlignRight | Qt::AlignVCenter,
        QStringLiteral("%1 %2").arg(L("Top", "极速")).arg(qRound(topSpd)));
}

void ForzaDashboardItem::drawTiresAndDynamics(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial) {
    drawCard(p, x, y, w, h);
    const auto& f = slot.curr;
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 10, y + 6, w - 20, 16), Qt::AlignLeft | Qt::AlignVCenter, L("Tires & Dynamics", "轮胎与动态"));

    const QString labels[4] = {L("FL", "左前"), L("FR", "右前"), L("RL", "左后"), L("RR", "右后")};
    const double tw = std::max(32.0, (w - 28) * 0.5);
    const double th = std::max(34.0, (h - 104) * 0.5);
    const int titlePx = std::clamp(static_cast<int>(th * 0.24), 10, 13);
    const int subPx = std::clamp(static_cast<int>(th * 0.19), 9, 11);
    for (int i = 0; i < 4; ++i) {
        const double tx = x + 10 + (i % 2) * (tw + 8);
        const double ty = y + 26 + (i / 2) * (th + 6);
        QColor tc = tireTempColor(f.tire_temp_c[i]);
        QColor bg = tc; bg.setAlpha(48);
        p->setPen(QPen(tc, 1.2));
        p->setBrush(bg);
        p->drawRoundedRect(QRectF(tx, ty, tw, th), 6, 6);
        p->setPen(QColor(242, 250, 255));
        p->setFont(pxFont(QStringLiteral("monospace"), titlePx, QFont::Bold));
        p->drawText(QRectF(tx + 6, ty + 3, tw - 16, titlePx + 6), Qt::AlignLeft, QStringLiteral("%1 %2°C").arg(labels[i]).arg(qRound(f.tire_temp_c[i])));
        p->setPen(QColor(168, 190, 218));
        p->setFont(pxFont(QStringLiteral("monospace"), subPx));
        p->drawText(QRectF(tx + 6, ty + titlePx + 8, tw - 16, subPx + 6), Qt::AlignLeft,
            QStringLiteral("%1 %2 · %3 %4%").arg(L("Slip", "滑移")).arg(f.tire_slip[i], 0, 'f', 2)
                .arg(L("W", "磨")).arg(qRound(std::clamp(f.tire_wear[i], 0.0f, 1.0f) * 100.0f)));
        const double sh = std::max(4.0, th - 8) * std::clamp(f.tire_susp[i], 0.0f, 1.0f);
        p->fillRect(QRectF(tx + tw - 8, ty + th - 4 - sh, 4, sh), tc);
    }

    const double infoY = y + h - 62;
    p->setPen(QColor(0, 217, 245));
    p->setFont(pxFont(QStringLiteral("monospace"), 10));
    p->drawText(QRectF(x + 10, infoY, w - 20, 16), Qt::AlignLeft,
        QStringLiteral("%1 HP | %2 Nm | %3 bar").arg(qRound(f.power_hp)).arg(qRound(f.torque_nm)).arg(f.boost_bar, 0, 'f', 2));

    const QString accelLbl = imperial ? QStringLiteral("0-60") : QStringLiteral("0-100");
    const QString accelVal = (slot.accel_result_s > 0.01f) ? QStringLiteral("%1s").arg(slot.accel_result_s, 0, 'f', 2)
        : (slot.accel_phase != 0 ? L("RUN…", "计时…") : L("READY", "就绪"));
    p->setPen(QColor(232, 240, 250));
    p->drawText(QRectF(x + 10, infoY + 18, w - 20, 16), Qt::AlignLeft,
        QStringLiteral("%1: %2 | %3: %4°/%5°").arg(accelLbl, accelVal, L("Drift", "漂移"))
            .arg(std::abs(f.drift_deg), 0, 'f', 1).arg(slot.peak_drift_deg, 0, 'f', 1));
    p->setPen(QColor(255, 184, 36));
    p->drawText(QRectF(x + 10, infoY + 36, w - 20, 16), Qt::AlignLeft,
        QStringLiteral("%1: %2s / %3s").arg(L("Air", "腾空")).arg(slot.air_current_s, 0, 'f', 2).arg(slot.air_best_s, 0, 'f', 2));
}

void ForzaDashboardItem::drawGMeter(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f, float peakG) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 8, y + 4, w * 0.55, 16), Qt::AlignLeft, L("G-Force", "G值雷达"));
    p->setPen(QColor(255, 184, 36));
    p->drawText(QRectF(x + w * 0.5, y + 4, w * 0.5 - 8, 16), Qt::AlignRight, QStringLiteral("%1 %2G").arg(L("Peak", "峰值")).arg(peakG, 0, 'f', 2));

    const double cx = x + w * 0.5;
    const double cy = y + h * 0.56;
    const double r = std::max(18.0, std::min(w, h) * 0.34);
    p->setPen(QPen(QColor(46, 64, 92), 1.0));
    p->setBrush(Qt::NoBrush);
    p->drawEllipse(QPointF(cx, cy), r, r);
    p->drawEllipse(QPointF(cx, cy), r * 0.5, r * 0.5);
    p->drawLine(QPointF(cx - r, cy), QPointF(cx + r, cy));
    p->drawLine(QPointF(cx, cy - r), QPointF(cx, cy + r));

    for (size_t i = 0; i < m_gTrailLen; ++i) {
        QColor tc(0, 217, 245, static_cast<int>(180.0 * (i + 1) / std::max<size_t>(1, m_gTrailLen)));
        p->setBrush(tc);
        p->setPen(Qt::NoPen);
        const double px = cx + std::clamp(m_gTrail[i].g_lat / 2.5f, -1.0f, 1.0f) * r;
        const double py = cy - std::clamp(m_gTrail[i].g_long / 2.5f, -1.0f, 1.0f) * r;
        p->drawEllipse(QPointF(px, py), 2.2, 2.2);
    }
    p->setBrush(QColor(255, 184, 36));
    const double dx = cx + std::clamp(f.g_lat / 2.5f, -1.0f, 1.0f) * r;
    const double dy = cy - std::clamp(f.g_long / 2.5f, -1.0f, 1.0f) * r;
    p->drawEllipse(QPointF(dx, dy), 5, 5);
}

void ForzaDashboardItem::drawPedalsAndSteer(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 10));
    p->drawText(QRectF(x + 8, y + 4, w - 16, 14), Qt::AlignLeft, L("Steer & Pedals", "转向与踏板"));

    const double steerY = y + 20.0;
    const double steerW = std::max(20.0, w - 20.0);
    p->fillRect(QRectF(x + 10, steerY, steerW, 6.0), QColor(26, 36, 51));
    const double midX = x + 10 + steerW * 0.5;
    const double sw = std::clamp(f.steer, -1.0f, 1.0f) * (steerW * 0.5);
    p->fillRect(QRectF(sw >= 0 ? midX : midX + sw, steerY, std::abs(sw), 6.0), QColor(0, 217, 245));

    const float vals[4] = {f.throttle, f.brake, f.clutch, f.handbrake};
    const QString lbls[4] = {L("THR", "油"), L("BRK", "刹"), L("CLU", "离"), L("HBK", "手")};
    const QColor cols[4] = {QColor(36, 230, 133), QColor(255, 76, 92), QColor(255, 184, 36), QColor(0, 217, 245)};
    const double bw = std::max(12.0, (w - 38.0) / 4.0);
    const double topBarY = steerY + 11.0;
    const double bh = std::max(12.0, h - 50.0);
    for (int i = 0; i < 4; ++i) {
        const double bx = x + 10 + i * (bw + 6);
        p->fillRect(QRectF(bx, topBarY, bw, bh), QColor(26, 36, 51));
        const double fh = bh * std::clamp(vals[i], 0.0f, 1.0f);
        p->fillRect(QRectF(bx, topBarY + bh - fh, bw, fh), cols[i]);
        p->setPen(QColor(143, 168, 199));
        p->setFont(pxFont(QStringLiteral("sans-serif"), 10));
        p->drawText(QRectF(bx, y + h - 17, bw, 15), Qt::AlignCenter, lbls[i]);
    }
}

void ForzaDashboardItem::drawTrack(QPainter* p, double x, double y, double w, double h, bool dual) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 10, y + 5, w - 20, 16), Qt::AlignLeft, L("Track Map", "赛道轨迹"));
    if (!m_boundsAValid || m_trackALen < 2) return;
    float minX = m_minXa, maxX = m_maxXa, minZ = m_minZa, maxZ = m_maxZa;
    if (dual && m_boundsBValid) {
        minX = std::min(minX, m_minXb); maxX = std::max(maxX, m_maxXb);
        minZ = std::min(minZ, m_minZb); maxZ = std::max(maxZ, m_maxZb);
    }
    const double sx = std::max<double>(10.0, maxX - minX);
    const double sz = std::max<double>(10.0, maxZ - minZ);
    const double sc = std::min((w - 28) / sx, (h - 32) / sz);
    auto mapPt = [&](float px, float pz) {
        return QPointF(x + w * 0.5 + (px - (minX + maxX) * 0.5) * sc,
                       y + 18 + (h - 24) * 0.5 + (pz - (minZ + maxZ) * 0.5) * sc);
    };
    QPainterPath pathA;
    for (size_t i = 0; i < m_trackALen; ++i) {
        QPointF pt = mapPt(m_trackA[i].x, m_trackA[i].z);
        if (i == 0) pathA.moveTo(pt); else pathA.lineTo(pt);
    }
    p->setPen(QPen(dual ? QColor(56, 158, 255) : QColor(0, 217, 245), 2.0));
    p->setBrush(Qt::NoBrush);
    p->drawPath(pathA);
    p->setBrush(dual ? QColor(56, 158, 255) : QColor(36, 230, 133));
    p->drawEllipse(mapPt(m_primary.curr.pos_x, m_primary.curr.pos_z), 4.5, 4.5);

    if (dual && m_hasSecondary && m_trackBLen >= 2) {
        QPainterPath pathB;
        for (size_t i = 0; i < m_trackBLen; ++i) {
            QPointF pt = mapPt(m_trackB[i].x, m_trackB[i].z);
            if (i == 0) pathB.moveTo(pt); else pathB.lineTo(pt);
        }
        p->setPen(QPen(QColor(255, 76, 92), 2.0));
        p->setBrush(Qt::NoBrush);
        p->drawPath(pathB);
        p->setBrush(QColor(255, 76, 92));
        p->drawEllipse(mapPt(m_secondary.curr.pos_x, m_secondary.curr.pos_z), 4.5, 4.5);
    }
}

void ForzaDashboardItem::drawTrace(QPainter* p, double x, double y, double w, double h, bool imperial) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 10, y + 5, w - 20, 16), Qt::AlignLeft, L("Speed / RPM / Throttle Trace", "速度 / 转速 / 油门曲线"));
    if (m_traceLen < 2) return;
    const double gx = x + 10, gy = y + 24, gw = std::max(10.0, w - 20), gh = std::max(10.0, h - 32);
    float peakSpd = imperial ? 180.0f : 280.0f;
    for (size_t i = 0; i < m_traceLen; ++i) {
        const float sv = imperial ? m_trace[i].speed_kph * 0.621371f : m_trace[i].speed_kph;
        if (sv > peakSpd) peakSpd = sv;
    }
    const float maxSpd = std::max(100.0f, peakSpd * 1.1f);
    QPainterPath spPath, rpmPath, thrPath;
    for (size_t i = 0; i < m_traceLen; ++i) {
        const double px = gx + gw * (static_cast<double>(i) / (m_traceLen - 1));
        const float sv = imperial ? m_trace[i].speed_kph * 0.621371f : m_trace[i].speed_kph;
        const double sy = gy + gh * (1.0 - std::clamp(sv / maxSpd, 0.0f, 1.0f));
        const double ry = gy + gh * (1.0 - std::clamp(m_trace[i].rpm_norm, 0.0f, 1.0f));
        const double ty = gy + gh * (1.0 - std::clamp(m_trace[i].throttle, 0.0f, 1.0f));
        if (i == 0) {
            spPath.moveTo(px, sy);
            rpmPath.moveTo(px, ry);
            thrPath.moveTo(px, ty);
        } else {
            spPath.lineTo(px, sy);
            rpmPath.lineTo(px, ry);
            thrPath.lineTo(px, ty);
        }
    }
    p->setPen(QPen(QColor(36, 230, 133, 130), 1.2));
    p->setBrush(Qt::NoBrush);
    p->drawPath(thrPath);
    p->setPen(QPen(QColor(255, 184, 36, 175), 1.5));
    p->drawPath(rpmPath);
    p->setPen(QPen(QColor(0, 217, 245), 2.0));
    p->drawPath(spPath);
}

void ForzaDashboardItem::drawAttitude(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 10, y + 5, w - 20, 16), Qt::AlignLeft, L("Attitude", "车身姿态"));
    const double cx = x + w * 0.5;
    const double cy = y + h * 0.54;
    const double r = std::max(18.0, std::min(w, h) * 0.30);
    p->setPen(QPen(QColor(46, 64, 92), 1.2));
    p->setBrush(Qt::NoBrush);
    p->drawEllipse(QPointF(cx, cy), r, r);
    const double roll = f.roll_deg * 3.14159265 / 180.0;
    const double po = std::clamp(f.pitch_deg / 30.0f, -1.0f, 1.0f) * r * 0.6;
    p->setPen(QPen(QColor(0, 217, 245), 2.2));
    p->drawLine(QPointF(cx - std::cos(roll) * r * 0.9, cy + po - std::sin(roll) * r * 0.9),
                QPointF(cx + std::cos(roll) * r * 0.9, cy + po + std::sin(roll) * r * 0.9));
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("monospace"), 10));
    p->drawText(QRectF(x + 6, y + h - 18, w - 12, 16), Qt::AlignCenter,
        QStringLiteral("%1: %2° / %3°").arg(L("P/R", "俯/倾")).arg(f.pitch_deg, 0, 'f', 1).arg(f.roll_deg, 0, 'f', 1));
}

void ForzaDashboardItem::drawProLab(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(0, 217, 245));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11, QFont::Bold));
    p->drawText(QRectF(x + 10, y + 6, w - 20, 16), Qt::AlignLeft, L("Pro Chassis & Attitude Lab", "车身姿态与底盘分析"));
    const auto& f = slot.curr;
    const float oversteer = (f.tire_slip[2] + f.tire_slip[3]) * 0.5f - (f.tire_slip[0] + f.tire_slip[1]) * 0.5f;
    const QPair<QString, QString> rows[5] = {
        {L("Pitch / Roll", "俯仰 / 侧倾"), QStringLiteral("%1° / %2°").arg(f.pitch_deg, 0, 'f', 1).arg(f.roll_deg, 0, 'f', 1)},
        {L("Yaw Heading", "航向角"), QStringLiteral("%1°").arg(f.yaw_deg, 0, 'f', 1)},
        {L("Oversteer Bal", "转向特性"), QStringLiteral("%1").arg(oversteer, 0, 'f', 2)},
        {L("Vert G", "垂向 G"), QStringLiteral("%1 G").arg(f.g_vert, 0, 'f', 2)},
        {L("Altitude Y", "海拔 Y"), QStringLiteral("%1 m").arg(f.pos_y, 0, 'f', 1)},
    };
    const double step = std::max(16.0, (h - 32.0) / 5.0);
    p->setFont(pxFont(QStringLiteral("monospace"), 11));
    for (int i = 0; i < 5; ++i) {
        const double ry = y + 26 + i * step;
        p->setPen(QColor(143, 168, 199));
        p->drawText(QRectF(x + 12, ry, w * 0.55, 18), Qt::AlignLeft | Qt::AlignVCenter, rows[i].first);
        p->setPen(QColor(240, 248, 255));
        p->drawText(QRectF(x + w * 0.5, ry, w * 0.5 - 12, 18), Qt::AlignRight | Qt::AlignVCenter, rows[i].second);
    }
}
