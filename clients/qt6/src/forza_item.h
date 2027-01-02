#pragma once

#include <QElapsedTimer>
#include <QQuickPaintedItem>
#include <QString>
#include <QVariantList>
#include <vector>

#include "forza_shm_reader.h"

class ForzaDashboardItem : public QQuickPaintedItem {
    Q_OBJECT
    Q_PROPERTY(QString shmPath READ shmPath WRITE setShmPath NOTIFY stateChanged)
    Q_PROPERTY(bool dualPkMode READ dualPkMode WRITE setDualPkMode NOTIFY stateChanged)
    Q_PROPERTY(QString panelMode READ panelMode WRITE setPanelMode NOTIFY stateChanged)
    Q_PROPERTY(QString locale READ locale WRITE setLocale NOTIFY stateChanged)
    Q_PROPERTY(QString liveBadge READ liveBadge NOTIFY stateChanged)
    Q_PROPERTY(QString carBadge READ carBadge NOTIFY stateChanged)
    Q_PROPERTY(QString primaryDriverId READ primaryDriverId NOTIFY stateChanged)
    Q_PROPERTY(QString secondaryDriverId READ secondaryDriverId NOTIFY stateChanged)
    Q_PROPERTY(int primaryCarOrdinal READ primaryCarOrdinal NOTIFY stateChanged)

public:
    explicit ForzaDashboardItem(QQuickItem* parent = nullptr);

    QString shmPath() const { return m_shmPath; }
    void setShmPath(const QString& path);

    bool dualPkMode() const { return m_dualPkMode; }
    void setDualPkMode(bool on);

    QString panelMode() const { return m_panelMode; }
    void setPanelMode(const QString& mode);

    QString locale() const { return m_locale; }
    void setLocale(const QString& loc);

    QString liveBadge() const { return m_liveBadge; }
    QString carBadge() const { return m_carBadge; }
    QString primaryDriverId() const;
    QString secondaryDriverId() const;
    int primaryCarOrdinal() const { return m_hasPrimary ? m_primary.curr.car_ordinal : 0; }

    Q_INVOKABLE QVariantList activeDrivers();
    // Called exclusively from QML FrameAnimation (native Wayland/DWM VSync — never QTimer!).
    Q_INVOKABLE void onVsyncFrame();
    Q_INVOKABLE void resetRates();

    void paint(QPainter* painter) override;

Q_SIGNALS:
    void stateChanged();

private:
    bool isZh() const { return m_locale == QStringLiteral("zh-Hans"); }
    QString L(const char* en, const char* zh) const { return isZh() ? QString::fromUtf8(zh) : QString::fromUtf8(en); }

    void drawShiftBar(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawSessionStrip(QPainter* p, double x, double y, double w, double h);
    void drawGauge(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial, const QColor& accent);
    void drawTiresAndDynamics(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot, bool imperial);
    void drawGMeter(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f, float peakG);
    void drawPedalsAndSteer(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawTrack(QPainter* p, double x, double y, double w, double h, bool dual);
    void drawTrace(QPainter* p, double x, double y, double w, double h, bool imperial);
    void drawAttitude(QPainter* p, double x, double y, double w, double h, const ForzaTelemetryFrame& f);
    void drawProLab(QPainter* p, double x, double y, double w, double h, const ForzaDriverSlot& slot);

    QString m_shmPath;
    bool m_dualPkMode = false;
    QString m_panelMode = QStringLiteral("split");
    QString m_locale = QStringLiteral("en-US");
    QString m_liveBadge = QStringLiteral("IDLE");
    QString m_carBadge = QStringLiteral("—");

    ForzaShmReader m_reader;
    uint64_t m_lastGen = 0;
    ForzaShmHeader m_hdr;
    ForzaDriverSlot m_primary{};
    ForzaDriverSlot m_secondary{};
    ForzaDriverSlot m_scratch{};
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
    uint32_t m_lastAutoResetSeq = 0;
    qint64 m_autoResetHintUntilMs = 0;
};
