#include "forza_item.h"

#include <QPainter>
#include <QPainterPath>
#include <algorithm>
#include <cmath>

namespace {
QString gearText(uint32_t gearRaw, bool raceOn) {
    if (!raceOn || gearRaw == 11) return QStringLiteral("N");
    if (gearRaw == 0) return QStringLiteral("R");
    return (gearRaw <= 10) ? QString::number(gearRaw) : QStringLiteral("-");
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
    // Use Qt6's HiDPI-native Image backing store (FramebufferObject breaks fractional Wayland scaling).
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

void ForzaDashboardItem::resetRates() {
    m_vsyncCount = 0;
    m_drawCount = 0;
    m_vsyncHz = 0.0;
    m_drawHz = 0.0;
    m_rateTimer.restart();
    m_liveBadge = QStringLiteral("IDLE");
    Q_EMIT stateChanged();
}

void ForzaDashboardItem::onVsyncFrame() {
    if (!m_reader.isOpen() && !m_shmPath.isEmpty()) {
        m_reader.open(m_shmPath.toStdString());
    }
    bool drew = false;
    if (m_reader.isOpen()) {
        uint64_t gen = m_reader.currentGeneration();
        if (gen != m_lastGen || m_lastGen == 0) {
            m_lastGen = gen;
            m_hdr = m_reader.readHeader();
            m_hasPrimary = m_reader.readDriver(m_hdr.primary_idx, m_primary);
            m_hasSecondary = (m_hdr.secondary_idx != UINT32_MAX) && m_reader.readDriver(m_hdr.secondary_idx, m_secondary);
            if (m_hasPrimary) {
                m_trackALen = m_reader.readTrack(false, m_trackA.data(), m_trackA.size(), m_minXa, m_maxXa, m_minZa, m_maxZa, m_boundsAValid);
                m_traceLen = m_reader.readTrace(m_trace.data(), m_trace.size());
                m_gTrailLen = m_reader.readGTrail(m_gTrail.data(), m_gTrail.size());
                const QString carName = QString::fromUtf8(m_primary.car_name_utf8, std::min<int>(m_primary.car_name_len, 96));
                m_carBadge = QStringLiteral("PI %1 · %2").arg(m_primary.curr.car_pi).arg(carName.isEmpty() ? QString::number(m_primary.curr.car_ordinal) : carName);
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
    if (elapsed >= 0.5) {
        const double vh = m_vsyncCount / elapsed;
        const double dh = m_drawCount / elapsed;
        m_vsyncHz = (m_vsyncHz < 0.1) ? vh : (m_vsyncHz * 0.35 + vh * 0.65);
        m_drawHz = (m_drawHz < 0.1) ? dh : (m_drawHz * 0.35 + dh * 0.65);
        m_vsyncCount = 0;
        m_drawCount = 0;
        m_rateTimer.restart();
        if (m_hdr.isStreaming()) {
            m_liveBadge = QStringLiteral("LIVE | VSync %1 | Draw %2 | UDP %3 Hz")
                .arg(qRound(m_vsyncHz)).arg(qRound(m_drawHz)).arg(qRound(m_hdr.udpHz()));
        } else {
            m_liveBadge = QStringLiteral("IDLE");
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
        p->drawText(QRectF(0, 0, w, h), Qt::AlignCenter, QStringLiteral("Forza Telemetry Idle (0% CPU)"));
        return;
    }

    const double pad = 10.0;
    const double shiftH = 18.0;
    drawShiftBar(p, pad, pad, w - pad * 2, shiftH, m_primary.curr);
    const double topY = pad + shiftH + 10.0;
    const double bodyH = std::max(140.0, h - topY - pad);
    const double gap = 10.0;

    if (m_dualPkMode && m_hasSecondary) {
        const double bh = 48.0;
        drawCard(p, pad, topY, w - pad * 2, bh);
        const bool imp = m_hdr.use_imperial;
        const float sa = imp ? m_primary.curr.speed_mph : m_primary.curr.speed_kph;
        const float sb = imp ? m_secondary.curr.speed_mph : m_secondary.curr.speed_kph;
        const float diff = sa - sb;
        const double ratio = std::clamp<double>((diff / 60.0) * 0.5 + 0.5, 0.05, 0.95);
        p->setFont(pxFont(QStringLiteral("sans-serif"), 13, QFont::Bold));
        p->setPen(QColor(56, 158, 255));
        p->drawText(QRectF(pad + 12, topY + 6, 260, 20), Qt::AlignLeft, QStringLiteral("A: %1 (%2)").arg(QString::fromUtf8(m_primary.name_utf8, m_primary.name_len)).arg(qRound(sa)));
        p->setPen(QColor(255, 76, 92));
        p->drawText(QRectF(w - pad - 272, topY + 6, 260, 20), Qt::AlignRight, QStringLiteral("B: %1 (%2)").arg(QString::fromUtf8(m_secondary.name_utf8, m_secondary.name_len)).arg(qRound(sb)));
        const double bw = w - pad * 2 - 24;
        p->fillRect(QRectF(pad + 12, topY + 30, bw * ratio, 10), QColor(56, 158, 255));
        p->fillRect(QRectF(pad + 12 + bw * ratio, topY + 30, bw * (1.0 - ratio), 10), QColor(255, 76, 92));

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

    const double r1h = bodyH * 0.58;
    const double r2h = bodyH - r1h - gap;
    const double r2y = topY + r1h + gap;
    const double c1w = (w - pad * 2) * 0.34;
    const double c2w = (w - pad * 2) * 0.33;
    const double c3w = (w - pad * 2) - c1w - c2w - gap * 2;

    drawGauge(p, pad, topY, c1w, r1h, m_primary, m_hdr.use_imperial, QColor(0, 217, 245));
    drawTires(p, pad + c1w + gap, topY, c2w, r1h, m_primary.curr);
    const double rt = r1h * 0.62;
    drawGMeter(p, pad + c1w + c2w + gap * 2, topY, c3w, rt, m_primary.curr, m_primary.peak_g);
    drawPedals(p, pad + c1w + c2w + gap * 2, topY + rt + gap * 0.6, c3w, r1h - rt - gap * 0.6, m_primary.curr);

    const double mw = (w - pad * 2) * 0.36;
    const double tw = (w - pad * 2) * 0.42;
    const double aw = (w - pad * 2) - mw - tw - gap * 2;
    drawTrack(p, pad, r2y, mw, r2h, false);
    drawTrace(p, pad + mw + gap, r2y, tw, r2h, m_hdr.use_imperial);
    drawAttitude(p, pad + mw + tw + gap * 2, r2y, aw, r2h, m_primary.curr);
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

void ForzaDashboardItem::drawGauge(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial, const QColor& accent) {
    drawCard(p, x, y, w, h);
    const auto& f = slot.curr;
    const double cx = x + w * 0.5;
    const double cy = y + h * 0.47;
    const double r = std::clamp(std::min(w, h) * 0.34, 28.0, 120.0);
    const float rpmNorm = (f.max_rpm > 1.0f) ? std::clamp(f.rpm / f.max_rpm, 0.0f, 1.0f) : 0.0f;
    const QRectF arcRect(cx - r, cy - r, r * 2, r * 2);
    const double arcW = std::clamp(r * 0.12, 5.0, 11.0);

    p->setPen(QPen(QColor(36, 46, 64), arcW, Qt::SolidLine, Qt::RoundCap));
    p->drawArc(arcRect, 210 * 16, -240 * 16);
    QColor arcCol = (rpmNorm > 0.88f) ? QColor(255, 76, 92) : (rpmNorm > 0.72f ? QColor(255, 184, 36) : accent);
    p->setPen(QPen(arcCol, arcW, Qt::SolidLine, Qt::RoundCap));
    p->drawArc(arcRect, 210 * 16, static_cast<int>(-240 * 16 * rpmNorm));

    const float spd = imperial ? f.speed_mph : f.speed_kph;
    const int spdPx = std::clamp(static_cast<int>(r * 0.46), 18, 42);
    const int unitPx = std::clamp(static_cast<int>(r * 0.16), 10, 14);
    const int gearPx = std::clamp(static_cast<int>(r * 0.32), 14, 28);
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
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 10, y + h - 22, w - 20, 18), Qt::AlignLeft, QStringLiteral("RPM %1/%2").arg(qRound(f.rpm)).arg(qRound(f.max_rpm)));
}

void ForzaDashboardItem::drawTires(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    drawCard(p, x, y, w, h);
    const char* labels[4] = {"FL", "FR", "RL", "RR"};
    const double tw = (w - 30) * 0.5;
    const double th = std::max(36.0, (h - 60) * 0.5);
    const int titlePx = std::clamp(static_cast<int>(th * 0.24), 10, 14);
    const int subPx = std::clamp(static_cast<int>(th * 0.20), 9, 12);
    for (int i = 0; i < 4; ++i) {
        const double tx = x + 10 + (i % 2) * (tw + 10);
        const double ty = y + 12 + (i / 2) * (th + 8);
        QColor tc = tireTempColor(f.tire_temp_c[i]);
        QColor bg = tc; bg.setAlpha(48);
        p->setPen(QPen(tc, 1.2));
        p->setBrush(bg);
        p->drawRoundedRect(QRectF(tx, ty, tw, th), 6, 6);
        p->setPen(QColor(242, 250, 255));
        p->setFont(pxFont(QStringLiteral("monospace"), titlePx, QFont::Bold));
        p->drawText(QRectF(tx + 6, ty + 4, tw - 16, titlePx + 6), Qt::AlignLeft, QStringLiteral("%1 %2°C").arg(labels[i]).arg(qRound(f.tire_temp_c[i])));
        p->setPen(QColor(168, 190, 218));
        p->setFont(pxFont(QStringLiteral("monospace"), subPx));
        p->drawText(QRectF(tx + 6, ty + titlePx + 10, tw - 16, subPx + 6), Qt::AlignLeft, QStringLiteral("Slip %1").arg(f.tire_slip[i], 0, 'f', 2));
        const double sh = (th - 8) * std::clamp(f.tire_susp[i], 0.0f, 1.0f);
        p->fillRect(QRectF(tx + tw - 8, ty + th - 4 - sh, 4, sh), tc);
    }
    p->setPen(QColor(0, 217, 245));
    p->setFont(pxFont(QStringLiteral("monospace"), 11));
    p->drawText(QRectF(x + 10, y + h - 24, w - 20, 18), Qt::AlignLeft,
        QStringLiteral("%1 HP | %2 Nm | %3 bar | Fuel %4%")
            .arg(qRound(f.power_hp)).arg(qRound(f.torque_nm))
            .arg(f.boost_bar, 0, 'f', 2).arg(qRound(f.fuel * 100.0f)));
}

void ForzaDashboardItem::drawGMeter(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f, float peakG) {
    drawCard(p, x, y, w, h);
    p->setPen(QColor(143, 168, 199));
    p->setFont(pxFont(QStringLiteral("sans-serif"), 11));
    p->drawText(QRectF(x + 8, y + 4, w - 16, 18), Qt::AlignLeft, QStringLiteral("G-Force (Peak %1G)").arg(peakG, 0, 'f', 2));
    const double cx = x + w * 0.5;
    const double cy = y + h * 0.56;
    const double r = std::max(18.0, std::min(w, h) * 0.34);
    p->setPen(QPen(QColor(46, 64, 92), 1.0));
    p->setBrush(Qt::NoBrush);
    p->drawEllipse(QPointF(cx, cy), r, r);
    p->drawEllipse(QPointF(cx, cy), r * 0.5, r * 0.5);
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

void ForzaDashboardItem::drawPedals(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    drawCard(p, x, y, w, h);
    const float vals[4] = {f.throttle, f.brake, f.clutch, f.handbrake};
    const char* lbls[4] = {"T", "B", "C", "H"};
    const QColor cols[4] = {QColor(36, 230, 133), QColor(255, 76, 92), QColor(255, 184, 36), QColor(0, 217, 245)};
    const double bw = std::max(12.0, (w - 40.0) / 4.0);
    const double bh = std::max(16.0, h - 30.0);
    for (int i = 0; i < 4; ++i) {
        const double bx = x + 12 + i * (bw + 6);
        p->fillRect(QRectF(bx, y + 10, bw, bh), QColor(26, 36, 51));
        const double fh = bh * std::clamp(vals[i], 0.0f, 1.0f);
        p->fillRect(QRectF(bx, y + 10 + bh - fh, bw, fh), cols[i]);
        p->setPen(QColor(143, 168, 199));
        p->setFont(pxFont(QStringLiteral("monospace"), 11));
        p->drawText(QRectF(bx, y + h - 18, bw, 16), Qt::AlignCenter, QString::fromLatin1(lbls[i]));
    }
}

void ForzaDashboardItem::drawTrack(QPainter* p, double x, double y, double w, double h, bool dual) {
    drawCard(p, x, y, w, h);
    if (!m_boundsAValid || m_trackALen < 2) return;
    float minX = m_minXa, maxX = m_maxXa, minZ = m_minZa, maxZ = m_maxZa;
    if (dual && m_boundsBValid) {
        minX = std::min(minX, m_minXb); maxX = std::max(maxX, m_maxXb);
        minZ = std::min(minZ, m_minZb); maxZ = std::max(maxZ, m_maxZb);
    }
    const double sx = std::max<double>(10.0, maxX - minX);
    const double sz = std::max<double>(10.0, maxZ - minZ);
    const double sc = std::min((w - 28) / sx, (h - 24) / sz);
    auto mapPt = [&](float px, float pz) {
        return QPointF(x + w * 0.5 + (px - (minX + maxX) * 0.5) * sc,
                       y + h * 0.5 + (pz - (minZ + maxZ) * 0.5) * sc);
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
    if (m_traceLen < 2) return;
    const double gx = x + 10, gy = y + 12, gw = w - 20, gh = h - 24;
    const float maxSpd = imperial ? 240.0f : 380.0f;
    QPainterPath spPath, rpmPath;
    for (size_t i = 0; i < m_traceLen; ++i) {
        const double px = gx + gw * (static_cast<double>(i) / (m_traceLen - 1));
        const float sv = imperial ? m_trace[i].speed_kph * 0.621371f : m_trace[i].speed_kph;
        const double sy = gy + gh * (1.0 - std::clamp(sv / maxSpd, 0.0f, 1.0f));
        const double ry = gy + gh * (1.0 - std::clamp(m_trace[i].rpm_norm, 0.0f, 1.0f));
        if (i == 0) { spPath.moveTo(px, sy); rpmPath.moveTo(px, ry); }
        else { spPath.lineTo(px, sy); rpmPath.lineTo(px, ry); }
    }
    p->setPen(QPen(QColor(255, 184, 36, 175), 1.5));
    p->setBrush(Qt::NoBrush);
    p->drawPath(rpmPath);
    p->setPen(QPen(QColor(0, 217, 245), 2.0));
    p->drawPath(spPath);
}

void ForzaDashboardItem::drawAttitude(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f) {
    drawCard(p, x, y, w, h);
    const double cx = x + w * 0.5;
    const double cy = y + h * 0.52;
    const double r = std::max(18.0, std::min(w, h) * 0.30);
    p->setPen(QPen(QColor(46, 64, 92), 1.2));
    p->setBrush(Qt::NoBrush);
    p->drawEllipse(QPointF(cx, cy), r, r);
    const double roll = f.roll_deg * 3.14159265 / 180.0;
    const double po = std::clamp(f.pitch_deg / 30.0f, -1.0f, 1.0f) * r * 0.6;
    p->setPen(QPen(QColor(0, 217, 245), 2.2));
    p->drawLine(QPointF(cx - std::cos(roll) * r * 0.9, cy + po - std::sin(roll) * r * 0.9),
                QPointF(cx + std::cos(roll) * r * 0.9, cy + po + std::sin(roll) * r * 0.9));
}
