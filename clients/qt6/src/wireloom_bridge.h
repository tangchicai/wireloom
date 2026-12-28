#pragma once

#include <QJsonObject>
#include <QObject>
#include <QString>
#include <QVariantList>
#include <QVariantMap>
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
    Q_PROPERTY(QString localDisplayName READ localDisplayName NOTIFY stateChanged)
    Q_PROPERTY(QString telemetrySummary READ telemetrySummary NOTIFY stateChanged)
    Q_PROPERTY(QString actionBanner READ actionBanner NOTIFY stateChanged)
    Q_PROPERTY(QString chunkProgress READ chunkProgress NOTIFY stateChanged)
    Q_PROPERTY(QString lastInvite READ lastInvite NOTIFY stateChanged)
    Q_PROPERTY(QString activeChannel READ activeChannel NOTIFY channelsChanged)
    Q_PROPERTY(QVariantList channels READ channels NOTIFY channelsChanged)
    Q_PROPERTY(QVariantList peers READ peers NOTIFY peersChanged)
    Q_PROPERTY(QVariantList messages READ messages NOTIFY messagesChanged)
    Q_PROPERTY(bool hasMoreMessages READ hasMoreMessages NOTIFY messagesChanged)
    Q_PROPERTY(QVariantList files READ files NOTIFY filesChanged)
    Q_PROPERTY(QVariantList adapters READ adapters NOTIFY adaptersChanged)
    Q_PROPERTY(bool voiceActive READ voiceActive NOTIFY mediaStateChanged)
    Q_PROPERTY(bool voiceMuted READ voiceMuted NOTIFY mediaStateChanged)
    Q_PROPERTY(bool voiceDeafened READ voiceDeafened NOTIFY mediaStateChanged)
    Q_PROPERTY(bool voicePttMode READ voicePttMode NOTIFY mediaStateChanged)
    Q_PROPERTY(bool voicePttPressed READ voicePttPressed NOTIFY mediaStateChanged)
    Q_PROPERTY(double voiceMasterVolume READ voiceMasterVolume NOTIFY mediaStateChanged)
    Q_PROPERTY(double voiceVadThresholdDb READ voiceVadThresholdDb NOTIFY mediaStateChanged)
    Q_PROPERTY(QString voiceQualityPreset READ voiceQualityPreset NOTIFY mediaStateChanged)
    Q_PROPERTY(QVariantList peerMixes READ peerMixes NOTIFY peersChanged)
    Q_PROPERTY(bool screenSharing READ screenSharing NOTIFY mediaStateChanged)
    Q_PROPERTY(QString screenInfo READ screenInfo NOTIFY mediaStateChanged)
    Q_PROPERTY(bool forzaStreaming READ forzaStreaming NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaUdpListening READ forzaUdpListening NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaDemoActive READ forzaDemoActive NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaDemoDual READ forzaDemoDual NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaUseImperial READ forzaUseImperial NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaRecording READ forzaRecording NOTIFY forzaStateChanged)
    Q_PROPERTY(QString forzaGameProfile READ forzaGameProfile NOTIFY forzaStateChanged)
    Q_PROPERTY(QString forzaShmPath READ forzaShmPath NOTIFY forzaStateChanged)
    Q_PROPERTY(QString forzaUdpPortsText READ forzaUdpPortsText NOTIFY forzaStateChanged)
    Q_PROPERTY(QString guiVersionText READ guiVersionText CONSTANT)
    Q_PROPERTY(QString coreVersionText READ coreVersionText NOTIFY stateChanged)
    Q_PROPERTY(QString routeDiagSummary READ routeDiagSummary NOTIFY routeDiagChanged)
    Q_PROPERTY(QString routeDiagJson READ routeDiagJson NOTIFY routeDiagChanged)
    Q_PROPERTY(bool routeHasHijack READ routeHasHijack NOTIFY routeDiagChanged)
    Q_PROPERTY(QString platformTag READ platformTag CONSTANT)
    Q_PROPERTY(QString languagePref READ languagePref WRITE setLanguagePref NOTIFY languageChanged)
    Q_PROPERTY(QString effectiveLocale READ effectiveLocale NOTIFY languageChanged)
    Q_PROPERTY(QVariantMap tr READ strings NOTIFY languageChanged)

