#pragma once

#include <QHash>
#include <QJsonObject>
#include <QObject>
#include <QPair>
#include <QString>
#include <QTimer>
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
class GameStateSnapshot;
}

class WireLoomBridge : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString connectionStatus READ connectionStatus NOTIFY stateChanged)
    Q_PROPERTY(QString connectionStatusColor READ connectionStatusColor NOTIFY stateChanged)
    Q_PROPERTY(QString nodeSummary READ nodeSummary NOTIFY stateChanged)
    Q_PROPERTY(QString localDisplayName READ localDisplayName NOTIFY stateChanged)
    Q_PROPERTY(QString selfAvatarPath READ selfAvatarPath NOTIFY stateChanged)
    Q_PROPERTY(QString selfAvatarBg READ selfAvatarBg NOTIFY stateChanged)
    Q_PROPERTY(QString selfAvatarFg READ selfAvatarFg NOTIFY stateChanged)
    Q_PROPERTY(QString telemetrySummary READ telemetrySummary NOTIFY stateChanged)
    Q_PROPERTY(QString actionBanner READ actionBanner NOTIFY stateChanged)
    Q_PROPERTY(QString chunkProgress READ chunkProgress NOTIFY stateChanged)
    Q_PROPERTY(QString lastInvite READ lastInvite NOTIFY stateChanged)
    Q_PROPERTY(QString activeChannel READ activeChannel NOTIFY channelsChanged)
    Q_PROPERTY(QString activeChannelName READ activeChannelName NOTIFY channelsChanged)
    Q_PROPERTY(QString defaultChannelName READ defaultChannelName NOTIFY channelsChanged)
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
    Q_PROPERTY(bool screenWatching READ screenWatching NOTIFY mediaStateChanged)
    Q_PROPERTY(QString screenTargetLabel READ screenTargetLabel NOTIFY mediaStateChanged)
    Q_PROPERTY(QString screenInfo READ screenInfo NOTIFY mediaStateChanged)
    Q_PROPERTY(bool forzaStreaming READ forzaStreaming NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaUdpListening READ forzaUdpListening NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaDemoActive READ forzaDemoActive NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaDemoDual READ forzaDemoDual NOTIFY forzaStateChanged)
    Q_PROPERTY(int forzaDemoHz READ forzaDemoHz NOTIFY forzaStateChanged)
    Q_PROPERTY(int forzaDriverCount READ forzaDriverCount NOTIFY forzaStateChanged)
    Q_PROPERTY(qulonglong forzaPacketsTotal READ forzaPacketsTotal NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaUseImperial READ forzaUseImperial NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaRecording READ forzaRecording NOTIFY forzaStateChanged)
    Q_PROPERTY(bool forzaAutoReset READ forzaAutoReset WRITE setForzaAutoReset NOTIFY forzaStateChanged)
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

    // Persisted layout & HUD preferences (synced with ui-state.json, preserving unknown keys)
    Q_PROPERTY(double leftPaneWidth READ leftPaneWidth WRITE setLeftPaneWidth NOTIFY layoutChanged)
    Q_PROPERTY(double leftChannelsHeight READ leftChannelsHeight WRITE setLeftChannelsHeight NOTIFY layoutChanged)
    Q_PROPERTY(double rightPaneWidth READ rightPaneWidth WRITE setRightPaneWidth NOTIFY layoutChanged)
    Q_PROPERTY(bool leftPaneCollapsed READ leftPaneCollapsed WRITE setLeftPaneCollapsed NOTIFY layoutChanged)
    Q_PROPERTY(bool rightPaneCollapsed READ rightPaneCollapsed WRITE setRightPaneCollapsed NOTIFY layoutChanged)
    Q_PROPERTY(double forzaSplitRatio READ forzaSplitRatio WRITE setForzaSplitRatio NOTIFY layoutChanged)
    Q_PROPERTY(bool forzaChatMirrored READ forzaChatMirrored WRITE setForzaChatMirrored NOTIFY layoutChanged)
    Q_PROPERTY(QString forzaHudLayout READ forzaHudLayout WRITE setForzaHudLayout NOTIFY layoutChanged)
    Q_PROPERTY(double forzaHudOpacity READ forzaHudOpacity WRITE setForzaHudOpacity NOTIFY layoutChanged)
    Q_PROPERTY(bool forzaHudLocked READ forzaHudLocked WRITE setForzaHudLocked NOTIFY layoutChanged)
    Q_PROPERTY(bool forzaHudShowMinimap READ forzaHudShowMinimap WRITE setForzaHudShowMinimap NOTIFY layoutChanged)
    Q_PROPERTY(QString accentColor READ accentColor WRITE setAccentColor NOTIFY layoutChanged)
    Q_PROPERTY(QVariantMap theme READ themeTokens NOTIFY layoutChanged)
    Q_PROPERTY(QVariantList accentPresets READ accentPresets CONSTANT)
    Q_PROPERTY(QVariantMap gameState READ gameState NOTIFY gameStateChanged)
    Q_PROPERTY(bool gameTurnAlert READ gameTurnAlert NOTIFY gameStateChanged)

