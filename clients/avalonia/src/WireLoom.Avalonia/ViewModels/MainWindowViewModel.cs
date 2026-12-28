using System.Collections.ObjectModel;
using Avalonia.Media.Imaging;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ipc;
using WireLoom.Avalonia.Ui;

namespace WireLoom.Avalonia.ViewModels;

public sealed record ChannelRow(string Id, string Name, bool IsActive)
{
    public string DisplayLabel => IsActive ? $"▸ #{Name}" : $"  #{Name}";
}

public sealed record PeerRow(string NodeIdHex, string Fingerprint, string Name, string StateText, string RoleText, string MetricsText, string EndpointsText, bool IsOnline, bool CanRemove);

public sealed partial class MessageRow : ObservableObject
{
    public MessageRow(
        string eventIdHex,
        string shortId,
        string channelId,
        string sender,
        string body,
        string? firstCode,
        string tagText,
        ulong hlcPhysicalMs,
        uint hlcLogical,
        string shortTime,
        string fullTime,
        string dateLabel,
        bool isDeleted,
        bool isSelf,
        string replyToEventIdHex,
        string replyToSender,
        string replyToPreview,
        string attachmentFileIdHex,
        string attachmentFilename,
        string attachmentLocalPath,
        bool isImage,
        bool attachmentReady)
    {
        EventIdHex = eventIdHex;
        ShortId = shortId;
        ChannelId = channelId;
        Sender = sender;
        Body = body;
        FirstCode = firstCode ?? string.Empty;
        TagText = tagText;
        HlcPhysicalMs = hlcPhysicalMs;
        HlcLogical = hlcLogical;
        ShortTime = shortTime;
        FullTime = fullTime;
        DateLabel = dateLabel;
        IsDeleted = isDeleted;
        IsSelf = isSelf;
        ReplyToEventIdHex = replyToEventIdHex;
        ReplyToSender = replyToSender;
        ReplyToPreview = replyToPreview;
        AttachmentFileIdHex = attachmentFileIdHex;
        AttachmentFilename = attachmentFilename;
        AttachmentLocalPath = attachmentLocalPath;
        IsImage = isImage;
        AttachmentReady = attachmentReady;
        if (!isDeleted && isImage && attachmentReady && !string.IsNullOrEmpty(attachmentLocalPath) && File.Exists(attachmentLocalPath))
        {
            try { AttachmentBitmap = new Bitmap(attachmentLocalPath); } catch { }
        }
    }

    public string EventIdHex { get; }
    public string ShortId { get; }
    public string ChannelId { get; }
    public string Sender { get; }
    public string Body { get; }
    public string FirstCode { get; }
    public bool HasCodeBlock => !string.IsNullOrEmpty(FirstCode);
    public string TagText { get; }
    public ulong HlcPhysicalMs { get; }
    public uint HlcLogical { get; }
    public string ShortTime { get; }
    public string FullTime { get; }
    public string DateLabel { get; private set; }
    public bool IsDeleted { get; }
    public bool IsSelf { get; }
    public bool CanMutate => IsSelf && !IsDeleted;
    public bool CanReply => !IsDeleted;
    public string SenderInitial => string.IsNullOrWhiteSpace(Sender)
        ? "?"
        : Sender.Trim()[..1].ToUpperInvariant();
    public string CardBackground => IsHighlighted ? "#163459" : (IsSelf ? "#0F213A" : "#121A29");
    public string CardBorder => IsHighlighted ? "#38BDF8" : (IsSelf ? "#1E3D66" : "#1E2B3F");
    public string AvatarBackground => IsSelf ? "#0369A1" : "#243247";
    public string SenderBrush => IsSelf ? "#7DD3FC" : "#60A5FA";
    public string ReplyToEventIdHex { get; }
    public string ReplyToSender { get; }
    public string ReplyToPreview { get; }
    public bool HasReplyQuote => !IsDeleted && !string.IsNullOrEmpty(ReplyToPreview);
    public string ReplyQuoteText => $"↩ {ReplyToSender}: {ReplyToPreview}";
    public string AttachmentFileIdHex { get; }
    public string AttachmentFilename { get; }
    public string AttachmentLocalPath { get; }
    public bool IsImage { get; }
    public bool AttachmentReady { get; }
    public Bitmap? AttachmentBitmap { get; }
    public bool ShowInlineImage => AttachmentBitmap is not null;
    public bool ShowImageLoading => !IsDeleted && IsImage && !AttachmentReady && !string.IsNullOrEmpty(AttachmentFileIdHex);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CardBackground))]
    [NotifyPropertyChangedFor(nameof(CardBorder))]
    private bool _isHighlighted;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(DisplayTimestamp))]
    private bool _showFullTimestamp;

    public string DisplayTimestamp => ShowFullTimestamp ? FullTime : ShortTime;

    public void RefreshLocale(UiLocale locale)
    {
        DateLabel = UiStrings.FormatDatePill(HlcPhysicalMs, locale);
    }
}

public sealed record FileRow(string FileIdHex, string ShortId, string Filename, string MetaText);

public sealed record AdapterRow(string Ipv4, string Name, string KindText, string IpMtuText, bool IsSelected, bool IsProxy, bool CanBind);

public sealed partial class MainWindowViewModel : ObservableObject, IAsyncDisposable
{
    private readonly string _socketPath;
    private readonly UiStateModel _uiState;
    private readonly HashSet<string> _expandedTimestamps = new(StringComparer.Ordinal);
    private WireLoomIpcClient? _client;
    private string _daemonVersion = string.Empty;
    private bool _isConnected;

    [ObservableProperty] private UiStrings _str;
    [ObservableProperty] private LanguagePref _languagePref;
    [ObservableProperty] private string _connectionStatus = string.Empty;
    [ObservableProperty] private string _nodeSummary = string.Empty;
    [ObservableProperty] private string _scalingDiagnostics = "Avalonia 12";
    [ObservableProperty] private string _telemetrySummary = string.Empty;
    [ObservableProperty] private string _chunkProgress = string.Empty;
    [ObservableProperty] private string _activeChannel = "general";
    [ObservableProperty] private string _newChannelInput = string.Empty;
    [ObservableProperty] private string _searchQuery = string.Empty;
    [ObservableProperty] private string _composerText = string.Empty;
    [ObservableProperty] private string _editingEventIdHex = string.Empty;
    [ObservableProperty] private string _editingShortId = string.Empty;
    [ObservableProperty] private string _replyEventIdHex = string.Empty;
    [ObservableProperty] private string _replySender = string.Empty;
    [ObservableProperty] private string _replyPreview = string.Empty;
    [ObservableProperty] private string _pendingImagePath = string.Empty;
    [ObservableProperty] private bool _hasMoreMessages;
    [ObservableProperty] private string _localDisplayName = string.Empty;
    [ObservableProperty] private string _displayNameInput = string.Empty;
    [ObservableProperty] private string _forzaUdpPortsText = "5300,5555";
    [ObservableProperty] private bool _confirmDeleteChannel;
    [ObservableProperty] private string _uploadPathInput = string.Empty;
    [ObservableProperty] private string _inviteInput = string.Empty;
    [ObservableProperty] private string _lastInviteOutput = string.Empty;
    [ObservableProperty] private string _actionBanner = string.Empty;
    [ObservableProperty] private bool _voiceActive;
    [ObservableProperty] private bool _voiceMuted;
    [ObservableProperty] private bool _screenSharing;
    [ObservableProperty] private bool _screenWatching;
    [ObservableProperty] private string _screenInfo = string.Empty;
    [ObservableProperty] private uint _shareBitrateMbps = 50;
    [ObservableProperty] private uint _shareFps = 60;
    [ObservableProperty] private bool _isAtBottom = true;
    [ObservableProperty] private int _unreadBelowCount;
    [ObservableProperty] private string _stickyDateText = string.Empty;

