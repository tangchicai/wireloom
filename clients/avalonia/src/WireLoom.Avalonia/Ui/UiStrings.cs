using System.Globalization;

namespace WireLoom.Avalonia.Ui;

public enum LanguagePref
{
    Auto,
    EnUs,
    ZhHans
}

public enum UiLocale
{
    EnUs,
    ZhHans
}

public sealed class UiStrings
{
    public UiLocale Locale { get; init; }
    public string ConnectingDaemon { get; init; } = "";
    public string Reconnecting { get; init; } = "";
    public string Connected { get; init; } = "";
    public string Offline { get; init; } = "";
    public string NotConnected { get; init; } = "";
    public string Reconnect { get; init; } = "";
    public string Refresh { get; init; } = "";
    public string Channels { get; init; } = "";
    public string NewChannelPlaceholder { get; init; } = "";
    public string PeersHeader { get; init; } = "";
    public string Dial { get; init; } = "";
    public string SelfSuffix { get; init; } = "";
    public string RoleFull { get; init; } = "";
    public string RoleLight { get; init; } = "";
    public string InitCluster { get; init; } = "";
    public string NewInvite { get; init; } = "";
    public string CopyInvite { get; init; } = "";
    public string InviteOutputPlaceholder { get; init; } = "";
    public string InvitePastePlaceholder { get; init; } = "";
    public string Join { get; init; } = "";
    public string ChatHeaderSuffix { get; init; } = "";
    public string DeleteChannelBtn { get; init; } = "";
    public string DeleteChannelPromptPrefix { get; init; } = "";
    public string KeepMessagesGeneral { get; init; } = "";
    public string DeleteMessages { get; init; } = "";
    public string Cancel { get; init; } = "";
    public string ConfirmAction { get; init; } = "";
    public string SearchPlaceholder { get; init; } = "";
    public string Search { get; init; } = "";
    public string ComposerPlaceholder { get; init; } = "";
    public string Send { get; init; } = "";
    public string Save { get; init; } = "";
    public string Edit { get; init; } = "";
    public string Delete { get; init; } = "";
    public string CancelEdit { get; init; } = "";
    public string EditingPrefix { get; init; } = "";
    public string MsgDeleted { get; init; } = "";
    public string TagDeleted { get; init; } = "";
    public string TagEdited { get; init; } = "";
    public string MenuCopy { get; init; } = "";
    public string MenuCopyMessage { get; init; } = "";
    public string MenuCopyCode { get; init; } = "";
    public string MenuCut { get; init; } = "";
    public string MenuPaste { get; init; } = "";
    public string MenuSelectAll { get; init; } = "";
    public string MenuUndo { get; init; } = "";
    public string MenuRedo { get; init; } = "";
    public string MenuToggleTimestamp { get; init; } = "";
    public string CodeCopied { get; init; } = "";
    public string TextCopied { get; init; } = "";
    public string JumpToBottom { get; init; } = "";
    // v1.1.0 Nav & Menus
    public string NavChat { get; init; } = "";
    public string NavForza { get; init; } = "";
    public string NavGames { get; init; } = "";
    public string NavFiles { get; init; } = "";
    public string NavSettings { get; init; } = "";
    public string MenuChannel { get; init; } = "";
    public string MenuCluster { get; init; } = "";
    public string MenuVoice { get; init; } = "";
    public string MenuScreen { get; init; } = "";
    public string MenuForza { get; init; } = "";
    public string MenuMore { get; init; } = "";
    public string ToggleLeftPane { get; init; } = "";
    public string ToggleRightPane { get; init; } = "";
    public string ResetLayout { get; init; } = "";
    public string FilesHeader { get; init; } = "";
    public string UploadPlaceholder { get; init; } = "";
    public string PickFile { get; init; } = "";
    public string Upload { get; init; } = "";
    public string Fetch { get; init; } = "";
    public string InspectFileStatus { get; init; } = "";
    public string VoiceHeader { get; init; } = "";
    public string VoiceStatePrefix { get; init; } = "";
    public string VoiceInRoom { get; init; } = "";
    public string VoiceOff { get; init; } = "";
    public string MicPrefix { get; init; } = "";
    public string MicMuted { get; init; } = "";
    public string MicLive { get; init; } = "";
    public string JoinVoice { get; init; } = "";
    public string LeaveVoice { get; init; } = "";
    public string Mute { get; init; } = "";
    public string Unmute { get; init; } = "";
    public string SyncVoiceState { get; init; } = "";
    public string ScreenHeader { get; init; } = "";
    public string ScreenIdle { get; init; } = "";
    public string ScreenSharing { get; init; } = "";
    public string ScreenWatching { get; init; } = "";
    public string TargetPrefix { get; init; } = "";
    public string TargetAllPeers { get; init; } = "";
    public string SwitchTarget { get; init; } = "";
    public string BitrateLabel { get; init; } = "";
    public string FpsLabel { get; init; } = "";
    public string StartShareShort { get; init; } = "";
    public string StopShareShort { get; init; } = "";
    public string WatchViewer { get; init; } = "";
    public string StopWatching { get; init; } = "";
    public string SharePortal { get; init; } = "";
    public string ShareTest { get; init; } = "";
    public string RequestPli { get; init; } = "";
    public string SyncScreenState { get; init; } = "";
    public string NetworkHeader { get; init; } = "";
    public string AutoBind { get; init; } = "";
    public string Bind { get; init; } = "";
    public string AdapterProxyExcluded { get; init; } = "";
    public string AdapterUp { get; init; } = "";
    public string AdapterDown { get; init; } = "";
    public string OverrideAdapter { get; init; } = "";
    public string ClearOverride { get; init; } = "";
    public string AdapterKindWireguard { get; init; } = "";
    public string AdapterKindLan { get; init; } = "";
    public string AdapterKindProxy { get; init; } = "";
    public string AdapterKindBridge { get; init; } = "";
    public string AdapterKindLoopback { get; init; } = "";
    public string AdapterKindOther { get; init; } = "";
    public string PeerStateOnline { get; init; } = "";
    public string PeerStateConnecting { get; init; } = "";
    public string PeerStateOffline { get; init; } = "";
    public string AddPeer { get; init; } = "";
    public string AddPeerHint { get; init; } = "";
    public string CopyPeerInfo { get; init; } = "";
    public string WatchPeerScreen { get; init; } = "";
    public string PeerVoiceMix { get; init; } = "";
    public string UpdateEndpoints { get; init; } = "";
    public string UpdateEndpointsHint { get; init; } = "";
    public string SettingsHeader { get; init; } = "";
    public string LanguageLabel { get; init; } = "";
    public string LangAuto { get; init; } = "";
    public string LangEnUs { get; init; } = "";
    public string LangZhHans { get; init; } = "";
    public string SettingsSaved { get; init; } = "";
    public string SettingsNotificationsNote { get; init; } = "";
    public string SettingsShortcutsNote { get; init; } = "";
    public string RouteDiagHeader { get; init; } = "";
    public string DiagnoseRoutes { get; init; } = "";
    public string CopySnippet { get; init; } = "";
    public string TelemetryIdle { get; init; } = "";
    public string NotifyNewMessage { get; init; } = "";
    public string Reply { get; init; } = "";
    public string ReplyingTo { get; init; } = "";
    public string CancelReply { get; init; } = "";
    public string LoadOlderMessages { get; init; } = "";
    public string SendImage { get; init; } = "";
    public string AttachFile { get; init; } = "";
    public string AccentColorHeader { get; init; } = "";
    public string AccentCustomPlaceholder { get; init; } = "";
    public string AccentApply { get; init; } = "";
    public string SaveFile { get; init; } = "";
    public string OpenFile { get; init; } = "";
    public string AttachmentDownloading { get; init; } = "";
    public string ImageTooLargeNote { get; init; } = "";
    public string ExpandComposer { get; init; } = "";
    public string CollapseComposer { get; init; } = "";
    public string SidebarFilterPlaceholder { get; init; } = "";
    public string CreateChannelTitle { get; init; } = "";
    public string CreateBtn { get; init; } = "";
    public string PeerDetailLink { get; init; } = "";
    public string PeerDetailEndpoint { get; init; } = "";
    public string PeerDetailFingerprint { get; init; } = "";
    public string CopyPeerAddress { get; init; } = "";
    public string RenameChannel { get; init; } = "";
    public string RenameChannelTitle { get; init; } = "";
    public string RenameChannelPlaceholder { get; init; } = "";
    public string ChannelManageSubmenu { get; init; } = "";
    public string DefaultChannelNoDeleteTip { get; init; } = "";
    public string DeleteChannelMergePrefix { get; init; } = "";
    public string ConfirmDeleteChannelBtn { get; init; } = "";
    public string LightboxSaveOriginal { get; init; } = "";
    public string LightboxOpenExternal { get; init; } = "";
    public string LightboxClose { get; init; } = "";
    public string LightboxSavedPrefix { get; init; } = "";
    public string MaxAttachmentsReached { get; init; } = "";
    public string ImageAttachedPrefix { get; init; } = "";
    public string ImageLoading { get; init; } = "";
    public string DisplayNameLabel { get; init; } = "";
    public string DisplayNamePlaceholder { get; init; } = "";
    public string SaveDisplayName { get; init; } = "";
    public string DeleteFile { get; init; } = "";
    public string RemovePeer { get; init; } = "";
    public string PasteImageHint { get; init; } = "";
    // Voice Advanced & Per-Peer Mix
    public string Deafen { get; init; } = "";
    public string Undeafen { get; init; } = "";
    public string PttMode { get; init; } = "";
    public string PttHold { get; init; } = "";
    public string MasterVolume { get; init; } = "";
    public string VadThreshold { get; init; } = "";
    public string VoiceQuality { get; init; } = "";
    public string PeerMixHeader { get; init; } = "";
    public string PeerMixEmpty { get; init; } = "";
    // Version & About
    public string VersionHeader { get; init; } = "";
    public string GuiVersionLabel { get; init; } = "";
    public string CoreVersionLabel { get; init; } = "";
    public string RuntimeLabel { get; init; } = "";
    public string CopyVersion { get; init; } = "";
    // 6 Danger confirmations
    public string ConfirmDeleteMessage { get; init; } = "";
    public string ConfirmDeleteFile { get; init; } = "";
    public string ConfirmRemovePeer { get; init; } = "";
    public string ConfirmInitCluster { get; init; } = "";
    public string ConfirmResetForza { get; init; } = "";
    // Forza Homealo Parity + Canvas i18n
    public string ForzaProfile { get; init; } = "";
    public string ForzaCsvRecord { get; init; } = "";
    public string ForzaCsvStop { get; init; } = "";
    public string ForzaEditCar { get; init; } = "";
    public string ForzaEditDriver { get; init; } = "";
    public string ForzaAutoFollow { get; init; } = "";
    public string ForzaSingleMode { get; init; } = "";
    public string ForzaDualPkMode { get; init; } = "";
    public string ForzaSwapPk { get; init; } = "";
    public string ForzaUdpStart { get; init; } = "";
    public string ForzaUdpStop { get; init; } = "";
    public string ForzaDemoSingle { get; init; } = "";
    public string ForzaDemoDual { get; init; } = "";
    public string ForzaDemoStop { get; init; } = "";
    public string ForzaUdpPorts { get; init; } = "";
    public string ForzaApply { get; init; } = "";
    public string ForzaHudLaunch { get; init; } = "";
    public string ForzaHudLayout { get; init; } = "";
    public string ForzaHudOpacity { get; init; } = "";
    public string ForzaHudLock { get; init; } = "";
    public string ForzaHudMinimap { get; init; } = "";
    public string ForzaHudResetPos { get; init; } = "";
    public string ForzaSendReport { get; init; } = "";
    public string ForzaMirrorChat { get; init; } = "";
    public string ForzaReset { get; init; } = "";
    public string ForzaAutoReset { get; init; } = "";
    public string ForzaAutoResetTriggered { get; init; } = "";
    public string ForzaSyncState { get; init; } = "";
    public string ForzaPanelSplit { get; init; } = "";
    public string ForzaPanelMap { get; init; } = "";
    public string ForzaPanelChart { get; init; } = "";
    public string ForzaPanelPro { get; init; } = "";
    public string ForzaWaitingSignal { get; init; } = "";
    public string ForzaWaitingHint { get; init; } = "";
    public string ForzaTimingDynamics { get; init; } = "";
    public string ForzaTopSpeed { get; init; } = "";
    public string ForzaPeakG { get; init; } = "";
    public string ForzaDriftPeak { get; init; } = "";
    public string ForzaAirCurPeak { get; init; } = "";
    public string ForzaBestLap { get; init; } = "";
    public string ForzaCurLap { get; init; } = "";
    public string ForzaTiresTitle { get; init; } = "";
    public string ForzaTrackTitle { get; init; } = "";
    public string ForzaDualTrackTitle { get; init; } = "";
    public string ForzaProLabTitle { get; init; } = "";
    public string ForzaPos { get; init; } = "";
    public string ForzaLap { get; init; } = "";
    public string ForzaFuel { get; init; } = "";
    public string ForzaDist { get; init; } = "";
    public string ForzaFl { get; init; } = "";
    public string ForzaFr { get; init; } = "";
    public string ForzaRl { get; init; } = "";
    public string ForzaRr { get; init; } = "";
    public string ForzaThr { get; init; } = "";
    public string ForzaBrk { get; init; } = "";
    public string ForzaClu { get; init; } = "";
    public string ForzaHbk { get; init; } = "";
    public string AvatarHeader { get; init; } = "";
    public string UploadAvatar { get; init; } = "";
    public string ResetAvatar { get; init; } = "";
    public string WinMenuRestore { get; init; } = "";
    public string WinMenuMaximize { get; init; } = "";
    public string WinMenuMinimize { get; init; } = "";
    public string WinMenuClose { get; init; } = "";
    // Mini-Games (Yijie Xiangqi + Gomoku 15x15)
    public string GameXiangqi { get; init; } = "";
    public string GameGomoku { get; init; } = "";
    public string GameModeAi { get; init; } = "";
    public string GameModeLocal { get; init; } = "";
    public string GameModeOnline { get; init; } = "";
    public string XqNormal { get; init; } = "";
    public string XqSemiBlind { get; init; } = "";
    public string XqFullBlind { get; init; } = "";
    public string GmFreestyle { get; init; } = "";
    public string GmRenju { get; init; } = "";
    public string GameSideRed { get; init; } = "";
    public string GameSideBlack { get; init; } = "";
    public string GameSideWhite { get; init; } = "";
    public string GameAutoAssist { get; init; } = "";
    public string GameNew { get; init; } = "";
    public string GameFlip { get; init; } = "";
    public string GameUndo { get; init; } = "";
    public string GameHint { get; init; } = "";
    public string GamePlayBest { get; init; } = "";
    public string GameSave { get; init; } = "";
    public string GameLoad { get; init; } = "";
    public string GameDraw { get; init; } = "";
    public string GameResign { get; init; } = "";
    public string GameTabAssist { get; init; } = "";
    public string GameTabMoves { get; init; } = "";
    public string GameTabReview { get; init; } = "";
    public string GameTabSaves { get; init; } = "";
    public string GameTogglePanel { get; init; } = "";
    public string GameToggleChat { get; init; } = "";
    public string GameOnlineInvite { get; init; } = "";
    public string GameOnlineJoin { get; init; } = "";
    public string GameOnlineWatch { get; init; } = "";
    public string GameOnlineLeave { get; init; } = "";
    public string GameSendToChat { get; init; } = "";
    public string GameStartReview { get; init; } = "";
    public string GameCancelReview { get; init; } = "";
    public string GameLiveBoard { get; init; } = "";
    public string GameAntiCheat { get; init; } = "";
    public string GameThinking { get; init; } = "";
    public string GameInCheck { get; init; } = "";
    public string GamePvLabel { get; init; } = "";
    public string GameNoSaves { get; init; } = "";
    public string GameNoMoves { get; init; } = "";

