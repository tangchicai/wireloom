#pragma once

#include <QElapsedTimer>
#include <QQuickPaintedItem>
#include <QString>
#include <vector>

#include "forza_shm_reader.h"

class ForzaDashboardItem : public QQuickPaintedItem {
    Q_OBJECT
    Q_PROPERTY(QString shmPath READ shmPath WRITE setShmPath NOTIFY stateChanged)
    Q_PROPERTY(bool dualPkMode READ dualPkMode WRITE setDualPkMode NOTIFY stateChanged)
    Q_PROPERTY(QString liveBadge READ liveBadge NOTIFY stateChanged)
    Q_PROPERTY(QString carBadge READ carBadge NOTIFY stateChanged)

public:
    explicit ForzaDashboardItem(QQuickItem* parent = nullptr);

    QString shmPath() const { return m_shmPath; }
    void setShmPath(const QString& path);

    bool dualPkMode() const { return m_dualPkMode; }
    void setDualPkMode(bool on);

    QString liveBadge() const { return m_liveBadge; }
    QString carBadge() const { return m_carBadge; }

    // Called exclusively from QML FrameAnimation (native Wayland/DWM VSync — never QTimer!).
    Q_INVOKABLE void onVsyncFrame();
    Q_INVOKABLE void resetRates();

    void paint(QPainter* painter) override;

Q_SIGNALS:
    void stateChanged();

private:
    void drawShiftBar(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawGauge(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial, const QColor& accent);
    void drawTires(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawGMeter(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f, float peakG);
    void drawPedals(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawTrack(QPainter* p, double x, double y, double w, double h, bool dual);
    void drawTrace(QPainter* p, double x, double y, double w, double h, bool imperial);
    void drawAttitude(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);

    QString m_shmPath;
    bool m_dualPkMode = false;
    QString m_liveBadge = QStringLiteral("IDLE");
    QString m_carBadge = QStringLiteral("—");

    ForzaShmReader m_reader;
    uint64_t m_lastGen = 0;
    ForzaShmHeader m_hdr;
    ForzaDriverSlot m_primary{};
    ForzaDriverSlot m_secondary{};
    bool m_hasPrimary = false;
    bool m_hasSecondary = false;

    std::vector<ForzaTrackPoint> m_trackA;
    std::vector<ForzaTrackPoint> m_trackB;
    size_t m_trackALen = 0;
    size_t m_trackBLen = 0;
    float m_minXa = 0, m_maxXa = 0, m_minZa = 0, m_maxZa = 0;
    float m_minXb = 0, m_maxXb = 0, m_minZb = 0, m_maxZb = 0;
    bool m_boundsAValid = false;
    bool m_boundsBValid = false;

    std::vector<ForzaTracePoint> m_trace;
    size_t m_traceLen = 0;
    std::vector<ForzaGPoint> m_gTrail;
    size_t m_gTrailLen = 0;

    QElapsedTimer m_rateTimer;
    int m_vsyncCount = 0;
    int m_drawCount = 0;
    double m_vsyncHz = 0.0;
    double m_drawHz = 0.0;
};