    public event Action<string, ChannelScrollState?>? RestoreChannelScrollRequested;
    public event Action<string>? ScrollToMessageRequested;
    private string _pendingJumpEventIdHex = string.Empty;
    private bool _isWindowActive = true;

    public void SetWindowActive(bool active)
    {
        _isWindowActive = active;
        if (active && IsAtBottom)
        {
            NativeNotifier.DismissChannel(ActiveChannel);
        }
    }
    public event Action? ScrollToBottomRequested;
    public event Action? LanguageChanged;
    public Func<ChannelScrollState>? CaptureCurrentScrollState { get; set; }

    public bool IsEditing => !string.IsNullOrEmpty(EditingEventIdHex);
    public string EditingBanner => IsEditing ? $"{Str.EditingPrefix} {EditingShortId}" : string.Empty;
    public bool IsReplying => !string.IsNullOrEmpty(ReplyEventIdHex);
    public string ReplyBanner => IsReplying ? $"↩ {Str.ReplyingTo} {ReplySender}: {ReplyPreview}" : string.Empty;
    public bool HasPendingImage => !string.IsNullOrEmpty(PendingImagePath);
    public string PendingImageBanner => HasPendingImage ? $"🖼 {Str.ImageAttachedPrefix}: {Path.GetFileName(PendingImagePath)}" : string.Empty;
    public string LoadOlderLabel => $"↑ {Str.LoadOlderMessages}";
    public string SendImageLabel => $"+ {Str.SendImage}";
    public bool CanDeleteChannel => !string.Equals(ActiveChannel, "general", StringComparison.OrdinalIgnoreCase);
    public string DeleteChannelPrompt => $"{Str.DeleteChannelPromptPrefix} #{ActiveChannel}?";
    public string ActiveChannelTitle => $"#{ActiveChannel} — {Str.ChatHeaderSuffix}";
    public string SubmitButtonLabel => IsEditing ? Str.Save : Str.Send;
    public string VoiceJoinLabel => VoiceActive ? $"● {Str.LeaveVoice}" : Str.JoinVoice;
    public string VoiceMuteLabel => VoiceMuted ? $"🔇 {Str.Unmute}" : Str.Mute;
    public string ScreenShareLabel => ScreenSharing ? $"■ {Str.StopShareShort}" : Str.StartShareShort;
    public string ScreenShareLongLabel => ScreenSharing ? $"■ {Str.StopScreenShare}" : Str.StartScreenShare;
    public string VoiceStateText =>
        $"{Str.VoiceStatePrefix}: {(VoiceActive ? Str.VoiceInRoom : Str.VoiceOff)} | {Str.MicPrefix}: {(VoiceMuted ? Str.MicMuted : Str.MicLive)}";
    public string Bitrate10Label => ShareBitrateMbps == 10 ? "[10M]" : "10M";
    public string Bitrate25Label => ShareBitrateMbps == 25 ? "[25M]" : "25M";
    public string Bitrate50Label => ShareBitrateMbps == 50 ? "[50M]" : "50M";
    public string Bitrate80Label => ShareBitrateMbps == 80 ? "[80M]" : "80M";
    public string Fps60Label => ShareFps == 60 ? "[60fps]" : "60fps";
    public string Fps120Label => ShareFps == 120 ? "[120fps]" : "120fps";
    public bool ShowStickyDatePill => !IsAtBottom && !string.IsNullOrEmpty(StickyDateText);
    public bool ShowJumpToBottom => !IsAtBottom;
    public string JumpToBottomLabel => UnreadBelowCount > 0 ? $"↓  {UnreadBelowCount}" : "↓";
    public string LangAutoButtonLabel => LanguagePref == LanguagePref.Auto ? $"● {Str.LangAuto}" : Str.LangAuto;
    public string LangEnUsButtonLabel => LanguagePref == LanguagePref.EnUs ? $"● {Str.LangEnUs}" : Str.LangEnUs;
    public string LangZhHansButtonLabel => LanguagePref == LanguagePref.ZhHans ? $"● {Str.LangZhHans}" : Str.LangZhHans;

    partial void OnActiveChannelChanged(string value)
    {
        OnPropertyChanged(nameof(ActiveChannelTitle));
        OnPropertyChanged(nameof(CanDeleteChannel));
        OnPropertyChanged(nameof(DeleteChannelPrompt));
    }

    partial void OnEditingEventIdHexChanged(string value)
    {
        OnPropertyChanged(nameof(IsEditing));
        OnPropertyChanged(nameof(EditingBanner));
        OnPropertyChanged(nameof(SubmitButtonLabel));
    }

    partial void OnEditingShortIdChanged(string value) => OnPropertyChanged(nameof(EditingBanner));
    partial void OnReplyEventIdHexChanged(string value) { OnPropertyChanged(nameof(IsReplying)); OnPropertyChanged(nameof(ReplyBanner)); }
    partial void OnReplySenderChanged(string value) => OnPropertyChanged(nameof(ReplyBanner));
    partial void OnReplyPreviewChanged(string value) => OnPropertyChanged(nameof(ReplyBanner));
    partial void OnPendingImagePathChanged(string value) { OnPropertyChanged(nameof(HasPendingImage)); OnPropertyChanged(nameof(PendingImageBanner)); }

    partial void OnVoiceActiveChanged(bool value)
    {
        OnPropertyChanged(nameof(VoiceJoinLabel));
        OnPropertyChanged(nameof(VoiceStateText));
    }

    partial void OnVoiceMutedChanged(bool value)
    {
        OnPropertyChanged(nameof(VoiceMuteLabel));
        OnPropertyChanged(nameof(VoiceStateText));
    }

    partial void OnScreenSharingChanged(bool value)
    {
        OnPropertyChanged(nameof(ScreenShareLabel));
        OnPropertyChanged(nameof(ScreenShareLongLabel));
    }

    partial void OnShareBitrateMbpsChanged(uint value)
    {
        OnPropertyChanged(nameof(Bitrate10Label));
        OnPropertyChanged(nameof(Bitrate25Label));
        OnPropertyChanged(nameof(Bitrate50Label));
        OnPropertyChanged(nameof(Bitrate80Label));
    }

    partial void OnShareFpsChanged(uint value)
    {
        OnPropertyChanged(nameof(Fps60Label));
        OnPropertyChanged(nameof(Fps120Label));
    }

    partial void OnIsAtBottomChanged(bool value)
    {
        OnPropertyChanged(nameof(ShowStickyDatePill));
        OnPropertyChanged(nameof(ShowJumpToBottom));
    }

    partial void OnUnreadBelowCountChanged(int value)
    {
        OnPropertyChanged(nameof(JumpToBottomLabel));
    }

    partial void OnStickyDateTextChanged(string value)
    {
        OnPropertyChanged(nameof(ShowStickyDatePill));
    }

    public ObservableCollection<ChannelRow> Channels { get; } = [];
    public ObservableCollection<PeerRow> Peers { get; } = [];
    public ObservableCollection<MessageRow> Messages { get; } = [];
    public ObservableCollection<FileRow> Files { get; } = [];
    public ObservableCollection<AdapterRow> Adapters { get; } = [];

