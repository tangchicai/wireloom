#include <QCommandLineParser>
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>

#include "forza_item.h"
#include "unix_domain_channel.h"
#include "wireloom_bridge.h"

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
    engine.rootContext()->setContextProperty(QStringLiteral("wireloom"), &bridge);
    engine.loadFromModule(QStringLiteral("WireLoom"), QStringLiteral("Main"));
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    return app.exec();
}
