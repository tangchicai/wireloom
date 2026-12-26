using System.Collections.ObjectModel;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ipc;

namespace WireLoom.Avalonia.ViewModels;

public sealed record PeerRow(string Fingerprint, string Name, string StateText, string RoleText, string MetricsText, string EndpointsText, bool IsOnline);

public sealed record MessageRow(string ShortId, string Sender, string Body, string TagText, string TimestampText);

public sealed partial class MainWindowViewModel : ObservableObject, IAsyncDisposable
{
    private readonly string _socketPath;
    private WireLoomIpcClient? _client;

    [ObservableProperty] private string _connectionStatus = "Connecting...";
    [ObservableProperty] private string _nodeSummary = "Not connected";
    [ObservableProperty] private string _scalingDiagnostics = "Scale: probing...";
    [ObservableProperty] private string _telemetrySummary = "Telemetry: Idle (M4/M5 ready)";
    [ObservableProperty] private string _searchQuery = string.Empty;
    [ObservableProperty] private string _composerText = string.Empty;
    [ObservableProperty] private string _inviteInput = string.Empty;
    [ObservableProperty] private string _lastInviteOutput = string.Empty;
    [ObservableProperty] private string _actionBanner = string.Empty;

    // Dedicated Simplified Chinese IME stress lab fields
    [ObservableProperty] private string _imeSingleLineText = string.Empty;
    [ObservableProperty] private string _imeMultiLineText = string.Empty;
    [ObservableProperty] private string _imeCornerText = string.Empty;
    [ObservableProperty] private int _enterSendCount;
    [ObservableProperty] private int _imeCommitCount;

    public ObservableCollection<PeerRow> Peers { get; } = [];
    public ObservableCollection<MessageRow> Messages { get; } = [];
    public ObservableCollection<string> ImeEventLog { get; } = [];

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
        if (_client is null)
        {
            return;
        }

        try
        {
            Response statusResp = await _client.RequestAsync(new Request { GetStatus = new GetStatusRequest() });
            if (statusResp.Ok && statusResp.GetStatus is { } st)
            {
                string role = st.Role == NodeRole.Light ? "LIGHT" : "FULL";
                NodeSummary = $"{st.DisplayName} ({st.Fingerprint}) | {role} | MTU {st.EffectiveMtu} | Peers {st.OnlinePeerCount}/{st.TotalPeerCount} | IPC Heads: {st.ConnectedIpcClients}";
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
        }
        catch (Exception ex)
        {
            ActionBanner = $"Refresh failed: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task RefreshMessagesAsync()
    {
        if (_client is null)
        {
            return;
        }

        Response msgResp = await _client.RequestAsync(new Request
        {
            ListMessages = new ListMessagesRequest
            {
                ChannelId = "general",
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
        if (_client is null || string.IsNullOrWhiteSpace(ComposerText))
        {
            return;
        }

        string text = ComposerText.TrimEnd('\r', '\n');
        if (string.IsNullOrWhiteSpace(text))
        {
            return;
        }

        try
        {
            Response resp = await _client.RequestAsync(new Request
            {
                SendMessage = new SendMessageRequest
                {
                    ChannelId = "general",
                    BodyText = text
                }
            });
            if (resp.Ok)
            {
                ComposerText = string.Empty;
                EnterSendCount++;
                LogImeEvent($"SEND #{EnterSendCount}: \"{text}\"");
            }
            else
            {
                ActionBanner = $"Send failed: {resp.Error?.Message}";
            }
        }
        catch (Exception ex)
        {
            ActionBanner = $"Send error: {ex.Message}";
        }
    }

    [RelayCommand]
    private async Task InitClusterAsync()
    {
        if (_client is null)
        {
            return;
        }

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
    private async Task JoinClusterAsync()
    {
        if (_client is null || string.IsNullOrWhiteSpace(InviteInput))
        {
            return;
        }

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
    private async Task TriggerVoiceAsync(string action)
    {
        if (_client is null)
        {
            return;
        }

        Response resp = await _client.RequestAsync(new Request
        {
            VoiceAction = new VoiceActionRequest { Action = action, RoomId = "general" }
        });
        ActionBanner = resp.Ok
            ? $"Voice: {(resp.VoiceAction?.Active == true ? "ACTIVE" : "OFF")} | {(resp.VoiceAction?.Muted == true ? "MUTED" : "LIVE")}"
            : $"Voice [{resp.Error?.Code}]: {resp.Error?.Message}";
    }

    [RelayCommand]
    private async Task TriggerScreenShareAsync(string action)
    {
        if (_client is null)
        {
            return;
        }

        Response resp = await _client.RequestAsync(new Request
        {
            ScreenShareAction = new ScreenShareActionRequest
            {
                Action = action,
                TargetBitrateMbps = 50,
                TargetFps = 60,
                MtuOverride = 0
            }
        });
        if (resp.Ok && resp.ScreenShareAction is { } sa)
        {
            string viewerNote = string.Empty;
            if (action == "watch" && TrySpawnViewer(_socketPath))
            {
                viewerNote = " (Viewer launched)";
            }
            string mode = sa.Sharing ? "SHARING" : sa.Watching ? "WATCHING" : "IDLE";
            string zc = sa.ZeroCopyActive ? "ON" : "OFF";
            ActionBanner = $"Screen: {mode}{viewerNote} | MTU {sa.NegotiatedMtu} | {sa.Codec} | ZC:{zc}";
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
            if (cand.Contains(System.IO.Path.DirectorySeparatorChar) && !System.IO.File.Exists(cand))
            {
                continue;
            }
            try
            {
                var psi = new System.Diagnostics.ProcessStartInfo(cand) { UseShellExecute = false };
                psi.ArgumentList.Add("--socket");
                psi.ArgumentList.Add(socketPath);
                if (System.Diagnostics.Process.Start(psi) is not null)
                {
                    return true;
                }
            }
            catch
            {
                // Try next candidate
            }
        }
        return false;
    }

    public void LogImeEvent(string line)
    {
        ImeEventLog.Insert(0, $"[{DateTime.Now:HH:mm:ss.fff}] {line}");
        while (ImeEventLog.Count > 30)
        {
            ImeEventLog.RemoveAt(ImeEventLog.Count - 1);
        }
    }

    public void UpdateScalingDiagnostics(double scale, double logicalW, double logicalH, string platform)
    {
        int physW = (int)Math.Round(logicalW * scale);
        int physH = (int)Math.Round(logicalH * scale);
        ScalingDiagnostics = $"Avalonia 12 | {platform} | Scale {scale:F2}x | Logical {logicalW:F0}x{logicalH:F0} -> Physical {physW}x{physH} px";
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
                    _ = RefreshAllAsync();
                    break;
                case Event.PayloadOneofCase.ChatMessageReceived when ev.ChatMessageReceived.Message is { } msg:
                    if (string.IsNullOrWhiteSpace(SearchQuery))
                    {
                        UpsertMessageRow(ToMessageRow(msg));
                    }
                    else
                    {
                        _ = RefreshMessagesAsync();
                    }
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
            if (Messages[i].ShortId == row.ShortId)
            {
                Messages[i] = row;
                return;
            }
        }
        Messages.Add(row);
    }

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
        string ts = DateTimeOffset.FromUnixTimeMilliseconds((long)m.HlcPhysicalMs).ToLocalTime().ToString("HH:mm:ss");
        return new MessageRow(shortId, m.SenderName, body, tag, ts);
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
