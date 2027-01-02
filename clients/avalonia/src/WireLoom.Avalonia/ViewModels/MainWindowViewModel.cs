using System.Collections.ObjectModel;
using System.Globalization;
using System.Reflection;
using System.Runtime.InteropServices;
using Avalonia.Media.Imaging;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Forza;
using WireLoom.Avalonia.Ipc;
using WireLoom.Avalonia.Ui;

namespace WireLoom.Avalonia.ViewModels;

public sealed record ChannelRow(
    string Id,
    string Name,
    bool IsActive,
    string ActiveBg = "#27272F",
    string IdleBg = "#1E1E24",
    string ActiveBorder = "#52525B",
    string IdleBorder = "#12FFFFFF")
{
    public bool IsDefault => string.Equals(Id, "general", StringComparison.OrdinalIgnoreCase);
    public string DisplayLabel => $"# {Name}";
    public string RowBackground => IsActive ? ActiveBg : IdleBg;
    public string RowBorder => IsActive ? ActiveBorder : IdleBorder;
    public string RowForeground => IsActive ? "#ECEEF2" : "#8E929B";
}

public sealed partial class PendingAttachmentItem : ObservableObject
{
    public PendingAttachmentItem(string localPath)
    {
        LocalPath = localPath;
        FileName = Path.GetFileName(localPath);
        IsImage = AlbumLayoutHelper.IsLikelyImagePath(localPath);
        if (IsImage)
        {
            _ = LoadThumbAsync();
        }
    }

    public string LocalPath { get; }
    public string FileName { get; }
    public bool IsImage { get; }
    public bool IsFile => !IsImage;
    public string ChipLabel => $"📎 {FileName}";

    [ObservableProperty] private Bitmap? _thumbnail;

    private async Task LoadThumbAsync()
    {
        try
        {
            Bitmap? bmp = await ImageBitmapCache.LoadDecodedAsync(LocalPath, 128).ConfigureAwait(false);
            if (bmp is not null)
            {
                Dispatcher.UIThread.Post(() => Thumbnail = bmp);
            }
        }
        catch (Exception ex)
        {
            CrashLogger.LogException("PendingAttachmentItem.LoadThumbAsync", ex);
        }
    }
}

public sealed partial class MessageAttachmentTile : ObservableObject
{
    public MessageAttachmentTile(
        string fileIdHex,
        string filename,
        string mime,
        string sizeText,
        string localPath,
        string thumbPath,
        string previewPath,
        int imageIndex,
        double tileWidth,
        double tileHeight,
        bool isSingleImage,
        string overflowBadge,
        IReadOnlyList<MessageAttachmentTile> albumSiblings)
    {
        FileIdHex = fileIdHex;
        Filename = filename;
        Mime = mime;
        SizeText = sizeText;
        LocalPath = localPath;
        ThumbPath = string.IsNullOrEmpty(thumbPath) ? localPath : thumbPath;
        PreviewPath = string.IsNullOrEmpty(previewPath) ? ThumbPath : previewPath;
        ImageIndex = imageIndex;
        TileWidth = tileWidth;
        TileHeight = tileHeight;
        IsSingleImage = isSingleImage;
        OverflowBadge = overflowBadge;
        AlbumSiblings = albumSiblings;
        _ = LoadBitmapAsync();
    }

    public string FileIdHex { get; }
    public string Filename { get; }
    public string Mime { get; }
    public string SizeText { get; }
    public string LocalPath { get; }
    public string ThumbPath { get; }
    public string PreviewPath { get; }
    public int ImageIndex { get; }
    public double TileWidth { get; }
    public double TileHeight { get; }
    public bool IsSingleImage { get; }
    public global::Avalonia.Media.Stretch ImageStretch =>
        IsSingleImage ? global::Avalonia.Media.Stretch.Uniform : global::Avalonia.Media.Stretch.UniformToFill;
    public string OverflowBadge { get; }
    public bool HasOverflowBadge => !string.IsNullOrEmpty(OverflowBadge);
    public IReadOnlyList<MessageAttachmentTile> AlbumSiblings { get; }

    [ObservableProperty] private Bitmap? _bitmap;
    [ObservableProperty] private bool _isLoading = true;
    [ObservableProperty] private bool _loadFailed;

    private async Task LoadBitmapAsync()
    {
        try
        {
            // Chat bubble strictly decodes Core's lightweight <=1024px thumbnail!
            int decodeW = Math.Clamp((int)Math.Ceiling(TileWidth * 2.0), 240, 1024);
            Bitmap? bmp = await ImageBitmapCache.LoadDecodedAsync(ThumbPath, decodeW).ConfigureAwait(false);
            Dispatcher.UIThread.Post(() =>
            {
                IsLoading = false;
                if (bmp is not null)
                {
                    Bitmap = bmp;
                    LoadFailed = false;
                }
                else
                {
                    LoadFailed = true;
                }
            });
        }
        catch (Exception ex)
        {
            CrashLogger.LogException("MessageAttachmentTile.LoadBitmapAsync", ex);
            Dispatcher.UIThread.Post(() =>
            {
                IsLoading = false;
                LoadFailed = true;
            });
        }
    }
}

public sealed record AlbumRowViewModel(double RowHeight, IReadOnlyList<MessageAttachmentTile> Tiles);

public sealed record MessageFileCardItem(
    string FileIdHex,
    string Filename,
    string Mime,
    string SizeText,
    string LocalPath,
    bool IsImage,
    bool Ready,
    bool ImageTooLarge,
    uint ImageWidth,
    uint ImageHeight,
    string DownloadingLabel,
    string TooLargeLabel)
{
    public string CardTitle => $"📎 {(string.IsNullOrEmpty(Filename) ? "attachment" : Filename)}";
    public string CardSub => ImageTooLarge
        ? $"{SizeText} · {ImageWidth}×{ImageHeight} · {TooLargeLabel}"
        : $"{SizeText} · {(string.IsNullOrEmpty(Mime) ? "file" : Mime)}{(IsImage && !Ready ? $" · {DownloadingLabel}" : string.Empty)}";
    public bool CanSave => !string.IsNullOrEmpty(FileIdHex);
    public bool CanOpenExternal => ImageTooLarge && !string.IsNullOrEmpty(LocalPath);
}

public sealed record PeerRow(
    string NodeIdHex,
    string Fingerprint,
    string RawName,
    string Name,
    string StateText,
    string LinkKindText,
    string RoleText,
    string MetricsText,
    string EndpointsText,
    bool IsOnline,
    bool CanRemove);

public sealed partial class PeerMixRow : ObservableObject
{
    public PeerMixRow(string nodeIdHex, string name, float volume = 1.0f, bool localMuted = false)
    {
        NodeIdHex = nodeIdHex;
        Name = name;
        _volume = volume;
        _localMuted = localMuted;
    }

    public string NodeIdHex { get; }
    public string Name { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(VolumeLabel))]
    private float _volume;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(MuteButtonText))]
    private bool _localMuted;

    public string VolumeLabel => $"{Math.Round(Volume * 100f):0}%";
    public string MuteButtonText => LocalMuted ? "🔇" : "🔊";
}

/// <summary>
/// Mutable observable driver pill row so 4Hz Forza telemetry updates patch properties in place
/// without clearing & recreating ObservableCollection items.
/// </summary>
public sealed partial class ForzaDriverPillRow : ObservableObject
{
    public ForzaDriverPillRow(
        string id,
        string name,
        string carText,
        string speedText,
        string dotColor,
        string pillBackground,
        string pillBorder)
    {
        Id = id;
        _name = name;
        _carText = carText;
        _speedText = speedText;
        _dotColor = dotColor;
        _pillBackground = pillBackground;
        _pillBorder = pillBorder;
    }

    public string Id { get; }

    [ObservableProperty] private string _name;
    [ObservableProperty] private string _carText;
    [ObservableProperty] private string _speedText;
    [ObservableProperty] private string _dotColor;
    [ObservableProperty] private string _pillBackground;
    [ObservableProperty] private string _pillBorder;

    public override string ToString() => Name == Id ? Id : $"{Name} ({Id})";
}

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
        string attachmentMime,
        string attachmentSizeText,
        string attachmentLocalPath,
        bool isImage,
        bool attachmentReady,
        IReadOnlyList<MessageAttachmentTile> readyImages,
        IReadOnlyList<AlbumRowViewModel> albumRows,
        IReadOnlyList<MessageFileCardItem> fileCards,
        string selfBubbleBg,
        string selfBubbleBorder,
        string peerBubbleBg,
        string peerBubbleBorder,
        string highlightBg,
        string highlightBorder,
        string avatarBg,
        string avatarFg,
        Bitmap? avatarBitmap)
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
        AttachmentMime = attachmentMime;
        AttachmentSizeText = attachmentSizeText;
        AttachmentLocalPath = attachmentLocalPath;
        IsImage = isImage;
        AttachmentReady = attachmentReady;
        ReadyImages = readyImages;
        AlbumRows = albumRows;
        FileCards = fileCards;
        _selfBubbleBg = selfBubbleBg;
        _selfBubbleBorder = selfBubbleBorder;
        _peerBubbleBg = peerBubbleBg;
        _peerBubbleBorder = peerBubbleBorder;
        _highlightBg = highlightBg;
        _highlightBorder = highlightBorder;
        AvatarBackground = avatarBg;
        AvatarForeground = avatarFg;
        AvatarBitmap = avatarBitmap;
    }

    private readonly string _selfBubbleBg;
    private readonly string _selfBubbleBorder;
    private readonly string _peerBubbleBg;
    private readonly string _peerBubbleBorder;
    private readonly string _highlightBg;
    private readonly string _highlightBorder;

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
    public string CardBackground => IsHighlighted ? _highlightBg : (IsSelf ? _selfBubbleBg : _peerBubbleBg);
    public string CardBorder => IsHighlighted ? _highlightBorder : (IsSelf ? _selfBubbleBorder : _peerBubbleBorder);
    public string AvatarBackground { get; }
    public string AvatarForeground { get; }
    public Bitmap? AvatarBitmap { get; }
    public bool HasCustomAvatar => AvatarBitmap is not null;
    public bool HasInitialAvatar => AvatarBitmap is null;
    public string SenderBrush => IsSelf ? "#FFFFFF" : "#C8CBD3";
    public string ReplyToEventIdHex { get; }
    public string ReplyToSender { get; }
    public string ReplyToPreview { get; }
    public bool HasReplyQuote => !IsDeleted && !string.IsNullOrEmpty(ReplyToPreview);
    public string ReplyQuoteText => $"↩ {ReplyToSender}: {ReplyToPreview}";
    public string AttachmentFileIdHex { get; }
    public string AttachmentFilename { get; }
    public string AttachmentMime { get; }
    public string AttachmentSizeText { get; }
    public string AttachmentLocalPath { get; }
    public bool IsImage { get; }
    public bool AttachmentReady { get; }
    public IReadOnlyList<MessageAttachmentTile> ReadyImages { get; }
    public IReadOnlyList<AlbumRowViewModel> AlbumRows { get; }
    public IReadOnlyList<MessageFileCardItem> FileCards { get; }
    public bool HasAlbum => !IsDeleted && AlbumRows.Count > 0;
    public bool HasFileCards => !IsDeleted && FileCards.Count > 0;
    public bool HasBodyText => IsDeleted || !string.IsNullOrEmpty(Body);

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