public:
    explicit WireLoomBridge(const QString& socketPath, QObject* parent = nullptr);

    QString connectionStatus() const;
    QString nodeSummary() const;
    QString localDisplayName() const { return m_localDisplayName; }
    QString telemetrySummary() const;
    QString actionBanner() const { return m_actionBanner; }
    QString chunkProgress() const { return m_chunkProgress; }
    QString lastInvite() const { return m_lastInvite; }
    QString activeChannel() const { return m_activeChannel; }
    QVariantList channels() const { return m_channels; }
    QVariantList peers() const { return m_peers; }
    QVariantList messages() const { return m_messages; }
    bool hasMoreMessages() const { return m_hasMoreMessages; }
    QVariantList files() const { return m_files; }
    QVariantList adapters() const { return m_adapters; }
    bool voiceActive() const { return m_voiceActive; }
    bool voiceMuted() const { return m_voiceMuted; }
    bool voiceDeafened() const { return m_voiceDeafened; }
    bool voicePttMode() const { return m_voicePttMode; }
    bool voicePttPressed() const { return m_voicePttPressed; }
    double voiceMasterVolume() const { return m_voiceMasterVolume; }
    double voiceVadThresholdDb() const { return m_voiceVadThresholdDb; }
    QString voiceQualityPreset() const { return m_voiceQualityPreset; }
    QVariantList peerMixes() const { return m_peerMixes; }
    bool screenSharing() const { return m_screenSharing; }
    QString screenInfo() const;
    bool forzaStreaming() const { return m_forzaStreaming; }
    bool forzaUdpListening() const { return m_forzaUdpListening; }
    bool forzaDemoActive() const { return m_forzaDemoActive; }
    bool forzaDemoDual() const { return m_forzaDemoDual; }
    bool forzaUseImperial() const { return m_forzaUseImperial; }
    bool forzaRecording() const { return m_forzaRecording; }
    QString forzaGameProfile() const { return m_forzaGameProfile; }
    QString forzaShmPath() const { return m_forzaShmPath; }
    QString forzaUdpPortsText() const { return m_forzaUdpPortsText; }
    QString guiVersionText() const;
    QString coreVersionText() const;
    QString routeDiagSummary() const { return m_routeDiagSummary; }
    QString routeDiagJson() const { return m_routeDiagJson; }
    bool routeHasHijack() const { return m_routeHasHijack; }
    QString platformTag() const;

    QString languagePref() const { return m_languagePref; }
    void setLanguagePref(const QString& pref);
    QString effectiveLocale() const;
    QVariantMap strings() const;

    Q_INVOKABLE void reconnect();
    Q_INVOKABLE void refreshAll(const QString& searchQuery = QString(), bool refreshAdapters = false);
    Q_INVOKABLE void selectChannel(const QString& channelId);
    Q_INVOKABLE void createChannel(const QString& rawName);
    Q_INVOKABLE void deleteChannel(const QString& channelId, bool moveMessagesToGeneral);
    Q_INVOKABLE void sendMessage(const QString& text, const QString& replyToEventIdHex = QString(), const QString& localImagePath = QString());
    Q_INVOKABLE void loadOlderMessages();
    Q_INVOKABLE void setDisplayName(const QString& displayName);
    Q_INVOKABLE void openLocalFile(const QString& path) const;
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
    Q_INVOKABLE void setVoiceMasterVolume(double volume);
    Q_INVOKABLE void setVoiceVadThreshold(double db);
    Q_INVOKABLE void setVoiceQuality(const QString& preset);
    Q_INVOKABLE void setVoicePttPressed(bool pressed);
    Q_INVOKABLE void setPeerMix(const QString& nodeIdHex, double volume, bool localMuted);
    Q_INVOKABLE void screenShareAction(const QString& action, int bitrateMbps = 50, int fps = 60);
    Q_INVOKABLE void forzaAction(const QString& action, int demoHz = 120, bool hasImperial = false, bool useImperial = false, const QString& gameProfile = QString(), bool hasRecording = false, bool recording = false);
    Q_INVOKABLE void launchForzaHud();
    Q_INVOKABLE void diagnoseRoutes();
    Q_INVOKABLE void copyToClipboard(const QString& text, bool isCode = false);
    Q_INVOKABLE QString clipboardText() const;
    Q_INVOKABLE QString pasteImageFromClipboard() const;
    Q_INVOKABLE void openUrl(const QString& url) const;
    Q_INVOKABLE void deleteFile(const QString& fileIdHex);
    Q_INVOKABLE void removePeer(const QString& nodeIdHex);
    Q_INVOKABLE QVariantMap getChannelScroll(const QString& channelId) const;
    Q_INVOKABLE void saveChannelScroll(const QString& channelId, bool atBottom, double fraction);
    Q_INVOKABLE void dismissChannelNotifications(const QString& channelId);
    Q_INVOKABLE void setWindowReadState(bool active, bool atBottom);

