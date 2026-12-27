using System.Collections.ObjectModel;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ipc;

namespace WireLoom.Avalonia.ViewModels;

public sealed record ChannelRow(string Id, string Name, bool IsActive)
{
    public string DisplayLabel => IsActive ? $"▸ #{Name}" : $"  #{Name}";
}

public sealed record PeerRow(string Fingerprint, string Name, string StateText, string RoleText, string MetricsText, string EndpointsText, bool IsOnline);

public sealed record MessageRow(string EventIdHex, string ShortId, string ChannelId, string Sender, string Body, string TagText, string TimestampText, bool IsDeleted, bool IsSelf)
{
    public bool CanMutate => IsSelf && !IsDeleted;
}

public sealed record FileRow(string FileIdHex, string ShortId, string Filename, string MetaText);

public sealed record AdapterRow(string Ipv4, string Name, string KindText, string IpMtuText, bool IsSelected, bool IsProxy, bool CanBind);

public sealed partial class MainWindowViewModel : ObservableObject, IAsyncDisposable
{
    private readonly string _socketPath;
    private WireLoomIpcClient? _client;

    [ObservableProperty] private string _connectionStatus = "Connecting...";
    [ObservableProperty] private string _nodeSummary = "Not connected";
    [ObservableProperty] private string _scalingDiagnostics = "Scale: probing...";
    [ObservableProperty] private string _telemetrySummary = "Telemetry: Idle";
    [ObservableProperty] private string _chunkProgress = string.Empty;
    [ObservableProperty] private string _activeChannel = "general";
    [ObservableProperty] private string _newChannelInput = string.Empty;
    [ObservableProperty] private string _searchQuery = string.Empty;
    [ObservableProperty] private string _composerText = string.Empty;
    [ObservableProperty] private string _editingEventIdHex = string.Empty;
    [ObservableProperty] private string _editingBanner = string.Empty;
    [ObservableProperty] private bool _confirmDeleteChannel;
    [ObservableProperty] private string _uploadPathInput = string.Empty;
    [ObservableProperty] private string _inviteInput = string.Empty;
    [ObservableProperty] private string _lastInviteOutput = string.Empty;
    [ObservableProperty] private string _actionBanner = string.Empty;
    [ObservableProperty] private bool _voiceActive;
    [ObservableProperty] private bool _voiceMuted;
    [ObservableProperty] private bool _screenSharing;
    [ObservableProperty] private string _screenInfo = "IDLE";
    [ObservableProperty] private uint _shareBitrateMbps = 50;
    [ObservableProperty] private uint _shareFps = 60;

    public bool IsEditing => !string.IsNullOrEmpty(EditingEventIdHex);
    public bool CanDeleteChannel => !string.Equals(ActiveChannel, "general", StringComparison.OrdinalIgnoreCase);
    public string DeleteChannelPrompt => $"Delete #{ActiveChannel}?";
    public string ActiveChannelTitle => $"#{ActiveChannel} — Local-First OpLog Chat";
    public string SubmitButtonLabel => IsEditing ? "Save" : "Send";
    public string VoiceJoinLabel => VoiceActive ? "● Leave Voice" : "Join Voice";
    public string VoiceMuteLabel => VoiceMuted ? "🔇 Unmute" : "Mute";
    public string ScreenShareLabel => ScreenSharing ? "■ Stop Share" : "Start Share";
    public string VoiceStateText => $"State: {(VoiceActive ? "IN ROOM" : "OFF")} | Mic: {(VoiceMuted ? "MUTED" : "LIVE")}";
    public string Bitrate10Label => ShareBitrateMbps == 10 ? "[10M]" : "10M";
    public string Bitrate25Label => ShareBitrateMbps == 25 ? "[25M]" : "25M";
    public string Bitrate50Label => ShareBitrateMbps == 50 ? "[50M]" : "50M";
    public string Bitrate80Label => ShareBitrateMbps == 80 ? "[80M]" : "80M";
    public string Fps60Label => ShareFps == 60 ? "[60fps]" : "60fps";
    public string Fps120Label => ShareFps == 120 ? "[120fps]" : "120fps";