    public string AdapterKindLabel(int protoKind) => protoKind switch
    {
        1 => AdapterKindProxy,
        2 => AdapterKindWireguard,
        3 => AdapterKindLan,
        4 => AdapterKindBridge,
        5 => AdapterKindLoopback,
        _ => AdapterKindOther
    };

    public string PeerStateLabel(int protoState) => protoState switch
    {
        3 => PeerStateOnline,
        2 => PeerStateConnecting,
        _ => PeerStateOffline
    };

    public static readonly UiStrings EnUs = new()
    {
        Locale = UiLocale.EnUs,
        ConnectingDaemon = "Connecting to wireloomd...",
        Reconnecting = "Reconnecting...",
        Connected = "Connected",
        Offline = "Offline",
        NotConnected = "Not connected",
        Reconnect = "Reconnect",
        Refresh = "Refresh",
        Channels = "Channels",
        NewChannelPlaceholder = "new-channel",
        PeersHeader = "Peers (WireGuard / PEX)",
        Dial = "Dial",
        SelfSuffix = "(self)",
        RoleFull = "FULL",
        RoleLight = "LIGHT",
        InitCluster = "Init Cluster",
        NewInvite = "New Invite",
        CopyInvite = "Copy Latest Invite",
        InviteOutputPlaceholder = "Generated wl1:... invite",
        InvitePastePlaceholder = "Paste wl1:... invite",
        Join = "Join Cluster",
        ChatHeaderSuffix = "Local-First OpLog Chat",
        DeleteChannelBtn = "Delete Channel",
        DeleteChannelPromptPrefix = "Delete",
        KeepMessagesGeneral = "Keep -> #general",
        DeleteMessages = "Delete Messages",
        Cancel = "Cancel",
        ConfirmAction = "Confirm",
        SearchPlaceholder = "Search messages (FTS5)...",
        Search = "Search",
        ComposerPlaceholder = "Write a message (Enter to send, Shift+Enter for newline, Markdown supported)...",
        Send = "Send",
        Save = "Save",
        Edit = "Edit",
        Delete = "Delete",
        CancelEdit = "Cancel Edit",
        EditingPrefix = "Editing message",
        MsgDeleted = "<deleted>",
        TagDeleted = "[deleted]",
        TagEdited = "(edited)",
        MenuCopy = "Copy",
        MenuCopyMessage = "Copy Message",
        MenuCopyCode = "Copy Code",
        MenuCut = "Cut",
        MenuPaste = "Paste",
        MenuSelectAll = "Select All",
        MenuUndo = "Undo",
        MenuRedo = "Redo",
        MenuToggleTimestamp = "Toggle Full Timestamp",
        CodeCopied = "Code copied to clipboard",
        TextCopied = "Copied to clipboard",
        JumpToBottom = "Jump to latest",
        NavChat = "Chat",
        NavForza = "Forza",
        NavGames = "Games",
        NavFiles = "Files",
        NavSettings = "Settings",
        MenuChannel = "Channel",
        MenuCluster = "Cluster",
        MenuVoice = "Voice",
        MenuScreen = "Screen",
        MenuForza = "Forza",
        MenuMore = "More",
        ToggleLeftPane = "Toggle Left Sidebar",
        ToggleRightPane = "Toggle Inspector Drawer",
        ResetLayout = "Reset Layout Sizes",
        FilesHeader = "Mini ChunkStore (BLAKE3 / RF=2)",
        UploadPlaceholder = "Local file path to upload...",
        PickFile = "Browse…",
        Upload = "Upload",
        Fetch = "Fetch",
        InspectFileStatus = "Inspect Chunk Status",
        VoiceHeader = "Opus Voice (P0 DSCP EF)",
        VoiceStatePrefix = "State",
        VoiceInRoom = "IN ROOM",
        VoiceOff = "OFF",
        MicPrefix = "Mic",
        MicMuted = "MUTED",
        MicLive = "LIVE",
        JoinVoice = "Join Voice",
        LeaveVoice = "Leave Voice",
        Mute = "Mute",
        Unmute = "Unmute",
        SyncVoiceState = "Refresh Voice State",
        ScreenHeader = "50 Mbps Screen Share (1408 MTU + RS-FEC)",
        ScreenIdle = "IDLE",
        ScreenSharing = "SHARING",
        ScreenWatching = "WATCHING",
        TargetPrefix = "Target",
        TargetAllPeers = "All Peers",
        SwitchTarget = "Switch Target",
        BitrateLabel = "Bitrate:",
        FpsLabel = "FPS:",
        StartShareShort = "Share",
        StopShareShort = "Stop Share",
        WatchViewer = "Watch",
        StopWatching = "Stop Watch",
        SharePortal = "Share via Native Portal",
        ShareTest = "Share Test Pattern",
        RequestPli = "Request PLI",
        SyncScreenState = "Refresh Screen State",
        NetworkHeader = "WireGuard & Adapter Classifier",
        AutoBind = "Auto",
        Bind = "Bind",
        AdapterProxyExcluded = "ProxyTun (EXCLUDED)",
        AdapterUp = "UP",
        AdapterDown = "DOWN",
        OverrideAdapter = "Override Classification…",
        ClearOverride = "Clear Override (Auto)",
        AdapterKindWireguard = "WireGuard",
        AdapterKindLan = "Physical LAN",
        AdapterKindProxy = "Proxy TUN",
        AdapterKindBridge = "Virtual Bridge",
        AdapterKindLoopback = "Loopback",
        AdapterKindOther = "Other",
        PeerStateOnline = "ONLINE",
        PeerStateConnecting = "CONNECTING",
        PeerStateOffline = "OFFLINE",
        AddPeer = "Add Peer Manually…",
        AddPeerHint = "Node ID (64 hex) | Name | host:port",
        CopyPeerInfo = "Copy Fingerprint & Endpoints",
        WatchPeerScreen = "Watch Peer Screen",
        PeerVoiceMix = "Peer Voice Mix…",
        UpdateEndpoints = "Update Endpoints…",
        UpdateEndpointsHint = "Comma-separated host:port endpoints",
        SettingsHeader = "Settings",
        LanguageLabel = "Interface Language",
        LangAuto = "Follow System (Auto)",
        LangEnUs = "English (en-US)",
        LangZhHans = "简体中文 (zh-Hans)",
        SettingsSaved = "Settings saved",
        SettingsNotificationsNote = "Notifications use native OS APIs only (system sounds & focus mode apply).",
        SettingsShortcutsNote = "Chat: Enter sends, Shift+Enter inserts newline, click timestamp to toggle full date/time.",
        RouteDiagHeader = "Route Health & sing-box Bypass",
        DiagnoseRoutes = "Diagnose Routes",
        CopySnippet = "Copy sing-box Snippet",
        TelemetryIdle = "Telemetry: Idle",
        NotifyNewMessage = "New message",
        Reply = "Reply",
        ReplyingTo = "Replying to",
        CancelReply = "Cancel Reply",
        LoadOlderMessages = "Load older messages",
        SendImage = "Attach",
        AttachFile = "Attach",
        AccentColorHeader = "Theme Accent Color",
        AccentCustomPlaceholder = "Custom #RRGGBB",
        AccentApply = "Apply",
        SaveFile = "Save",
        OpenFile = "Open",
        AttachmentDownloading = "Syncing attachment...",
        ImageTooLargeNote = "Image resolution too large — click to open externally",
        ExpandComposer = "Expand input",
        CollapseComposer = "Collapse input",
        SidebarFilterPlaceholder = "Filter channels & peers...",
        CreateChannelTitle = "New Channel",
        CreateBtn = "Create",
        PeerDetailLink = "Link",
        PeerDetailEndpoint = "Endpoint",
        PeerDetailFingerprint = "Fingerprint",
        CopyPeerAddress = "Copy Address",
        RenameChannel = "Rename Channel",
        RenameChannelTitle = "Rename Channel",
        RenameChannelPlaceholder = "New display name...",
        ChannelManageSubmenu = "Manage",
        DefaultChannelNoDeleteTip = "Default channel cannot be deleted; rename only",
        DeleteChannelMergePrefix = "Before deleting, merge chat history into default channel",
        ConfirmDeleteChannelBtn = "Confirm Delete",
        LightboxSaveOriginal = "Save Original",
        LightboxOpenExternal = "Open Externally",
        LightboxClose = "Close",
        LightboxSavedPrefix = "Saved to",
        MaxAttachmentsReached = "Up to 20 attachments per message",
        ImageAttachedPrefix = "Image attached",
        ImageLoading = "Loading image...",
        DisplayNameLabel = "Display Name",
        DisplayNamePlaceholder = "Enter new display name...",
        SaveDisplayName = "Save Name",
        DeleteFile = "Delete",
        RemovePeer = "Remove Peer",
        PasteImageHint = "Image / Ctrl+V",
        Deafen = "Deafen",
        Undeafen = "Undeafen",
        PttMode = "PTT Mode",
        PttHold = "Hold to Talk",
        MasterVolume = "Master Volume",
        VadThreshold = "VAD Threshold",
        VoiceQuality = "Voice Quality",
        PeerMixHeader = "Per-Peer Volume Mix",
        PeerMixEmpty = "No remote peers yet",
        VersionHeader = "About & Versions",
        GuiVersionLabel = "GUI",
        CoreVersionLabel = "Core",
        RuntimeLabel = "Runtime",
        CopyVersion = "Copy Version",
        ConfirmDeleteMessage = "Delete this message permanently?",
        ConfirmDeleteFile = "Delete this file from local ChunkStore?",
        ConfirmRemovePeer = "Remove this peer from local peer book?",
        ConfirmInitCluster = "Initialize a new cluster? Existing cluster state may be replaced.",
        ConfirmResetForza = "Reset Forza session stats and track trajectory?",
        ForzaProfile = "Profile",
        ForzaCsvRecord = "CSV Rec",
        ForzaCsvStop = "Stop CSV",
        ForzaEditCar = "Car Name",
        ForzaEditDriver = "Driver Alias",
        ForzaAutoFollow = "Auto Follow",
        ForzaSingleMode = "Single Car",
        ForzaDualPkMode = "Dual PK",
        ForzaSwapPk = "Swap A/B",
        ForzaUdpStart = "Listen UDP",
        ForzaUdpStop = "Stop UDP",
        ForzaDemoSingle = "Demo",
        ForzaDemoDual = "Demo PK",
        ForzaDemoStop = "Stop Demo",
        ForzaUdpPorts = "UDP Ports",
        ForzaApply = "Apply",
        ForzaHudLaunch = "Launch HUD",
        ForzaHudLayout = "HUD",
        ForzaHudOpacity = "Opacity",
        ForzaHudLock = "Click-Through Lock",
        ForzaHudMinimap = "Track Mini-Map",
        ForzaHudResetPos = "Reset HUD Position",
        ForzaSendReport = "Report",
        ForzaMirrorChat = "Mirror Chat",
        ForzaReset = "Reset Stats",
        ForzaAutoReset = "Auto Reset",
        ForzaAutoResetTriggered = "Track auto-reset",
        ForzaSyncState = "Sync Forza State",
        ForzaPanelSplit = "Split",
        ForzaPanelMap = "Map",
        ForzaPanelChart = "Chart",
        ForzaPanelPro = "Pro",
        ForzaWaitingSignal = "FORZA TELEMETRY IDLE (0% CPU)",
        ForzaWaitingHint = "Start UDP (FH6 :5555 / FH5 :5300) or Demo to render at native monitor VSync",
        ForzaTimingDynamics = "TIMING & DYNAMICS",
        ForzaTopSpeed = "TOP SPEED",
        ForzaPeakG = "PEAK G",
        ForzaDriftPeak = "DRIFT / PK",
        ForzaAirCurPeak = "AIR CUR/PK",
        ForzaBestLap = "BEST LAP",
        ForzaCurLap = "CUR LAP",
        ForzaTiresTitle = "TIRES (TEMP · SLIP · SUSP · WEAR)",
        ForzaTrackTitle = "TRACK TRAJECTORY",
        ForzaDualTrackTitle = "DUAL PK TRACK OVERLAY (A RED · B BLUE)",
        ForzaProLabTitle = "PRO ATTITUDE & CHASSIS LAB",
        ForzaPos = "POS",
        ForzaLap = "LAP",
        ForzaFuel = "FUEL",
        ForzaDist = "DIST",
        ForzaFl = "FL",
        ForzaFr = "FR",
        ForzaRl = "RL",
        ForzaRr = "RR",
        ForzaThr = "THR",
        ForzaBrk = "BRK",
        ForzaClu = "CLU",
        ForzaHbk = "HBK",
        AvatarHeader = "Avatar",
        UploadAvatar = "Upload Avatar",
        ResetAvatar = "Reset Default",
        WinMenuRestore = "Restore",
        WinMenuMaximize = "Maximize",
        WinMenuMinimize = "Minimize",
        WinMenuClose = "Close",
        GameXiangqi = "Xiangqi",
        GameGomoku = "Gomoku",
        GameModeAi = "vs AI (PIMC)",
        GameModeLocal = "Local 2P",
        GameModeOnline = "Channel Online",
        XqNormal = "Normal",
        XqSemiBlind = "Semi-Blind",
        XqFullBlind = "Full-Blind",
        GmFreestyle = "Freestyle",
        GmRenju = "Pro Renju",
        GameSideRed = "Play Red",
        GameSideBlack = "Play Black",
        GameSideWhite = "Play White",
        GameAutoAssist = "Auto Assist",
        GameNew = "New Game",
        GameFlip = "Flip",
        GameUndo = "Undo",
        GameHint = "+1 Hint",
        GamePlayBest = "Play Best",
        GameSave = "Save",
        GameLoad = "Load",
        GameDraw = "Draw",
        GameResign = "Resign",
        GameTabAssist = "AI Assist",
        GameTabMoves = "Moves",
        GameTabReview = "Review",
        GameTabSaves = "Saves",
        GameTogglePanel = "Panel",
        GameToggleChat = "Chat",
        GameOnlineInvite = "Create Room",
        GameOnlineJoin = "Join",
        GameOnlineWatch = "Watch",
        GameOnlineLeave = "Leave",
        GameSendToChat = "Post to Chat",
        GameStartReview = "Analyze Game",
        GameCancelReview = "Cancel",
        GameLiveBoard = "Back to Live",
        GameAntiCheat = "Online anti-cheat: AI Assist & Hints disabled until match ends.",
        GameThinking = "Thinking...",
        GameInCheck = "Check!",
        GamePvLabel = "Line (blind spoiler-safe):",
        GameNoSaves = "No saved games yet.",
        GameNoMoves = "No moves yet.",
    };

