#include "unix_domain_channel.h"

#include <QDir>
#include <QStandardPaths>
#include <cstring>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <winsock2.h>
#include <ws2tcpip.h>
#include <afunix.h>
#else
#include <cerrno>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
#endif

namespace {
#ifdef _WIN32
struct WsaInit {
    WsaInit() {
        WSADATA data{};
        WSAStartup(MAKEWORD(2, 2), &data);
    }
    ~WsaInit() { WSACleanup(); }
};
void ensureWsaInitialized() {
    static WsaInit init;
}
constexpr uintptr_t kInvalidSock = INVALID_SOCKET;
#else
constexpr int kInvalidSock = -1;
#endif

bool readExact(
#ifdef _WIN32
    SOCKET sock,
#else
    int sock,
#endif
    uint8_t* dst,
    size_t len) {
    size_t offset = 0;
    while (offset < len) {
#ifdef _WIN32
        int n = ::recv(sock, reinterpret_cast<char*>(dst + offset), static_cast<int>(len - offset), 0);
#else
        ssize_t n = ::recv(sock, dst + offset, len - offset, 0);
        if (n < 0 && errno == EINTR) {
            continue;
        }
#endif
        if (n <= 0) {
            return false;
        }
        offset += static_cast<size_t>(n);
    }
    return true;
}

bool writeExact(
#ifdef _WIN32
    SOCKET sock,
#else
    int sock,
#endif
    const uint8_t* src,
    size_t len) {
    size_t offset = 0;
    while (offset < len) {
#ifdef _WIN32
        int n = ::send(sock, reinterpret_cast<const char*>(src + offset), static_cast<int>(len - offset), 0);
#else
        ssize_t n = ::send(sock, src + offset, len - offset, MSG_NOSIGNAL);
        if (n < 0 && errno == EINTR) {
            continue;
        }
#endif
        if (n <= 0) {
            return false;
        }
        offset += static_cast<size_t>(n);
    }
    return true;
}
} // namespace

UnixDomainChannel::UnixDomainChannel(QObject* parent) : QObject(parent) {
#ifdef _WIN32
    ensureWsaInitialized();
#endif
}

UnixDomainChannel::~UnixDomainChannel() {
    disconnectFromDaemon();
}

QString UnixDomainChannel::defaultSocketPath() {
    QByteArray env = qgetenv("WIRELOOM_SOCKET");
    if (!env.trimmed().isEmpty()) {
        return QString::fromUtf8(env.trimmed());
    }
#ifdef _WIN32
    QString local = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
    return QDir(local).filePath(QStringLiteral("wireloom/ipc.sock"));
#else
    QByteArray xdg = qgetenv("XDG_RUNTIME_DIR");
    if (!xdg.trimmed().isEmpty()) {
        return QDir(QString::fromUtf8(xdg)).filePath(QStringLiteral("wireloom/ipc.sock"));
    }
    return QStringLiteral("/tmp/wireloom/ipc.sock");
#endif
}