public:
    explicit WireLoomBridge(const QString& socketPath, QObject* parent = nullptr);

    QString connectionStatus() const;
    QString connectionStatusColor() const;
    QString nodeSummary() const;
    QString localDisplayName() const { return m_localDisplayName; }
    QString telemetrySummary() const;
    QString actionBanner() const { return m_actionBanner; }
    QString chunkProgress() const { return m_chunkProgress; }
    QString lastInvite() const { return m_lastInvite; }
    QString activeChannel() const { return m_activeChannel; }
    QString activeChannelName() const;
    QString defaultChannelName() const;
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
    bool screenWatching() const { return m_screenWatching; }
    QString screenTargetLabel() const;
    QString screenInfo() const;
    bool forzaStreaming() const { return m_forzaStreaming; }
    bool forzaUdpListening() const { return m_forzaUdpListening; }
    bool forzaDemoActive() const { return m_forzaDemoActive; }
    bool forzaDemoDual() const { return m_forzaDemoDual; }
    int forzaDemoHz() const { return m_forzaDemoHz; }
    int forzaDriverCount() const { return m_forzaDriverCount; }
    qulonglong forzaPacketsTotal() const { return m_forzaPacketsTotal; }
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

    double leftPaneWidth() const { return m_leftPaneWidth; }
    void setLeftPaneWidth(double w);
    double leftChannelsHeight() const { return m_leftChannelsHeight; }
    void setLeftChannelsHeight(double h);
    double rightPaneWidth() const { return m_rightPaneWidth; }
    void setRightPaneWidth(double w);
    bool leftPaneCollapsed() const { return m_leftPaneCollapsed; }
    void setLeftPaneCollapsed(bool c);
    bool rightPaneCollapsed() const { return m_rightPaneCollapsed; }
    void setRightPaneCollapsed(bool c);
    double forzaSplitRatio() const { return m_forzaSplitRatio; }
    void setForzaSplitRatio(double r);
    bool forzaChatMirrored() const { return m_forzaChatMirrored; }
    void setForzaChatMirrored(bool m);
    QString forzaHudLayout() const { return m_forzaHudLayout; }
    void setForzaHudLayout(const QString& l);
    double forzaHudOpacity() const { return m_forzaHudOpacity; }
    void setForzaHudOpacity(double o);
    bool forzaHudLocked() const { return m_forzaHudLocked; }
    void setForzaHudLocked(bool l);
    bool forzaHudShowMinimap() const { return m_forzaHudShowMinimap; }
    void setForzaHudShowMinimap(bool m);
    QString accentColor() const { return m_accentColor; }
    void setAccentColor(const QString& hex);
    QVariantMap themeTokens() const;
    QVariantList accentPresets() const;

    Q_INVOKABLE void saveLayoutState() const;
    Q_INVOKABLE void resetLayout();
    Q_INVOKABLE void copyVersionInfo();
    QVariantMap gameState() const { return m_gameState; }
    bool gameTurnAlert() const { return m_gameTurnAlert; }
    Q_INVOKABLE void gameAction(const QString& action, const QString& gameId = QString(), int fromSq = 0, int toSq = 0, int intArg = 0, bool boolArg = false, const QString& textArg = QString(), const QString& targetHex = QString());

    Q_INVOKABLE void reconnect();
    Q_INVOKABLE void refreshAll(const QString& searchQuery = QString(), bool refreshAdapters = false);
    Q_INVOKABLE void refreshAdapters(bool refresh = true);
    Q_INVOKABLE void refreshFiles();
    Q_INVOKABLE void selectChannel(const QString& channelId);
    Q_INVOKABLE void createChannel(const QString& rawName);
    Q_INVOKABLE void renameChannel(const QString& channelId, const QString& newName);
    Q_INVOKABLE void deleteChannel(const QString& channelId, bool moveMessagesToGeneral);
    Q_INVOKABLE void sendMessage(const QString& text, const QString& replyToEventIdHex = QString(), const QString& localImagePath = QString());
    Q_INVOKABLE void sendMessageMulti(const QString& text, const QString& replyToEventIdHex, const QStringList& localAttachmentPaths);
    Q_INVOKABLE bool saveFileCopy(const QString& srcPath, const QString& destUrlOrPath);
    Q_INVOKABLE bool isLikelyImagePath(const QString& path) const;
    Q_INVOKABLE QString basenameOf(const QString& path) const;
    Q_INVOKABLE QString toLocalFilePath(const QString& urlOrPath) const;
    Q_INVOKABLE void loadOlderMessages();
    Q_INVOKABLE void setDisplayName(const QString& displayName);
    Q_INVOKABLE void setAvatar(const QString& localPath);
    QString selfAvatarPath() const { return m_selfAvatarPath; }
    QString selfAvatarBg() const;
    QString selfAvatarFg() const;
    Q_INVOKABLE void openLocalFile(const QString& path) const;
    Q_INVOKABLE void editMessage(const QString& eventIdHex, const QString& newBody);
    Q_INVOKABLE void deleteMessage(const QString& eventIdHex);
    Q_INVOKABLE void putFile(const QString& localPath);
    Q_INVOKABLE void fetchFile(const QString& fileIdHex, const QString& filename);
    Q_INVOKABLE void getFileStatus(const QString& fileIdHex);
    Q_INVOKABLE void initCluster();
    Q_INVOKABLE void createInvite();
    Q_INVOKABLE void joinCluster(const QString& inviteCode);
    Q_INVOKABLE void addPeer(const QString& rawSpec);
    Q_INVOKABLE void updateLocalEndpoints(const QString& csvEndpoints);
    Q_INVOKABLE void reconnectPeers();
    Q_INVOKABLE void selectBindAdapter(const QString& adapterIdOrIp);
    Q_INVOKABLE void setAdapterOverride(const QString& adapterIdOrName, int kindEnum);
    Q_INVOKABLE void voiceAction(const QString& action);
    Q_INVOKABLE void setVoiceMasterVolume(double volume);
    Q_INVOKABLE void setVoiceVadThreshold(double db);
    Q_INVOKABLE void setVoiceQuality(const QString& preset);
    Q_INVOKABLE void setVoicePttPressed(bool pressed);
    Q_INVOKABLE void setPeerMix(const QString& nodeIdHex, double volume, bool localMuted);
    Q_INVOKABLE void cycleScreenTarget();
    Q_INVOKABLE void watchPeerScreen(const QString& nodeIdHex, const QString& label, int bitrateMbps = 50, int fps = 60);
    Q_INVOKABLE void screenShareAction(const QString& action, int bitrateMbps = 50, int fps = 60);
    Q_INVOKABLE void forzaAction(const QString& action, int demoHz = 120, bool hasImperial = false, bool useImperial = false, const QString& gameProfile = QString(), bool hasRecording = false, bool recording = false);
    bool forzaAutoReset() const { return m_forzaAutoReset; }
    Q_INVOKABLE void setForzaAutoReset(bool enabled);
    Q_INVOKABLE void forzaSetDemoHz(int demoHz);
    Q_INVOKABLE void forzaSelectDrivers(const QString& primaryId, const QString& secondaryId);
    Q_INVOKABLE void forzaSetCarName(int carOrdinal, const QString& customName);
    Q_INVOKABLE void forzaSetDriverAlias(const QString& driverId, const QString& customName);
    Q_INVOKABLE void forzaSetUdpPorts(const QString& csvPorts);
    Q_INVOKABLE void launchForzaHud(bool resetPos = false);
    Q_INVOKABLE void diagnoseRoutes();
    Q_INVOKABLE void copyToClipboard(const QString& text, bool isCode = false);
    Q_INVOKABLE QString clipboardText() const;
    Q_INVOKABLE QString pasteImageFromClipboard() const;
    Q_INVOKABLE void openUrl(const QString& url) const;
    Q_INVOKABLE void deleteFile(const QString& fileIdHex);
    Q_INVOKABLE void removePeer(const QString& nodeIdHex);
    Q_INVOKABLE QVariantMap getChannelScroll(const QString& channelId) const;
    Q_INVOKABLE void saveChannelScroll(const QString& channelId, bool atBottom, double fraction);
    Q_INVOKABLE QVariantMap loadWindowState() const;
    Q_INVOKABLE void scheduleWindowStateSave(double width, double height, bool maximized);
    Q_INVOKABLE void flushWindowState(double width, double height, bool maximized);
    Q_INVOKABLE void dismissChannelNotifications(const QString& channelId);
    Q_INVOKABLE void setWindowReadState(bool active, bool atBottom, bool chatVisible = true);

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
    void gameStateChanged();
    void routeDiagChanged();
    void languageChanged();
    void layoutChanged();