    public static readonly UiStrings ZhHans = new()
    {
        Locale = UiLocale.ZhHans,
        ConnectingDaemon = "正在连接 wireloomd...",
        Reconnecting = "正在重新连接...",
        Connected = "已连接",
        Offline = "离线",
        NotConnected = "未连接",
        Reconnect = "重连",
        Refresh = "刷新",
        Channels = "频道",
        NewChannelPlaceholder = "新建频道名",
        PeersHeader = "节点 (WireGuard / PEX)",
        Dial = "拨号重连",
        SelfSuffix = "（本机）",
        RoleFull = "完整节点",
        RoleLight = "轻节点",
        InitCluster = "初始化集群",
        NewInvite = "生成邀请码",
        CopyInvite = "复制最新邀请码",
        InviteOutputPlaceholder = "生成的 wl1:... 邀请码",
        InvitePastePlaceholder = "粘贴 wl1:... 邀请码",
        Join = "加入集群",
        ChatHeaderSuffix = "本地优先 OpLog 聊天",
        DeleteChannelBtn = "删除频道",
        DeleteChannelPromptPrefix = "确认删除频道",
        KeepMessagesGeneral = "保留消息到 #general",
        DeleteMessages = "同时删除消息",
        Cancel = "取消",
        ConfirmAction = "确认",
        SearchPlaceholder = "全文检索消息 (FTS5)...",
        Search = "搜索",
        ComposerPlaceholder = "输入消息（Enter 发送，Shift+Enter 换行，支持 Markdown 代码块）...",
        Send = "发送",
        Save = "保存",
        Edit = "编辑",
        Delete = "删除",
        CancelEdit = "取消编辑",
        EditingPrefix = "正在编辑消息",
        MsgDeleted = "<已删除>",
        TagDeleted = "[已删除]",
        TagEdited = "（已编辑）",
        MenuCopy = "复制",
        MenuCopyMessage = "复制消息",
        MenuCopyCode = "复制代码",
        MenuCut = "剪切",
        MenuPaste = "粘贴",
        MenuSelectAll = "全选",
        MenuUndo = "撤销",
        MenuRedo = "重做",
        MenuToggleTimestamp = "切换完整时间",
        CodeCopied = "代码已复制到剪贴板",
        TextCopied = "已复制到剪贴板",
        JumpToBottom = "跳转到底部",
        NavChat = "聊天",
        NavForza = "Forza",
        NavGames = "对弈",
        NavFiles = "文件",
        NavSettings = "设置",
        MenuChannel = "频道",
        MenuCluster = "集群",
        MenuVoice = "语音",
        MenuScreen = "投屏",
        MenuForza = "遥测",
        MenuMore = "更多",
        ToggleLeftPane = "显示/隐藏左侧栏",
        ToggleRightPane = "显示/隐藏右侧抽屉",
        ResetLayout = "重置布局尺寸",
        FilesHeader = "分布式分块存储 (BLAKE3 / RF=2)",
        UploadPlaceholder = "输入本地文件路径上传...",
        PickFile = "选择文件…",
        Upload = "上传",
        Fetch = "拉取",
        InspectFileStatus = "查看分块与副本状态",
        VoiceHeader = "Opus 语音 (P0 DSCP EF)",
        VoiceStatePrefix = "状态",
        VoiceInRoom = "通话中",
        VoiceOff = "未加入",
        MicPrefix = "麦克风",
        MicMuted = "已静音",
        MicLive = "已开启",
        JoinVoice = "加入语音",
        LeaveVoice = "退出语音",
        Mute = "静音",
        Unmute = "取消静音",
        SyncVoiceState = "刷新语音状态",
        ScreenHeader = "50 Mbps 屏幕共享 (1408 MTU + RS-FEC)",
        ScreenIdle = "空闲",
        ScreenSharing = "共享中",
        ScreenWatching = "观看中",
        TargetPrefix = "目标",
        TargetAllPeers = "所有节点",
        SwitchTarget = "切换目标",
        BitrateLabel = "码率：",
        FpsLabel = "帧率：",
        StartShareShort = "开始共享",
        StopShareShort = "停止共享",
        WatchViewer = "观看画面",
        StopWatching = "停止观看",
        SharePortal = "原生 Portal 共享",
        ShareTest = "发送诊断测试画面",
        RequestPli = "请求关键帧",
        SyncScreenState = "刷新投屏状态",
        NetworkHeader = "WireGuard 与网卡分类",
        AutoBind = "自动",
        Bind = "绑定",
        AdapterProxyExcluded = "代理虚拟网卡（已排除）",
        AdapterUp = "启用",
        AdapterDown = "未启用",
        OverrideAdapter = "强制覆盖网卡类型…",
        ClearOverride = "清除覆盖（自动识别）",
        AdapterKindWireguard = "WireGuard",
        AdapterKindLan = "物理局域网",
        AdapterKindProxy = "代理 TUN",
        AdapterKindBridge = "虚拟网桥",
        AdapterKindLoopback = "本机回环",
        AdapterKindOther = "其他网卡",
        PeerStateOnline = "在线",
        PeerStateConnecting = "连接中",
        PeerStateOffline = "离线",
        AddPeer = "手动添加节点…",
        AddPeerHint = "节点ID(64位十六进制) | 名称 | host:port",
        CopyPeerInfo = "复制指纹与端点",
        WatchPeerScreen = "观看该节点屏幕",
        PeerVoiceMix = "调整节点音量/静音…",
        UpdateEndpoints = "更新对外端点…",
        UpdateEndpointsHint = "逗号分隔的 host:port 端点",
        SettingsHeader = "设置",
        LanguageLabel = "界面语言",
        LangAuto = "跟随系统（自动）",
        LangEnUs = "English (en-US)",
        LangZhHans = "简体中文 (zh-Hans)",
        SettingsSaved = "设置已保存",
        SettingsNotificationsNote = "消息通知仅通过系统原生通知接口推送（遵循系统提示音与勿扰设置）。",
        SettingsShortcutsNote = "聊天快捷键：Enter 发送，Shift+Enter 换行，点击消息时间切换完整时间戳。",
        RouteDiagHeader = "路由健康诊断与 sing-box 旁路规则",
        DiagnoseRoutes = "诊断路由",
        CopySnippet = "复制 sing-box 片段",
        TelemetryIdle = "遥测：空闲",
        NotifyNewMessage = "新消息",
        Reply = "回复",
        ReplyingTo = "正在回复",
        CancelReply = "取消回复",
        LoadOlderMessages = "加载更早消息",
        SendImage = "附件",
        AttachFile = "附件",
        AccentColorHeader = "应用主题色",
        AccentCustomPlaceholder = "自定义 #RRGGBB",
        AccentApply = "应用",
        SaveFile = "保存",
        OpenFile = "打开",
        AttachmentDownloading = "正在同步附件...",
        ImageTooLargeNote = "图片分辨率过大，点击用外部程序打开",
        ExpandComposer = "展开输入",
        CollapseComposer = "收起输入",
        SidebarFilterPlaceholder = "筛选频道与节点...",
        CreateChannelTitle = "新建频道",
        CreateBtn = "创建",
        PeerDetailLink = "连接方式",
        PeerDetailEndpoint = "节点地址",
        PeerDetailFingerprint = "节点指纹",
        CopyPeerAddress = "复制地址",
        RenameChannel = "重命名频道",
        RenameChannelTitle = "重命名频道",
        RenameChannelPlaceholder = "输入新的频道显示名称...",
        ChannelManageSubmenu = "管理",
        DefaultChannelNoDeleteTip = "默认频道不可删除，仅支持重命名",
        DeleteChannelMergePrefix = "删除前将该频道的聊天记录合并导入到默认频道",
        ConfirmDeleteChannelBtn = "确认删除",
        LightboxSaveOriginal = "保存原图",
        LightboxOpenExternal = "外部打开",
        LightboxClose = "关闭",
        LightboxSavedPrefix = "已保存至",
        MaxAttachmentsReached = "单条消息最多附加 20 个文件",
        ImageAttachedPrefix = "已附加图片",
        ImageLoading = "正在同步图片...",
        DisplayNameLabel = "节点昵称",
        DisplayNamePlaceholder = "输入新的显示名称...",
        SaveDisplayName = "修改名字",
        DeleteFile = "删除",
        RemovePeer = "删除节点",
        PasteImageHint = "图片 / Ctrl+V",
        Deafen = "关闭听筒",
        Undeafen = "开启听筒",
        PttMode = "按键说话",
        PttHold = "按住说话",
        MasterVolume = "总音量",
        VadThreshold = "VAD 门限",
        VoiceQuality = "音质档位",
        PeerMixHeader = "成员独立混音",
        PeerMixEmpty = "暂无远端节点",
        VersionHeader = "关于与版本",
        GuiVersionLabel = "客户端",
        CoreVersionLabel = "核心服务",
        RuntimeLabel = "运行环境",
        CopyVersion = "复制版本信息",
        ConfirmDeleteMessage = "确认永久删除该消息？",
        ConfirmDeleteFile = "确认从本地 ChunkStore 删除该文件？",
        ConfirmRemovePeer = "确认从本地节点簿移除该节点？",
        ConfirmInitCluster = "确认初始化新集群？现有集群状态可能被替换。",
        ConfirmResetForza = "确认重置 Forza 统计数据与赛道轨迹？",
        ForzaProfile = "游戏配置",
        ForzaCsvRecord = "CSV 录制",
        ForzaCsvStop = "停止录制",
        ForzaEditCar = "改车型名",
        ForzaEditDriver = "改车手名",
        ForzaAutoFollow = "自动跟随",
        ForzaSingleMode = "单车仪表",
        ForzaDualPkMode = "双车 PK",
        ForzaSwapPk = "互换 A/B",
        ForzaUdpStart = "监听 UDP",
        ForzaUdpStop = "停止 UDP",
        ForzaDemoSingle = "单人演示",
        ForzaDemoDual = "双人 PK",
        ForzaDemoStop = "停止演示",
        ForzaUdpPorts = "UDP 端口",
        ForzaApply = "应用",
        ForzaHudLaunch = "启动 HUD",
        ForzaHudLayout = "HUD",
        ForzaHudOpacity = "透明度",
        ForzaHudLock = "锁定穿透",
        ForzaHudMinimap = "赛道小地图",
        ForzaHudResetPos = "重置 HUD 位置",
        ForzaSendReport = "发战报",
        ForzaMirrorChat = "左右镜像",
        ForzaReset = "重置统计",
        ForzaAutoReset = "自动重置",
        ForzaAutoResetTriggered = "已自动重置轨迹",
        ForzaSyncState = "同步遥测状态",
        ForzaPanelSplit = "分屏",
        ForzaPanelMap = "赛道",
        ForzaPanelChart = "曲线",
        ForzaPanelPro = "专业",
        ForzaWaitingSignal = "Forza 遥测空闲（0% CPU）",
        ForzaWaitingHint = "启动 UDP (FH6 :5555 / FH5 :5300) 或演示以激活原生显示器 VSync",
        ForzaTimingDynamics = "计时与动态状态",
        ForzaTopSpeed = "极速",
        ForzaPeakG = "峰值 G",
        ForzaDriftPeak = "漂移 / 峰值",
        ForzaAirCurPeak = "腾空 当前/峰值",
        ForzaBestLap = "最佳圈速",
        ForzaCurLap = "当前圈速",
        ForzaTiresTitle = "四轮状态（温度 · 滑移 · 悬架 · 磨损）",
        ForzaTrackTitle = "赛道轨迹",
        ForzaDualTrackTitle = "双车 PK 赛道叠加（A 红 · B 蓝）",
        ForzaProLabTitle = "车身姿态与底盘分析",
        ForzaPos = "排名",
        ForzaLap = "圈数",
        ForzaFuel = "油量",
        ForzaDist = "里程",
        ForzaFl = "左前",
        ForzaFr = "右前",
        ForzaRl = "左后",
        ForzaRr = "右后",
        ForzaThr = "油门",
        ForzaBrk = "刹车",
        ForzaClu = "离合",
        ForzaHbk = "手刹",
        AvatarHeader = "头像",
        UploadAvatar = "上传头像",
        ResetAvatar = "恢复默认字母头像",
        WinMenuRestore = "还原",
        WinMenuMaximize = "最大化",
        WinMenuMinimize = "最小化",
        WinMenuClose = "关闭",
        GameXiangqi = "弈界象棋",
        GameGomoku = "五子棋",
        GameModeAi = "单机人机",
        GameModeLocal = "本地双人",
        GameModeOnline = "频道联机",
        XqNormal = "普通象棋",
        XqSemiBlind = "半盲揭棋",
        XqFullBlind = "全随机盲棋",
        GmFreestyle = "无禁手",
        GmRenju = "专业禁手",
        GameSideRed = "执红先手",
        GameSideBlack = "执黑",
        GameSideWhite = "执白后手",
        GameAutoAssist = "自动辅助",
        GameNew = "新局",
        GameFlip = "翻转",
        GameUndo = "悔棋",
        GameHint = "高一档提示",
        GamePlayBest = "一键走子",
        GameSave = "存档",
        GameLoad = "读档",
        GameDraw = "求和",
        GameResign = "认输",
        GameTabAssist = "AI 辅助",
        GameTabMoves = "着法记录",
        GameTabReview = "整局复盘",
        GameTabSaves = "棋局存档",
        GameTogglePanel = "辅助栏",
        GameToggleChat = "聊天栏",
        GameOnlineInvite = "发起对局",
        GameOnlineJoin = "参战",
        GameOnlineWatch = "观战",
        GameOnlineLeave = "退出房间",
        GameSendToChat = "发到聊天",
        GameStartReview = "整局复盘",
        GameCancelReview = "取消分析",
        GameLiveBoard = "回到实时棋局",
        GameAntiCheat = "联机反作弊：对局进行中已禁用 AI 辅助与高一档提示（结束后可复盘）。",
        GameThinking = "思考中...",
        GameInCheck = "将军!",
        GamePvLabel = "后续走势推演（盲棋防剧透）：",
        GameNoSaves = "暂无棋局存档。",
        GameNoMoves = "暂无着法记录。",
    };