bool UnixDomainChannel::connectToPath(const QString& socketPath, QString* errorOut) {
    disconnectFromDaemon();

    const QByteArray pathBytes = socketPath.toUtf8();
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    if (static_cast<size_t>(pathBytes.size()) >= sizeof(addr.sun_path)) {
        if (errorOut) *errorOut = QStringLiteral("AF_UNIX socket path too long");
        return false;
    }
    std::memcpy(addr.sun_path, pathBytes.constData(), static_cast<size_t>(pathBytes.size()) + 1);

#ifdef _WIN32
    SOCKET sock = ::socket(AF_UNIX, SOCK_STREAM, 0);
    if (sock == INVALID_SOCKET) {
        if (errorOut) *errorOut = QStringLiteral("WSA AF_UNIX socket() failed");
        return false;
    }
    if (::connect(sock, reinterpret_cast<const sockaddr*>(&addr), sizeof(addr)) != 0) {
        int err = WSAGetLastError();
        ::closesocket(sock);
        if (errorOut) *errorOut = QStringLiteral("AF_UNIX connect() failed (WSA %1)").arg(err);
        return false;
    }
    m_sock = static_cast<uintptr_t>(sock);
#else
    int sock = ::socket(AF_UNIX, SOCK_STREAM, 0);
    if (sock < 0) {
        if (errorOut) *errorOut = QStringLiteral("AF_UNIX socket() failed: %1").arg(QString::fromLocal8Bit(std::strerror(errno)));
        return false;
    }
    if (::connect(sock, reinterpret_cast<const sockaddr*>(&addr), sizeof(addr)) != 0) {
        int err = errno;
        ::close(sock);
        if (errorOut) *errorOut = QStringLiteral("AF_UNIX connect() failed: %1").arg(QString::fromLocal8Bit(std::strerror(err)));
        return false;
    }
    m_sock = sock;
#endif

    m_running.store(true);
    m_readThread = std::thread(&UnixDomainChannel::readLoop, this);
    return true;
}

void UnixDomainChannel::disconnectFromDaemon() {
    m_running.store(false);
    closeSocketHandle();
    if (m_readThread.joinable()) {
        m_readThread.join();
    }
}

void UnixDomainChannel::closeSocketHandle() {
    std::lock_guard<std::mutex> lock(m_writeMutex);
    if (m_sock == kInvalidSock) {
        return;
    }
#ifdef _WIN32
    SOCKET s = static_cast<SOCKET>(m_sock);
    ::shutdown(s, SD_BOTH);
    ::closesocket(s);
#else
    ::shutdown(m_sock, SHUT_RDWR);
    ::close(m_sock);
#endif
    m_sock = kInvalidSock;
}

bool UnixDomainChannel::sendRawPayload(const QByteArray& serializedEnvelope) {
    const uint32_t len = static_cast<uint32_t>(serializedEnvelope.size());
    if (len == 0 || len > kMaxFrameBytes) {
        return false;
    }
    uint8_t hdr[4] = {
        static_cast<uint8_t>(len & 0xFFu),
        static_cast<uint8_t>((len >> 8) & 0xFFu),
        static_cast<uint8_t>((len >> 16) & 0xFFu),
        static_cast<uint8_t>((len >> 24) & 0xFFu),
    };

    std::lock_guard<std::mutex> lock(m_writeMutex);
    if (m_sock == kInvalidSock) {
        return false;
    }
#ifdef _WIN32
    SOCKET s = static_cast<SOCKET>(m_sock);
#else
    int s = m_sock;
#endif
    return writeExact(s, hdr, 4)
        && writeExact(s, reinterpret_cast<const uint8_t*>(serializedEnvelope.constData()), len);
}

void UnixDomainChannel::readLoop() {
    QString reason = QStringLiteral("daemon closed IPC");
    while (m_running.load()) {
#ifdef _WIN32
        SOCKET s = static_cast<SOCKET>(m_sock);
        if (m_sock == kInvalidSock) break;
#else
        int s = m_sock;
        if (s < 0) break;
#endif
        uint8_t hdr[4]{};
        if (!readExact(s, hdr, 4)) {
            break;
        }
        const uint32_t len = static_cast<uint32_t>(hdr[0])
            | (static_cast<uint32_t>(hdr[1]) << 8)
            | (static_cast<uint32_t>(hdr[2]) << 16)
            | (static_cast<uint32_t>(hdr[3]) << 24);
        if (len == 0 || len > kMaxFrameBytes) {
            reason = QStringLiteral("invalid IPC frame size %1").arg(len);
            break;
        }
        QByteArray payload(static_cast<qsizetype>(len), Qt::Uninitialized);
        if (!readExact(s, reinterpret_cast<uint8_t*>(payload.data()), len)) {
            break;
        }
        Q_EMIT envelopeReceived(payload);
    }
    if (m_running.exchange(false)) {
        Q_EMIT disconnected(reason);
    }
}
