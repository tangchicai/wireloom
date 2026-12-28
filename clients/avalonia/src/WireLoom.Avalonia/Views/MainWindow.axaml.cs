using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Input.Platform;
using Avalonia.Interactivity;
using Avalonia.Platform.Storage;
using Avalonia.Threading;
using Avalonia.VisualTree;
using WireLoom.Avalonia.Ui;
using WireLoom.Avalonia.ViewModels;

namespace WireLoom.Avalonia.Views;

public partial class MainWindow : Window
{
    private MainWindowViewModel? _boundVm;
    private bool _programmaticScroll;

    public MainWindow()
    {
        InitializeComponent();

        Opened += (_, _) => UpdateDiagnostics();
        ScalingChanged += (_, _) => UpdateDiagnostics();
        SizeChanged += (_, _) =>
        {
            UpdateDiagnostics();
            if (_boundVm is { IsAtBottom: true })
            {
                OnScrollToBottomRequested();
            }
        };
        Activated += (_, _) => _boundVm?.SetWindowActive(true);
        Deactivated += (_, _) => _boundVm?.SetWindowActive(false);
        Closing += (_, _) => _boundVm?.PersistCurrentScrollState();
        DataContextChanged += OnWindowDataContextChanged;

        // Tunnel KeyDown on both chat composers: Enter sends ONLY when Shift is not pressed.
        ComposerBox.AddHandler(KeyDownEvent, OnComposerKeyDown, RoutingStrategies.Tunnel);
        ForzaComposerBox.AddHandler(KeyDownEvent, OnComposerKeyDown, RoutingStrategies.Tunnel);

        ChatScrollViewer.ScrollChanged += OnChatScrollChanged;
        ForzaDashControl.TelemetryHeaderUpdated += u => Dispatcher.UIThread.Post(() =>
        {
            _boundVm?.ApplyForzaHeaderTelemetry(u);
        });
        PttHoldButton.AddHandler(PointerPressedEvent, (_, _) => _ = _boundVm?.SetPttPressedAsync(true), RoutingStrategies.Tunnel);
        PttHoldButton.AddHandler(PointerReleasedEvent, (_, _) => _ = _boundVm?.SetPttPressedAsync(false), RoutingStrategies.Tunnel);
        PttHoldButton.PointerCaptureLost += (_, _) => _ = _boundVm?.SetPttPressedAsync(false);

        AttachTextBoxContextMenu(ComposerBox, readOnly: false);
        AttachTextBoxContextMenu(ForzaComposerBox, readOnly: false);
        AttachTextBoxContextMenu(SearchBox, readOnly: false);
        AttachTextBoxContextMenu(NewChannelBox, readOnly: false);
        AttachTextBoxContextMenu(InviteInputBox, readOnly: false);
        AttachTextBoxContextMenu(InviteOutputBox, readOnly: true);
        AttachTextBoxContextMenu(UploadPathBox, readOnly: false);
    }

    private void OnWindowDataContextChanged(object? sender, EventArgs e)
    {
        if (_boundVm is not null)
        {
            _boundVm.RestoreChannelScrollRequested -= OnRestoreChannelScroll;
            _boundVm.ScrollToBottomRequested -= OnScrollToBottomRequested;
            _boundVm.ScrollToMessageRequested -= OnScrollToMessageRequested;
            _boundVm.LanguageChanged -= OnLanguageChanged;
            _boundVm.ForzaShmUpdated -= OnForzaShmUpdated;
            _boundVm.ForzaDualPkChanged -= OnForzaDualPkChanged;
            _boundVm.ForzaRightModeChanged -= OnForzaRightModeChanged;
            _boundVm.ForzaChartWindowChanged -= OnForzaChartWindowChanged;
            _boundVm.CaptureCurrentScrollState = null;
        }

        _boundVm = DataContext as MainWindowViewModel;
        if (_boundVm is not null)
        {
            _boundVm.RestoreChannelScrollRequested += OnRestoreChannelScroll;
            _boundVm.ScrollToBottomRequested += OnScrollToBottomRequested;
            _boundVm.ScrollToMessageRequested += OnScrollToMessageRequested;
            _boundVm.LanguageChanged += OnLanguageChanged;
            _boundVm.ForzaShmUpdated += OnForzaShmUpdated;
            _boundVm.ForzaDualPkChanged += OnForzaDualPkChanged;
            _boundVm.ForzaRightModeChanged += OnForzaRightModeChanged;
            _boundVm.ForzaChartWindowChanged += OnForzaChartWindowChanged;
            _boundVm.CaptureCurrentScrollState = CaptureScrollState;
            _boundVm.SetWindowActive(IsActive);
        }
    }