    public static string ToCode(LanguagePref pref) => pref switch
    {
        LanguagePref.EnUs => "en-US",
        LanguagePref.ZhHans => "zh-Hans",
        _ => "auto"
    };

    public static LanguagePref FromCode(string? code) => (code?.Trim()) switch
    {
        "en-US" or "en" or "en_US" => LanguagePref.EnUs,
        "zh-Hans" or "zh-CN" or "zh_CN" => LanguagePref.ZhHans,
        _ => LanguagePref.Auto
    };

    public static UiLocale ResolveLocale(LanguagePref pref) => pref switch
    {
        LanguagePref.EnUs => UiLocale.EnUs,
        LanguagePref.ZhHans => UiLocale.ZhHans,
        _ => DetectSystemLocale()
    };

    public static UiStrings ForPref(LanguagePref pref) =>
        ResolveLocale(pref) == UiLocale.ZhHans ? ZhHans : EnUs;

    public static UiLocale DetectSystemLocale()
    {
        foreach (string envVar in new[] { "LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE" })
        {
            string? val = Environment.GetEnvironmentVariable(envVar);
            if (!string.IsNullOrWhiteSpace(val))
            {
                string first = val.Split(':')[0].Trim();
                if (!string.IsNullOrEmpty(first)
                    && !first.Equals("C", StringComparison.OrdinalIgnoreCase)
                    && !first.Equals("POSIX", StringComparison.OrdinalIgnoreCase))
                {
                    return IsSimplifiedChineseTag(first) ? UiLocale.ZhHans : UiLocale.EnUs;
                }
            }
        }

        string uiCulture = CultureInfo.CurrentUICulture.Name;
        return IsSimplifiedChineseTag(uiCulture) ? UiLocale.ZhHans : UiLocale.EnUs;
    }

