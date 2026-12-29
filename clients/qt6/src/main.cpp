#include <QCommandLineParser>
#include <QGuiApplication>
#include <QImage>
#include <QPainter>
#include <QPainterPath>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickImageProvider>
#include <QUrl>

#include "forza_item.h"
#include "unix_domain_channel.h"
#include "wireloom_bridge.h"

namespace {
class CircularAvatarProvider : public QQuickImageProvider {
public:
    CircularAvatarProvider() : QQuickImageProvider(QQuickImageProvider::Image) {}

    QImage requestImage(const QString& id, QSize* size, const QSize& requestedSize) override {
        const QString path = QUrl::fromPercentEncoding(id.toUtf8());
        QImage src(path);
        if (src.isNull()) {
            return QImage();
        }
        const int dim = (requestedSize.width() > 0) ? requestedSize.width() : 64;
        const int side = qMin(src.width(), src.height());
        const QImage cropped = src.copy((src.width() - side) / 2, (src.height() - side) / 2, side, side)
            .scaled(dim, dim, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
        QImage out(dim, dim, QImage::Format_ARGB32_Premultiplied);
        out.fill(Qt::transparent);
        QPainter p(&out);
        p.setRenderHint(QPainter::Antialiasing, true);
        p.setRenderHint(QPainter::SmoothPixmapTransform, true);
        QPainterPath clip;
        clip.addEllipse(0, 0, dim, dim);
        p.setClipPath(clip);
        p.drawImage(0, 0, cropped);
        p.end();
        if (size) {
            *size = out.size();
        }
        return out;
    }
};
} // namespace

int main(int argc, char* argv[]) {
#if defined(Q_OS_LINUX)
    // Strictly Wayland-only on Linux (never fall back to X11/XCB).
    qputenv("QT_QPA_PLATFORM", QByteArrayLiteral("wayland"));
    // Prefer native Wayland zwp-text-input-v3 over legacy QT_IM_MODULE overrides (e.g. ibus/fcitx).
    qunsetenv("QT_IM_MODULE");
    qputenv("QT_IM_MODULES", QByteArrayLiteral("wayland;fcitx;ibus"));
#endif
    // Enable crisp native fractional scaling on Qt 6 Wayland (wp-fractional-scale-v1) and Windows PerMonitorV2.
    QGuiApplication::setHighDpiScaleFactorRoundingPolicy(
        Qt::HighDpiScaleFactorRoundingPolicy::PassThrough);

    QGuiApplication app(argc, argv);
    app.setApplicationName(QStringLiteral("wireloom-ui-qt6"));
    app.setApplicationVersion(QStringLiteral("0.1.0"));

    QCommandLineParser parser;
    parser.addHelpOption();
    parser.addVersionOption();
    QCommandLineOption socketOpt(
        QStringList{QStringLiteral("socket")},
        QStringLiteral("Path to wireloomd AF_UNIX socket"),
        QStringLiteral("path"));
    parser.addOption(socketOpt);
    parser.process(app);

    const QString socketPath = parser.isSet(socketOpt)
        ? parser.value(socketOpt)
        : UnixDomainChannel::defaultSocketPath();

    WireLoomBridge bridge(socketPath);

    qmlRegisterType<ForzaDashboardItem>("WireLoom", 1, 0, "ForzaDashboardItem");
    QQmlApplicationEngine engine;
    engine.addImageProvider(QStringLiteral("avatar"), new CircularAvatarProvider());
    engine.rootContext()->setContextProperty(QStringLiteral("wireloom"), &bridge);
    engine.loadFromModule(QStringLiteral("WireLoom"), QStringLiteral("Main"));
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    return app.exec();
}