public sealed record AdapterRow(string Ipv4, string RawName, string Name, string KindText, string IpMtuText, bool IsSelected, bool IsProxy, bool CanBind);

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
    [ObservableProperty] private string _activeWorkspace = "chat"; // "chat" | "forza" | "files" | "settings"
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
    [ObservableProperty] private string _uploadPathInput = string.Empty;
    [ObservableProperty] private string _lastInviteOutput = string.Empty;
    [ObservableProperty] private string _actionBanner = string.Empty;
    [ObservableProperty] private bool _voiceActive;
    [ObservableProperty] private bool _voiceMuted;
    [ObservableProperty] private bool _voiceDeafened;
    [ObservableProperty] private bool _voicePttMode;
    [ObservableProperty] private bool _voicePttPressed;
    [ObservableProperty] private float _voiceMasterVolume = 1.0f;
    [ObservableProperty] private float _voiceVadThresholdDb = -45.0f;
    [ObservableProperty] private string _voiceQualityPreset = "voip_32k";
    [ObservableProperty] private bool _screenSharing;
    [ObservableProperty] private bool _screenWatching;
    [ObservableProperty] private string _screenTargetNodeIdHex = string.Empty;
    [ObservableProperty] private string _screenTargetName = string.Empty;
    [ObservableProperty] private string _screenInfo = string.Empty;
    [ObservableProperty] private uint _shareBitrateMbps = 50;
    [ObservableProperty] private uint _shareFps = 60;
    [ObservableProperty] private bool _isAtBottom = true;
    [ObservableProperty] private int _unreadBelowCount;
    [ObservableProperty] private string _stickyDateText = string.Empty;

    // Persisted Layout properties
    [ObservableProperty] private double _leftPaneWidth = 250.0;
    [ObservableProperty] private double _leftChannelsHeight = 150.0;
    [ObservableProperty] private double _rightPaneWidth = 330.0;
    [ObservableProperty] private bool _leftPaneCollapsed;
    [ObservableProperty] private bool _rightPaneCollapsed;
    [ObservableProperty] private double _forzaSplitRatio = 0.66;
    [ObservableProperty] private bool _forzaChatMirrored;

    // Modal Prompt & 6 Danger Confirmations
    [ObservableProperty] private bool _isPromptOpen;
    [ObservableProperty] private string _promptKind = string.Empty;
    [ObservableProperty] private string _promptTitle = string.Empty;
    [ObservableProperty] private string _promptHint = string.Empty;
    [ObservableProperty] private string _promptInput = string.Empty;
    private string _promptExtra = string.Empty;

    [ObservableProperty] private bool _isDangerOpen;
    [ObservableProperty] private string _dangerKind = string.Empty;
    [ObservableProperty] private string _dangerText = string.Empty;
    [ObservableProperty] private string _dangerPayload = string.Empty;
    [ObservableProperty] private bool _deleteChannelMergeChecked = true;

    [ObservableProperty] private string _connectionStatusColor = ThemeTokens.SemanticWarning;
    [ObservableProperty] private string _sidebarFilter = string.Empty;
    private readonly List<ChannelRow> _allChannels = [];
    private readonly List<PeerRow> _allPeers = [];

    // Multi-attachment pending queue (up to 20 files/images per message)
    public ObservableCollection<PendingAttachmentItem> PendingAttachments { get; } = [];
    public bool HasPendingAttachments => PendingAttachments.Count > 0;

    // In-app Lightbox gallery state
    [ObservableProperty] private bool _isLightboxOpen;
    [ObservableProperty] private int _lightboxIndex;
    [ObservableProperty] private Bitmap? _lightboxBitmap;
    private List<MessageAttachmentTile> _lightboxImages = [];
    public bool HasMultipleLightboxImages => _lightboxImages.Count > 1;
    public string LightboxCounterText => _lightboxImages.Count > 0 ? $"{LightboxIndex + 1} / {_lightboxImages.Count}" : string.Empty;
    public MessageAttachmentTile? CurrentLightboxImage =>
        _lightboxImages.Count > 0 && LightboxIndex >= 0 && LightboxIndex < _lightboxImages.Count
            ? _lightboxImages[LightboxIndex] : null;
    public string LightboxCaptionText => CurrentLightboxImage is { } img ? $"{img.Filename} ({img.SizeText})" : string.Empty;

    public void AddPendingAttachment(string localPath)
    {
        if (string.IsNullOrWhiteSpace(localPath) || !File.Exists(localPath)) return;
        if (PendingAttachments.Any(x => string.Equals(x.LocalPath, localPath, StringComparison.Ordinal))) return;
        if (PendingAttachments.Count >= AlbumLayoutHelper.MaxPendingAttachments)
        {
            ActionBanner = Str.MaxAttachmentsReached;
            return;
        }
        PendingAttachments.Add(new PendingAttachmentItem(localPath));
        OnPropertyChanged(nameof(HasPendingAttachments));
        OnPropertyChanged(nameof(HasComposerDraft));
        OnPropertyChanged(nameof(ComposerSendFg));
    }

    [RelayCommand]
    private void RemovePendingAttachment(PendingAttachmentItem? item)
    {
        if (item is null) return;
        PendingAttachments.Remove(item);
        OnPropertyChanged(nameof(HasPendingAttachments));
        OnPropertyChanged(nameof(HasComposerDraft));
        OnPropertyChanged(nameof(ComposerSendFg));
    }

    public void OpenLightbox(IReadOnlyList<MessageAttachmentTile> images, int startIndex)
    {
        if (images.Count == 0) return;
        _lightboxImages = [.. images];
        LightboxIndex = Math.Clamp(startIndex, 0, _lightboxImages.Count - 1);
        IsLightboxOpen = true;
        OnPropertyChanged(nameof(HasMultipleLightboxImages));
        OnPropertyChanged(nameof(LightboxCounterText));
        OnPropertyChanged(nameof(CurrentLightboxImage));
        OnPropertyChanged(nameof(LightboxCaptionText));
        _ = LoadLightboxBitmapAsync();
    }

    [RelayCommand]
    private void OpenLightboxTile(MessageAttachmentTile? tile)
    {
        if (tile is null) return;
        OpenLightbox(tile.AlbumSiblings, tile.ImageIndex);
    }

    [RelayCommand]
    private void CloseLightbox()
    {
        IsLightboxOpen = false;
        LightboxBitmap = null;
    }

    [RelayCommand]
    private void LightboxPrev()
    {
        if (_lightboxImages.Count <= 1) return;
        LightboxIndex = (LightboxIndex + _lightboxImages.Count - 1) % _lightboxImages.Count;
        OnPropertyChanged(nameof(LightboxCounterText));
        OnPropertyChanged(nameof(CurrentLightboxImage));
        OnPropertyChanged(nameof(LightboxCaptionText));
        _ = LoadLightboxBitmapAsync();
    }

    [RelayCommand]
    private void LightboxNext()
    {
        if (_lightboxImages.Count <= 1) return;
        LightboxIndex = (LightboxIndex + 1) % _lightboxImages.Count;
        OnPropertyChanged(nameof(LightboxCounterText));
        OnPropertyChanged(nameof(CurrentLightboxImage));
        OnPropertyChanged(nameof(LightboxCaptionText));
        _ = LoadLightboxBitmapAsync();
    }

    [RelayCommand]
    private void OpenCurrentLightboxExternal()
    {
        if (CurrentLightboxImage is { } img) OpenImage(img.LocalPath);
    }

    public void SaveCurrentLightboxCopy(string destPath)
    {
        if (CurrentLightboxImage is not { } img || string.IsNullOrWhiteSpace(destPath)) return;
        try
        {
            File.Copy(img.LocalPath, destPath, overwrite: true);
            ActionBanner = $"{Str.LightboxSavedPrefix} {destPath}";
        }
        catch (Exception ex)
        {
            ActionBanner = ex.Message;
        }
    }

    private async Task LoadLightboxBitmapAsync()
    {
        try
        {
            if (CurrentLightboxImage is not { } img) return;
            // Lightbox loads GPU-safe PreviewPath (<= 4096px) decoded cleanly to <= 2048px width
            Bitmap? bmp = await ImageBitmapCache.LoadDecodedAsync(img.PreviewPath, 2048).ConfigureAwait(false);
            Dispatcher.UIThread.Post(() =>
            {
                if (IsLightboxOpen && CurrentLightboxImage?.LocalPath == img.LocalPath)
                    LightboxBitmap = bmp;
            });
        }
        catch (Exception ex)
        {
            CrashLogger.LogException("MainWindowViewModel.LoadLightboxBitmapAsync", ex);
        }
    }

    partial void OnSidebarFilterChanged(string value) => ApplySidebarFilter();

    private void ApplySidebarFilter()
    {
        string needle = SidebarFilter.Trim();
        Channels.Clear();
        foreach (ChannelRow c in _allChannels)
        {
            if (string.IsNullOrEmpty(needle)
                || c.Name.Contains(needle, StringComparison.OrdinalIgnoreCase)
                || c.Id.Contains(needle, StringComparison.OrdinalIgnoreCase))
            {
                Channels.Add(c);
            }
        }
        Peers.Clear();
        foreach (PeerRow p in _allPeers)
        {
            if (string.IsNullOrEmpty(needle)
                || p.Name.Contains(needle, StringComparison.OrdinalIgnoreCase)
                || p.Fingerprint.Contains(needle, StringComparison.OrdinalIgnoreCase)
                || p.EndpointsText.Contains(needle, StringComparison.OrdinalIgnoreCase))
            {
                Peers.Add(p);
            }
        }
    }

    public string MenuClusterLabel => Str.MenuCluster;
    public string MenuVoiceLabel => $"{Str.MenuVoice} ▾";
    public string MenuScreenLabel => $"{Str.MenuScreen} ▾";
    public string MenuForzaLabel => $"{Str.MenuForza} ▾";
    public string PromptConfirmLabel => PromptKind == "create_channel"
        ? Str.CreateBtn
        : (PromptKind == "rename_channel" ? Str.Save : Str.ConfirmAction);

    partial void OnPromptKindChanged(string value) => OnPropertyChanged(nameof(PromptConfirmLabel));

    public bool IsDangerDeleteChannel => DangerKind == "delete_channel";
    public string DangerConfirmButtonLabel => IsDangerDeleteChannel ? Str.ConfirmDeleteChannelBtn : Str.ConfirmAction;
    public string DeleteChannelMergeCheckboxText => $"{Str.DeleteChannelMergePrefix} (#{DefaultChannelName})";

    partial void OnDangerKindChanged(string value)
    {
        OnPropertyChanged(nameof(IsDangerDeleteChannel));
        OnPropertyChanged(nameof(DangerConfirmButtonLabel));
        OnPropertyChanged(nameof(DeleteChannelMergeCheckboxText));
    }

    public bool IsChatWorkspace => ActiveWorkspace == "chat";
    public bool IsForzaWorkspace => ActiveWorkspace == "forza";
    public bool IsGamesWorkspace => ActiveWorkspace == "games";
    public bool IsFilesWorkspace => ActiveWorkspace == "files";
    public bool IsSettingsWorkspace => ActiveWorkspace == "settings";
    public bool IsFullRightWorkspace => IsSettingsWorkspace || IsFilesWorkspace;
    public bool IsDailyWorkspace => !IsForzaWorkspace && !IsGamesWorkspace;
    public bool ForzaMode => IsForzaWorkspace;
    public bool IsLoadingOlderMessages { get; private set; }
    private bool _refreshInFlight;
    private bool _refreshQueued;

    [ObservableProperty]
    private ThemeTokens _theme = ThemeTokens.FromHex(ThemeTokens.DefaultGraphiteHex);

    public IReadOnlyList<AccentPresetItem> AccentPresets => ThemeTokens.BuildPresets(Str.Locale);

    public string NavChatBg => IsChatWorkspace ? Theme.AccentPrimary : "Transparent";
    public string NavForzaBg => IsForzaWorkspace ? Theme.AccentPrimary : "Transparent";
    public string NavGamesBg => IsGamesWorkspace ? Theme.AccentPrimary : "Transparent";
    public string NavFilesBg => IsFilesWorkspace ? Theme.AccentPrimary : "Transparent";
    public string NavSettingsBg => IsSettingsWorkspace ? Theme.AccentPrimary : "Transparent";

    public string NavChatFg => IsChatWorkspace ? Theme.AccentFg : Theme.TextSecondary;
    public string NavForzaFg => IsForzaWorkspace ? Theme.AccentFg : Theme.TextSecondary;
    public string NavGamesFg => IsGamesWorkspace ? Theme.AccentFg : Theme.TextSecondary;
    public string NavFilesFg => IsFilesWorkspace ? Theme.AccentFg : Theme.TextSecondary;
    public string NavSettingsFg => IsSettingsWorkspace ? Theme.AccentFg : Theme.TextSecondary;

    [ObservableProperty]
    private bool _gameTurnAlert;

    public GameStateSnapshot? GameState { get; private set; }
    public event Action<GameStateSnapshot>? GameStateUpdated;

    public bool HasComposerDraft => !string.IsNullOrWhiteSpace(ComposerText) || PendingAttachments.Count > 0;
    public string ComposerSendFg => HasComposerDraft ? Theme.AccentLabel : Theme.TextSecondary;

    private string _selfNodeIdHex = string.Empty;
    private readonly Dictionary<string, string> _peerAvatarPaths = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Bitmap> _avatarBitmapCache = new(StringComparer.Ordinal);

    [ObservableProperty]
    private string _selfAvatarPath = string.Empty;

    public Bitmap? SelfAvatarBitmap => GetOrLoadAvatarBitmap(SelfAvatarPath);
    public bool HasSelfCustomAvatar => SelfAvatarBitmap is not null;
    public bool HasSelfInitialAvatar => SelfAvatarBitmap is null;
    public string SelfInitial => string.IsNullOrWhiteSpace(LocalDisplayName)
        ? "?"
        : LocalDisplayName.Trim()[..1].ToUpperInvariant();
    public string SelfAvatarBg => ThemeTokens.AvatarBgForSeed(string.IsNullOrEmpty(_selfNodeIdHex) ? LocalDisplayName : _selfNodeIdHex);
    public string SelfAvatarFg => ThemeTokens.AvatarFgForSeed(string.IsNullOrEmpty(_selfNodeIdHex) ? LocalDisplayName : _selfNodeIdHex);

    private Bitmap? GetOrLoadAvatarBitmap(string? path)
    {
        if (string.IsNullOrWhiteSpace(path) || !File.Exists(path)) return null;
        if (_avatarBitmapCache.TryGetValue(path, out Bitmap? cached)) return cached;
        try
        {
            var fi = new FileInfo(path);
            if (fi.Length <= 0 || fi.Length > 8L * 1024 * 1024) return null;
            using FileStream fs = new(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            Bitmap bmp = Bitmap.DecodeToWidth(fs, 96);
            if (_avatarBitmapCache.Count >= 64) _avatarBitmapCache.Clear();
            _avatarBitmapCache[path] = bmp;
            return bmp;
        }
        catch (Exception ex)
        {
            CrashLogger.LogException($"GetOrLoadAvatarBitmap({path})", ex);
            return null;
        }
    }

    partial void OnSelfAvatarPathChanged(string value)
    {
        OnPropertyChanged(nameof(SelfAvatarBitmap));
        OnPropertyChanged(nameof(HasSelfCustomAvatar));
        OnPropertyChanged(nameof(HasSelfInitialAvatar));
        OnPropertyChanged(nameof(SelfAvatarBg));
        OnPropertyChanged(nameof(SelfAvatarFg));
    }

    partial void OnLocalDisplayNameChanged(string value)
    {
        OnPropertyChanged(nameof(SelfInitial));
        OnPropertyChanged(nameof(SelfAvatarBg));
        OnPropertyChanged(nameof(SelfAvatarFg));
    }

    partial void OnComposerTextChanged(string value)
    {
        OnPropertyChanged(nameof(HasComposerDraft));
        OnPropertyChanged(nameof(ComposerSendFg));
    }

    [ObservableProperty]
    private string _accentColor = ThemeTokens.DefaultGraphiteHex;

    [ObservableProperty]
    private string _accentColorInput = ThemeTokens.DefaultGraphiteHex;

    partial void OnAccentColorChanged(string value)
    {
        Theme = ThemeTokens.FromHex(value);
        Theme.ApplyToApplicationResources();
        OnPropertyChanged(nameof(NavChatBg));
        OnPropertyChanged(nameof(NavForzaBg));
        OnPropertyChanged(nameof(NavGamesBg));
        OnPropertyChanged(nameof(NavFilesBg));
        OnPropertyChanged(nameof(NavSettingsBg));
        OnPropertyChanged(nameof(NavChatFg));
        OnPropertyChanged(nameof(NavForzaFg));
        OnPropertyChanged(nameof(NavGamesFg));
        OnPropertyChanged(nameof(NavFilesFg));
        OnPropertyChanged(nameof(NavSettingsFg));
        OnPropertyChanged(nameof(ComposerSendFg));
        RebuildChannelThemeColors();
        AccentColorChanged?.Invoke(value);
    }

    private void RebuildChannelThemeColors()
    {
        for (int i = 0; i < _allChannels.Count; i++)
        {
            ChannelRow c = _allChannels[i];
            _allChannels[i] = new ChannelRow(c.Id, c.Name, c.Id == ActiveChannel, Theme.AccentSoftBg, Theme.BgL3, Theme.AccentBorder, Theme.BorderRest);
        }
        ApplySidebarFilter();
    }

    public event Action<string>? AccentColorChanged;

    [RelayCommand]
    private void SetAccentColor(string hex)
    {
        string norm = UiStateModel.NormalizeAccentHex(hex);
        AccentColor = norm;
        AccentColorInput = norm;
        _uiState.AccentColor = norm;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void ApplyCustomAccentColor() => SetAccentColor(AccentColorInput);

    partial void OnActiveWorkspaceChanged(string value)
    {
        OnPropertyChanged(nameof(IsChatWorkspace));
        OnPropertyChanged(nameof(IsForzaWorkspace));
        OnPropertyChanged(nameof(IsGamesWorkspace));
        OnPropertyChanged(nameof(IsFilesWorkspace));
        OnPropertyChanged(nameof(IsSettingsWorkspace));
        OnPropertyChanged(nameof(IsFullRightWorkspace));
        OnPropertyChanged(nameof(IsDailyWorkspace));
        OnPropertyChanged(nameof(ForzaMode));
        OnPropertyChanged(nameof(NavChatBg));
        OnPropertyChanged(nameof(NavForzaBg));
        OnPropertyChanged(nameof(NavGamesBg));
        OnPropertyChanged(nameof(NavFilesBg));
        OnPropertyChanged(nameof(NavSettingsBg));
        OnPropertyChanged(nameof(NavChatFg));
        OnPropertyChanged(nameof(NavForzaFg));
        OnPropertyChanged(nameof(NavGamesFg));
        OnPropertyChanged(nameof(NavFilesFg));
        OnPropertyChanged(nameof(NavSettingsFg));
        WorkspaceChanged?.Invoke(value);
    }

    public event Action<string>? WorkspaceChanged;
    public event Action? LayoutStateChanged;

    private readonly Dictionary<string, (float Volume, bool Muted)> _peerMixCache = new(StringComparer.Ordinal);
    public ObservableCollection<PeerMixRow> PeerMixes { get; } = [];
    public bool HasPeerMixes => PeerMixes.Count > 0;

    private static readonly string _guiInformationalVersion =
        typeof(MainWindowViewModel).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion
        ?? typeof(MainWindowViewModel).Assembly.GetName().Version?.ToString()
        ?? "0.1.0";

    public string GuiVersionText => $"Avalonia 12 · v{_guiInformationalVersion}";
    public string CoreVersionText => _isConnected && !string.IsNullOrEmpty(_daemonVersion)
        ? $"wireloomd v{_daemonVersion}"
        : Str.NotConnected;
    public string RuntimeVersionText => $".NET {Environment.Version} · {RuntimeInformation.OSArchitecture} · {(OperatingSystem.IsLinux() ? "Linux Wayland" : OperatingSystem.IsWindows() ? "Windows" : OperatingSystem.IsMacOS() ? "macOS" : "Desktop")}";
    public string FullVersionCopyText => $"WireLoom GUI: {GuiVersionText}\nWireLoom Core: {CoreVersionText}\nRuntime: {RuntimeVersionText}";

    public event Action<string, ChannelScrollState?>? RestoreChannelScrollRequested;
    public event Action<string>? ScrollToMessageRequested;
    private string _pendingJumpEventIdHex = string.Empty;
    private bool _isWindowActive = true;

    private bool IsChatVisibleWorkspace => IsChatWorkspace || IsForzaWorkspace || IsGamesWorkspace;

    public void SetWindowActive(bool active)
    {
        _isWindowActive = active;
        if (active && IsAtBottom && IsChatVisibleWorkspace)
        {
            NativeNotifier.DismissChannel(ActiveChannel);
        }
    }

    public WindowStateModel? GetSavedWindowState() => _uiState.GetWindowState("avalonia");

    public void PersistWindowState(WindowStateModel state)
    {
        if (_uiState.SetWindowState(state, "avalonia"))
        {
            UiStateStore.Save(_uiState);
        }
    }

    public event Action? ScrollToBottomRequested;
    public event Action? ComposerSubmitted;
    public event Action? LanguageChanged;
    public Func<ChannelScrollState>? CaptureCurrentScrollState { get; set; }

    public bool IsEditing => !string.IsNullOrEmpty(EditingEventIdHex);
    public string EditingBanner => IsEditing ? $"{Str.EditingPrefix} {EditingShortId}" : string.Empty;
    public bool IsReplying => !string.IsNullOrEmpty(ReplyEventIdHex);
    public string ReplyBanner => IsReplying ? $"↩ {Str.ReplyingTo} {ReplySender}: {ReplyPreview}" : string.Empty;
    public bool HasPendingImage => !string.IsNullOrEmpty(PendingImagePath);
    public string PendingImageBanner => HasPendingImage ? $"📎 {Str.ImageAttachedPrefix}: {Path.GetFileName(PendingImagePath)}" : string.Empty;
    public string LoadOlderLabel => $"↑ {Str.LoadOlderMessages}";
    public string SendImageLabel => $"+ {Str.AttachFile}";
    public bool CanDeleteChannel => !string.Equals(ActiveChannel, "general", StringComparison.OrdinalIgnoreCase);
    public bool HasLastInvite => !string.IsNullOrEmpty(LastInviteOutput);
    public string ActiveChannelName =>
        _allChannels.FirstOrDefault(c => string.Equals(c.Id, ActiveChannel, StringComparison.Ordinal))?.Name is { Length: > 0 } n
            ? n : ActiveChannel;
    public string DefaultChannelName =>
        _allChannels.FirstOrDefault(c => string.Equals(c.Id, "general", StringComparison.Ordinal))?.Name is { Length: > 0 } n
            ? n : "general";
    public string ActiveChannelTitle => $"#{ActiveChannelName}";
    public string SubmitButtonLabel => IsEditing ? Str.Save : Str.Send;
    public string VoiceJoinLabel => VoiceActive ? $"● {Str.LeaveVoice}" : Str.JoinVoice;
    public string VoiceMuteLabel => VoiceMuted ? $"🔇 {Str.Unmute}" : Str.Mute;
    public string VoiceDeafenLabel => VoiceDeafened ? $"🔕 {Str.Undeafen}" : Str.Deafen;
    public string VoicePttModeLabel => VoicePttMode ? $"● {Str.PttMode}" : Str.PttMode;
    public string VoicePttHoldLabel => VoicePttPressed ? $"● {Str.PttHold}" : Str.PttHold;
    public string VoiceMasterVolumeLabel => $"{Str.MasterVolume}: {Math.Round(VoiceMasterVolume * 100f):0}%";
    public string VoiceVadLabel => $"{Str.VadThreshold}: {VoiceVadThresholdDb:0} dB";
    public string VoiceQ32Label => VoiceQualityPreset == "voip_32k" ? "[32k]" : "32k";
    public string VoiceQ64Label => VoiceQualityPreset == "voip_64k" ? "[64k]" : "64k";
    public string VoiceQ128Label => VoiceQualityPreset == "music_128k" ? "[128k]" : "128k";
    public string VoiceQ256Label => VoiceQualityPreset == "music_256k" ? "[256k]" : "256k";
    public string VoiceQ510Label => VoiceQualityPreset == "studio_510k" ? "[510k]" : "510k";
    public string VoiceQPcm16Label => VoiceQualityPreset == "pcm_16" ? "[PCM16]" : "PCM16";
    public string VoiceQPcm24Label => VoiceQualityPreset == "pcm_24" ? "[PCM24]" : "PCM24";
    public string ScreenShareLabel => ScreenSharing ? $"■ {Str.StopShareShort}" : Str.StartShareShort;
    public string ScreenWatchLabel => ScreenWatching ? $"■ {Str.StopWatching}" : Str.WatchViewer;
    public string ScreenTargetDisplay => string.IsNullOrEmpty(ScreenTargetName) ? Str.TargetAllPeers : ScreenTargetName;
    public string VoiceStateText =>
        $"{Str.VoiceStatePrefix}: {(VoiceActive ? Str.VoiceInRoom : Str.VoiceOff)} | {Str.MicPrefix}: {(VoiceMuted ? Str.MicMuted : Str.MicLive)}";
    public string Bitrate20Label => ShareBitrateMbps == 20 ? "[20M]" : "20M";
    public string Bitrate35Label => ShareBitrateMbps == 35 ? "[35M]" : "35M";
    public string Bitrate50Label => ShareBitrateMbps == 50 ? "[50M]" : "50M";
    public string Bitrate80Label => ShareBitrateMbps == 80 ? "[80M]" : "80M";
    public string Fps30Label => ShareFps == 30 ? "[30]" : "30";
    public string Fps60Label => ShareFps == 60 ? "[60]" : "60";
    public string Fps120Label => ShareFps == 120 ? "[120]" : "120";
    public string BottomStatusText => !string.IsNullOrEmpty(ActionBanner) ? ActionBanner : TelemetrySummary;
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
    }

    partial void OnLastInviteOutputChanged(string value) => OnPropertyChanged(nameof(HasLastInvite));
    partial void OnActionBannerChanged(string value) => OnPropertyChanged(nameof(BottomStatusText));
    partial void OnTelemetrySummaryChanged(string value) => OnPropertyChanged(nameof(BottomStatusText));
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
    partial void OnVoiceActiveChanged(bool value) { OnPropertyChanged(nameof(VoiceJoinLabel)); OnPropertyChanged(nameof(VoiceStateText)); }
    partial void OnVoiceMutedChanged(bool value) { OnPropertyChanged(nameof(VoiceMuteLabel)); OnPropertyChanged(nameof(VoiceStateText)); }
    partial void OnVoiceDeafenedChanged(bool value) => OnPropertyChanged(nameof(VoiceDeafenLabel));
    partial void OnVoicePttModeChanged(bool value) => OnPropertyChanged(nameof(VoicePttModeLabel));
    partial void OnVoicePttPressedChanged(bool value) => OnPropertyChanged(nameof(VoicePttHoldLabel));
    partial void OnVoiceMasterVolumeChanged(float value) => OnPropertyChanged(nameof(VoiceMasterVolumeLabel));
    partial void OnVoiceVadThresholdDbChanged(float value) => OnPropertyChanged(nameof(VoiceVadLabel));
    partial void OnVoiceQualityPresetChanged(string value)
    {
        OnPropertyChanged(nameof(VoiceQ32Label));
        OnPropertyChanged(nameof(VoiceQ64Label));
        OnPropertyChanged(nameof(VoiceQ128Label));
        OnPropertyChanged(nameof(VoiceQ256Label));
        OnPropertyChanged(nameof(VoiceQ510Label));
        OnPropertyChanged(nameof(VoiceQPcm16Label));
        OnPropertyChanged(nameof(VoiceQPcm24Label));
    }
    partial void OnScreenSharingChanged(bool value) => OnPropertyChanged(nameof(ScreenShareLabel));
    partial void OnScreenWatchingChanged(bool value) => OnPropertyChanged(nameof(ScreenWatchLabel));
    partial void OnScreenTargetNameChanged(string value) => OnPropertyChanged(nameof(ScreenTargetDisplay));
    partial void OnShareBitrateMbpsChanged(uint value)
    {
        OnPropertyChanged(nameof(Bitrate20Label));
        OnPropertyChanged(nameof(Bitrate35Label));
        OnPropertyChanged(nameof(Bitrate50Label));
        OnPropertyChanged(nameof(Bitrate80Label));
    }
    partial void OnShareFpsChanged(uint value)
    {
        OnPropertyChanged(nameof(Fps30Label));
        OnPropertyChanged(nameof(Fps60Label));
        OnPropertyChanged(nameof(Fps120Label));
    }
    partial void OnIsAtBottomChanged(bool value)
    {
        OnPropertyChanged(nameof(ShowStickyDatePill));
        OnPropertyChanged(nameof(ShowJumpToBottom));
    }
    partial void OnUnreadBelowCountChanged(int value) => OnPropertyChanged(nameof(JumpToBottomLabel));
    partial void OnStickyDateTextChanged(string value) => OnPropertyChanged(nameof(ShowStickyDatePill));

    public ObservableCollection<ChannelRow> Channels { get; } = [];
    public ObservableCollection<PeerRow> Peers { get; } = [];
    public ObservableCollection<MessageRow> Messages { get; } = [];
    public ObservableCollection<FileRow> Files { get; } = [];
    public ObservableCollection<AdapterRow> Adapters { get; } = [];

    [ObservableProperty] private bool _forzaStreaming;
    [ObservableProperty] private bool _forzaUdpListening;
    [ObservableProperty] private bool _forzaDemoActive;
    [ObservableProperty] private bool _forzaDemoDual;
    [ObservableProperty] private uint _forzaDemoHz = 120;
    [ObservableProperty] private bool _forzaUseImperial;
    [ObservableProperty] private bool _forzaDualPkMode;
    [ObservableProperty] private bool _forzaRecording;
    [ObservableProperty] private bool _forzaAutoReset = true;
    [ObservableProperty] private string _forzaGameProfile = "auto";
    [ObservableProperty] private string _forzaRightMode = "split";
    [ObservableProperty] private int _forzaChartWindowMin = 1;
    [ObservableProperty] private string _forzaShmPath = string.Empty;
    [ObservableProperty] private string _forzaLiveBadge = "IDLE";
    [ObservableProperty] private string _forzaCarBadge = "—";

    [ObservableProperty] private string _forzaCarClass = "--";
    [ObservableProperty] private string _forzaCarClassBg = "#334155";
    [ObservableProperty] private string _forzaCarPi = "---";
    [ObservableProperty] private string _forzaCarTitle = "FORZA TELEMETRY";
    [ObservableProperty] private string _forzaCarSpecs = "FH6 :5555 / FH5 :5300 UDP · 0% Idle CPU";
    [ObservableProperty] private string _forzaRacePos = "--";
    [ObservableProperty] private string _forzaLapText = "--";
    [ObservableProperty] private string _forzaFuelText = "--%";
    [ObservableProperty] private string _forzaDistText = "0.00 km";
    [ObservableProperty] private string _forzaLiveStatusText = "IDLE";
    [ObservableProperty] private string _forzaLiveStatusBg = "#334155";
    [ObservableProperty] private string _forzaRateBadge = "UDP 0Hz · VSync --";
    [ObservableProperty] private string _forzaOnlineDriversBadge = "0";
    [ObservableProperty] private bool _forzaAutoFollow = true;
    [ObservableProperty] private string _forzaPrimaryDriverId = string.Empty;
    [ObservableProperty] private string _forzaSecondaryDriverId = string.Empty;
    [ObservableProperty] private int _forzaCurrentCarOrdinal;

    [ObservableProperty] private bool _isEditingForzaCar;
    [ObservableProperty] private string _editForzaCarOrdinal = string.Empty;
    [ObservableProperty] private string _editForzaCarName = string.Empty;
    [ObservableProperty] private bool _isEditingForzaDriver;
    [ObservableProperty] private string _editForzaDriverId = string.Empty;
    [ObservableProperty] private string _editForzaDriverAlias = string.Empty;
    [ObservableProperty] private string _forzaUdpPortsInput = "5300,5555";
    [ObservableProperty] private string _forzaHudLayout = "standard";
    [ObservableProperty] private double _forzaHudOpacity = 0.85;
    [ObservableProperty] private bool _forzaHudLocked;
    [ObservableProperty] private bool _forzaHudShowMinimap = true;

    public ObservableCollection<ForzaDriverPillRow> ForzaDrivers { get; } = [];
    public static string[] ForzaHudLayouts { get; } = ["standard", "compact", "dual"];

    [ObservableProperty] private string _routeDiagSummary = string.Empty;
    [ObservableProperty] private string _routeDiagJson = string.Empty;
    [ObservableProperty] private bool _routeHasHijack;

    public event Action<string, bool>? ForzaShmUpdated;
    public event Action<bool>? ForzaDualPkChanged;
    public event Action<string>? ForzaRightModeChanged;
    public event Action<int>? ForzaChartWindowChanged;

    public string ForzaUdpLabel => ForzaUdpListening ? Str.ForzaUdpStop : Str.ForzaUdpStart;
    public string ForzaAutoResetLabel => ForzaAutoReset ? $"● {Str.ForzaAutoReset}" : Str.ForzaAutoReset;
    public string ForzaDemoSingleLabel => (ForzaDemoActive && !ForzaDemoDual) ? Str.ForzaDemoStop : Str.ForzaDemoSingle;
    public string ForzaDemoDualLabel => (ForzaDemoActive && ForzaDemoDual) ? Str.ForzaDemoStop : Str.ForzaDemoDual;
    public string ForzaUnitLabel => ForzaUseImperial ? "MPH" : "KM/H";
    public string ForzaProfileLabel => $"{Str.ForzaProfile}: {ForzaGameProfile.ToUpperInvariant()}";
    public string ForzaCsvLabel => ForzaRecording ? Str.ForzaCsvStop : Str.ForzaCsvRecord;
    public string ForzaPkLabel => ForzaDualPkMode ? Str.ForzaSingleMode : Str.ForzaDualPkMode;
    public string ForzaRightSplitLabel => ForzaRightMode == "split" ? $"[{Str.ForzaPanelSplit}]" : Str.ForzaPanelSplit;
    public string ForzaRightMapLabel => ForzaRightMode == "map" ? $"[{Str.ForzaPanelMap}]" : Str.ForzaPanelMap;
    public string ForzaRightChartLabel => ForzaRightMode == "chart" ? $"[{Str.ForzaPanelChart}]" : Str.ForzaPanelChart;
    public string ForzaRightProLabel => ForzaRightMode == "pro" ? $"[{Str.ForzaPanelPro}]" : Str.ForzaPanelPro;
    public string ForzaHudOpacityLabel => $"{Str.ForzaHudOpacity}: {Math.Round(ForzaHudOpacity * 100):0}%";
    public string ForzaHudMinimapLabel => $"{Str.ForzaHudMinimap}: {(ForzaHudShowMinimap ? "ON" : "OFF")}";
    public bool HasRouteDiag => !string.IsNullOrEmpty(RouteDiagSummary);
    public bool HasRouteJson => !string.IsNullOrEmpty(RouteDiagJson);

    partial void OnForzaUdpListeningChanged(bool value) => OnPropertyChanged(nameof(ForzaUdpLabel));
    partial void OnForzaDemoActiveChanged(bool value) { OnPropertyChanged(nameof(ForzaDemoSingleLabel)); OnPropertyChanged(nameof(ForzaDemoDualLabel)); }
    partial void OnForzaDemoDualChanged(bool value) { OnPropertyChanged(nameof(ForzaDemoSingleLabel)); OnPropertyChanged(nameof(ForzaDemoDualLabel)); }
    partial void OnForzaUseImperialChanged(bool value) => OnPropertyChanged(nameof(ForzaUnitLabel));
    partial void OnForzaGameProfileChanged(string value) => OnPropertyChanged(nameof(ForzaProfileLabel));
    partial void OnForzaRecordingChanged(bool value) => OnPropertyChanged(nameof(ForzaCsvLabel));
    partial void OnForzaAutoResetChanged(bool value) => OnPropertyChanged(nameof(ForzaAutoResetLabel));
    partial void OnForzaDualPkModeChanged(bool value) => OnPropertyChanged(nameof(ForzaPkLabel));
    partial void OnForzaRightModeChanged(string value)
    {
        OnPropertyChanged(nameof(ForzaRightSplitLabel));
        OnPropertyChanged(nameof(ForzaRightMapLabel));
        OnPropertyChanged(nameof(ForzaRightChartLabel));
        OnPropertyChanged(nameof(ForzaRightProLabel));
    }
    partial void OnForzaHudOpacityChanged(double value) => OnPropertyChanged(nameof(ForzaHudOpacityLabel));
    partial void OnForzaHudShowMinimapChanged(bool value) => OnPropertyChanged(nameof(ForzaHudMinimapLabel));
    partial void OnRouteDiagSummaryChanged(string value) => OnPropertyChanged(nameof(HasRouteDiag));
    partial void OnRouteDiagJsonChanged(string value) => OnPropertyChanged(nameof(HasRouteJson));

    public MainWindowViewModel(string socketPath)
    {
        _socketPath = socketPath;
        _uiState = UiStateStore.Load();
        _uiState.ClampLayout();
        _languagePref = UiStrings.FromCode(_uiState.Language);
        _str = UiStrings.ForPref(_languagePref);
        _leftPaneWidth = _uiState.LeftPaneWidth;
        _leftChannelsHeight = _uiState.LeftChannelsHeight;
        _rightPaneWidth = _uiState.RightPaneWidth;
        _leftPaneCollapsed = _uiState.LeftPaneCollapsed;
        _rightPaneCollapsed = _uiState.RightPaneCollapsed;
        _forzaSplitRatio = _uiState.ForzaSplitRatio;
        _forzaChatMirrored = _uiState.ForzaChatMirrored;
        _voiceMasterVolume = _uiState.VoiceMasterVolume;
        _voiceVadThresholdDb = _uiState.VoiceVadThresholdDb;
        _accentColor = UiStateModel.NormalizeAccentHex(_uiState.AccentColor);
        _accentColorInput = _accentColor;
        _theme = ThemeTokens.FromHex(_accentColor);
        _theme.ApplyToApplicationResources();
        _voiceQualityPreset = _uiState.VoiceQualityPreset;
        _forzaHudLayout = _uiState.ForzaHudLayout;
        _forzaHudOpacity = _uiState.ForzaHudOpacity;
        _forzaHudLocked = _uiState.ForzaHudLocked;
        _forzaHudShowMinimap = _uiState.ForzaHudShowMinimap;
        _forzaAutoReset = _uiState.ForzaAutoReset;
        _connectionStatus = _str.ConnectingDaemon;
        _nodeSummary = _str.NotConnected;
        _telemetrySummary = _str.TelemetryIdle;
        _screenInfo = _str.ScreenIdle;
    }

    public async Task InitializeAsync()
    {
        await ReconnectAsync();
    }

    public void SaveLayoutFromView(double leftW, double leftChH, double rightW, double forzaRatio)
    {
        bool dirty = false;
        double lw = Math.Clamp(leftW, 150.0, 380.0);
        double lh = Math.Clamp(leftChH, 90.0, 360.0);
        double rw = Math.Clamp(rightW, 280.0, 480.0);
        double fr = Math.Clamp(forzaRatio, 0.45, 0.80);
        if (Math.Abs(_uiState.LeftPaneWidth - lw) >= 1.0) { _uiState.LeftPaneWidth = LeftPaneWidth = lw; dirty = true; }
        if (Math.Abs(_uiState.LeftChannelsHeight - lh) >= 1.0) { _uiState.LeftChannelsHeight = LeftChannelsHeight = lh; dirty = true; }
        if (Math.Abs(_uiState.RightPaneWidth - rw) >= 1.0) { _uiState.RightPaneWidth = RightPaneWidth = rw; dirty = true; }
        if (Math.Abs(_uiState.ForzaSplitRatio - fr) >= 0.005) { _uiState.ForzaSplitRatio = ForzaSplitRatio = fr; dirty = true; }
        if (dirty) UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private async Task SwitchWorkspaceAsync(string ws)
    {
        if (string.IsNullOrWhiteSpace(ws) || ws == ActiveWorkspace) return;
        ActionBanner = string.Empty;
        bool wasForza = IsForzaWorkspace;
        ActiveWorkspace = ws;
        if (_isWindowActive && IsAtBottom && IsChatVisibleWorkspace)
        {
            NativeNotifier.DismissChannel(ActiveChannel);
        }
        if (wasForza && !IsForzaWorkspace)
        {
            ForzaShmUpdated?.Invoke(ForzaShmPath, false);
        }
        if (IsForzaWorkspace)
        {
            await SendForzaActionAsync($"get_state|{ForzaDemoHz}");
        }
        else if (IsGamesWorkspace)
        {
            await SendGameActionAsync(new GameActionRequest { Action = "get_state", ChannelId = ActiveChannel });
        }
        else if (IsSettingsWorkspace)
        {
            await RefreshAdaptersOnlyAsync(refreshAdapters: true);
        }
        else if (IsFilesWorkspace)
        {
            await RefreshFilesOnlyAsync();
        }
    }

    [RelayCommand]
    private void ToggleLeftPane()
    {
        LeftPaneCollapsed = !LeftPaneCollapsed;
        _uiState.LeftPaneCollapsed = LeftPaneCollapsed;
        UiStateStore.Save(_uiState);
        LayoutStateChanged?.Invoke();
    }

    [RelayCommand]
    private void ToggleRightPane()
    {
        RightPaneCollapsed = !RightPaneCollapsed;
        _uiState.RightPaneCollapsed = RightPaneCollapsed;
        UiStateStore.Save(_uiState);
        LayoutStateChanged?.Invoke();
    }

    [RelayCommand]
    private void ToggleForzaMirror()
    {
        ForzaChatMirrored = !ForzaChatMirrored;
        _uiState.ForzaChatMirrored = ForzaChatMirrored;
        UiStateStore.Save(_uiState);
        LayoutStateChanged?.Invoke();
    }

    [RelayCommand]
    private void ResetLayout()
    {
        _uiState.ResetLayout();
        LeftPaneWidth = _uiState.LeftPaneWidth;
        LeftChannelsHeight = _uiState.LeftChannelsHeight;
        RightPaneWidth = _uiState.RightPaneWidth;
        LeftPaneCollapsed = _uiState.LeftPaneCollapsed;
        RightPaneCollapsed = _uiState.RightPaneCollapsed;
        ForzaSplitRatio = _uiState.ForzaSplitRatio;
        ForzaChatMirrored = _uiState.ForzaChatMirrored;
        UiStateStore.Save(_uiState);
        LayoutStateChanged?.Invoke();
    }

    [RelayCommand]
    private void OpenPrompt(string kind)
    {
        _promptExtra = string.Empty;
        PromptKind = kind;
        PromptInput = kind == "forza_ports" ? ForzaUdpPortsText : string.Empty;
        (PromptTitle, PromptHint) = kind switch
        {
            "create_channel" => (Str.CreateChannelTitle, Str.NewChannelPlaceholder),
            "join_cluster" => (Str.Join, Str.InvitePastePlaceholder),
            "add_peer" => (Str.AddPeer, Str.AddPeerHint),
            "update_endpoints" => (Str.UpdateEndpoints, Str.UpdateEndpointsHint),
            "forza_ports" => (Str.ForzaUdpPorts, "5300, 5555"),
            _ => (string.Empty, string.Empty)
        };
        IsPromptOpen = true;
    }

    public void OpenRenameChannel(ChannelRow channel)
    {
        _promptExtra = channel.Id;
        PromptKind = "rename_channel";
        PromptTitle = Str.RenameChannelTitle;
        PromptHint = Str.RenameChannelPlaceholder;
        PromptInput = channel.Name;
        IsPromptOpen = true;
    }

    [RelayCommand]
    private void CancelPrompt() => IsPromptOpen = false;

    [RelayCommand]
    private async Task SubmitPromptAsync()
    {
        string kind = PromptKind;
        string raw = PromptInput.Trim();
        string extra = _promptExtra;
        IsPromptOpen = false;
        PromptInput = string.Empty;
        _promptExtra = string.Empty;
        if (kind == "create_channel" && !string.IsNullOrEmpty(raw))
        {
            NewChannelInput = raw;
            await CreateChannelAsync();
        }
        else if (kind == "rename_channel" && !string.IsNullOrEmpty(extra) && !string.IsNullOrEmpty(raw))
        {
            await RenameChannelAsync(extra, raw);
        }
        else if (kind == "join_cluster" && !string.IsNullOrEmpty(raw))
        {
            await JoinClusterWithCodeAsync(raw);
        }
        else if (kind == "add_peer" && !string.IsNullOrEmpty(raw))
        {
            await AddPeerAsync(raw);
        }
        else if (kind == "update_endpoints")
        {
            await UpdateLocalEndpointsAsync(raw);
        }
        else if (kind == "forza_ports" && !string.IsNullOrEmpty(raw))
        {
            ForzaUdpPortsInput = raw;
            await ApplyForzaUdpPortsAsync();
        }
    }

    public void RequestDanger(string kind, string text, string payload = "")
    {
        DangerKind = kind;
        DangerText = text;
        DangerPayload = payload;
        DeleteChannelMergeChecked = true;
        OnPropertyChanged(nameof(DeleteChannelMergeCheckboxText));
        IsDangerOpen = true;
    }

    public void RequestDeleteChannel(ChannelRow channel)
    {
        if (channel.IsDefault) return;
        RequestDanger("delete_channel", $"{Str.DeleteChannelPromptPrefix} #{channel.Name}?", channel.Id);
    }

    [RelayCommand]
    private void RequestDeleteCurrentChannel()
    {
        if (!CanDeleteChannel) return;
        RequestDanger("delete_channel", $"{Str.DeleteChannelPromptPrefix} #{ActiveChannelName}?", ActiveChannel);
    }

    [RelayCommand]
    private void RequestInitCluster() => RequestDanger("init_cluster", Str.ConfirmInitCluster);

    [RelayCommand]
    private void RequestResetForza() => RequestDanger("reset_forza", Str.ConfirmResetForza);

    [RelayCommand]
    private void RequestDeleteMessage(MessageRow? row)
    {
        if (row is null || !row.CanMutate) return;
        RequestDanger("delete_message", Str.ConfirmDeleteMessage, row.EventIdHex);
    }

    [RelayCommand]
    private void RequestDeleteFile(FileRow? row)
    {
        if (row is null) return;
        RequestDanger("delete_file", $"{Str.ConfirmDeleteFile} ({row.Filename})", row.FileIdHex);
    }

    [RelayCommand]
    private void RequestRemovePeer(PeerRow? row)
    {
        if (row is null || !row.CanRemove) return;
        RequestDanger("remove_peer", $"{Str.ConfirmRemovePeer} ({row.Name})", row.NodeIdHex);
    }

    [RelayCommand]
    private void CancelDanger() => IsDangerOpen = false;

    [RelayCommand]
    private async Task ConfirmDangerAsync(string? mode)
    {
        string kind = DangerKind;
        string payload = DangerPayload;
        IsDangerOpen = false;
        switch (kind)
        {
            case "delete_channel":
                await DeleteChannelConfirmedAsync(payload, DeleteChannelMergeChecked);
                break;
            case "delete_message":
                await DeleteMessageByHexAsync(payload);
                break;
            case "delete_file":
                await DeleteFileByHexAsync(payload);
                break;
            case "remove_peer":
                await RemovePeerByHexAsync(payload);
                break;
            case "init_cluster":
                await InitClusterAsync();
                break;
            case "reset_forza":
                await SendForzaActionAsync($"reset_stats|{ForzaDemoHz}");
                break;
        }
    }

    /// <summary>
    /// Patches ForzaDrivers in-place by DriverId so 4Hz updates never clear & rebuild UI items.
    /// </summary>
    public void ApplyForzaHeaderTelemetry(ForzaHeaderTelemetryUpdate u)
    {
        ForzaCarClass = u.CarClassText;
        ForzaCarClassBg = u.CarClassBgHex;
        ForzaCarPi = u.CarPiText;
        ForzaCarTitle = u.CarTitle;
        ForzaCarSpecs = u.CarSpecsText;
        ForzaCurrentCarOrdinal = u.CarOrdinal;
        if (!string.IsNullOrEmpty(u.PrimaryDriverId)) ForzaPrimaryDriverId = u.PrimaryDriverId;
        ForzaRacePos = u.RacePosText;
        ForzaLapText = u.LapText;
        ForzaFuelText = u.FuelText;
        ForzaDistText = u.DistText;
        ForzaLiveStatusText = u.LiveStatusText;
        ForzaLiveStatusBg = u.LiveStatusBgHex;
        ForzaRateBadge = u.RateBadgeText;
        ForzaLiveBadge = u.RateBadgeText;
        ForzaCarBadge = u.CarTitle;
        ForzaOnlineDriversBadge = $"{u.Drivers.Count}";

        bool imp = ForzaUseImperial;
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (ForzaDriverSummary d in u.Drivers)
        {
            seen.Add(d.Id);
            float spd = imp ? d.SpeedMph : d.SpeedKph;
            string spdTxt = d.Online ? $"{Math.Round(spd):0} {(imp ? "mph" : "km/h")}" : "OFF";
            string dot = !d.Online ? "#64748B" : d.IsDemo ? "#F59E0B" : "#22C55E";
            string bg = d.IsPrimary ? "#0C4A6E" : "#0F172A";
            string border = d.IsPrimary ? "#38BDF8" : "#1E293B";
            string carTxt = string.IsNullOrWhiteSpace(d.CarName) ? d.GameName : d.CarName;

            ForzaDriverPillRow? existing = null;
            for (int i = 0; i < ForzaDrivers.Count; i++)
            {
                if (string.Equals(ForzaDrivers[i].Id, d.Id, StringComparison.Ordinal))
                {
                    existing = ForzaDrivers[i];
                    break;
                }
            }

            if (existing is not null)
            {
                existing.Name = d.Name;
                existing.CarText = carTxt;
                existing.SpeedText = spdTxt;
                existing.DotColor = dot;
                existing.PillBackground = bg;
                existing.PillBorder = border;
            }
            else
            {
                ForzaDrivers.Add(new ForzaDriverPillRow(d.Id, d.Name, carTxt, spdTxt, dot, bg, border));
            }
        }

        for (int i = ForzaDrivers.Count - 1; i >= 0; i--)
        {
            if (!seen.Contains(ForzaDrivers[i].Id))
            {
                ForzaDrivers.RemoveAt(i);
            }
        }

        if (string.IsNullOrEmpty(ForzaSecondaryDriverId) && u.Drivers.Count >= 2)
        {
            ForzaSecondaryDriverId = u.Drivers[1].Id;
        }
    }

    [RelayCommand]
    private void ToggleForzaDualPk()
    {
        ForzaDualPkMode = !ForzaDualPkMode;
        ForzaDualPkChanged?.Invoke(ForzaDualPkMode);
    }

    [RelayCommand]
    private void SetForzaRightMode(string mode)
    {
        if (string.IsNullOrWhiteSpace(mode)) return;
        ForzaRightMode = mode;
        ForzaRightModeChanged?.Invoke(mode);
    }

    [RelayCommand]
    private void SetForzaChartWindow(string minsStr)
    {
        if (int.TryParse(minsStr, out int m) && m is >= 1 and <= 10)
        {
            ForzaChartWindowMin = m;
            ForzaChartWindowChanged?.Invoke(m);
        }
    }

    [RelayCommand]
    private async Task SetForzaDemoHzAsync(string hzStr)
    {
        if (!uint.TryParse(hzStr, out uint hz)) return;
        string act = ForzaDemoDual ? "start_demo_dual" : "start_demo";
        await SendForzaActionAsync($"{act}|{hz}");
    }

    [RelayCommand]
    private async Task CycleForzaProfileAsync()
    {
        string[] order = ["auto", "fh6", "fh5", "fh4", "fm"];
        int idx = Array.IndexOf(order, ForzaGameProfile.ToLowerInvariant());
        string next = order[(idx + 1) % order.Length];
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest { Action = "set_options", GameProfile = next }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private async Task ToggleForzaRecordingAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest { Action = "set_options", Recording = !ForzaRecording }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private async Task ToggleForzaAutoResetAsync()
    {
        bool next = !ForzaAutoReset;
        ForzaAutoReset = next;
        _uiState.ForzaAutoReset = next;
        UiStateStore.Save(_uiState);
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest { Action = "set_options", AutoReset = next, ChannelId = ActiveChannel }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private async Task ApplyForzaUdpPortsAsync()
    {
        if (_client is null) return;
        var req = new ForzaActionRequest { Action = "set_udp_ports" };
        foreach (string part in ForzaUdpPortsInput.Split([',', ';', ' '], StringSplitOptions.RemoveEmptyEntries))
        {
            if (uint.TryParse(part.Trim(), out uint p) && p is >= 1 and <= 65535)
                req.UdpPorts.Add(p);
        }
        if (req.UdpPorts.Count == 0) return;
        Response resp = await _client.RequestAsync(new Request { ForzaAction = req });
        if (resp.Ok && resp.ForzaAction is { } fz)
        {
            ApplyForzaState(fz);
            ActionBanner = $"UDP: {ForzaUdpPortsText}";
        }
    }

    [RelayCommand]
    private async Task SelectForzaAutoFollowAsync()
    {
        ForzaAutoFollow = true;
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest { Action = "select_drivers", PrimaryDriverId = string.Empty, SecondaryDriverId = ForzaSecondaryDriverId }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private async Task SelectForzaDriverAsync(string driverId)
    {
        if (string.IsNullOrWhiteSpace(driverId) || _client is null) return;
        ForzaAutoFollow = false;
        ForzaPrimaryDriverId = driverId;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest
            {
                Action = "select_drivers",
                PrimaryDriverId = driverId,
                SecondaryDriverId = ForzaSecondaryDriverId
            }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private async Task SwapForzaPkDriversAsync()
    {
        if (_client is null) return;
        string a = ForzaPrimaryDriverId;
        string b = ForzaSecondaryDriverId;
        if (string.IsNullOrEmpty(b) && ForzaDrivers.Count >= 2)
        {
            a = ForzaDrivers[0].Id;
            b = ForzaDrivers[1].Id;
        }
        if (string.IsNullOrEmpty(a) || string.IsNullOrEmpty(b)) return;
        ForzaPrimaryDriverId = b;
        ForzaSecondaryDriverId = a;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest
            {
                Action = "select_drivers",
                PrimaryDriverId = ForzaPrimaryDriverId,
                SecondaryDriverId = ForzaSecondaryDriverId
            }
        });
        if (resp.Ok && resp.ForzaAction is { } fz) ApplyForzaState(fz);
    }

    [RelayCommand]
    private void OpenForzaCarEditor()
    {
        EditForzaCarOrdinal = ForzaCurrentCarOrdinal > 0 ? ForzaCurrentCarOrdinal.ToString(CultureInfo.InvariantCulture) : string.Empty;
        EditForzaCarName = ForzaCarTitle;
        IsEditingForzaDriver = false;
        IsEditingForzaCar = true;
    }

    [RelayCommand]
    private void CancelForzaCarEditor() => IsEditingForzaCar = false;

    [RelayCommand]
    private async Task SaveForzaCarNameAsync()
    {
        if (_client is null || !int.TryParse(EditForzaCarOrdinal.Trim(), out int ord) || ord <= 0) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest
            {
                Action = "set_car_name",
                CarOrdinal = ord,
                CustomName = EditForzaCarName.Trim()
            }
        });
        if (resp.Ok)
        {
            IsEditingForzaCar = false;
            ActionBanner = $"✓ Car #{ord}: {EditForzaCarName.Trim()}";
        }
    }

    [RelayCommand]
    private void OpenForzaDriverEditor()
    {
        EditForzaDriverId = string.IsNullOrEmpty(ForzaPrimaryDriverId) ? "127.0.0.1" : ForzaPrimaryDriverId;
        EditForzaDriverAlias = ForzaDrivers.FirstOrDefault(d => d.Id == EditForzaDriverId)?.Name ?? string.Empty;
        IsEditingForzaCar = false;
        IsEditingForzaDriver = true;
    }

    [RelayCommand]
    private void CancelForzaDriverEditor() => IsEditingForzaDriver = false;

    [RelayCommand]
    private async Task SaveForzaDriverAliasAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(EditForzaDriverId)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            ForzaAction = new ForzaActionRequest
            {
                Action = "set_driver_alias",
                PrimaryDriverId = EditForzaDriverId.Trim(),
                CustomName = EditForzaDriverAlias.Trim()
            }
        });
        if (resp.Ok)
        {
            IsEditingForzaDriver = false;
            ActionBanner = $"✓ {EditForzaDriverId.Trim()} -> {EditForzaDriverAlias.Trim()}";
        }
    }

    [RelayCommand]
    private void SetForzaHudLayout(string layout)
    {
        if (layout is not ("standard" or "compact" or "dual")) return;
        ForzaHudLayout = layout;
        _uiState.ForzaHudLayout = layout;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void AdjustForzaHudOpacity(string deltaStr)
    {
        if (!double.TryParse(deltaStr, CultureInfo.InvariantCulture, out double delta)) return;
        ForzaHudOpacity = Math.Clamp(Math.Round((ForzaHudOpacity + delta) * 20.0) / 20.0, 0.25, 1.0);
        _uiState.ForzaHudOpacity = ForzaHudOpacity;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void ToggleForzaHudLocked()
    {
        ForzaHudLocked = !ForzaHudLocked;
        _uiState.ForzaHudLocked = ForzaHudLocked;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void ToggleForzaHudMinimap()
    {
        ForzaHudShowMinimap = !ForzaHudShowMinimap;
        _uiState.ForzaHudShowMinimap = ForzaHudShowMinimap;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void ResetForzaHudPos() => LaunchForzaHudInternal(resetPos: true);

    [RelayCommand]
    private void LaunchForzaHud() => LaunchForzaHudInternal(resetPos: false);

    private void LaunchForzaHudInternal(bool resetPos)
    {
        string cand = ResolveViewerBinary();
        try
        {
            var psi = new System.Diagnostics.ProcessStartInfo(cand) { UseShellExecute = false };
            psi.ArgumentList.Add("--mode");
            psi.ArgumentList.Add("hud");
            psi.ArgumentList.Add("--hud-layout");
            psi.ArgumentList.Add(ForzaHudLayout);
            psi.ArgumentList.Add("--hud-opacity");
            psi.ArgumentList.Add(ForzaHudOpacity.ToString("0.00", CultureInfo.InvariantCulture));
            if (ForzaHudLocked) psi.ArgumentList.Add("--hud-locked");
            psi.ArgumentList.Add("--hud-minimap");
            psi.ArgumentList.Add(ForzaHudShowMinimap ? "true" : "false");
            if (resetPos) psi.ArgumentList.Add("--hud-reset-pos");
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
        uint hz = parts.Length > 1 && uint.TryParse(parts[1], out uint parsedHz) ? parsedHz : ForzaDemoHz;
        if (action == "toggle_udp") action = ForzaUdpListening ? "stop_udp" : "start_udp";
        else if (action == "toggle_demo") action = (ForzaDemoActive && !ForzaDemoDual) ? "stop_demo" : "start_demo";
        else if (action == "toggle_dual") action = (ForzaDemoActive && ForzaDemoDual) ? "stop_demo" : "start_demo_dual";
        if (action == "start_demo_dual")
        {
            ForzaDualPkMode = true;
            ForzaDualPkChanged?.Invoke(true);
        }
        var fzReq = new ForzaActionRequest { Action = action, DemoHz = hz, ChannelId = ActiveChannel };
        if (action == "toggle_unit")
        {
            fzReq.Action = "set_options";
            fzReq.UseImperial = !ForzaUseImperial;
        }
        Response resp = await _client.RequestAsync(new Request { ForzaAction = fzReq });
        if (resp.Ok && resp.ForzaAction is { } fz)
        {
            ApplyForzaState(fz);
        }
    }

    public async Task SendGameActionAsync(GameActionRequest req)
    {
        if (_client is null) return;
        try
        {
            if (string.IsNullOrEmpty(req.ChannelId)) req.ChannelId = ActiveChannel;
            Response resp = await _client.RequestAsync(new Request { GameAction = req });
            if (resp.Ok && resp.GameAction?.State is { } gs)
            {
                ApplyGameState(gs);
            }
        }
        catch { }
    }

    private void ApplyGameState(GameStateSnapshot gs)
    {
        GameState = gs;
        GameTurnAlert = gs.YourTurnAlert && !IsGamesWorkspace;
        GameStateUpdated?.Invoke(gs);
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

    private void ApplyForzaState(ForzaActionResponse fz) =>
        ApplyForzaState(fz.Active, fz.UdpListening, fz.DemoActive, fz.DemoDual, fz.DemoHz, fz.UseImperial, fz.Recording, fz.AutoReset, fz.GameProfile, fz.ShmPath, fz.UdpPorts);

    private void ApplyForzaState(bool active, bool udp, bool demo, bool dual, uint demoHz, bool imperial, bool recording, bool autoReset, string? profile, string shmPath, IEnumerable<uint>? udpPorts = null)
    {
        ForzaStreaming = active;
        ForzaUdpListening = udp;
        ForzaDemoActive = demo;
        ForzaDemoDual = dual;
        if (demoHz > 0) ForzaDemoHz = demoHz;
        ForzaUseImperial = imperial;
        ForzaRecording = recording;
        ForzaAutoReset = autoReset;
        if (!string.IsNullOrWhiteSpace(profile)) ForzaGameProfile = profile;
        if (udpPorts is not null)
        {
            string joined = string.Join(",", udpPorts);
            if (!string.IsNullOrEmpty(joined))
            {
                ForzaUdpPortsText = joined;
                ForzaUdpPortsInput = joined;
            }
        }
        if (!active)
        {
            ForzaLiveBadge = udp ? $"IDLE | UDP {ForzaUdpPortsText}" : "IDLE";
            ForzaLiveStatusText = udp ? $"UDP {ForzaUdpPortsText}" : "IDLE";
            ForzaLiveStatusBg = "#334155";
        }
        if (!string.IsNullOrEmpty(shmPath)) ForzaShmPath = shmPath;
        ForzaShmUpdated?.Invoke(ForzaShmPath, active && IsForzaWorkspace);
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

        ConnectionStatus = _isConnected ? $"{Str.Connected} (v{_daemonVersion})" : Str.NotConnected;
        ConnectionStatusColor = _isConnected ? ThemeTokens.SemanticConnected : ThemeTokens.SemanticDisconnected;
        if (string.IsNullOrEmpty(TelemetrySummary) || TelemetrySummary == UiStrings.EnUs.TelemetryIdle || TelemetrySummary == UiStrings.ZhHans.TelemetryIdle)
            TelemetrySummary = Str.TelemetryIdle;
        if (!ScreenSharing && !ScreenWatching && (ScreenInfo == UiStrings.EnUs.ScreenIdle || ScreenInfo == UiStrings.ZhHans.ScreenIdle))
            ScreenInfo = Str.ScreenIdle;

        foreach (MessageRow m in Messages) m.RefreshLocale(Str.Locale);
        NotifyAllLocalizedComputed();
        ActionBanner = Str.SettingsSaved;
        LanguageChanged?.Invoke();
        _ = RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    private void NotifyAllLocalizedComputed()
    {
        OnPropertyChanged(nameof(EditingBanner));
        OnPropertyChanged(nameof(ActiveChannelTitle));
        OnPropertyChanged(nameof(AccentPresets));
        OnPropertyChanged(nameof(DeleteChannelMergeCheckboxText));
        OnPropertyChanged(nameof(SubmitButtonLabel));
        OnPropertyChanged(nameof(MenuClusterLabel));
        OnPropertyChanged(nameof(MenuVoiceLabel));
        OnPropertyChanged(nameof(MenuScreenLabel));
        OnPropertyChanged(nameof(MenuForzaLabel));
        OnPropertyChanged(nameof(PromptConfirmLabel));
        OnPropertyChanged(nameof(VoiceJoinLabel));
        OnPropertyChanged(nameof(VoiceMuteLabel));
        OnPropertyChanged(nameof(VoiceDeafenLabel));
        OnPropertyChanged(nameof(VoicePttModeLabel));
        OnPropertyChanged(nameof(VoicePttHoldLabel));
        OnPropertyChanged(nameof(VoiceMasterVolumeLabel));
        OnPropertyChanged(nameof(VoiceVadLabel));
        OnPropertyChanged(nameof(CoreVersionText));
        OnPropertyChanged(nameof(ForzaUdpLabel));
        OnPropertyChanged(nameof(ForzaAutoResetLabel));
        OnPropertyChanged(nameof(ForzaDemoSingleLabel));
        OnPropertyChanged(nameof(ForzaDemoDualLabel));
        OnPropertyChanged(nameof(ForzaProfileLabel));
        OnPropertyChanged(nameof(ForzaCsvLabel));
        OnPropertyChanged(nameof(ForzaPkLabel));
        OnPropertyChanged(nameof(ForzaRightSplitLabel));
        OnPropertyChanged(nameof(ForzaRightMapLabel));
        OnPropertyChanged(nameof(ForzaRightChartLabel));
        OnPropertyChanged(nameof(ForzaRightProLabel));
        OnPropertyChanged(nameof(ForzaHudOpacityLabel));
        OnPropertyChanged(nameof(ForzaHudMinimapLabel));
        OnPropertyChanged(nameof(ScreenShareLabel));
        OnPropertyChanged(nameof(ScreenWatchLabel));
        OnPropertyChanged(nameof(ScreenTargetDisplay));
        OnPropertyChanged(nameof(VoiceStateText));
        OnPropertyChanged(nameof(LangAutoButtonLabel));
        OnPropertyChanged(nameof(LangEnUsButtonLabel));
        OnPropertyChanged(nameof(LangZhHansButtonLabel));
        OnPropertyChanged(nameof(ReplyBanner));
        OnPropertyChanged(nameof(PendingImageBanner));
        OnPropertyChanged(nameof(LoadOlderLabel));
        OnPropertyChanged(nameof(SendImageLabel));
        OnPropertyChanged(nameof(DangerConfirmButtonLabel));
    }

    public void UpdateScrollTelemetry(bool atBottom, string topVisibleDateLabel)
    {
        bool becameAtBottom = atBottom && !IsAtBottom;
        IsAtBottom = atBottom;
        if (atBottom)
        {
            if (UnreadBelowCount != 0) UnreadBelowCount = 0;
            if (!string.IsNullOrEmpty(StickyDateText)) StickyDateText = string.Empty;
            if (becameAtBottom && _isWindowActive && IsChatVisibleWorkspace)
                NativeNotifier.DismissChannel(ActiveChannel);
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
            return;
        _uiState.ChannelScroll[ActiveChannel] = captured;
        UiStateStore.Save(_uiState);
    }

    [RelayCommand]
    private void JumpToBottom()
    {
        UnreadBelowCount = 0;
        IsAtBottom = true;
        StickyDateText = string.Empty;
        if (_isWindowActive && IsChatVisibleWorkspace)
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
            if (m.IsHighlighted) m.IsHighlighted = false;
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
        if (row.ShowFullTimestamp) _expandedTimestamps.Add(row.EventIdHex);
        else _expandedTimestamps.Remove(row.EventIdHex);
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
        ConnectionStatusColor = ThemeTokens.SemanticWarning;
        try
        {
            WireLoomIpcClient client = await WireLoomIpcClient.ConnectAsync(_socketPath, _guiInformationalVersion);
            client.EventReceived += OnDaemonEvent;
            client.Disconnected += reason => Dispatcher.UIThread.Post(() =>
            {
                _isConnected = false;
                ConnectionStatus = $"{Str.Offline}: {reason}";
                ConnectionStatusColor = ThemeTokens.SemanticDisconnected;
            });
            _client = client;
            _isConnected = true;
            _daemonVersion = client.HelloAck.DaemonVersion;
            ConnectionStatus = $"{Str.Connected} (v{_daemonVersion})";
            ConnectionStatusColor = ThemeTokens.SemanticConnected;
            OnPropertyChanged(nameof(CoreVersionText));
            await RefreshCoreAsync(refreshAdapters: true, restoreScroll: true);
            await SyncVoiceStatusAsync();
            await TriggerScreenShareAsync("status");
            if (_client is not null)
            {
                Response fzSync = await _client.RequestAsync(new Request
                {
                    ForzaAction = new ForzaActionRequest
                    {
                        Action = "set_options",
                        DemoHz = ForzaDemoHz,
                        AutoReset = _uiState.ForzaAutoReset,
                        ChannelId = ActiveChannel
                    }
                });
                if (fzSync.Ok && fzSync.ForzaAction is { } fzInit) ApplyForzaState(fzInit);
            }
        }
        catch (Exception ex)
        {
            _isConnected = false;
            ConnectionStatus = $"{Str.Offline}: {ex.Message}";
            ConnectionStatusColor = ThemeTokens.SemanticDisconnected;
            OnPropertyChanged(nameof(CoreVersionText));
        }
    }

    [RelayCommand]
    private async Task RefreshAllAsync() => await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);

    [RelayCommand]
    private async Task RefreshAdaptersAsync() => await RefreshAdaptersOnlyAsync(refreshAdapters: true);

    private async Task RefreshFilesOnlyAsync()
    {
        if (_client is null) return;
        try
        {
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
        }
        catch { }
    }

    private async Task RefreshAdaptersOnlyAsync(bool refreshAdapters)
    {
        if (_client is null) return;
        try
        {
            Response adResp = await _client.RequestAsync(new Request { ListAdapters = new ListAdaptersRequest { Refresh = refreshAdapters } });
            if (adResp.Ok && adResp.ListAdapters is { } la)
            {
                Adapters.Clear();
                foreach (NetworkAdapterInfo a in la.Adapters)
                {
                    bool isProxy = a.Kind == AdapterKind.ProxyTun;
                    string kind = isProxy ? Str.AdapterProxyExcluded : Str.AdapterKindLabel((int)a.Kind);
                    string name = a.IsSelectedBind ? $"★ {a.Name} [BIND]" : a.Name;
                    string ipMtu = $"{a.Ipv4Address}/{a.PrefixLen} | MTU {a.Mtu} | {(a.IsUp ? Str.AdapterUp : Str.AdapterDown)}";
                    Adapters.Add(new AdapterRow(a.Ipv4Address, a.Name, name, kind, ipMtu, a.IsSelectedBind, isProxy, a.IsUp && !isProxy && !a.IsSelectedBind));
                }
            }
        }
        catch { }
    }

    private async Task RequestCoalescedRefreshAsync()
    {
        if (_refreshInFlight)
        {
            _refreshQueued = true;
            return;
        }
        _refreshInFlight = true;
        try
        {
            do
            {
                _refreshQueued = false;
                await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
            }
            while (_refreshQueued);
        }
        finally
        {
            _refreshInFlight = false;
        }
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
                        DisplayNameInput = st.DisplayName;
                }
                _selfNodeIdHex = st.NodeId.IsEmpty ? string.Empty : Convert.ToHexString(st.NodeId.Span).ToLowerInvariant();
                SelfAvatarPath = st.AvatarLocalPath ?? string.Empty;
                if (!string.IsNullOrEmpty(_selfNodeIdHex))
                {
                    if (string.IsNullOrEmpty(SelfAvatarPath)) _peerAvatarPaths.Remove(_selfNodeIdHex);
                    else _peerAvatarPaths[_selfNodeIdHex] = SelfAvatarPath;
                }
                OnPropertyChanged(nameof(SelfAvatarBg));
                OnPropertyChanged(nameof(SelfAvatarFg));
                string role = st.Role == NodeRole.Light ? "LIGHT" : "FULL";
                NodeSummary = $"{st.DisplayName} ({st.Fingerprint}) · {role} · MTU {st.EffectiveMtu} · {st.OnlinePeerCount}/{st.TotalPeerCount} · IPC: {st.ConnectedIpcClients}";
            }

            Response chResp = await _client.RequestAsync(new Request { ListChannels = new ListChannelsRequest() });
            if (chResp.Ok && chResp.ListChannels is { } lc)
            {
                _allChannels.Clear();
                foreach (ChannelInfo c in lc.Channels)
                    _allChannels.Add(new ChannelRow(c.ChannelId, c.Name, c.ChannelId == ActiveChannel, Theme.AccentSoftBg, Theme.BgL3, Theme.AccentBorder, Theme.BorderRest));
                OnPropertyChanged(nameof(ActiveChannelTitle));
                OnPropertyChanged(nameof(DefaultChannelName));
            }

            Response peersResp = await _client.RequestAsync(new Request { ListPeers = new ListPeersRequest() });
            if (peersResp.Ok && peersResp.ListPeers is { } lp)
            {
                _allPeers.Clear();
                PeerMixes.Clear();
                _peerAvatarPaths.Clear();
                foreach (PeerInfo p in lp.Peers)
                {
                    PeerRow pr = ToPeerRow(p);
                    _allPeers.Add(pr);
                    if (!string.IsNullOrEmpty(pr.NodeIdHex) && !string.IsNullOrEmpty(p.AvatarLocalPath))
                        _peerAvatarPaths[pr.NodeIdHex] = p.AvatarLocalPath;
                    if (p.IsSelf)
                    {
                        _selfNodeIdHex = pr.NodeIdHex;
                        SelfAvatarPath = p.AvatarLocalPath ?? string.Empty;
                    }
                    if (!p.IsSelf)
                    {
                        var (vol, muted) = _peerMixCache.TryGetValue(pr.NodeIdHex, out var cached) ? cached : (1.0f, false);
                        PeerMixes.Add(new PeerMixRow(pr.NodeIdHex, p.DisplayName, vol, muted));
                    }
                }
                OnPropertyChanged(nameof(HasPeerMixes));
            }
            ApplySidebarFilter();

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
                    bool isProxy = a.Kind == AdapterKind.ProxyTun;
                    string kind = isProxy ? Str.AdapterProxyExcluded : Str.AdapterKindLabel((int)a.Kind);
                    string name = a.IsSelectedBind ? $"★ {a.Name} [BIND]" : a.Name;
                    string ipMtu = $"{a.Ipv4Address}/{a.PrefixLen} | MTU {a.Mtu} | {(a.IsUp ? Str.AdapterUp : Str.AdapterDown)}";
                    Adapters.Add(new AdapterRow(a.Ipv4Address, a.Name, name, kind, ipMtu, a.IsSelectedBind, isProxy, a.IsUp && !isProxy && !a.IsSelectedBind));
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
        ActionBanner = string.Empty;
        if (!string.Equals(channelId, ActiveChannel, StringComparison.Ordinal))
            PersistCurrentScrollState();
        ActiveChannel = channelId;
        EditingEventIdHex = string.Empty;
        EditingShortId = string.Empty;
        UnreadBelowCount = 0;
        StickyDateText = string.Empty;
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
    }

    private async Task DeleteChannelConfirmedAsync(string targetCh, bool moveToGeneral)
    {
        if (_client is null || string.IsNullOrEmpty(targetCh) || string.Equals(targetCh, "general", StringComparison.OrdinalIgnoreCase)) return;
        PersistCurrentScrollState();
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteChannel = new DeleteChannelRequest { ChannelId = targetCh, MoveMessagesToGeneral = moveToGeneral }
        });
        if (resp.Ok && resp.DeleteChannel is { } dc)
        {
            _uiState.ChannelScroll.Remove(targetCh);
            UiStateStore.Save(_uiState);
            ActiveChannel = "general";
            EditingEventIdHex = string.Empty;
            EditingShortId = string.Empty;
            UnreadBelowCount = 0;
            ActionBanner = string.Empty;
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
            UnreadBelowCount = 0;
            ActionBanner = string.Empty;
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    private async Task RenameChannelAsync(string channelId, string newName)
    {
        if (_client is null || string.IsNullOrWhiteSpace(channelId) || string.IsNullOrWhiteSpace(newName)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            RenameChannel = new RenameChannelRequest { ChannelId = channelId.Trim(), Name = newName.Trim() }
        });
        if (resp.Ok)
        {
            ActionBanner = string.Empty;
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else
        {
            ActionBanner = $"{resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshMessagesAsync() => await RefreshMessagesInternalAsync(restoreScroll: false);

    private async Task RefreshMessagesInternalAsync(bool restoreScroll)
    {
        if (_client is null) return;
        Response msgResp = await _client.RequestAsync(new Request
        {
            ListMessages = new ListMessagesRequest
            {
                ChannelId = ActiveChannel,
                Limit = 40,
                SearchQuery = SearchQuery
            }
        });
        if (msgResp.Ok && msgResp.ListMessages is { } lm)
        {
            HasMoreMessages = lm.HasMore;
            bool identical = !restoreScroll && Messages.Count == lm.Messages.Count;
            if (identical)
            {
                for (int i = 0; i < lm.Messages.Count; i++)
                {
                    ChatMessage m = lm.Messages[i];
                    MessageRow cur = Messages[i];
                    string hex = Convert.ToHexString(m.EventId.Span).ToLowerInvariant();
                    string body = m.IsDeleted ? Str.MsgDeleted : m.BodyText;
                    if (cur.EventIdHex != hex
                        || cur.Body != body
                        || cur.IsDeleted != m.IsDeleted
                        || cur.AttachmentLocalPath != m.AttachmentLocalPath
                        || cur.AttachmentReady != m.AttachmentReady
                        || cur.ReadyImages.Count + cur.FileCards.Count != (m.Attachments.Count > 0 ? m.Attachments.Count : (string.IsNullOrEmpty(m.AttachmentFilename) && m.AttachmentFileId.IsEmpty ? 0 : 1))
                        || cur.Sender != m.SenderName)
                    {
                        identical = false;
                        break;
                    }
                }
            }

            if (!identical)
            {
                Messages.Clear();
                foreach (ChatMessage m in lm.Messages) Messages.Add(ToMessageRow(m));
            }

            if (restoreScroll)
            {
                _uiState.ChannelScroll.TryGetValue(ActiveChannel, out ChannelScrollState? saved);
                if (saved is null || saved.AtBottom) NativeNotifier.DismissChannel(ActiveChannel);
                RestoreChannelScrollRequested?.Invoke(ActiveChannel, saved);
            }
            else if (!identical && IsAtBottom)
            {
                ScrollToBottomRequested?.Invoke();
            }
        }
    }

    [RelayCommand]
    private async Task LoadOlderMessagesAsync()
    {
        if (_client is null || Messages.Count == 0 || IsLoadingOlderMessages) return;
        IsLoadingOlderMessages = true;
        try
        {
            MessageRow oldest = Messages[0];
            Response resp = await _client.RequestAsync(new Request
            {
                ListMessages = new ListMessagesRequest
                {
                    ChannelId = ActiveChannel,
                    Limit = 40,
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
                    if (existing.Add(row.EventIdHex)) Messages.Insert(insertIdx++, row);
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
        finally
        {
            IsLoadingOlderMessages = false;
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
        else ActionBanner = $"{resp.Error?.Message}";
    }

    public async Task SetAvatarAsync(string localImagePath)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            SetAvatar = new SetAvatarRequest { LocalImagePath = localImagePath ?? string.Empty }
        });
        if (resp.Ok && resp.SetAvatar is { } sa)
        {
            SelfAvatarPath = sa.AvatarLocalPath ?? string.Empty;
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    [RelayCommand]
    private Task ResetAvatarAsync() => SetAvatarAsync(string.Empty);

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
    private void ClearPendingImage() => PendingImagePath = string.Empty;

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
    private void OpenFileCardAttachment(MessageFileCardItem? card)
    {
        if (card is null || string.IsNullOrEmpty(card.LocalPath)) return;
        OpenImage(card.LocalPath);
    }

    [RelayCommand]
    private async Task FetchFileCardAttachmentAsync(MessageFileCardItem? card)
    {
        if (card is null || string.IsNullOrEmpty(card.FileIdHex)) return;
        await FetchFileAsync(new FileRow(card.FileIdHex, card.FileIdHex[..Math.Min(8, card.FileIdHex.Length)], card.Filename, string.Empty));
    }

    [RelayCommand]
    private async Task SendMessageAsync()
    {
        if (_client is null) return;
        string text = (ComposerText ?? string.Empty).TrimEnd('\r', '\n');
        List<string> paths = PendingAttachments.Select(p => p.LocalPath).ToList();
        if (paths.Count == 0 && !string.IsNullOrWhiteSpace(PendingImagePath))
            paths.Add(PendingImagePath.Trim());
        if (string.IsNullOrWhiteSpace(text) && paths.Count == 0) return;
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
                    ComposerSubmitted?.Invoke();
                    await RefreshMessagesInternalAsync(restoreScroll: false);
                }
                else ActionBanner = $"{resp.Error?.Message}";
                return;
            }

            var smReq = new SendMessageRequest
            {
                ChannelId = ActiveChannel,
                BodyText = text,
                LocalImagePath = paths.Count > 0 ? paths[0] : string.Empty
            };
            foreach (string lp in paths) smReq.LocalAttachmentPaths.Add(lp);
            if (!string.IsNullOrEmpty(ReplyEventIdHex))
                smReq.ReplyToEventId = ByteString.CopyFrom(Convert.FromHexString(ReplyEventIdHex));
            Response sendResp = await _client.RequestAsync(new Request { SendMessage = smReq });
            if (sendResp.Ok)
            {
                ComposerText = string.Empty;
                PendingImagePath = string.Empty;
                PendingAttachments.Clear();
                OnPropertyChanged(nameof(HasPendingAttachments));
                OnPropertyChanged(nameof(HasComposerDraft));
                OnPropertyChanged(nameof(ComposerSendFg));
                CancelReply();
                IsAtBottom = true;
                UnreadBelowCount = 0;
                ComposerSubmitted?.Invoke();
                ScrollToBottomRequested?.Invoke();
            }
            else ActionBanner = $"{sendResp.Error?.Message}";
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

    private async Task DeleteMessageByHexAsync(string eventIdHex)
    {
        if (_client is null || string.IsNullOrEmpty(eventIdHex)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteMessage = new DeleteMessageRequest { TargetEventId = ByteString.CopyFrom(Convert.FromHexString(eventIdHex)) }
        });
        if (resp.Ok) await RefreshMessagesInternalAsync(restoreScroll: false);
        else ActionBanner = $"{resp.Error?.Message}";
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
        else ActionBanner = $"{resp.Error?.Message}";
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
        else ActionBanner = $"{resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task InspectFileStatusAsync(FileRow? row)
    {
        if (_client is null || row is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            GetFileStatus = new GetFileStatusRequest
            {
                FileId = ByteString.CopyFrom(Convert.FromHexString(row.FileIdHex))
            }
        });
        if (resp.Ok && resp.GetFileStatus?.Manifest is { } m)
        {
            ActionBanner = $"{m.Filename} ({FormatBytes(m.TotalBytes)}): {m.ChunksPresentLocally}/{m.TotalChunks} chunks · RF={m.CompleteClusterReplicas}";
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    private async Task DeleteFileByHexAsync(string fileIdHex)
    {
        if (_client is null || string.IsNullOrEmpty(fileIdHex)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteFile = new DeleteFileRequest { FileId = ByteString.CopyFrom(Convert.FromHexString(fileIdHex)) }
        });
        if (!resp.Ok) ActionBanner = $"{resp.Error?.Message}";
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    private async Task AddPeerAsync(string rawSpec)
    {
        if (_client is null) return;
        string[] parts = rawSpec.Split('|');
        string hex = parts[0].Trim();
        if (hex.StartsWith("0x", StringComparison.OrdinalIgnoreCase)) hex = hex[2..];
        byte[] nodeId;
        try { nodeId = Convert.FromHexString(hex); }
        catch
        {
            ActionBanner = Str.AddPeerHint;
            return;
        }
        if (nodeId.Length == 0) { ActionBanner = Str.AddPeerHint; return; }
        string name = parts.Length >= 2 && !string.IsNullOrWhiteSpace(parts[1]) ? parts[1].Trim() : "Peer";
        var req = new AddPeerRequest
        {
            NodeId = ByteString.CopyFrom(nodeId),
            DisplayName = name,
            Role = NodeRole.Full
        };
        if (parts.Length >= 3)
        {
            foreach (string ep in parts[2].Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                req.Endpoints.Add(ep);
        }
        Response resp = await _client.RequestAsync(new Request { AddPeer = req });
        if (resp.Ok)
        {
            ActionBanner = $"+ {name}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    private async Task RemovePeerByHexAsync(string nodeIdHex)
    {
        if (_client is null || string.IsNullOrEmpty(nodeIdHex)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            RemovePeer = new RemovePeerRequest { NodeId = ByteString.CopyFrom(Convert.FromHexString(nodeIdHex)) }
        });
        if (!resp.Ok) ActionBanner = $"{resp.Error?.Message}";
        await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
    }

    private async Task UpdateLocalEndpointsAsync(string csvEndpoints)
    {
        if (_client is null) return;
        var req = new UpdateLocalEndpointsRequest();
        foreach (string ep in csvEndpoints.Split([',', ';', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            req.Endpoints.Add(ep);
        Response resp = await _client.RequestAsync(new Request { UpdateLocalEndpoints = req });
        if (resp.Ok && resp.UpdateLocalEndpoints is { } u)
            ActionBanner = $"Endpoints #{u.NewEndpointSeq}: {string.Join(", ", u.Endpoints)}";
        else ActionBanner = $"{resp.Error?.Message}";
    }

    public async Task SetAdapterOverrideAsync(string adapterIdOrName, AdapterKind kind)
    {
        if (_client is null || string.IsNullOrWhiteSpace(adapterIdOrName)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            SetAdapterOverride = new SetAdapterOverrideRequest
            {
                AdapterIdOrName = adapterIdOrName.Trim(),
                Kind = kind
            }
        });
        if (resp.Ok) await RefreshCoreAsync(refreshAdapters: true, restoreScroll: false);
        else ActionBanner = $"{resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task SelectBindAdapterAsync(string? target)
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            SelectBindAdapter = new SelectBindAdapterRequest { AdapterIdOrIp = target?.Trim() ?? string.Empty }
        });
        if (resp.Ok && resp.SelectBindAdapter is { } sb)
        {
            ActionBanner = $"{Str.Bind}: {sb.BoundListenAddr} (MTU {sb.EffectiveMtu})";
            await RefreshCoreAsync(refreshAdapters: true, restoreScroll: false);
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    private async Task InitClusterAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request
        {
            InitCluster = new InitClusterRequest { DisplayName = Environment.MachineName, Role = NodeRole.Full }
        });
        if (resp.Ok && resp.InitCluster is { } ic)
        {
            LastInviteOutput = ic.InviteCode;
            ActionBanner = $"{Str.InitCluster}: {ic.ClusterIdHex}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: false);
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task CreateInviteAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request { CreateInvite = new CreateInviteRequest { TtlSeconds = 0 } });
        if (resp.Ok && resp.CreateInvite is { } ci)
        {
            LastInviteOutput = ci.InviteCode;
            ActionBanner = Str.CopyInvite;
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    private async Task JoinClusterWithCodeAsync(string inviteCode)
    {
        if (_client is null || string.IsNullOrWhiteSpace(inviteCode)) return;
        Response resp = await _client.RequestAsync(new Request
        {
            JoinCluster = new JoinClusterRequest
            {
                InviteCode = inviteCode.Trim(),
                DisplayName = Environment.MachineName,
                Role = NodeRole.Full
            }
        });
        if (resp.Ok && resp.JoinCluster is { } jc)
        {
            ActionBanner = $"{Str.Join}: {jc.ClusterIdHex}";
            await RefreshCoreAsync(refreshAdapters: false, restoreScroll: true);
        }
        else ActionBanner = $"{resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task ReconnectPeersAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request { ReconnectPeers = new ReconnectPeersRequest() });
        if (resp.Ok && resp.ReconnectPeers is { } rp) ActionBanner = $"{Str.Dial}: {rp.TriggeredPeers}";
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
    private void CycleScreenTarget()
    {
        List<PeerRow> remotes = Peers.Where(p => p.CanRemove).ToList();
        if (remotes.Count == 0)
        {
            ScreenTargetNodeIdHex = string.Empty;
            ScreenTargetName = string.Empty;
            return;
        }
        if (string.IsNullOrEmpty(ScreenTargetNodeIdHex))
        {
            ScreenTargetNodeIdHex = remotes[0].NodeIdHex;
            ScreenTargetName = remotes[0].RawName;
            return;
        }
        int idx = remotes.FindIndex(p => p.NodeIdHex == ScreenTargetNodeIdHex);
        if (idx >= 0 && idx + 1 < remotes.Count)
        {
            ScreenTargetNodeIdHex = remotes[idx + 1].NodeIdHex;
            ScreenTargetName = remotes[idx + 1].RawName;
        }
        else
        {
            ScreenTargetNodeIdHex = string.Empty;
            ScreenTargetName = string.Empty;
        }
    }

    public async Task WatchPeerScreenAsync(PeerRow peer)
    {
        ScreenTargetNodeIdHex = peer.NodeIdHex;
        ScreenTargetName = peer.RawName;
        await TriggerScreenShareAsync("watch");
    }

    private async Task SyncVoiceStatusAsync()
    {
        if (_client is null) return;
        try
        {
            Response resp = await _client.RequestAsync(new Request
            {
                VoiceAction = new VoiceActionRequest { Action = "status", RoomId = ActiveChannel }
            });
            if (resp.Ok && resp.VoiceAction is { } va) ApplyVoiceResponse(va);
        }
        catch { }
    }

    private void ApplyVoiceResponse(VoiceActionResponse va)
    {
        VoiceActive = va.Active;
        VoiceMuted = va.Muted;
        VoiceDeafened = va.Deafened;
        VoicePttMode = va.PttMode;
        if (va.MasterVolume > 0.001f || VoiceMasterVolume != 0f)
            VoiceMasterVolume = Math.Clamp(va.MasterVolume, 0.0f, 2.0f);
        if (va.VadThresholdDb < -1.0f)
            VoiceVadThresholdDb = Math.Clamp(va.VadThresholdDb, -80.0f, -10.0f);
        if (!string.IsNullOrWhiteSpace(va.QualityPreset))
            VoiceQualityPreset = va.QualityPreset;
    }

    [RelayCommand]
    private async Task TriggerVoiceAsync(string action)
    {
        if (_client is null) return;
        var req = new VoiceActionRequest { Action = action, RoomId = ActiveChannel };
        if (action == "set_ptt_mode") req.Flag = !VoicePttMode;
        Response resp = await _client.RequestAsync(new Request { VoiceAction = req });
        if (resp.Ok && resp.VoiceAction is { } va)
        {
            ApplyVoiceResponse(va);
            ActionBanner = VoiceStateText;
        }
        else ActionBanner = $"{resp.Error?.Code}: {resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task AdjustVoiceMasterVolumeAsync(string deltaStr)
    {
        if (_client is null || !float.TryParse(deltaStr, CultureInfo.InvariantCulture, out float delta)) return;
        float next = Math.Clamp(MathF.Round((VoiceMasterVolume + delta) * 20f) / 20f, 0.0f, 2.0f);
        _uiState.VoiceMasterVolume = next;
        UiStateStore.Save(_uiState);
        Response resp = await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = "set_master_volume", RoomId = ActiveChannel, Volume = next }
        });
        if (resp.Ok && resp.VoiceAction is { } va) ApplyVoiceResponse(va);
    }

    [RelayCommand]
    private async Task AdjustVoiceVadAsync(string deltaStr)
    {
        if (_client is null || !float.TryParse(deltaStr, CultureInfo.InvariantCulture, out float delta)) return;
        float next = Math.Clamp(VoiceVadThresholdDb + delta, -80.0f, -10.0f);
        _uiState.VoiceVadThresholdDb = next;
        UiStateStore.Save(_uiState);
        Response resp = await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = "set_vad_threshold", RoomId = ActiveChannel, VadThresholdDb = next }
        });
        if (resp.Ok && resp.VoiceAction is { } va) ApplyVoiceResponse(va);
    }

    [RelayCommand]
    private async Task SetVoiceQualityAsync(string preset)
    {
        if (_client is null || string.IsNullOrWhiteSpace(preset)) return;
        _uiState.VoiceQualityPreset = preset;
        UiStateStore.Save(_uiState);
        Response resp = await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = "set_quality", RoomId = ActiveChannel, QualityPreset = preset }
        });
        if (resp.Ok && resp.VoiceAction is { } va) ApplyVoiceResponse(va);
    }

    public async Task SetPttPressedAsync(bool pressed)
    {
        if (VoicePttPressed == pressed) return;
        VoicePttPressed = pressed;
        if (_client is null) return;
        await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = "set_ptt_pressed", RoomId = ActiveChannel, Flag = pressed }
        });
    }

    [RelayCommand]
    private async Task PeerMixVolumeDownAsync(PeerMixRow? row)
    {
        if (row is null) return;
        await UpdatePeerMixAsync(row, Math.Clamp(row.Volume - 0.1f, 0.0f, 2.0f), row.LocalMuted);
    }

    [RelayCommand]
    private async Task PeerMixVolumeUpAsync(PeerMixRow? row)
    {
        if (row is null) return;
        await UpdatePeerMixAsync(row, Math.Clamp(row.Volume + 0.1f, 0.0f, 2.0f), row.LocalMuted);
    }

    [RelayCommand]
    private async Task TogglePeerMixMuteAsync(PeerMixRow? row)
    {
        if (row is null) return;
        await UpdatePeerMixAsync(row, row.Volume, !row.LocalMuted);
    }

    private async Task UpdatePeerMixAsync(PeerMixRow row, float volume, bool muted)
    {
        row.Volume = MathF.Round(volume * 20f) / 20f;
        row.LocalMuted = muted;
        _peerMixCache[row.NodeIdHex] = (row.Volume, row.LocalMuted);
        if (_client is null || string.IsNullOrEmpty(row.NodeIdHex)) return;
        await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest
            {
                Action = "set_peer_mix",
                RoomId = ActiveChannel,
                TargetNodeId = ByteString.CopyFrom(Convert.FromHexString(row.NodeIdHex)),
                Volume = row.Volume,
                Flag = row.LocalMuted
            }
        });
    }

    [RelayCommand]
    private async Task TriggerScreenShareAsync(string action)
    {
        if (_client is null) return;
        var req = new ScreenShareActionRequest
        {
            Action = action,
            TargetBitrateMbps = ShareBitrateMbps,
            TargetFps = ShareFps,
            MtuOverride = 0
        };
        if (!string.IsNullOrEmpty(ScreenTargetNodeIdHex))
            req.TargetNodeId = ByteString.CopyFrom(Convert.FromHexString(ScreenTargetNodeIdHex));

        Response resp = await _client.RequestAsync(new Request { ScreenShareAction = req });
        if (resp.Ok && resp.ScreenShareAction is { } sa)
        {
            bool wasWatching = ScreenWatching;
            ScreenSharing = sa.Sharing;
            ScreenWatching = sa.Watching;
            if (!wasWatching && sa.Watching)
            {
                TrySpawnViewer(_socketPath, ScreenTargetNodeIdHex);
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
                if (IsScreenStatusBanner(ActionBanner)) ActionBanner = string.Empty;
            }
        }
        else ActionBanner = $"{resp.Error?.Code}: {resp.Error?.Message}";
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

    private static string ResolveViewerBinary()
    {
        string exeName = OperatingSystem.IsWindows() ? "wireloom-viewer.exe" : "wireloom-viewer";
        string[] candidates =
        {
            Path.Combine(AppContext.BaseDirectory, exeName),
            Path.Combine("clients", "viewer", "target", "release", exeName),
            Path.Combine("clients", "viewer", "target", "debug", exeName),
            Path.Combine("..", "viewer", "target", "release", exeName),
            Path.Combine("..", "viewer", "target", "debug", exeName),
        };
        foreach (string cand in candidates)
            if (File.Exists(cand)) return cand;
        return exeName;
    }

    private void TrySpawnViewer(string socketPath, string targetPeerHex)
    {
        try
        {
            var psi = new System.Diagnostics.ProcessStartInfo(ResolveViewerBinary()) { UseShellExecute = false };
            psi.ArgumentList.Add("--socket");
            psi.ArgumentList.Add(socketPath);
            psi.ArgumentList.Add("--passive");
            if (!string.IsNullOrEmpty(targetPeerHex))
            {
                psi.ArgumentList.Add("--peer");
                psi.ArgumentList.Add(targetPeerHex);
            }
            var proc = new System.Diagnostics.Process { StartInfo = psi, EnableRaisingEvents = true };
            proc.Exited += (_, _) =>
            {
                proc.Dispose();
                Dispatcher.UIThread.Post(() =>
                {
                    if (ScreenWatching)
                    {
                        _ = TriggerScreenShareAsync("stop_watch");
                    }
                });
            };
            if (!proc.Start())
            {
                proc.Dispose();
            }
        }
        catch { }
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
                    _ = RequestCoalescedRefreshAsync();
                    break;
                case Event.PayloadOneofCase.ChatMessageReceived when ev.ChatMessageReceived.Message is { } msg:
                    string msgHex = Convert.ToHexString(msg.EventId.Span).ToLowerInvariant();
                    bool alreadyExists = Messages.Any(x => x.EventIdHex == msgHex);
                    bool activelyReading = _isWindowActive && IsAtBottom && msg.ChannelId == ActiveChannel && (IsChatWorkspace || IsForzaWorkspace || IsGamesWorkspace);
                    if (!msg.IsSelf && !msg.IsDeleted && !msg.IsEdited && !alreadyExists && !activelyReading)
                    {
                        string notifyBody = string.IsNullOrWhiteSpace(msg.BodyText) && !string.IsNullOrEmpty(msg.AttachmentFilename)
                            ? $"[Image] {msg.AttachmentFilename}"
                            : msg.BodyText;
                        NativeNotifier.Notify(msg.ChannelId, $"{msg.SenderName} · #{msg.ChannelId}", notifyBody);
                    }
                    if (msg.ChannelId != ActiveChannel) break;
                    if (string.IsNullOrWhiteSpace(SearchQuery))
                    {
                        bool inserted = UpsertMessageRow(ToMessageRow(msg));
                        if (inserted)
                        {
                            if (IsAtBottom || msg.IsSelf) ScrollToBottomRequested?.Invoke();
                            else UnreadBelowCount++;
                        }
                    }
                    else _ = RefreshMessagesInternalAsync(restoreScroll: false);
                    break;
                case Event.PayloadOneofCase.ChunkTransferProgress when ev.ChunkTransferProgress is { } p:
                    string fid = Convert.ToHexString(p.FileId.Span).ToLowerInvariant();
                    string shortId = fid.Length >= 8 ? fid[..8] : fid;
                    ChunkProgress = $"{shortId}: {p.CompletedChunks}/{p.TotalChunks} ({p.BytesPerSec / 1024} KB/s, {p.ActiveSources} src)";
                    break;
                case Event.PayloadOneofCase.ForzaStateChanged when ev.ForzaStateChanged is { } fz:
                    ApplyForzaState(fz.Active, fz.UdpListening, fz.DemoActive, fz.DemoDual, fz.DemoHz, fz.UseImperial, fz.Recording, fz.AutoReset, fz.GameProfile, fz.ShmPath, fz.UdpPorts);
                    break;
                case Event.PayloadOneofCase.GameStateChanged when ev.GameStateChanged?.State is { } gs:
                    ApplyGameState(gs);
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
                        if (wasWatching || wasSharing || IsScreenStatusBanner(ActionBanner)) ActionBanner = string.Empty;
                    }
                    bool mediaIdle = !t.VoiceActive && !t.ScreenSharing && !t.ScreenWatching
                        && t.VideoBitrateKbps == 0 && t.VideoFps <= 0.01f && t.VoiceLevelDb <= -89.5f;
                    TelemetrySummary = mediaIdle
                        ? Str.TelemetryIdle
                        : $"Voice {t.VoiceLevelDb:F1} dBFS | RTT {t.RttMs}ms | MTU {t.EffectiveMtu} | Loss {t.PacketLossPercent:F2}% | {t.VideoBitrateKbps / 1000.0:F1} Mbps@{t.VideoFps:F0}fps | FEC {t.FecOverheadPercent:F1}% | ZC {(t.ZeroCopyActive ? "ON" : "OFF")}";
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
        string state = Str.PeerStateLabel((int)p.State);
        string role = p.Role == NodeRole.Light ? Str.RoleLight : Str.RoleFull;
        string link = Str.AdapterKindLabel((int)p.LinkKind);
        string display = p.IsSelf ? $"{p.DisplayName} {Str.SelfSuffix}" : p.DisplayName;
        string nodeHex = Convert.ToHexString(p.NodeId.Span).ToLowerInvariant();
        return new PeerRow(
            nodeHex,
            p.Fingerprint,
            p.DisplayName,
            display,
            state,
            link,
            role,
            $"{p.RttMs}ms | MTU {p.EffectiveMtu}",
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
        bool isImg = AlbumLayoutHelper.IsLikelyImagePath(attName, attMime);
        string attSize = FormatBytes(m.AttachmentBytes);

        // Multi-attachment album & file cards (two-tier: ThumbPath <=1024px in chat bubble, PreviewPath <=4096px in lightbox)
        List<(string Fid, string Name, string Mime, string Size, string LocalPath, string ThumbPath, string PreviewPath)> rawImages = [];
        List<MessageFileCardItem> fileCards = [];
        void CollectAtt(
            string fid,
            string fname,
            string mime,
            ulong bytes,
            string localPath,
            string thumbPath,
            string previewPath,
            uint imgW,
            uint imgH,
            bool tooLarge,
            bool ready,
            bool isImgHint)
        {
            bool imgFlag = isImgHint || AlbumLayoutHelper.IsLikelyImagePath(fname, mime);
            string sz = FormatBytes(bytes);
            if (!m.IsDeleted && imgFlag && ready && !tooLarge && !string.IsNullOrEmpty(thumbPath) && File.Exists(thumbPath))
            {
                string safeOrig = string.IsNullOrEmpty(localPath) ? thumbPath : localPath;
                string safePrev = (!string.IsNullOrEmpty(previewPath) && File.Exists(previewPath)) ? previewPath : thumbPath;
                rawImages.Add((fid, string.IsNullOrEmpty(fname) ? "image" : fname, mime, sz, safeOrig, thumbPath, safePrev));
            }
            else if (!m.IsDeleted)
            {
                fileCards.Add(new MessageFileCardItem(
                    fid,
                    string.IsNullOrEmpty(fname) ? "attachment" : fname,
                    string.IsNullOrEmpty(mime) ? "file" : mime,
                    sz,
                    localPath,
                    imgFlag,
                    ready,
                    tooLarge,
                    imgW,
                    imgH,
                    Str.AttachmentDownloading,
                    Str.ImageTooLargeNote));
            }
        }

        if (m.Attachments.Count > 0)
        {
            foreach (MessageAttachment a in m.Attachments)
            {
                string fid = a.FileId.IsEmpty ? string.Empty : Convert.ToHexString(a.FileId.Span).ToLowerInvariant();
                CollectAtt(
                    fid,
                    a.Filename ?? string.Empty,
                    a.Mime ?? string.Empty,
                    a.Bytes,
                    a.LocalPath ?? string.Empty,
                    a.ThumbPath ?? string.Empty,
                    a.PreviewPath ?? string.Empty,
                    a.ImageWidth,
                    a.ImageHeight,
                    a.ImageTooLarge,
                    a.Ready,
                    a.IsImage);
            }
        }
        else if (!m.AttachmentFileId.IsEmpty || !string.IsNullOrEmpty(m.AttachmentLocalPath) || !string.IsNullOrEmpty(m.AttachmentFilename))
        {
            string lp = m.AttachmentLocalPath ?? string.Empty;
            CollectAtt(attFileIdHex, attName, attMime, m.AttachmentBytes, lp, lp, lp, 0, 0, false, m.AttachmentReady, isImg);
        }

        List<MessageAttachmentTile> readyTiles = [];
        List<AlbumRowViewModel> albumRows = [];
        if (rawImages.Count > 0)
        {
            var (specs, overflow) = AlbumLayoutHelper.ComputeRows(rawImages.Count);
            bool isSingle = rawImages.Count == 1;
            // Create tile instances for all images so Lightbox can browse beyond 9!
            for (int i = 0; i < rawImages.Count; i++)
            {
                var r = rawImages[i];
                // Find row geometry for visible tiles (indices 0..8); off-grid tiles use default 440x280
                double tw = AlbumLayoutHelper.MaxWidthPx;
                double th = 280;
                foreach (AlbumRowSpec sp in specs)
                {
                    if (i >= sp.StartIndex && i < sp.StartIndex + sp.Columns)
                    {
                        tw = (AlbumLayoutHelper.MaxWidthPx - AlbumLayoutHelper.GapPx * (sp.Columns - 1)) / sp.Columns;
                        th = sp.RowHeight;
                        break;
                    }
                }
                string badge = (i == AlbumLayoutHelper.MaxVisibleTiles - 1 && overflow > 0) ? $"+{overflow}" : string.Empty;
                readyTiles.Add(new MessageAttachmentTile(r.Fid, r.Name, r.Mime, r.Size, r.LocalPath, r.ThumbPath, r.PreviewPath, i, tw, th, isSingle, badge, readyTiles));
            }
            foreach (AlbumRowSpec sp in specs)
            {
                List<MessageAttachmentTile> rowTiles = [];
                for (int c = 0; c < sp.Columns && sp.StartIndex + c < readyTiles.Count; c++)
                    rowTiles.Add(readyTiles[sp.StartIndex + c]);
                albumRows.Add(new AlbumRowViewModel(sp.RowHeight, rowTiles));
            }
        }

        string shortTs = UiStrings.FormatShortTime(m.HlcPhysicalMs);
        string fullTs = UiStrings.FormatFullTime(m.HlcPhysicalMs);
        string dateLabel = UiStrings.FormatDatePill(m.HlcPhysicalMs, Str.Locale);
        string replyToHex = m.ReplyToEventId.IsEmpty ? string.Empty : Convert.ToHexString(m.ReplyToEventId.Span).ToLowerInvariant();
        string senderIdHex = m.SenderNodeId.IsEmpty ? string.Empty : Convert.ToHexString(m.SenderNodeId.Span).ToLowerInvariant();
        string avSeed = string.IsNullOrEmpty(senderIdHex) ? (m.SenderName ?? string.Empty) : senderIdHex;
        string avBg = ThemeTokens.AvatarBgForSeed(avSeed);
        string avFg = ThemeTokens.AvatarFgForSeed(avSeed);
        Bitmap? avBmp = (!string.IsNullOrEmpty(senderIdHex) && _peerAvatarPaths.TryGetValue(senderIdHex, out string? avPath))
            ? GetOrLoadAvatarBitmap(avPath)
            : null;
        return new MessageRow(
            hex, shortId, m.ChannelId, m.SenderName ?? string.Empty, body, firstCode, tag,
            m.HlcPhysicalMs, m.HlcLogical, shortTs, fullTs, dateLabel, m.IsDeleted, m.IsSelf,
            replyToHex, m.ReplyToSender ?? string.Empty, m.ReplyToPreview ?? string.Empty,
            attFileIdHex, attName, attMime, attSize, m.AttachmentLocalPath ?? string.Empty, isImg, m.AttachmentReady,
            readyTiles, albumRows, fileCards,
            Theme.BubbleSelf, Theme.BubbleSelfBorder, Theme.BubblePeer, Theme.BubblePeerBorder,
            Theme.AccentSoftBg, Theme.AccentPrimary, avBg, avFg, avBmp)
        {
            ShowFullTimestamp = _expandedTimestamps.Contains(hex)
        };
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