    private void OnForzaShmUpdated(string path, bool streaming)
    {
        ForzaDashControl.UpdateState(path, streaming);
        if (streaming && !ForzaDashControl.IsEffectivelyVisible)
        {
            // If ForzaMode just toggled on, re-arm once parent Grid.IsVisible binding propagates.
            Dispatcher.UIThread.Post(() =>
            {
                if (_boundVm is { ForzaMode: true, ForzaStreaming: true })
                {
                    ForzaDashControl.UpdateState(_boundVm.ForzaShmPath, true);
                }
            }, DispatcherPriority.Loaded);
        }
    }

    private void OnForzaDualPkChanged(bool dualPk) =>
        ForzaDashControl.SetDualPkMode(dualPk);

    private void OnForzaRightModeChanged(string mode) =>
        ForzaDashControl.SetRightPanelMode(mode);

    private void OnForzaChartWindowChanged(int minutes) =>
        ForzaDashControl.SetChartWindowMinutes(minutes);

    private void OnCopyVersionClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null) return;
        CopyToClipboard(_boundVm.FullVersionCopyText, _boundVm.Str.TextCopied);
    }

    private void UpdateDiagnostics()
    {
        if (_boundVm is null) return;

        string platform = OperatingSystem.IsLinux()
            ? (Environment.GetEnvironmentVariable("WAYLAND_DISPLAY") is { Length: > 0 } ? "Linux Wayland" : "Linux")
            : OperatingSystem.IsWindows() ? "Windows Win32"
            : OperatingSystem.IsMacOS() ? "macOS" : "Desktop";
        _boundVm.UpdateScalingDiagnostics(RenderScaling, Bounds.Width, Bounds.Height, platform);
    }

    private void OnComposerKeyDown(object? sender, KeyEventArgs e)
    {
        if (_boundVm is null) return;
        TextBox targetBox = sender as TextBox ?? ComposerBox;

        if (e.Key == Key.Enter && !e.KeyModifiers.HasFlag(KeyModifiers.Shift))
        {
            string currentText = targetBox.Text ?? string.Empty;
            if (currentText.Length > 0 || _boundVm.HasPendingImage)
            {
                e.Handled = true;
                if (!string.Equals(_boundVm.ComposerText, currentText, StringComparison.Ordinal))
                {
                    _boundVm.ComposerText = currentText;
                }
                _ = _boundVm.SendMessageCommand.ExecuteAsync(null);
            }
            return;
        }

        if (e.Key == Key.V && (e.KeyModifiers.HasFlag(KeyModifiers.Control) || e.KeyModifiers.HasFlag(KeyModifiers.Meta)))
        {
            _ = TryPasteImageFromClipboardAsync(targetBox, fallbackToTextBox: false);
        }
    }

    private async Task TryPasteImageFromClipboardAsync(TextBox targetBox, bool fallbackToTextBox)
    {
        if (_boundVm is null) return;
        try
        {
            if (Clipboard is not null)
            {
                string? saved = await ReadClipboardImageFileAsync(Clipboard);
                if (!string.IsNullOrEmpty(saved))
                {
                    _boundVm.PendingImagePath = saved;
                    return;
                }
            }
        }
        catch { }

        if (fallbackToTextBox)
        {
            targetBox.Paste();
        }
    }

    private static async Task<string?> ReadClipboardImageFileAsync(IClipboard clipboard)
    {
        if (await clipboard.TryGetBitmapAsync() is { } bmp)
        {
            using (bmp)
            {
                string dir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    "wireloom",
                    "clipboard-images");
                Directory.CreateDirectory(dir);
                string path = Path.Combine(dir, $"clip-{DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()}.png");
                using (FileStream fs = File.Create(path))
                {
                    bmp.Save(fs, new global::Avalonia.Media.Imaging.PngBitmapEncoderOptions());
                }
                return path;
            }
        }

        if (await clipboard.TryGetFilesAsync() is { } items)
        {
            foreach (IStorageItem item in items)
            {
                string? lp = item.TryGetLocalPath();
                if (!string.IsNullOrEmpty(lp) && IsImagePath(lp))
                {
                    return lp;
                }
            }
        }

        return null;
    }

    private static bool IsImagePath(string path)
    {
        if (!File.Exists(path)) return false;
        string ext = Path.GetExtension(path).ToLowerInvariant();
        return ext is ".png" or ".jpg" or ".jpeg" or ".webp" or ".gif" or ".bmp";
    }

    private async void OnPickImageClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || StorageProvider is null) return;
        try
        {
            IReadOnlyList<IStorageFile> files = await StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
            {
                Title = _boundVm.Str.SendImage,
                AllowMultiple = false,
                FileTypeFilter =
                [
                    new FilePickerFileType("Images")
                    {
                        Patterns = ["*.png", "*.jpg", "*.jpeg", "*.webp", "*.gif", "*.bmp"]
                    }
                ]
            });
            if (files.Count > 0)
            {
                string? localPath = files[0].TryGetLocalPath();
                if (!string.IsNullOrEmpty(localPath))
                {
                    _boundVm.PendingImagePath = localPath;
                }
            }
        }
        catch { }
    }

    private void AttachTextBoxContextMenu(TextBox box, bool readOnly)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();

            if (!readOnly)
            {
                var undo = new MenuItem { Header = s.MenuUndo, IsEnabled = box.CanUndo };
                undo.Click += (_, _) => box.Undo();
                menu.Items.Add(undo);

                var redo = new MenuItem { Header = s.MenuRedo, IsEnabled = box.CanRedo };
                redo.Click += (_, _) => box.Redo();
                menu.Items.Add(redo);

                menu.Items.Add(new Separator());

                var cut = new MenuItem { Header = s.MenuCut };
                cut.Click += (_, _) => box.Cut();
                menu.Items.Add(cut);
            }

            var copy = new MenuItem { Header = s.MenuCopy };
            copy.Click += (_, _) => box.Copy();
            menu.Items.Add(copy);

            if (!readOnly)
            {
                var paste = new MenuItem { Header = s.MenuPaste };
                paste.Click += (_, _) =>
                {
                    if (ReferenceEquals(box, ComposerBox) || ReferenceEquals(box, ForzaComposerBox))
                    {
                        _ = TryPasteImageFromClipboardAsync(box, fallbackToTextBox: true);
                    }
                    else
                    {
                        box.Paste();
                    }
                };
                menu.Items.Add(paste);
            }

            menu.Items.Add(new Separator());
            var selectAll = new MenuItem { Header = s.MenuSelectAll };
            selectAll.Click += (_, _) => box.SelectAll();
            menu.Items.Add(selectAll);
        };
        box.ContextMenu = menu;
    }

    private ContextMenu BuildMessageContextMenu(MessageRow row, Control host)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();

            string selected = GetSelectedTextUnder(host);
            if (!string.IsNullOrEmpty(selected))
            {
                var copySel = new MenuItem { Header = s.MenuCopy };
                copySel.Click += (_, _) => CopyToClipboard(selected, s.TextCopied);
                menu.Items.Add(copySel);
            }

            var copyMsg = new MenuItem { Header = s.MenuCopyMessage };
            copyMsg.Click += (_, _) => CopyToClipboard(row.Body, s.TextCopied);
            menu.Items.Add(copyMsg);

            if (row.HasCodeBlock)
            {
                var copyCode = new MenuItem { Header = s.MenuCopyCode };
                copyCode.Click += (_, _) => CopyToClipboard(row.FirstCode, s.CodeCopied);
                menu.Items.Add(copyCode);
            }

            var toggleTs = new MenuItem { Header = s.MenuToggleTimestamp };
            toggleTs.Click += (_, _) => _boundVm?.ToggleTimestampCommand.Execute(row);
            menu.Items.Add(toggleTs);

            if (row.CanReply)
            {
                var replyItem = new MenuItem { Header = s.Reply };
                replyItem.Click += (_, _) => _boundVm?.StartReplyCommand.Execute(row);
                menu.Items.Add(replyItem);
            }

            if (row.CanMutate)
            {
                menu.Items.Add(new Separator());
                var edit = new MenuItem { Header = s.Edit };
                edit.Click += (_, _) => _boundVm?.StartEditMessageCommand.Execute(row);
                menu.Items.Add(edit);

                var del = new MenuItem { Header = s.Delete };
                del.Click += (_, _) => _ = _boundVm?.DeleteMessageCommand.ExecuteAsync(row);
                menu.Items.Add(del);
            }
        };
        return menu;
    }

    private static string GetSelectedTextUnder(Control root)
    {
        foreach (Visual v in root.GetVisualDescendants())
        {
            if (v is SelectableTextBlock stb && !string.IsNullOrEmpty(stb.SelectedText))
            {
                return stb.SelectedText;
            }
        }
        return string.Empty;
    }

    private void OnMessageCardLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Border card && card.DataContext is MessageRow row)
        {
            card.ContextMenu = BuildMessageContextMenu(row, card);
        }
    }

    private void OnMessageCardDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Border card && card.DataContext is MessageRow row)
        {
            card.ContextMenu = BuildMessageContextMenu(row, card);
        }
    }

    private void OnMarkdownBodyLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is StackPanel panel)
        {
            RenderMarkdownForPanel(panel);
        }
    }

    private void OnMarkdownBodyDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is StackPanel panel)
        {
            RenderMarkdownForPanel(panel);
        }
    }

    private void RenderMarkdownForPanel(StackPanel panel)
    {
        if (panel.DataContext is not MessageRow row) return;
        UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
        ContextMenu ctx = BuildMessageContextMenu(row, panel);
        MarkdownRenderer.PopulatePanel(
            panel,
            row.Body,
            s.MenuCopyCode,
            code => CopyToClipboard(code, s.CodeCopied),
            ctx);
    }

    private void OnLanguageChanged()
    {
        foreach (Visual v in MessagesItemsControl.GetVisualDescendants())
        {
            if (v is StackPanel sp && sp.Name == "MarkdownBodyHost")
            {
                RenderMarkdownForPanel(sp);
            }
        }
        UpdateScrollTelemetryNow();
    }

    private void CopyToClipboard(string text, string bannerText)
    {
        if (Clipboard is null) return;
        _ = Clipboard.SetTextAsync(text);
        if (_boundVm is not null)
        {
            _boundVm.ActionBanner = bannerText;
        }
    }

    private void OnChatScrollChanged(object? sender, ScrollChangedEventArgs e)
    {
        if (_programmaticScroll) return;
        // Preserve bottom scroll pinning when window is maximized/resized or extent grows while at bottom!
        if (_boundVm is { IsAtBottom: true }
            && (Math.Abs(e.ViewportDelta.Y) > 0.5 || Math.Abs(e.ExtentDelta.Y) > 0.5))
        {
            double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
            if (Math.Abs(ChatScrollViewer.Offset.Y - maxY) > 1.5)
            {
                _programmaticScroll = true;
                try
                {
                    ChatScrollViewer.Offset = new Vector(ChatScrollViewer.Offset.X, maxY);
                }
                finally
                {
                    _programmaticScroll = false;
                }
                return;
            }
        }
        UpdateScrollTelemetryNow();
    }

    private void UpdateScrollTelemetryNow()
    {
        if (_boundVm is null) return;
        double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
        bool atBottom = maxY <= 2.0 || ChatScrollViewer.Offset.Y >= maxY - 24.0;
        MessageRow? topRow = FindTopVisibleMessage();
        _boundVm.UpdateScrollTelemetry(atBottom, topRow?.DateLabel ?? string.Empty);
    }

    private MessageRow? FindTopVisibleMessage()
    {
        if (_boundVm is null || _boundVm.Messages.Count == 0) return null;

        MessageRow? best = null;
        double bestTop = double.MaxValue;

        foreach (Visual v in MessagesItemsControl.GetVisualDescendants())
        {
            if (v is Border b && b.DataContext is MessageRow row)
            {
                Point? pos = b.TranslatePoint(new Point(0, 0), ChatScrollViewer);
                if (pos is not { } p) continue;
                double bottom = p.Y + b.Bounds.Height;
                if (bottom >= 4.0 && p.Y < bestTop)
                {
                    bestTop = p.Y;
                    best = row;
                }
            }
        }

        if (best is not null) return best;

        // Fallback proportional estimate before visual realization finishes.
        double maxY = Math.Max(1.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
        double frac = Math.Clamp(ChatScrollViewer.Offset.Y / maxY, 0.0, 1.0);
        int idx = Math.Clamp((int)Math.Floor(frac * (_boundVm.Messages.Count - 1)), 0, _boundVm.Messages.Count - 1);
        return _boundVm.Messages[idx];
    }

    private ChannelScrollState CaptureScrollState()
    {
        double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
        bool atBottom = maxY <= 2.0 || ChatScrollViewer.Offset.Y >= maxY - 24.0;
        double frac = maxY > 1.0 ? Math.Clamp(ChatScrollViewer.Offset.Y / maxY, 0.0, 1.0) : 1.0;
        string anchor = atBottom ? string.Empty : (FindTopVisibleMessage()?.EventIdHex ?? string.Empty);
        return new ChannelScrollState
        {
            AtBottom = atBottom,
            Fraction = frac,
            AnchorEventId = anchor
        };
    }

    private void OnRestoreChannelScroll(string channelId, ChannelScrollState? saved)
    {
        Dispatcher.UIThread.Post(() =>
        {
            _programmaticScroll = true;
            try
            {
                ChatScrollViewer.UpdateLayout();
                double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
                if (saved is null || saved.AtBottom)
                {
                    ChatScrollViewer.Offset = new Vector(0, maxY);
                }
                else
                {
                    double targetY = Math.Clamp(saved.Fraction, 0.0, 1.0) * maxY;
                    ChatScrollViewer.Offset = new Vector(0, targetY);
                }
            }
            finally
            {
                _programmaticScroll = false;
                UpdateScrollTelemetryNow();
            }
        }, DispatcherPriority.Loaded);
    }

    private void OnScrollToBottomRequested()
    {
        Dispatcher.UIThread.Post(() =>
        {
            _programmaticScroll = true;
            try
            {
                ChatScrollViewer.UpdateLayout();
                double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
                ChatScrollViewer.Offset = new Vector(0, maxY);
                if (_boundVm is { ForzaMode: true, Messages.Count: > 0 })
                {
                    ForzaChatList.ScrollIntoView(_boundVm.Messages[^1]);
                }
            }
            finally
            {
                _programmaticScroll = false;
                UpdateScrollTelemetryNow();
            }
        }, DispatcherPriority.Loaded);
    }

    private void OnScrollToMessageRequested(string targetEventIdHex)
    {
        Dispatcher.UIThread.Post(() =>
        {
            _programmaticScroll = true;
            try
            {
                ChatScrollViewer.UpdateLayout();
                foreach (Visual v in MessagesItemsControl.GetVisualDescendants())
                {
                    if (v is Border b && b.DataContext is MessageRow row && row.EventIdHex == targetEventIdHex)
                    {
                        Point? pos = b.TranslatePoint(new Point(0, 0), ChatScrollViewer);
                        if (pos is { } p)
                        {
                            double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
                            double targetY = Math.Clamp(ChatScrollViewer.Offset.Y + p.Y - ChatScrollViewer.Viewport.Height * 0.35, 0.0, maxY);
                            ChatScrollViewer.Offset = new Vector(0, targetY);
                        }
                        break;
                    }
                }
            }
            finally
            {
                _programmaticScroll = false;
                UpdateScrollTelemetryNow();
            }
        }, DispatcherPriority.Loaded);
    }
}