    [ObservableProperty] private bool _forzaMode;
    [ObservableProperty] private bool _forzaControlsOpen;
    [ObservableProperty] private bool _forzaStreaming;
    [ObservableProperty] private bool _forzaUdpListening;
    [ObservableProperty] private bool _forzaDemoActive;
    [ObservableProperty] private bool _forzaDemoDual;
    [ObservableProperty] private bool _forzaUseImperial;
    [ObservableProperty] private bool _forzaDualPkMode;
    [ObservableProperty] private string _forzaShmPath = string.Empty;
    [ObservableProperty] private string _forzaLiveBadge = "IDLE";
    [ObservableProperty] private string _forzaCarBadge = "—";
    [ObservableProperty] private string _routeDiagSummary = string.Empty;
    [ObservableProperty] private string _routeDiagJson = string.Empty;
    [ObservableProperty] private bool _routeHasHijack;

    public event Action<string, bool>? ForzaShmUpdated;
    public event Action<bool>? ForzaDualPkChanged;
    public string ForzaModeLabel => ForzaMode ? "● Forza" : "Forza";
    public string ForzaUdpLabel => ForzaUdpListening ? "Stop UDP" : "Listen UDP";
    public string ForzaDemoSingleLabel => (ForzaDemoActive && !ForzaDemoDual) ? "Stop Demo" : "Demo";
    public string ForzaDemoDualLabel => (ForzaDemoActive && ForzaDemoDual) ? "Stop Demo" : "Demo PK";
    public string ForzaUnitLabel => ForzaUseImperial ? "mph" : "km/h";
    public string ForzaPkLabel => ForzaDualPkMode ? "Single" : "Dual PK";
    public bool HasRouteDiag => !string.IsNullOrEmpty(RouteDiagSummary);
    public bool HasRouteJson => !string.IsNullOrEmpty(RouteDiagJson);

    partial void OnForzaModeChanged(bool value) => OnPropertyChanged(nameof(ForzaModeLabel));
    partial void OnForzaUdpListeningChanged(bool value) => OnPropertyChanged(nameof(ForzaUdpLabel));
    partial void OnForzaDemoActiveChanged(bool value) { OnPropertyChanged(nameof(ForzaDemoSingleLabel)); OnPropertyChanged(nameof(ForzaDemoDualLabel)); }
    partial void OnForzaDemoDualChanged(bool value) { OnPropertyChanged(nameof(ForzaDemoSingleLabel)); OnPropertyChanged(nameof(ForzaDemoDualLabel)); }
    partial void OnForzaUseImperialChanged(bool value) => OnPropertyChanged(nameof(ForzaUnitLabel));
    partial void OnForzaDualPkModeChanged(bool value) => OnPropertyChanged(nameof(ForzaPkLabel));
    partial void OnRouteDiagSummaryChanged(string value) => OnPropertyChanged(nameof(HasRouteDiag));
    partial void OnRouteDiagJsonChanged(string value) => OnPropertyChanged(nameof(HasRouteJson));

    [RelayCommand]
    private async Task ToggleForzaModeAsync()
    {
        ForzaMode = !ForzaMode;
        if (ForzaMode)
        {
            await SendForzaActionAsync("get_state|120");
            ScrollToBottomRequested?.Invoke();
        }
        else
        {
            ForzaShmUpdated?.Invoke(ForzaShmPath, false);
        }
    }

    [RelayCommand]
    private void ToggleForzaControls() => ForzaControlsOpen = !ForzaControlsOpen;

    [RelayCommand]
    private void ToggleForzaDualPk()
    {
        ForzaDualPkMode = !ForzaDualPkMode;
        ForzaDualPkChanged?.Invoke(ForzaDualPkMode);
    }

    [RelayCommand]
    private void LaunchForzaHud()
    {
        try
        {
            var psi = new System.Diagnostics.ProcessStartInfo("wireloom-viewer") { UseShellExecute = false };
            psi.ArgumentList.Add("--mode");
            psi.ArgumentList.Add("hud");
            if (!string.IsNullOrEmpty(ForzaShmPath))
            {
                psi.ArgumentList.Add("--forza-shm");
                psi.ArgumentList.Add(ForzaShmPath);
            }
            System.Diagnostics.Process.Start(psi);
        }
        catch { }
    }

    [RelayCommand]
    private async Task SendForzaActionAsync(string spec)
    {
        if (_client is null) return;
        string[] parts = spec.Split('|');
        string action = parts[0];
        uint hz = parts.Length > 1 && uint.TryParse(parts[1], out uint parsedHz) ? parsedHz : 120u;
        if (action == "toggle_udp") action = ForzaUdpListening ? "stop_udp" : "start_udp";
        else if (action == "toggle_demo") action = (ForzaDemoActive && !ForzaDemoDual) ? "stop_demo" : "start_demo";
        else if (action == "toggle_dual") action = (ForzaDemoActive && ForzaDemoDual) ? "stop_demo" : "start_demo_dual";
        var fzReq = new ForzaActionRequest { Action = action, DemoHz = hz, ChannelId = ActiveChannel };
        if (action == "toggle_unit")
        {
            fzReq.Action = "set_options";
            fzReq.UseImperial = !ForzaUseImperial;
        }
        Response resp = await _client.RequestAsync(new Request { ForzaAction = fzReq });
        if (resp.Ok && resp.ForzaAction is { } fz)
        {
            ApplyForzaState(fz.Active, fz.UdpListening, fz.DemoActive, fz.DemoDual, fz.UseImperial, fz.ShmPath, fz.UdpPorts);
        }
    }