    partial void OnActiveChannelChanged(string value) => OnPropertyChanged(nameof(ActiveChannelTitle));
    partial void OnEditingEventIdHexChanged(string value)
    {
        OnPropertyChanged(nameof(IsEditing));
        OnPropertyChanged(nameof(SubmitButtonLabel));
    }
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
    partial void OnScreenSharingChanged(bool value) => OnPropertyChanged(nameof(ScreenShareLabel));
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

    public ObservableCollection<ChannelRow> Channels { get; } = [];
    public ObservableCollection<PeerRow> Peers { get; } = [];
    public ObservableCollection<MessageRow> Messages { get; } = [];
    public ObservableCollection<FileRow> Files { get; } = [];
    public ObservableCollection<AdapterRow> Adapters { get; } = [];

    public MainWindowViewModel(string socketPath)
    {
        _socketPath = socketPath;
    }

    public async Task InitializeAsync()
    {
        await ReconnectAsync();
    }

    [RelayCommand]
    private async Task ReconnectAsync()
    {
        if (_client is not null)
        {
            await _client.DisposeAsync();
            _client = null;
        }

        ConnectionStatus = $"Connecting to {_socketPath}...";
        try
        {
            WireLoomIpcClient client = await WireLoomIpcClient.ConnectAsync(_socketPath, "0.1.0");
            client.EventReceived += OnDaemonEvent;
            client.Disconnected += reason => Dispatcher.UIThread.Post(() => ConnectionStatus = $"Disconnected: {reason}");
            _client = client;
            ConnectionStatus = $"Connected (v{client.HelloAck.DaemonVersion})";
            await RefreshAllAsync();
        }
        catch (Exception ex)
        {
            ConnectionStatus = $"Offline: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshAllAsync()
    {
        await RefreshCoreAsync(refreshAdapters: false);
    }

    [RelayCommand]
    private async Task RefreshAdaptersAsync()
    {
        await RefreshCoreAsync(refreshAdapters: true);
    }

    private async Task RefreshCoreAsync(bool refreshAdapters)
    {
        if (_client is null) return;

        try
        {
            Response statusResp = await _client.RequestAsync(new Request { GetStatus = new GetStatusRequest() });
            if (statusResp.Ok && statusResp.GetStatus is { } st)
            {
                string role = st.Role == NodeRole.Light ? "LIGHT" : "FULL";
                NodeSummary = $"{st.DisplayName} ({st.Fingerprint}) | {role} | MTU {st.EffectiveMtu} | Peers {st.OnlinePeerCount}/{st.TotalPeerCount} | IPC Heads: {st.ConnectedIpcClients}";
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

            await RefreshMessagesAsync();

            Response filesResp = await _client.RequestAsync(new Request { ListFiles = new ListFilesRequest { ChannelId = string.Empty } });
            if (filesResp.Ok && filesResp.ListFiles is { } lf)
            {
                Files.Clear();
                foreach (FileManifestInfo f in lf.Files)
                {
                    string hex = Convert.ToHexString(f.FileId.Span).ToLowerInvariant();
                    string shortId = hex.Length >= 8 ? hex[..8] : hex;
                    string meta = $"{shortId} | {FormatBytes(f.TotalBytes)} | {f.ChunksPresentLocally}/{f.TotalChunks} chunks | RF={f.CompleteClusterReplicas}";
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
                        AdapterKind.ProxyTun => "ProxyTun (EXCLUDED)",
                        AdapterKind.VirtualBridge => "VirtualBridge",
                        AdapterKind.Loopback => "Loopback",
                        _ => "Other"
                    };
                    string name = a.IsSelectedBind ? $"★ {a.Name} [BIND]" : a.Name;
                    string ipMtu = $"{a.Ipv4Address}/{a.PrefixLen} | MTU {a.Mtu} | {(a.IsUp ? "UP" : "DOWN")}";
                    bool isProxy = a.Kind == AdapterKind.ProxyTun;
                    Adapters.Add(new AdapterRow(a.Ipv4Address, name, kind, ipMtu, a.IsSelectedBind, isProxy, a.IsUp && !isProxy && !a.IsSelectedBind));
                }
            }
        }
        catch (Exception ex)
        {
            ActionBanner = $"Refresh failed: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task SelectChannelAsync(string channelId)
    {
        if (string.IsNullOrWhiteSpace(channelId)) return;
        ActiveChannel = channelId;
        EditingEventIdHex = string.Empty;
        EditingBanner = string.Empty;
        ConfirmDeleteChannel = false;
        OnPropertyChanged(nameof(CanDeleteChannel));
        OnPropertyChanged(nameof(DeleteChannelPrompt));
        await RefreshCoreAsync(refreshAdapters: false);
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
            ActiveChannel = "general";
            EditingEventIdHex = string.Empty;
            EditingBanner = string.Empty;
            OnPropertyChanged(nameof(CanDeleteChannel));
            OnPropertyChanged(nameof(DeleteChannelPrompt));
            ActionBanner = moveToGeneral
                ? $"Deleted #{targetCh} ({dc.AffectedMessages} msgs moved -> #general)"
                : $"Deleted #{targetCh} ({dc.AffectedMessages} msgs purged)";
            await RefreshCoreAsync(refreshAdapters: false);
        }
        else
        {
            ActionBanner = $"Delete channel failed: {resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task CreateChannelAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(NewChannelInput)) return;
        string clean = NewChannelInput.Trim().TrimStart('#').ToLowerInvariant().Replace(' ', '-');
        if (string.IsNullOrEmpty(clean)) return;

        Response resp = await _client.RequestAsync(new Request
        {
            CreateChannel = new CreateChannelRequest { ChannelId = clean, Name = clean }
        });
        if (resp.Ok)
        {
            ActiveChannel = clean;
            NewChannelInput = string.Empty;
            ConfirmDeleteChannel = false;
            OnPropertyChanged(nameof(CanDeleteChannel));
            OnPropertyChanged(nameof(DeleteChannelPrompt));
            ActionBanner = $"Channel #{clean} ready";
            await RefreshCoreAsync(refreshAdapters: false);
        }
        else
        {
            ActionBanner = $"Create channel failed: {resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshMessagesAsync()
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
            Messages.Clear();
            foreach (ChatMessage m in lm.Messages)
            {
                Messages.Add(ToMessageRow(m));
            }
        }
    }

    [RelayCommand]
    private async Task SendMessageAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(ComposerText)) return;

        string text = ComposerText.TrimEnd('\r', '\n');
        if (string.IsNullOrWhiteSpace(text)) return;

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
                    EditingBanner = string.Empty;
                    ComposerText = string.Empty;
                    await RefreshMessagesAsync();
                }
                else
                {
                    ActionBanner = $"Edit failed: {resp.Error?.Message}";
                }
                return;
            }

            Response sendResp = await _client.RequestAsync(new Request
            {
                SendMessage = new SendMessageRequest
                {
                    ChannelId = ActiveChannel,
                    BodyText = text
                }
            });
            if (sendResp.Ok)
            {
                ComposerText = string.Empty;
            }
            else
            {
                ActionBanner = $"Send failed: {sendResp.Error?.Message}";
            }
        }
        catch (Exception ex)
        {
            ActionBanner = $"Send error: {ex.Message}";
        }
    }

    [RelayCommand]
    private void StartEditMessage(MessageRow row)
    {
        if (row.IsDeleted) return;
        EditingEventIdHex = row.EventIdHex;
        EditingBanner = $"Editing message {row.ShortId}";
        ComposerText = row.Body;
    }

    [RelayCommand]
    private void CancelEdit()
    {
        EditingEventIdHex = string.Empty;
        EditingBanner = string.Empty;
        ComposerText = string.Empty;
    }

    [RelayCommand]
    private async Task DeleteMessageAsync(MessageRow row)
    {
        if (_client is null || row.IsDeleted) return;
        byte[] targetBytes = Convert.FromHexString(row.EventIdHex);
        Response resp = await _client.RequestAsync(new Request
        {
            DeleteMessage = new DeleteMessageRequest { TargetEventId = ByteString.CopyFrom(targetBytes) }
        });
        if (resp.Ok)
        {
            await RefreshMessagesAsync();
        }
        else
        {
            ActionBanner = $"Delete failed: {resp.Error?.Message}";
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
            ActionBanner = $"Uploaded {mf.Filename} to ChunkStore";
            await RefreshCoreAsync(refreshAdapters: false);
        }
        else
        {
            ActionBanner = $"Upload failed: {resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task FetchFileAsync(FileRow row)
    {
        if (_client is null) return;
        string dlDir = System.IO.Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
            "Downloads",
            "WireLoom");
        System.IO.Directory.CreateDirectory(dlDir);
        string exportPath = System.IO.Path.Combine(dlDir, row.Filename);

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
            ActionBanner = $"Fetched {ff.ChunksFetched} chunks -> {outPath}";
            await RefreshCoreAsync(refreshAdapters: false);
        }
        else
        {
            ActionBanner = $"Fetch failed: {resp.Error?.Message}";
        }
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
            ActionBanner = $"Bound {sb.BoundListenAddr} (MTU {sb.EffectiveMtu})";
            await RefreshCoreAsync(refreshAdapters: true);
        }
        else
        {
            ActionBanner = $"Bind failed: {resp.Error?.Message}";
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
            ActionBanner = $"Cluster initialized: {ic.ClusterIdHex}";
            await RefreshAllAsync();
        }
        else
        {
            ActionBanner = $"Init failed: {resp.Error?.Message}";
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
            ActionBanner = "Generated new wl1: invite";
        }
        else
        {
            ActionBanner = $"Invite failed: {resp.Error?.Message}";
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
            ActionBanner = $"Joined cluster {jc.ClusterIdHex}";
            await RefreshAllAsync();
        }
        else
        {
            ActionBanner = $"Join failed: {resp.Error?.Message}";
        }
    }

    [RelayCommand]
    private async Task ReconnectPeersAsync()
    {
        if (_client is null) return;
        Response resp = await _client.RequestAsync(new Request { ReconnectPeers = new ReconnectPeersRequest() });
        if (resp.Ok && resp.ReconnectPeers is { } rp)
        {
            ActionBanner = $"Dialed {rp.TriggeredPeers} peers";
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
            VoiceAction = new VoiceActionRequest { Action = action, RoomId = ActiveChannel }
        });
        if (resp.Ok && resp.VoiceAction is { } va)
        {
            VoiceActive = va.Active;
            VoiceMuted = va.Muted;
            ActionBanner = $"Voice: {(va.Active ? "ACTIVE" : "OFF")} | {(va.Muted ? "MUTED" : "LIVE")}";
        }
        else
        {
            ActionBanner = $"Voice [{resp.Error?.Code}]: {resp.Error?.Message}";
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
            string viewerNote = string.Empty;
            if (action == "watch" && TrySpawnViewer(_socketPath))
            {
                viewerNote = " (Viewer launched)";
            }
            string mode = sa.Sharing ? "SHARING" : sa.Watching ? "WATCHING" : "IDLE";
            string zc = sa.ZeroCopyActive ? "ON" : "OFF";
            ScreenInfo = $"{mode} | {sa.Codec} | MTU {sa.NegotiatedMtu} | ZC:{zc}";
            ActionBanner = $"Screen: {mode}{viewerNote} | {ShareBitrateMbps}Mbps@{ShareFps}fps | MTU {sa.NegotiatedMtu}";
        }
        else
        {
            ActionBanner = $"ScreenShare [{resp.Error?.Code}]: {resp.Error?.Message}";
        }
    }

    private static bool TrySpawnViewer(string socketPath)
    {
        string exeName = OperatingSystem.IsWindows() ? "wireloom-viewer.exe" : "wireloom-viewer";
        string[] candidates =
        {
            System.IO.Path.Combine(AppContext.BaseDirectory, exeName),
            System.IO.Path.Combine("clients", "viewer", "target", "release", exeName),
            System.IO.Path.Combine("clients", "viewer", "target", "debug", exeName),
            System.IO.Path.Combine("..", "viewer", "target", "release", exeName),
            System.IO.Path.Combine("..", "viewer", "target", "debug", exeName),
            exeName
        };
        foreach (string cand in candidates)
        {
            if (cand.Contains(System.IO.Path.DirectorySeparatorChar) && !System.IO.File.Exists(cand)) continue;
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
                    _ = RefreshAllAsync();
                    break;
                case Event.PayloadOneofCase.ChatMessageReceived when ev.ChatMessageReceived.Message is { } msg:
                    if (msg.ChannelId != ActiveChannel) break;
                    if (string.IsNullOrWhiteSpace(SearchQuery))
                    {
                        UpsertMessageRow(ToMessageRow(msg));
                    }
                    else
                    {
                        _ = RefreshMessagesAsync();
                    }
                    break;
                case Event.PayloadOneofCase.ChunkTransferProgress when ev.ChunkTransferProgress is { } p:
                    string fid = Convert.ToHexString(p.FileId.Span).ToLowerInvariant();
                    string shortId = fid.Length >= 8 ? fid[..8] : fid;
                    ChunkProgress = $"Transfer {shortId}: {p.CompletedChunks}/{p.TotalChunks} chunks ({p.BytesPerSec / 1024} KB/s, {p.ActiveSources} src)";
                    break;
                case Event.PayloadOneofCase.MediaTelemetry when ev.MediaTelemetry is { } t:
                    TelemetrySummary = $"Voice {t.VoiceLevelDb:F1} dBFS | RTT {t.RttMs}ms | MTU {t.EffectiveMtu} | Loss {t.PacketLossPercent:F2}% | Video {t.VideoBitrateKbps / 1000.0:F1} Mbps@{t.VideoFps:F0}fps | FEC {t.FecOverheadPercent:F1}% | ZC {(t.ZeroCopyActive ? "ON" : "OFF")}";
                    break;
            }
        });
    }

    private void UpsertMessageRow(MessageRow row)
    {
        for (int i = 0; i < Messages.Count; i++)
        {
            if (Messages[i].EventIdHex == row.EventIdHex)
            {
                Messages[i] = row;
                return;
            }
        }
        Messages.Add(row);
    }

    private static string FormatBytes(ulong b) =>
        b >= 1024UL * 1024UL ? $"{b / (1024.0 * 1024.0):F1} MiB"
        : b >= 1024UL ? $"{b / 1024.0:F1} KiB"
        : $"{b} B";

    private static PeerRow ToPeerRow(PeerInfo p)
    {
        string state = p.State switch
        {
            PeerConnectionState.Online => "ONLINE",
            PeerConnectionState.Connecting => "CONNECT",
            PeerConnectionState.Offline => "OFFLINE",
            _ => "UNKNOWN"
        };
        string role = p.Role == NodeRole.Light ? "LIGHT" : "FULL";
        string link = p.LinkKind switch
        {
            AdapterKind.WireguardTun => "WG",
            AdapterKind.PhysicalLan => "LAN",
            AdapterKind.Loopback => "LOCAL",
            _ => "OTHER"
        };
        string display = p.IsSelf ? $"{p.DisplayName} (self)" : p.DisplayName;
        return new PeerRow(
            p.Fingerprint,
            display,
            state,
            role,
            $"{link} | {p.RttMs}ms | MTU {p.EffectiveMtu}",
            string.Join(", ", p.Endpoints),
            p.State == PeerConnectionState.Online);
    }

    private static MessageRow ToMessageRow(ChatMessage m)
    {
        string hex = Convert.ToHexString(m.EventId.Span).ToLowerInvariant();
        string shortId = hex.Length >= 12 ? hex[..12] : hex;
        string body = m.IsDeleted ? "<deleted>" : m.BodyText;
        string tag = m.IsDeleted ? "[tombstone]" : m.IsEdited ? "(edited)" : string.Empty;
        if (!m.AttachmentFileId.IsEmpty)
        {
            string fhex = Convert.ToHexString(m.AttachmentFileId.Span).ToLowerInvariant();
            string fshort = fhex.Length >= 8 ? fhex[..8] : fhex;
            tag = string.IsNullOrEmpty(tag) ? $"[file:{fshort}]" : $"{tag} [file:{fshort}]";
        }
        string ts = !string.IsNullOrEmpty(m.DisplayTime)
            ? m.DisplayTime
            : DateTimeOffset.FromUnixTimeMilliseconds((long)m.HlcPhysicalMs).ToLocalTime().ToString("MM-dd HH:mm:ss");
        return new MessageRow(hex, shortId, m.ChannelId, m.SenderName, body, tag, ts, m.IsDeleted, m.IsSelf);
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
