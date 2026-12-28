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
    public string InviteOutputPlaceholder { get; init; } = "";
    public string InvitePastePlaceholder { get; init; } = "";
    public string Join { get; init; } = "";
    public string ChatHeaderSuffix { get; init; } = "";
    public string DeleteChannelBtn { get; init; } = "";
    public string DeleteChannelPromptPrefix { get; init; } = "";
    public string KeepMessagesGeneral { get; init; } = "";
    public string DeleteMessages { get; init; } = "";
    public string Cancel { get; init; } = "";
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
    public string TabFiles { get; init; } = "";
    public string TabMedia { get; init; } = "";
    public string TabNetwork { get; init; } = "";
    public string TabSettings { get; init; } = "";
    public string FilesHeader { get; init; } = "";
    public string UploadPlaceholder { get; init; } = "";
    public string Upload { get; init; } = "";
    public string Fetch { get; init; } = "";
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
    public string ScreenHeader { get; init; } = "";
    public string ScreenIdle { get; init; } = "";
    public string ScreenSharing { get; init; } = "";
    public string ScreenWatching { get; init; } = "";
    public string BitrateLabel { get; init; } = "";
    public string FpsLabel { get; init; } = "";
    public string StartScreenShare { get; init; } = "";
    public string StopScreenShare { get; init; } = "";
    public string StartShareShort { get; init; } = "";
    public string StopShareShort { get; init; } = "";
    public string WatchViewer { get; init; } = "";
    public string RequestPli { get; init; } = "";
    public string NetworkHeader { get; init; } = "";
    public string AutoBind { get; init; } = "";
    public string Bind { get; init; } = "";
    public string AdapterProxyExcluded { get; init; } = "";
    public string AdapterUp { get; init; } = "";
    public string AdapterDown { get; init; } = "";
    public string SettingsHeader { get; init; } = "";
    public string LanguageLabel { get; init; } = "";
    public string LangAuto { get; init; } = "";
    public string LangEnUs { get; init; } = "";
    public string LangZhHans { get; init; } = "";
    public string SettingsSaved { get; init; } = "";
    public string SettingsNotificationsNote { get; init; } = "";
    public string SettingsShortcutsNote { get; init; } = "";
    public string TelemetryIdle { get; init; } = "";
    public string NotifyNewMessage { get; init; } = "";
    public string Reply { get; init; } = "";
    public string ReplyingTo { get; init; } = "";
    public string CancelReply { get; init; } = "";
    public string LoadOlderMessages { get; init; } = "";
    public string SendImage { get; init; } = "";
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
    // Forza Homealo Parity
    public string ForzaProfile { get; init; } = "";
    public string ForzaCsvRecord { get; init; } = "";
    public string ForzaCsvStop { get; init; } = "";
    public string ForzaEditCar { get; init; } = "";
    public string ForzaEditDriver { get; init; } = "";
    public string ForzaAutoFollow { get; init; } = "";
    public string ForzaSingleMode { get; init; } = "";
    public string ForzaDualPkMode { get; init; } = "";
    public string ForzaSwapPk { get; init; } = "";
    public string ForzaUdpPorts { get; init; } = "";
    public string ForzaApply { get; init; } = "";
    public string ForzaHudLayout { get; init; } = "";
    public string ForzaHudOpacity { get; init; } = "";
    public string ForzaHudLock { get; init; } = "";
    public string ForzaClearTracks { get; init; } = "";
    public string ForzaSendReport { get; init; } = "";
    public string ForzaControls { get; init; } = "";
    public string ForzaReset { get; init; } = "";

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
        InviteOutputPlaceholder = "Generated wl1:... invite",
        InvitePastePlaceholder = "Paste wl1:... invite",
        Join = "Join",
        ChatHeaderSuffix = "Local-First OpLog Chat",
        DeleteChannelBtn = "Delete #ch",
        DeleteChannelPromptPrefix = "Delete",
        KeepMessagesGeneral = "Keep -> #general",
        DeleteMessages = "Delete Messages",
        Cancel = "Cancel",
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
        TabFiles = "Files",
        TabMedia = "Media",
        TabNetwork = "Network",
        TabSettings = "Settings",
        FilesHeader = "Mini ChunkStore (BLAKE3 / RF=2)",
        UploadPlaceholder = "Local file path to upload...",
        Upload = "Upload",
        Fetch = "Fetch",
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
        ScreenHeader = "50 Mbps Screen Share (1408 MTU + RS-FEC)",
        ScreenIdle = "IDLE",
        ScreenSharing = "SHARING",
        ScreenWatching = "WATCHING",
        BitrateLabel = "Bitrate:",
        FpsLabel = "FPS:",
        StartScreenShare = "Start Screen Share",
        StopScreenShare = "Stop Screen Share",
        StartShareShort = "Start Share",
        StopShareShort = "Stop Share",
        WatchViewer = "Watch (Viewer)",
        RequestPli = "Request PLI",
        NetworkHeader = "WireGuard & Adapter Classifier",
        AutoBind = "Auto",
        Bind = "Bind",
        AdapterProxyExcluded = "ProxyTun (EXCLUDED)",
        AdapterUp = "UP",
        AdapterDown = "DOWN",
        SettingsHeader = "Settings",
        LanguageLabel = "Interface Language",
        LangAuto = "Follow System (Auto)",
        LangEnUs = "English (en-US)",
        LangZhHans = "简体中文 (zh-Hans)",
        SettingsSaved = "Settings saved",
        SettingsNotificationsNote = "Notifications use native OS APIs only (system sounds & focus mode apply).",
        SettingsShortcutsNote = "Chat: Enter sends, Shift+Enter inserts newline, click timestamp to toggle full date/time.",
        TelemetryIdle = "Telemetry: Idle",
        NotifyNewMessage = "New message",
        Reply = "Reply",
        ReplyingTo = "Replying to",
        CancelReply = "Cancel Reply",
        LoadOlderMessages = "Load older messages",
        SendImage = "Image",
        ImageAttachedPrefix = "Image attached",
        ImageLoading = "Loading image...",
        DisplayNameLabel = "Display Name",
        DisplayNamePlaceholder = "Enter new display name...",
        SaveDisplayName = "Save Name",
        DeleteFile = "Delete",
        RemovePeer = "Remove",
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
        ForzaProfile = "Profile",
        ForzaCsvRecord = "CSV Rec",
        ForzaCsvStop = "Stop CSV",
        ForzaEditCar = "Car Name",
        ForzaEditDriver = "Driver Alias",
        ForzaAutoFollow = "Auto Follow",
        ForzaSingleMode = "Single Car",
        ForzaDualPkMode = "Dual PK",
        ForzaSwapPk = "Swap",
        ForzaUdpPorts = "UDP Ports",
        ForzaApply = "Apply",
        ForzaHudLayout = "HUD",
        ForzaHudOpacity = "Opacity",
        ForzaHudLock = "Click-Through Lock",
        ForzaClearTracks = "Clear",
        ForzaSendReport = "Report",
        ForzaControls = "Controls",
        ForzaReset = "Reset",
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
        InviteOutputPlaceholder = "生成的 wl1:... 邀请码",
        InvitePastePlaceholder = "粘贴 wl1:... 邀请码",
        Join = "加入",
        ChatHeaderSuffix = "本地优先 OpLog 聊天",
        DeleteChannelBtn = "删除频道",
        DeleteChannelPromptPrefix = "确认删除频道",
        KeepMessagesGeneral = "保留消息到 #general",
        DeleteMessages = "同时删除消息",
        Cancel = "取消",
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
        TabFiles = "文件",
        TabMedia = "音视频",
        TabNetwork = "网络",
        TabSettings = "设置",
        FilesHeader = "分布式分块存储 (BLAKE3 / RF=2)",
        UploadPlaceholder = "输入本地文件路径上传...",
        Upload = "上传",
        Fetch = "拉取",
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
        ScreenHeader = "50 Mbps 屏幕共享 (1408 MTU + RS-FEC)",
        ScreenIdle = "空闲",
        ScreenSharing = "共享中",
        ScreenWatching = "观看中",
        BitrateLabel = "码率：",
        FpsLabel = "帧率：",
        StartScreenShare = "开始屏幕共享",
        StopScreenShare = "停止屏幕共享",
        StartShareShort = "开始共享",
        StopShareShort = "停止共享",
        WatchViewer = "观看画面",
        RequestPli = "请求关键帧",
        NetworkHeader = "WireGuard 与网卡分类",
        AutoBind = "自动",
        Bind = "绑定",
        AdapterProxyExcluded = "代理虚拟网卡（已排除）",
        AdapterUp = "启用",
        AdapterDown = "未启用",
        SettingsHeader = "设置",
        LanguageLabel = "界面语言",
        LangAuto = "跟随系统（自动）",
        LangEnUs = "English (en-US)",
        LangZhHans = "简体中文 (zh-Hans)",
        SettingsSaved = "设置已保存",
        SettingsNotificationsNote = "消息通知仅通过系统原生通知接口推送（遵循系统提示音与勿扰设置）。",
        SettingsShortcutsNote = "聊天快捷键：Enter 发送，Shift+Enter 换行，点击消息时间切换完整时间戳。",
        TelemetryIdle = "遥测：空闲",
        NotifyNewMessage = "新消息",
        Reply = "回复",
        ReplyingTo = "正在回复",
        CancelReply = "取消回复",
        LoadOlderMessages = "加载更早消息",
        SendImage = "发图片",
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
        ForzaProfile = "游戏配置",
        ForzaCsvRecord = "CSV 录制",
        ForzaCsvStop = "停止录制",
        ForzaEditCar = "改车型名",
        ForzaEditDriver = "改车手名",
        ForzaAutoFollow = "自动跟随",
        ForzaSingleMode = "单车仪表",
        ForzaDualPkMode = "双车 PK",
        ForzaSwapPk = "互换",
        ForzaUdpPorts = "UDP 端口",
        ForzaApply = "应用",
        ForzaHudLayout = "HUD",
        ForzaHudOpacity = "透明度",
        ForzaHudLock = "锁定穿透",
        ForzaClearTracks = "清轨迹",
        ForzaSendReport = "发战报",
        ForzaControls = "控制",
        ForzaReset = "重置",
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
