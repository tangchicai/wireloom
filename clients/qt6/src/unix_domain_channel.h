#pragma once

#include <QByteArray>
#include <QObject>
#include <QString>
#include <atomic>
#include <cstdint>
#include <mutex>
#include <thread>

/// Cross-platform native AF_UNIX length-prefixed Protobuf transport.
/// Explicitly avoids QLocalSocket because QLocalSocket uses Named Pipes on Windows
/// instead of Windows 10/11 AF_UNIX sockets.
class UnixDomainChannel : public QObject {
    Q_OBJECT
public:
    static constexpr uint32_t kMaxFrameBytes = 4 * 1024 * 1024;

    explicit UnixDomainChannel(QObject* parent = nullptr);
    ~UnixDomainChannel() override;

    bool connectToPath(const QString& socketPath, QString* errorOut = nullptr);
    void disconnectFromDaemon();
    bool sendRawPayload(const QByteArray& serializedEnvelope);

    static QString defaultSocketPath();

Q_SIGNALS:
    void envelopeReceived(QByteArray serializedEnvelope);
    void disconnected(QString reason);

private:
    void readLoop();
    void closeSocketHandle();

    std::atomic<bool> m_running{false};
    std::mutex m_writeMutex;
    std::thread m_readThread;
#ifdef _WIN32
    uintptr_t m_sock = ~static_cast<uintptr_t>(0);
#else
    int m_sock = -1;
#endif
};