Q_SIGNALS:
    void stateChanged();
    void channelsChanged();
    void peersChanged();
    void messagesChanged();
    void messagesReset();
    void chatMessageArrived(bool isSelf);
    void filesChanged();
    void adaptersChanged();
    void mediaStateChanged();
    void forzaStateChanged();
    void routeDiagChanged();
    void languageChanged();

private Q_SLOTS:
    void onEnvelopeReceived(QByteArray raw);
    void onDisconnected(QString reason);

private:
    void loadUiState();
    void saveUiState() const;
    void sendNativeNotification(const QString& sender, const QString& channelId, const QString& body);
    void sendRequest(const wireloom::ipc::v1::Request& req);
    void handleResponse(const wireloom::ipc::v1::Response& resp);
    void handleEvent(const wireloom::ipc::v1::Event& ev);
    QVariantMap messageToVariant(const wireloom::ipc::v1::ChatMessage& m) const;

    QString m_socketPath;
    UnixDomainChannel m_channel;
    uint64_t m_nextCorrId = 2;

    QString m_languagePref = QStringLiteral("auto");
    QJsonObject m_channelScrollState;

    QString m_connectedVersion;
    QString m_offlineReason;
    QString m_nodeSummary;
    QString m_localDisplayName;
    QString m_telemetrySummary;
    QString m_actionBanner;
    QString m_chunkProgress;
    QString m_lastInvite;
    QString m_activeChannel = QStringLiteral("general");
    QString m_activeSearchQuery;
    QVariantList m_channels;
    QVariantList m_peers;
    QVariantList m_messages;
    bool m_hasMoreMessages = false;
    bool m_loadingOlder = false;
    QVariantList m_files;
    QVariantList m_adapters;
    bool m_voiceActive = false;
    bool m_voiceMuted = false;
    bool m_voiceDeafened = false;
    bool m_voicePttMode = false;
    bool m_voicePttPressed = false;
    double m_voiceMasterVolume = 1.0;
    double m_voiceVadThresholdDb = -45.0;
    QString m_voiceQualityPreset = QStringLiteral("voip_32k");
    QVariantList m_peerMixes;
    QHash<QString, QPair<double, bool>> m_peerMixCache;
    bool m_screenSharing = false;
    bool m_screenWatching = false;
    QString m_screenCodec;
    uint32_t m_screenMtu = 1408;
    bool m_screenZeroCopy = false;
    bool m_forzaStreaming = false;
    bool m_forzaUdpListening = false;
    bool m_forzaDemoActive = false;
    bool m_forzaDemoDual = false;
    bool m_forzaUseImperial = false;
    bool m_forzaRecording = false;
    QString m_forzaGameProfile = QStringLiteral("auto");
    QString m_forzaShmPath;
    QString m_forzaUdpPortsText = QStringLiteral("5300,5555");
    QString m_routeDiagSummary;
    QString m_routeDiagJson;
    bool m_routeHasHijack = false;
    bool m_windowActive = true;
    bool m_chatAtBottom = true;
    QHash<QString, QList<uint>> m_activeNotifIds;
};