    [RelayCommand]
    private async Task DiagnoseRoutesAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request { DiagnoseRoutes = new DiagnoseRoutesRequest() });
        if (resp.Ok && resp.DiagnoseRoutes is { } dr)
        {
            var lines = new List<string>();
            foreach (var e in dr.Results)
                lines.Add($"[{e.Status}] {e.TargetLabel} ({e.TargetIp}) -> {e.ActualInterfaceName} : {e.Message}");
            lines.AddRange(dr.Warnings);
            RouteDiagSummary = string.Join('\n', lines);
            RouteDiagJson = dr.SingBoxExcludeJson;
            RouteHasHijack = dr.HasHijack;
        }
    }

    private void ApplyForzaState(bool active, bool udp, bool demo, bool dual, bool imperial, string shmPath, IEnumerable<uint>? udpPorts = null)
    {
        ForzaStreaming = active;
        ForzaUdpListening = udp;
        ForzaDemoActive = demo;
        ForzaDemoDual = dual;
        ForzaUseImperial = imperial;
        if (udpPorts is not null)
        {
            string joined = string.Join(",", udpPorts);
            if (!string.IsNullOrEmpty(joined)) ForzaUdpPortsText = joined;
        }
        if (!active)
        {
            ForzaLiveBadge = udp ? $"IDLE | UDP {ForzaUdpPortsText}" : "IDLE";
        }
        if (!string.IsNullOrEmpty(shmPath)) ForzaShmPath = shmPath;
        ForzaShmUpdated?.Invoke(ForzaShmPath, active && ForzaMode);
    }

    public MainWindowViewModel(string socketPath)
    {
        _socketPath = socketPath;
        _uiState = UiStateStore.Load();
        _languagePref = UiStrings.FromCode(_uiState.Language);
        _str = UiStrings.ForPref(_languagePref);
        _connectionStatus = _str.ConnectingDaemon;
        _nodeSummary = _str.NotConnected;
        _telemetrySummary = _str.TelemetryIdle;
        _screenInfo = _str.ScreenIdle;
    }

    public async Task InitializeAsync()
    {
        await ReconnectAsync();
    }

    [RelayCommand]
    private void SetLanguage(string code)
    {
        LanguagePref next = UiStrings.FromCode(code);
        if (next == LanguagePref) return;
        LanguagePref = next;
        Str = UiStrings.ForPref(next);
        _uiState.Language = UiStrings.ToCode(next);
        UiStateStore.Save(_uiState);

        if (_isConnected)
        {
            ConnectionStatus = $"{Str.Connected} (v{_daemonVersion})";
        }
        else
        {
            ConnectionStatus = Str.NotConnected;
        }
        if (string.IsNullOrEmpty(TelemetrySummary) || TelemetrySummary == UiStrings.EnUs.TelemetryIdle || TelemetrySummary == UiStrings.ZhHans.TelemetryIdle)
        {
            TelemetrySummary = Str.TelemetryIdle;
        }
        if (!ScreenSharing && !ScreenWatching && (ScreenInfo == UiStrings.EnUs.ScreenIdle || ScreenInfo == UiStrings.ZhHans.ScreenIdle))
        {
            ScreenInfo = Str.ScreenIdle;
        }

        foreach (MessageRow m in Messages)
        {
            m.RefreshLocale(Str.Locale);
        }

        NotifyAllLocalizedComputed();
        ActionBanner = Str.SettingsSaved;
        LanguageChanged?.Invoke();
        _ = RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    private void NotifyAllLocalizedComputed()
    {
        OnPropertyChanged(nameof(EditingBanner));
        OnPropertyChanged(nameof(DeleteChannelPrompt));
        OnPropertyChanged(nameof(ActiveChannelTitle));
        OnPropertyChanged(nameof(SubmitButtonLabel));
        OnPropertyChanged(nameof(VoiceJoinLabel));
        OnPropertyChanged(nameof(VoiceMuteLabel));
        OnPropertyChanged(nameof(ScreenShareLabel));
        OnPropertyChanged(nameof(ScreenShareLongLabel));
        OnPropertyChanged(nameof(VoiceStateText));
        OnPropertyChanged(nameof(LangAutoButtonLabel));
        OnPropertyChanged(nameof(LangEnUsButtonLabel));
        OnPropertyChanged(nameof(LangZhHansButtonLabel));
        OnPropertyChanged(nameof(ReplyBanner));
        OnPropertyChanged(nameof(PendingImageBanner));
        OnPropertyChanged(nameof(LoadOlderLabel));
        OnPropertyChanged(nameof(SendImageLabel));
    }

    public void UpdateScrollTelemetry(bool atBottom, string topVisibleDateLabel)
    {
        bool becameAtBottom = atBottom && !IsAtBottom;
        IsAtBottom = atBottom;
        if (atBottom)
        {
            if (UnreadBelowCount != 0) UnreadBelowCount = 0;
            if (!string.IsNullOrEmpty(StickyDateText)) StickyDateText = string.Empty;
            if (becameAtBottom && _isWindowActive)
            {
                NativeNotifier.DismissChannel(ActiveChannel);
            }
        }
        else if (!string.IsNullOrEmpty(topVisibleDateLabel))
        {
            StickyDateText = topVisibleDateLabel;
        }
    }

    public void PersistCurrentScrollState()
    {
        ChannelScrollState? captured = CaptureCurrentScrollState?.Invoke();
        if (captured is null) return;
        if (_uiState.ChannelScroll.TryGetValue(ActiveChannel, out ChannelScrollState? prev) && prev.ValueEquals(captured))
        {
            return;
        }
        _uiState.ChannelScroll[ActiveChannel] = captured;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void JumpToBottom()
    {
        UnreadBelowCount = 0;
        IsAtBottom = true;
        StickyDateText = string.Empty;
        NativeNotifier.DismissChannel(ActiveChannel);
        ScrollToBottomRequested?.Invoke();
    }

    [RelayCommand]
    private async Task JumpToReplyAsync(string? targetEventIdHex)
    {
        if (string.IsNullOrEmpty(targetEventIdHex)) return;
        MessageRow? found = Messages.FirstOrDefault(m => m.EventIdHex == targetEventIdHex);
        if (found is not null)
        {
            _pendingJumpEventIdHex = string.Empty;
            HighlightAndScrollTo(found);
            return;
        }
        if (HasMoreMessages)
        {
            _pendingJumpEventIdHex = targetEventIdHex;
            await LoadOlderMessagesAsync();
        }
    }

    private void HighlightAndScrollTo(MessageRow row)
    {
        foreach (MessageRow m in Messages)
        {
            if (m.IsHighlighted) m.IsHighlighted = false;
        }
        row.IsHighlighted = true;
        IsAtBottom = false;
        ScrollToMessageRequested?.Invoke(row.EventIdHex);
        _ = Task.Run(async () =>
        {
            await Task.Delay(2500).ConfigureAwait(false);
            Dispatcher.UIThread.Post(() => row.IsHighlighted = false);
        });
    }

    [RelayCommand]
    private void ToggleTimestamp(MessageRow? row)
    {
        if (row is null) return;
        row.ShowFullTimestamp = !row.ShowFullTimestamp;
        if (row.ShowFullTimestamp)
        {
            _expandedTimestamps.Add(row.EventIdHex);
        }
        else
        {
            _expandedTimestamps.Remove(row.EventIdHex);
        }
    }

    [RelayCommand]
    private async Task ReconnectAsync()
    {
        if (_client is not null)
        {
            await _client.DisposeAsync();
            _client = null;
        }

        _isConnected = false;
        ConnectionStatus = Str.ConnectingDaemon;
        try
        {
            WireLoomIpcClient client = await WireLoomIpcClient.ConnectAsync(_socketPath, "0.1.0");
            client.EventReceived += OnDaemonEvent;
            client.Disconnected += reason => Dispatcher.UIThread.Post(() =>
            {
                _isConnected = false;
                ConnectionStatus = $"{Str.Offline}: {reason}";
            });
            _client = client;
            _isConnected = true;
            _daemonVersion = client.HelloAck.DaemonVersion;
            ConnectionStatus = $"{Str.Connected} (v{_daemonVersion})";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        catch (Exception ex)
        {
            _isConnected = false;
            ConnectionStatus = $"{Str.Offline}: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshAllAsync()
    {
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    [RelayCommand]
    private async Task RefreshAdaptersAsync()
    {
        await RefreshCoreAsync(refreshAdapters: true, restoreScroll: false);
    }

    private async Task RefreshCoreAsync(bool refreshAdapters, bool restoreScroll)
    {
        if (_client is null) return;

        try
        {
            Response statusResp = await _client.RequestAsync(new Request { GetStatus = new GetStatusRequest() });
            if (statusResp.Ok && statusResp.GetStatus is { } st)
            {
                if (!string.IsNullOrEmpty(st.DisplayName) && LocalDisplayName != st.DisplayName)
                {
                    LocalDisplayName = st.DisplayName;
                    if (string.IsNullOrWhiteSpace(DisplayNameInput))
                    {
                        DisplayNameInput = st.DisplayName;
                    }
                }
                string role = st.Role == NodeRole.Light ? Str.RoleLight : Str.RoleFull;
                NodeSummary = $"{st.DisplayName} ({st.Fingerprint}) | {role} | MTU {st.EffectiveMtu} | Peers {st.OnlinePeerCount}/{st.TotalPeerCount} | IPC: {st.ConnectedIpcClients}";
            }

            Response chResp = await _client.RequestAsync(new Request { ListChannels = new ListChannelsRequest() });
            if (chResp.Ok && chResp.ListChannels is { } lc)
            {
                Channels.Clear();
                foreach (ChannelInfo c in lc.Channels)
                {
                    Channels.Add(new ChannelRow(c.ChannelId, c.Name, c.ChannelId == ActiveChannel));
                }
            }

            Response peersResp = await _client.RequestAsync(new Request { ListPeers = new ListPeersRequest() });
            if (peersResp.Ok && peersResp.ListPeers is { } lp)
            {
                Peers.Clear();
                foreach (PeerInfo p in lp.Peers)
                {
                    Peers.Add(ToPeerRow(p));
                }
            }

            await RefreshMessagesInternalAsync(restoreScroll);

            Response filesResp = await _client.RequestAsync(new Request { ListFiles = new ListFilesRequest { ChannelId = string.Empty } });
            if (filesResp.Ok && filesResp.ListFiles is { } lf)
            {
                Files.Clear();
                foreach (FileManifestInfo f in lf.Files)
                {
                    string hex = Convert.ToHexString(f.FileId.Span).ToLowerInvariant();
                    string shortId = hex.Length >= 8 ? hex[..8] : hex;
                    string meta = $"{shortId} | {FormatBytes(f.TotalBytes)} | {f.ChunksPresentLocally}/{f.TotalChunks} | RF={f.CompleteClusterReplicas}";
                    Files.Add(new FileRow(hex, shortId, f.Filename, meta));
                }
            }

            Response adResp = await _client.RequestAsync(new Request { ListAdapters = new ListAdaptersRequest { Refresh = refreshAdapters } });
            if (adResp.Ok && adResp.ListAdapters is { } la)
            {
                Adapters.Clear();
                foreach (NetworkAdapterInfo a in la.Adapters)
                {
                    string kind = a.Kind switch
                    {
                        AdapterKind.WireguardTun => "WireGuardTun",
                        AdapterKind.PhysicalLan => "PhysicalLan",
                        AdapterKind.ProxyTun => Str.AdapterProxyExcluded,
                        AdapterKind.VirtualBridge => "VirtualBridge",
                        AdapterKind.Loopback => "Loopback",
                        _ => "Other"
                    };
                    string name = a.IsSelectedBind ? $"★ {a.Name} [BIND]" : a.Name;
                    string ipMtu = $"{a.Ipv4Address}/{a.PrefixLen} | MTU {a.Mtu} | {(a.IsUp ? Str.AdapterUp : Str.AdapterDown)}";
                    bool isProxy = a.Kind == AdapterKind.ProxyTun;
                    Adapters.Add(new AdapterRow(a.Ipv4Address, name, kind, ipMtu, a.IsSelectedBind, isProxy, a.IsUp && !isProxy && !a.IsSelectedBind));
                }
            }
        }
        catch (Exception ex)
        {
            ActionBanner = $"{Str.Refresh}: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task SelectChannelAsync(string channelId)
    {
        if (string.IsNullOrWhiteSpace(channelId)) return;
        if (!string.Equals(channelId, ActiveChannel, StringComparison.Ordinal))
        {
            PersistCurrentScrollState();
        }
        ActiveChannel = channelId;
        EditingEventIdHex = string.Empty;
        EditingShortId = string.Empty;
        ConfirmDeleteChannel = false;
        UnreadBelowCount = 0;
        StickyDateText = string.Empty;
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
    }

    [RelayCommand]
    private void PromptDeleteChannel()
    {
        if (CanDeleteChannel) ConfirmDeleteChannel = true;
    }

    [RelayCommand]
    private void CancelDeleteChannel()
    {
        ConfirmDeleteChannel = false;
    }

    [RelayCommand]
    private async Task ConfirmDeleteChannelAsync(string? mode)
    {
        ConfirmDeleteChannel = false;
        if (_client is null || !CanDeleteChannel) return;
        bool moveToGeneral = string.Equals(mode, "keep", StringComparison.OrdinalIgnoreCase);
        string targetCh = ActiveChannel;
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteChannel = new DeleteChannelRequest
            {
                ChannelId = targetCh,
                MoveMessagesToGeneral = moveToGeneral
            }
        });
        if (resp.Ok && resp.DeleteChannel is { } dc)
        {
            _uiState.ChannelScroll.Remove(targetCh);
            UiStateStore.Save(_uiState);
            ActiveChannel = "general";
            EditingEventIdHex = string.Empty;
            EditingShortId = string.Empty;
            UnreadBelowCount = 0;
            ActionBanner = moveToGeneral
                ? $"#{targetCh} -> #general ({dc.AffectedMessages})"
                : $"#{targetCh} ({dc.AffectedMessages})";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task CreateChannelAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(NewChannelInput)) return;
        string clean = NewChannelInput.Trim().TrimStart('#').ToLowerInvariant().Replace(' ', '-');
        if (string.IsNullOrEmpty(clean)) return;

        PersistCurrentScrollState();
        Response resp = await _client.RequestAsync(new Request
        {
            CreateChannel = new CreateChannelRequest { ChannelId = clean, Name = clean }
        });
        if (resp.Ok)
        {
            ActiveChannel = clean;
            NewChannelInput = string.Empty;
            ConfirmDeleteChannel = false;
            UnreadBelowCount = 0;
            ActionBanner = $"#{clean}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshMessagesAsync()
    {
        await RefreshMessagesInternalAsync(restoreScroll: false);
    }

    private async Task RefreshMessagesInternalAsync(bool restoreScroll)
    {
        if (_client is null) return;

        Response msgResp = await _client.RequestAsync(new Request
        {
            ListMessages = new ListMessagesRequest
            {
                ChannelId = ActiveChannel,
                Limit = 200,
                SearchQuery = SearchQuery
            }
        });
        if (msgResp.Ok && msgResp.ListMessages is { } lm)
        {
            HasMoreMessages = lm.HasMore;
            Messages.Clear();
            foreach (ChatMessage m in lm.Messages)
            {
                Messages.Add(ToMessageRow(m));
            }

            if (restoreScroll)
            {
                _uiState.ChannelScroll.TryGetValue(ActiveChannel, out ChannelScrollState? saved);
                if (saved is null || saved.AtBottom)
                {
                    NativeNotifier.DismissChannel(ActiveChannel);
                }
                RestoreChannelScrollRequested?.Invoke(ActiveChannel, saved);
            }
            else if (IsAtBottom)
            {
                ScrollToBottomRequested?.Invoke();
            }
        }
    }

    [RelayCommand]
    private async Task LoadOlderMessagesAsync()
    {
        if (_client is null || Messages.Count == 0) return;
        MessageRow oldest = Messages[0];
        Response resp = await _client.RequestAsync(new Request
        {
            ListMessages = new ListMessagesRequest
            {
                ChannelId = ActiveChannel,
                Limit = 200,
                BeforeHlcPhysicalMs = oldest.HlcPhysicalMs,
                BeforeHlcLogical = oldest.HlcLogical,
                BeforeEventId = ByteString.CopyFrom(Convert.FromHexString(oldest.EventIdHex))
            }
        });
        if (resp.Ok && resp.ListMessages is { } lm)
        {
            HasMoreMessages = lm.HasMore;
            var existing = new HashSet<string>(Messages.Select(x => x.EventIdHex), StringComparer.Ordinal);
            int insertIdx = 0;
            foreach (ChatMessage m in lm.Messages)
            {
                MessageRow row = ToMessageRow(m);
                if (existing.Add(row.EventIdHex))
                {
                    Messages.Insert(insertIdx++, row);
                }
            }
            if (!string.IsNullOrEmpty(_pendingJumpEventIdHex))
            {
                MessageRow? target = Messages.FirstOrDefault(x => x.EventIdHex == _pendingJumpEventIdHex);
                if (target is not null)
                {
                    _pendingJumpEventIdHex = string.Empty;
                    HighlightAndScrollTo(target);
                }
                else if (!HasMoreMessages)
                {
                    _pendingJumpEventIdHex = string.Empty;
                }
            }
        }
    }

    [RelayCommand]
    private async Task SaveDisplayNameAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(DisplayNameInput)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            SetDisplayName = new SetDisplayNameRequest { DisplayName = DisplayNameInput.Trim() }
        });
        if (resp.Ok && resp.SetDisplayName is { } sd)
        {
            LocalDisplayName = sd.DisplayName;
            ActionBanner = $"✓ {sd.DisplayName}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private void StartReply(MessageRow? row)
    {
        if (row is null || row.IsDeleted) return;
        EditingEventIdHex = string.Empty;
        EditingShortId = string.Empty;
        ReplyEventIdHex = row.EventIdHex;
        ReplySender = row.Sender;
        string raw = string.IsNullOrWhiteSpace(row.Body) && !string.IsNullOrEmpty(row.AttachmentFilename)
            ? $"[Image] {row.AttachmentFilename}"
            : row.Body.Replace("\r", "").Replace("\n", " ").Trim();
        ReplyPreview = raw.Length > 60 ? raw[..60] + "…" : raw;
    }

    [RelayCommand]
    private void CancelReply()
    {
        ReplyEventIdHex = string.Empty;
        ReplySender = string.Empty;
        ReplyPreview = string.Empty;
    }

    [RelayCommand]
    private void ClearPendingImage()
    {
        PendingImagePath = string.Empty;
    }

    [RelayCommand]
    private void OpenImage(string? path)
    {
        if (string.IsNullOrWhiteSpace(path) || !File.Exists(path)) return;
        try
        {
            if (OperatingSystem.IsLinux())
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("xdg-open", path) { UseShellExecute = false });
            else
                System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(path) { UseShellExecute = true });
        }
        catch { }
    }

    [RelayCommand]
    private async Task FetchMessageAttachmentAsync(MessageRow? row)
    {
        if (row is null || string.IsNullOrEmpty(row.AttachmentFileIdHex)) return;
        await FetchFileAsync(new FileRow(row.AttachmentFileIdHex, row.AttachmentFileIdHex[..Math.Min(8, row.AttachmentFileIdHex.Length)], row.AttachmentFilename, string.Empty));
    }

    [RelayCommand]
    private async Task SendMessageAsync()
    {
        if (_client is null) return;

        string text = (ComposerText ?? string.Empty).TrimEnd('\r', '\n');
        string imgPath = PendingImagePath?.Trim() ?? string.Empty;
        if (string.IsNullOrWhiteSpace(text) && string.IsNullOrEmpty(imgPath)) return;
        NativeNotifier.DismissChannel(ActiveChannel);

        try
        {
            if (IsEditing)
            {
                byte[] targetBytes = Convert.FromHexString(EditingEventIdHex);
                Response resp = await _client.RequestAsync(new Request
                {
                    EditMessage = new EditMessageRequest
                    {
                        TargetEventId = ByteString.CopyFrom(targetBytes),
                        NewBodyText = text
                    }
                });
                if (resp.Ok)
                {
                    EditingEventIdHex = string.Empty;
                    EditingShortId = string.Empty;
                    ComposerText = string.Empty;
                    await RefreshMessagesInternalAsync(restoreScroll: false);
                }
                else
                {
                    ActionBanner = $"{resp.Error?.Message}";
                }
                return;
            }

            var smReq = new SendMessageRequest
            {
                ChannelId = ActiveChannel,
                BodyText = text,
                LocalImagePath = imgPath
            };
            if (!string.IsNullOrEmpty(ReplyEventIdHex))
            {
                smReq.ReplyToEventId = ByteString.CopyFrom(Convert.FromHexString(ReplyEventIdHex));
            }
            Response sendResp = await _client.RequestAsync(new Request { SendMessage = smReq });
            if (sendResp.Ok)
            {
                ComposerText = string.Empty;
                PendingImagePath = string.Empty;
                CancelReply();
                IsAtBottom = true;
                UnreadBelowCount = 0;
                ScrollToBottomRequested?.Invoke();
            }
            else
            {
                ActionBanner = $"{sendResp.Error?.Message}";
            }
        }
        catch (Exception ex)
        {
            ActionBanner = ex.Message;
        }
    }

    [RelayCommand]
    private void StartEditMessage(MessageRow row)
    {
        if (!row.CanMutate) return;
        EditingEventIdHex = row.EventIdHex;
        EditingShortId = row.ShortId;
        ComposerText = row.Body;
    }

    [RelayCommand]
    private void CancelEdit()
    {
        EditingEventIdHex = string.Empty;
        EditingShortId = string.Empty;
        ComposerText = string.Empty;
    }

    [RelayCommand]
    private async Task DeleteMessageAsync(MessageRow row)
    {
        if (_client is null || !row.CanMutate) return;
        byte[] targetBytes = Convert.FromHexString(row.EventIdHex);
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteMessage = new DeleteMessageRequest { TargetEventId = ByteString.CopyFrom(targetBytes) }
        });
        if (resp.Ok)
        {
            await RefreshMessagesInternalAsync(restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task PutFileAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(UploadPathInput)) return;
        string path = UploadPathInput.Trim().Trim('"');
        if (string.IsNullOrEmpty(path)) return;

        Response resp = await _client.RequestAsync(new Request
        {
            PutFile = new PutFileRequest { LocalPath = path, ChannelId = ActiveChannel }
        });
        if (resp.Ok && resp.PutFile?.Manifest is { } mf)
        {
            UploadPathInput = string.Empty;
            ActionBanner = $"{Str.Upload}: {mf.Filename}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task FetchFileAsync(FileRow row)
    {
        if (_client is null) return;
        string dlDir = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            "Downloads",
            "WireLoom");
        Directory.CreateDirectory(dlDir);
        string exportPath = Path.Combine(dlDir, row.Filename);

        Response resp = await _client.RequestAsync(new Request
        {
            FetchFile = new FetchFileRequest
            {
                FileId = ByteString.CopyFrom(Convert.FromHexString(row.FileIdHex)),
                ExportPath = exportPath,
                Pin = true
            }
        });
        if (resp.Ok && resp.FetchFile is { } ff)
        {
            string outPath = string.IsNullOrEmpty(ff.ExportedPath) ? exportPath : ff.ExportedPath;
            ActionBanner = $"{Str.Fetch} ({ff.ChunksFetched}) -> {outPath}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task DeleteFileAsync(FileRow row)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteFile = new DeleteFileRequest
            {
                FileId = ByteString.CopyFrom(Convert.FromHexString(row.FileIdHex))
            }
        });
        if (!resp.Ok)
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    [RelayCommand]
    private async Task RemovePeerAsync(PeerRow row)
    {
        if (_client is null || !row.CanRemove || string.IsNullOrEmpty(row.NodeIdHex)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            RemovePeer = new RemovePeerRequest
            {
                NodeId = ByteString.CopyFrom(Convert.FromHexString(row.NodeIdHex))
            }
        });
        if (!resp.Ok)
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    [RelayCommand]
    private async Task SelectBindAdapterAsync(string? target)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            SelectBindAdapter = new SelectBindAdapterRequest
            {
                AdapterIdOrIp = target?.Trim() ?? string.Empty
            }
        });
        if (resp.Ok && resp.SelectBindAdapter is { } sb)
        {
            ActionBanner = $"{Str.Bind}: {sb.BoundListenAddr} (MTU {sb.EffectiveMtu})";
            await RefreshCoreAsync(refreshAdapters: true, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task InitClusterAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            InitCluster = new InitClusterRequest
            {
                DisplayName = Environment.MachineName,
                Role = NodeRole.Full
            }
        });
        if (resp.Ok && resp.InitCluster is { } ic)
        {
            LastInviteOutput = ic.InviteCode;
            ActionBanner = $"{Str.InitCluster}: {ic.ClusterIdHex}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task CreateInviteAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            CreateInvite = new CreateInviteRequest { TtlSeconds = 0 }
        });
        if (resp.Ok && resp.CreateInvite is { } ci)
        {
            LastInviteOutput = ci.InviteCode;
            ActionBanner = Str.NewInvite;
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task JoinClusterAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(InviteInput)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            JoinCluster = new JoinClusterRequest
            {
                InviteCode = InviteInput.Trim(),
                DisplayName = Environment.MachineName,
                Role = NodeRole.Full
            }
        });
        if (resp.Ok && resp.JoinCluster is { } jc)
        {
            InviteInput = string.Empty;
            ActionBanner = $"{Str.Join}: {jc.ClusterIdHex}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task ReconnectPeersAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request { ReconnectPeers = new ReconnectPeersRequest() });
        if (resp.Ok && resp.ReconnectPeers is { } rp)
        {
            ActionBanner = $"{Str.Dial}: {rp.TriggeredPeers}";
        }
    }

    [RelayCommand]
    private void SetBitrate(string mbpsStr)
    {
        if (uint.TryParse(mbpsStr, out uint v)) ShareBitrateMbps = v;
    }

    [RelayCommand]
    private void SetFps(string fpsStr)
    {
        if (uint.TryParse(fpsStr, out uint v)) ShareFps = v;
    }

    [RelayCommand]
    private async Task TriggerVoiceAsync(string action)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = action, RoomId = "general" }
        });
        if (resp.Ok && resp.VoiceAction is { } va)
        {
            VoiceActive = va.Active;
            VoiceMuted = va.Muted;
            ActionBanner = VoiceStateText;
        }
        else
        {
            ActionBanner = $"{resp.Error?.Code}: {resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task TriggerScreenShareAsync(string action)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ScreenShareAction = new ScreenShareActionRequest
            {
                Action = action,
                TargetBitrateMbps = ShareBitrateMbps,
                TargetFps = ShareFps,
                MtuOverride = 0
            }
        });
        if (resp.Ok && resp.ScreenShareAction is { } sa)
        {
            ScreenSharing = sa.Sharing;
            ScreenWatching = sa.Watching;
            if (action == "watch")
            {
                TrySpawnViewer(_socketPath);
            }
            if (sa.Sharing || sa.Watching)
            {
                string mode = sa.Sharing ? Str.ScreenSharing : Str.ScreenWatching;
                string zc = sa.ZeroCopyActive ? "ON" : "OFF";
                ScreenInfo = $"{mode} | {sa.Codec} | MTU {sa.NegotiatedMtu} | ZC:{zc}";
                ActionBanner = $"{mode} | {ShareBitrateMbps}Mbps@{ShareFps}fps | MTU {sa.NegotiatedMtu}";
            }
            else
            {
                ScreenInfo = Str.ScreenIdle;
                if (IsScreenStatusBanner(ActionBanner))
                {
                    ActionBanner = string.Empty;
                }
            }
        }
        else
        {
            ActionBanner = $"{resp.Error?.Code}: {resp.Error?.Message}";
        }
    }

    private static bool IsScreenStatusBanner(string? banner)
    {
        if (string.IsNullOrEmpty(banner)) return false;
        return banner.StartsWith(UiStrings.EnUs.ScreenWatching, StringComparison.Ordinal)
            || banner.StartsWith(UiStrings.ZhHans.ScreenWatching, StringComparison.Ordinal)
            || banner.StartsWith(UiStrings.EnUs.ScreenSharing, StringComparison.Ordinal)
            || banner.StartsWith(UiStrings.ZhHans.ScreenSharing, StringComparison.Ordinal)
            || banner.StartsWith(UiStrings.EnUs.ScreenIdle, StringComparison.Ordinal)
            || banner.StartsWith(UiStrings.ZhHans.ScreenIdle, StringComparison.Ordinal);
    }

    private static bool TrySpawnViewer(string socketPath)
    {
        string exeName = OperatingSystem.IsWindows() ? "wireloom-viewer.exe" : "wireloom-viewer";
        string[] candidates =
        {
            Path.Combine(AppContext.BaseDirectory, exeName),
            Path.Combine("clients", "viewer", "target", "release", exeName),
            Path.Combine("clients", "viewer", "target", "debug", exeName),
            Path.Combine("..", "viewer", "target", "release", exeName),
            Path.Combine("..", "viewer", "target", "debug", exeName),
            exeName
        };
        foreach (string cand in candidates)
        {
            if (cand.Contains(Path.DirectorySeparatorChar) && !File.Exists(cand)) continue;
            try
            {
                var psi = new System.Diagnostics.ProcessStartInfo(cand) { UseShellExecute = false };
                psi.ArgumentList.Add("--socket");
                psi.ArgumentList.Add(socketPath);
                if (System.Diagnostics.Process.Start(psi) is not null) return true;
            }
            catch { }
        }
        return false;
    }

    public void UpdateScalingDiagnostics(double scale, double logicalW, double logicalH, string platform)
    {
        int physW = (int)Math.Round(logicalW * scale);
        int physH = (int)Math.Round(logicalH * scale);
        ScalingDiagnostics = $"Avalonia 12 | {platform} | {scale:F2}x ({physW}x{physH})";
    }

    private void OnDaemonEvent(Event ev)
    {
        Dispatcher.UIThread.Post(() =>
        {
            switch (ev.PayloadCase)
            {
                case Event.PayloadOneofCase.PeerPresenceChanged:
                case Event.PayloadOneofCase.PeerBookUpdated:
                case Event.PayloadOneofCase.ClusterStateChanged:
                case Event.PayloadOneofCase.AdaptersChanged:
                    _ = RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
                    break;
                case Event.PayloadOneofCase.ChatMessageReceived when ev.ChatMessageReceived.Message is { } msg:
                    string msgHex = Convert.ToHexString(msg.EventId.Span).ToLowerInvariant();
                    bool alreadyExists = Messages.Any(x => x.EventIdHex == msgHex);
                    bool activelyReading = _isWindowActive && IsAtBottom && msg.ChannelId == ActiveChannel;
                    if (!msg.IsSelf && !msg.IsDeleted && !msg.IsEdited && !alreadyExists && !activelyReading)
                    {
                        string notifyBody = string.IsNullOrWhiteSpace(msg.BodyText) && !string.IsNullOrEmpty(msg.AttachmentFilename)
                            ? $"[Image] {msg.AttachmentFilename}"
                            : msg.BodyText;
                        NativeNotifier.Notify(
                            msg.ChannelId,
                            $"{msg.SenderName} · #{msg.ChannelId}",
                            notifyBody);
                    }
                    if (msg.ChannelId != ActiveChannel) break;
                    if (string.IsNullOrWhiteSpace(SearchQuery))
                    {
                        bool inserted = UpsertMessageRow(ToMessageRow(msg));
                        if (inserted)
                        {
                            if (IsAtBottom)
                            {
                                ScrollToBottomRequested?.Invoke();
                            }
                            else
                            {
                                UnreadBelowCount++;
                            }
                        }
                    }
                    else
                    {
                        _ = RefreshMessagesInternalAsync(restoreScroll: false);
                    }
                    break;
                case Event.PayloadOneofCase.ChunkTransferProgress when ev.ChunkTransferProgress is { } p:
                    string fid = Convert.ToHexString(p.FileId.Span).ToLowerInvariant();
                    string shortId = fid.Length >= 8 ? fid[..8] : fid;
                    ChunkProgress = $"{shortId}: {p.CompletedChunks}/{p.TotalChunks} ({p.BytesPerSec / 1024} KB/s, {p.ActiveSources} src)";
                    break;
                case Event.PayloadOneofCase.ForzaStateChanged when ev.ForzaStateChanged is { } fz:
                    ApplyForzaState(fz.Active, fz.UdpListening, fz.DemoActive, fz.DemoDual, fz.UseImperial, fz.ShmPath, fz.UdpPorts);
                    break;
                case Event.PayloadOneofCase.MediaTelemetry when ev.MediaTelemetry is { } t:
                    bool wasWatching = ScreenWatching;
                    bool wasSharing = ScreenSharing;
                    VoiceActive = t.VoiceActive;
                    ScreenSharing = t.ScreenSharing;
                    ScreenWatching = t.ScreenWatching;
                    if (!t.ScreenSharing && !t.ScreenWatching)
                    {
                        ScreenInfo = Str.ScreenIdle;
                        if (wasWatching || wasSharing || IsScreenStatusBanner(ActionBanner))
                        {
                            ActionBanner = string.Empty;
                        }
                    }
                    bool mediaIdle = !t.VoiceActive && !t.ScreenSharing && !t.ScreenWatching
                        && t.VideoBitrateKbps == 0 && t.VideoFps <= 0.01f && t.VoiceLevelDb <= -89.5f;
                    if (mediaIdle)
                    {
                        TelemetrySummary = Str.TelemetryIdle;
                    }
                    else
                    {
                        TelemetrySummary = $"Voice {t.VoiceLevelDb:F1} dBFS | RTT {t.RttMs}ms | MTU {t.EffectiveMtu} | Loss {t.PacketLossPercent:F2}% | Video {t.VideoBitrateKbps / 1000.0:F1} Mbps@{t.VideoFps:F0}fps | FEC {t.FecOverheadPercent:F1}% | ZC {(t.ZeroCopyActive ? "ON" : "OFF")}";
                    }
                    break;
            }
        });
    }

    private bool UpsertMessageRow(MessageRow row)
    {
        for (int i = 0; i < Messages.Count; i++)
        {
            if (Messages[i].EventIdHex == row.EventIdHex)
            {
                row.ShowFullTimestamp = Messages[i].ShowFullTimestamp;
                Messages[i] = row;
                return false;
            }
        }
        Messages.Add(row);
        return true;
    }

    private static string FormatBytes(ulong b) =>
        b >= 1024UL * 1024UL ? $"{b / (1024.0 * 1024.0):F1} MiB"
        : b >= 1024UL ? $"{b / 1024.0:F1} KiB"
        : $"{b} B";

    private PeerRow ToPeerRow(PeerInfo p)
    {
        string state = p.State switch
        {
            PeerConnectionState.Online => "ONLINE",
            PeerConnectionState.Connecting => "CONNECT",
            PeerConnectionState.Offline => "OFFLINE",
            _ => "UNKNOWN"
        };
        string role = p.Role == NodeRole.Light ? Str.RoleLight : Str.RoleFull;
        string link = p.LinkKind switch
        {
            AdapterKind.WireguardTun => "WG",
            AdapterKind.PhysicalLan => "LAN",
            AdapterKind.Loopback => "LOCAL",
            _ => "OTHER"
        };
        string display = p.IsSelf ? $"{p.DisplayName} {Str.SelfSuffix}" : p.DisplayName;
        string nodeHex = Convert.ToHexString(p.NodeId.Span).ToLowerInvariant();
        return new PeerRow(
            nodeHex,
            p.Fingerprint,
            display,
            state,
            role,
            $"{link} | {p.RttMs}ms | MTU {p.EffectiveMtu}",
            string.Join(", ", p.Endpoints),
            p.State == PeerConnectionState.Online,
            !p.IsSelf);
    }

    private MessageRow ToMessageRow(ChatMessage m)
    {
        string hex = Convert.ToHexString(m.EventId.Span).ToLowerInvariant();
        string shortId = hex.Length >= 12 ? hex[..12] : hex;
        string body = m.IsDeleted ? Str.MsgDeleted : m.BodyText;
        string? firstCode = m.IsDeleted ? null : MarkdownRenderer.ExtractFirstCodeBlock(m.BodyText);
        string tag = m.IsDeleted ? Str.TagDeleted : m.IsEdited ? Str.TagEdited : string.Empty;
        string attFileIdHex = m.AttachmentFileId.IsEmpty ? string.Empty : Convert.ToHexString(m.AttachmentFileId.Span).ToLowerInvariant();
        string attMime = m.AttachmentMime ?? string.Empty;
        string attName = m.AttachmentFilename ?? string.Empty;
        string attLower = attName.ToLowerInvariant();
        bool isImg = attMime.StartsWith("image/", StringComparison.OrdinalIgnoreCase)
            || attLower.EndsWith(".png") || attLower.EndsWith(".jpg") || attLower.EndsWith(".jpeg")
            || attLower.EndsWith(".webp") || attLower.EndsWith(".gif") || attLower.EndsWith(".bmp");
        if (!string.IsNullOrEmpty(attFileIdHex) && !isImg)
        {
            string fshort = attFileIdHex.Length >= 8 ? attFileIdHex[..8] : attFileIdHex;
            tag = string.IsNullOrEmpty(tag) ? $"[file:{fshort}]" : $"{tag} [file:{fshort}]";
        }
        string shortTs = UiStrings.FormatShortTime(m.HlcPhysicalMs);
        string fullTs = UiStrings.FormatFullTime(m.HlcPhysicalMs);
        string dateLabel = UiStrings.FormatDatePill(m.HlcPhysicalMs, Str.Locale);
        string replyToHex = m.ReplyToEventId.IsEmpty ? string.Empty : Convert.ToHexString(m.ReplyToEventId.Span).ToLowerInvariant();
        var row = new MessageRow(
            hex, shortId, m.ChannelId, m.SenderName, body, firstCode, tag,
            m.HlcPhysicalMs, m.HlcLogical, shortTs, fullTs, dateLabel, m.IsDeleted, m.IsSelf,
            replyToHex, m.ReplyToSender ?? string.Empty, m.ReplyToPreview ?? string.Empty,
            attFileIdHex, attName, m.AttachmentLocalPath ?? string.Empty, isImg, m.AttachmentReady)
        {
            ShowFullTimestamp = _expandedTimestamps.Contains(hex)
        };
        return row;
    }

    public async ValueTask DisposeAsync()
    {
        if (_client is not null)
        {
            await _client.DisposeAsync().ConfigureAwait(false);
            _client = null;
        }
    }
}