    public static bool IsSimplifiedChineseTag(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)) return false;
        string clean = raw.Split('.')[0].Split('@')[0].Trim().ToLowerInvariant().Replace('_', '-');
        if (string.IsNullOrEmpty(clean)) return false;
        if (clean.Contains("hant", StringComparison.Ordinal)
            || clean.StartsWith("zh-tw", StringComparison.Ordinal)
            || clean.StartsWith("zh-hk", StringComparison.Ordinal)
            || clean.StartsWith("zh-mo", StringComparison.Ordinal))
        {
            return false;
        }
        return clean == "zh"
            || clean.StartsWith("zh-hans", StringComparison.Ordinal)
            || clean.StartsWith("zh-cn", StringComparison.Ordinal)
            || clean.StartsWith("zh-sg", StringComparison.Ordinal);
    }

    public static string FormatShortTime(ulong hlcMs)
    {
        if (hlcMs == 0) return string.Empty;
        return DateTimeOffset.FromUnixTimeMilliseconds((long)hlcMs).ToLocalTime().ToString("HH:mm");
    }

    public static string FormatFullTime(ulong hlcMs)
    {
        if (hlcMs == 0) return string.Empty;
        return DateTimeOffset.FromUnixTimeMilliseconds((long)hlcMs).ToLocalTime().ToString("yyyy-MM-dd HH:mm:ss");
    }

    public static string FormatDatePill(ulong hlcMs, UiLocale locale)
    {
        if (hlcMs == 0) return string.Empty;
        DateTimeOffset dt = DateTimeOffset.FromUnixTimeMilliseconds((long)hlcMs).ToLocalTime();
        return locale == UiLocale.ZhHans
            ? $"{dt.Year}年{dt.Month:D2}月{dt.Day:D2}日"
            : $"{dt.Year:D4}-{dt.Month:D2}-{dt.Day:D2}";
    }
}