private Q_SLOTS:
    void onEnvelopeReceived(QByteArray raw);
    void onDisconnected(QString reason);

private:
    void loadUiState();
    void saveUiState() const;
    void clampLayout();
    void sendNativeNotification(const QString& sender, const QString& channelId, const QString& body);
    void sendRequest(const wireloom::ipc::v1::Request& req);
    void handleResponse(const wireloom::ipc::v1::Response& resp);
    void handleEvent(const wireloom::ipc::v1::Event& ev);
    QVariantMap messageToVariant(const wireloom::ipc::v1::ChatMessage& m) const;
    void applyGameStateSnapshot(const wireloom::ipc::v1::GameStateSnapshot& s);

    void spawnTrackedViewer(const QString& targetPeerHex);

    QString m_socketPath;
    UnixDomainChannel m_channel;
    uint64_t m_nextCorrId = 2;

    mutable QJsonObject m_rawUiStateJson;
    QString m_languagePref = QStringLiteral("auto");
    QJsonObject m_channelScrollState;

    double m_leftPaneWidth = 250.0;
    double m_leftChannelsHeight = 150.0;
    double m_rightPaneWidth = 330.0;
    bool m_leftPaneCollapsed = false;
    bool m_rightPaneCollapsed = false;
    double m_forzaSplitRatio = 0.66;
    bool m_forzaChatMirrored = false;
    QString m_forzaHudLayout = QStringLiteral("standard");
    double m_forzaHudOpacity = 0.85;
    bool m_forzaHudLocked = false;
    bool m_forzaHudShowMinimap = true;
    QString m_accentColor = QStringLiteral("#52525B");

    QString m_connectedVersion;
    QString m_offlineReason;
    QString m_nodeSummary;
    QString m_localDisplayName;
    QString m_selfNodeIdHex;
    QString m_selfAvatarPath;
    QHash<QString, QString> m_peerAvatarMap;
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
    QString m_screenTargetNodeIdHex;
    QString m_screenTargetLabel;
    QString m_screenCodec;
    uint32_t m_screenMtu = 1408;
    bool m_screenZeroCopy = false;
    bool m_forzaStreaming = false;
    bool m_forzaUdpListening = false;
    bool m_forzaDemoActive = false;
    bool m_forzaDemoDual = false;
    int m_forzaDemoHz = 120;
    int m_forzaDriverCount = 0;
    qulonglong m_forzaPacketsTotal = 0;
    bool m_forzaUseImperial = false;
    bool m_forzaRecording = false;
    bool m_forzaAutoReset = true;
    QString m_forzaGameProfile = QStringLiteral("auto");
    QString m_forzaShmPath;
    QString m_forzaUdpPortsText = QStringLiteral("5300,5555");
    QString m_routeDiagSummary;
    QString m_routeDiagJson;
    bool m_routeHasHijack = false;
    QVariantMap m_gameState;
    bool m_gameTurnAlert = false;
    bool m_windowActive = true;
    bool m_chatAtBottom = true;
    bool m_chatVisible = true;
    QHash<QString, QList<uint>> m_activeNotifIds;
    QTimer m_refreshCoalesceTimer;
    QTimer m_winStateSaveTimer;
};
