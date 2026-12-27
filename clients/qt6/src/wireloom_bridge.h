#pragma once

#include <QObject>
#include <QString>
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
    Q_PROPERTY(QString chunkProgress READ chunkProgress NOTIFY stateChanged)
    Q_PROPERTY(QString lastInvite READ lastInvite NOTIFY stateChanged)
    Q_PROPERTY(QString activeChannel READ activeChannel NOTIFY channelsChanged)
    Q_PROPERTY(QVariantList channels READ channels NOTIFY channelsChanged)
    Q_PROPERTY(QVariantList peers READ peers NOTIFY peersChanged)
    Q_PROPERTY(QVariantList messages READ messages NOTIFY messagesChanged)
    Q_PROPERTY(QVariantList files READ files NOTIFY filesChanged)
    Q_PROPERTY(QVariantList adapters READ adapters NOTIFY adaptersChanged)
    Q_PROPERTY(bool voiceActive READ voiceActive NOTIFY mediaStateChanged)
    Q_PROPERTY(bool voiceMuted READ voiceMuted NOTIFY mediaStateChanged)
    Q_PROPERTY(bool screenSharing READ screenSharing NOTIFY mediaStateChanged)
    Q_PROPERTY(QString screenInfo READ screenInfo NOTIFY mediaStateChanged)
    Q_PROPERTY(QString platformTag READ platformTag CONSTANT)

public:
    explicit WireLoomBridge(const QString& socketPath, QObject* parent = nullptr);

    QString connectionStatus() const { return m_connectionStatus; }
    QString nodeSummary() const { return m_nodeSummary; }
    QString telemetrySummary() const { return m_telemetrySummary; }
    QString actionBanner() const { return m_actionBanner; }
    QString chunkProgress() const { return m_chunkProgress; }
    QString lastInvite() const { return m_lastInvite; }
    QString activeChannel() const { return m_activeChannel; }
    QVariantList channels() const { return m_channels; }
    QVariantList peers() const { return m_peers; }
    QVariantList messages() const { return m_messages; }
    QVariantList files() const { return m_files; }
    QVariantList adapters() const { return m_adapters; }
    bool voiceActive() const { return m_voiceActive; }
    bool voiceMuted() const { return m_voiceMuted; }
    bool screenSharing() const { return m_screenSharing; }
    QString screenInfo() const { return m_screenInfo; }
    QString platformTag() const;

    Q_INVOKABLE void reconnect();
    Q_INVOKABLE void refreshAll(const QString& searchQuery = QString(), bool refreshAdapters = false);
    Q_INVOKABLE void selectChannel(const QString& channelId);
    Q_INVOKABLE void createChannel(const QString& rawName);
    Q_INVOKABLE void deleteChannel(const QString& channelId, bool moveMessagesToGeneral);
    Q_INVOKABLE void sendMessage(const QString& text);
    Q_INVOKABLE void editMessage(const QString& eventIdHex, const QString& newBody);
    Q_INVOKABLE void deleteMessage(const QString& eventIdHex);
    Q_INVOKABLE void putFile(const QString& localPath);
    Q_INVOKABLE void fetchFile(const QString& fileIdHex, const QString& filename);
    Q_INVOKABLE void initCluster();
    Q_INVOKABLE void createInvite();
    Q_INVOKABLE void joinCluster(const QString& inviteCode);
    Q_INVOKABLE void reconnectPeers();
    Q_INVOKABLE void selectBindAdapter(const QString& adapterIdOrIp);
    Q_INVOKABLE void voiceAction(const QString& action);
    Q_INVOKABLE void screenShareAction(const QString& action, int bitrateMbps = 50, int fps = 60);

Q_SIGNALS:
    void stateChanged();
    void channelsChanged();
    void peersChanged();
    void messagesChanged();
    void filesChanged();
    void adaptersChanged();
    void mediaStateChanged();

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
    QString m_telemetrySummary = QStringLiteral("Telemetry: Idle");
    QString m_actionBanner;
    QString m_chunkProgress;
    QString m_lastInvite;
    QString m_activeChannel = QStringLiteral("general");
    QString m_activeSearchQuery;
    QVariantList m_channels;
    QVariantList m_peers;
    QVariantList m_messages;
    QVariantList m_files;
    QVariantList m_adapters;
    bool m_voiceActive = false;
    bool m_voiceMuted = false;
    bool m_screenSharing = false;
    QString m_screenInfo = QStringLiteral("IDLE");
};
