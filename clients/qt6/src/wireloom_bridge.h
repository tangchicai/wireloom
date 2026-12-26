#pragma once

#include <QObject>
#include <QString>
#include <QStringList>
#include <QVariantList>
#include <cstdint>

#include "unix_domain_channel.h"

namespace wireloom::ipc::v1 {
class IpcEnvelope;
class Request;
class Response;
class Event;
class ChatMessage;
}

class WireLoomBridge : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString connectionStatus READ connectionStatus NOTIFY stateChanged)
    Q_PROPERTY(QString nodeSummary READ nodeSummary NOTIFY stateChanged)
    Q_PROPERTY(QString telemetrySummary READ telemetrySummary NOTIFY stateChanged)
    Q_PROPERTY(QString actionBanner READ actionBanner NOTIFY stateChanged)
    Q_PROPERTY(QString lastInvite READ lastInvite NOTIFY stateChanged)
    Q_PROPERTY(QVariantList peers READ peers NOTIFY peersChanged)
    Q_PROPERTY(QVariantList messages READ messages NOTIFY messagesChanged)
    Q_PROPERTY(QStringList imeLog READ imeLog NOTIFY imeChanged)
    Q_PROPERTY(int enterSendCount READ enterSendCount NOTIFY imeChanged)
    Q_PROPERTY(int imeCommitCount READ imeCommitCount NOTIFY imeChanged)
    Q_PROPERTY(QString platformTag READ platformTag CONSTANT)

public:
    explicit WireLoomBridge(const QString& socketPath, QObject* parent = nullptr);

    QString connectionStatus() const { return m_connectionStatus; }
    QString nodeSummary() const { return m_nodeSummary; }
    QString telemetrySummary() const { return m_telemetrySummary; }
    QString actionBanner() const { return m_actionBanner; }
    QString lastInvite() const { return m_lastInvite; }
    QVariantList peers() const { return m_peers; }
    QVariantList messages() const { return m_messages; }
    QStringList imeLog() const { return m_imeLog; }
    int enterSendCount() const { return m_enterSendCount; }
    int imeCommitCount() const { return m_imeCommitCount; }
    QString platformTag() const;

    Q_INVOKABLE void reconnect();
    Q_INVOKABLE void refreshAll(const QString& searchQuery = QString());
    Q_INVOKABLE void sendMessage(const QString& text);
    Q_INVOKABLE void initCluster();
    Q_INVOKABLE void joinCluster(const QString& inviteCode);
    Q_INVOKABLE void voiceAction(const QString& action);
    Q_INVOKABLE void screenShareAction(const QString& action);
    Q_INVOKABLE void logImeEvent(const QString& text, bool isCommit = false);

Q_SIGNALS:
    void stateChanged();
    void peersChanged();
    void messagesChanged();
    void imeChanged();

private Q_SLOTS:
    void onEnvelopeReceived(QByteArray raw);
    void onDisconnected(QString reason);

private:
    void sendRequest(const wireloom::ipc::v1::Request& req);
    void handleResponse(const wireloom::ipc::v1::Response& resp);
    void handleEvent(const wireloom::ipc::v1::Event& ev);
    QVariantMap messageToVariant(const wireloom::ipc::v1::ChatMessage& m) const;

    QString m_socketPath;
    UnixDomainChannel m_channel;
    uint64_t m_nextCorrId = 2;

    QString m_connectionStatus = QStringLiteral("Connecting...");
    QString m_nodeSummary = QStringLiteral("Not connected");
    QString m_telemetrySummary = QStringLiteral("Telemetry: Idle (M4/M5 ready)");
    QString m_actionBanner;
    QString m_lastInvite;
    QString m_activeSearchQuery;
    QVariantList m_peers;
    QVariantList m_messages;
    QStringList m_imeLog;
    int m_enterSendCount = 0;
    int m_imeCommitCount = 0;
};
