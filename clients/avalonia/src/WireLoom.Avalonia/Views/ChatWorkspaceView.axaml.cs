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

public partial class ChatWorkspaceView : UserControl
{
    private MainWindowViewModel? _boundVm;
    private bool _programmaticScroll;
    private long _programmaticBottomUntilMs;
    private bool _suppressScrollTracking;
    private bool _savedWorkspaceAtBottom = true;
    private double _savedWorkspaceFraction = 1.0;
    private bool _imeComposing;
    private bool _composerExpanded;

    public ChatWorkspaceView()
    {
        InitializeComponent();
        DataContextChanged += OnViewDataContextChanged;

        ComposerBox.AddHandler(KeyDownEvent, OnComposerKeyDown, RoutingStrategies.Tunnel);
        ComposerBox.AddHandler(TextInputEvent, (_, _) => _imeComposing = false, RoutingStrategies.Tunnel);
        ComposerBox.TextChanged += (_, _) => Dispatcher.UIThread.Post(UpdateComposerLayout, DispatcherPriority.Render);
        SizeChanged += (_, _) => UpdateComposerLayout();
        ChatScrollViewer.ScrollChanged += OnChatScrollChanged;

        AttachTextBoxContextMenu(ComposerBox, isComposer: true);
        AttachTextBoxContextMenu(SearchBox, isComposer: false);

        DragDrop.SetAllowDrop(this, true);
        AddHandler(DragDrop.DropEvent, OnFileDropped);
    }

    private void OnFileDropped(object? sender, DragEventArgs e)
    {
        if (_boundVm is null) return;
        try
        {
            if (e.DataTransfer.TryGetFiles() is { } items)
            {
                bool addedAny = false;
                foreach (IStorageItem item in items)
                {
                    if (item.TryGetLocalPath() is { Length: > 0 } lp && File.Exists(lp))
                    {
                        _boundVm.AddPendingAttachment(lp);
                        addedAny = true;
                    }
                }
                if (addedAny) e.Handled = true;
            }
        }
        catch { }
    }

    private TopLevel? HostTopLevel => TopLevel.GetTopLevel(this);

    private void OnViewDataContextChanged(object? sender, EventArgs e)
    {
        if (_boundVm is not null)
        {
            _boundVm.RestoreChannelScrollRequested -= OnRestoreChannelScroll;
            _boundVm.ScrollToBottomRequested -= OnScrollToBottomRequested;
            _boundVm.ScrollToMessageRequested -= OnScrollToMessageRequested;
            _boundVm.ComposerSubmitted -= OnComposerSubmitted;
            _boundVm.LanguageChanged -= OnLanguageChanged;
            _boundVm.CaptureCurrentScrollState = null;
        }

        _boundVm = DataContext as MainWindowViewModel;
        if (_boundVm is not null)
        {
            _boundVm.RestoreChannelScrollRequested += OnRestoreChannelScroll;
            _boundVm.ScrollToBottomRequested += OnScrollToBottomRequested;
            _boundVm.ScrollToMessageRequested += OnScrollToMessageRequested;
            _boundVm.ComposerSubmitted += OnComposerSubmitted;
            _boundVm.LanguageChanged += OnLanguageChanged;
            _boundVm.CaptureCurrentScrollState = CaptureScrollState;
        }
        UpdateComposerLayout();
    }

    private void OnComposerSubmitted()
    {
        if (_composerExpanded)
        {
            _composerExpanded = false;
        }
        Dispatcher.UIThread.Post(UpdateComposerLayout, DispatcherPriority.Render);
    }

    private void OnToggleComposerExpandClicked(object? sender, RoutedEventArgs e)
    {
        _composerExpanded = !_composerExpanded;
        UpdateComposerLayout();
    }

    private static int EstimateWrappedLines(string text, double width)
    {
        if (string.IsNullOrEmpty(text)) return 1;
        double usableW = Math.Max(100.0, width - 36.0);
        double unitsPerLine = Math.Max(10.0, usableW / 7.6);
        int lines = 0;
        foreach (string para in text.Split('\n'))
        {
            double units = 0.0;
            foreach (char c in para)
            {
                if (c == '\r') continue;
                units += c <= 0x7F ? 1.0 : 1.85;
            }
            lines += Math.Max(1, (int)Math.Ceiling(units / unitsPerLine));
        }
        return Math.Max(1, lines);
    }

    private void UpdateComposerLayout()
    {
        double chatContentH = Math.Max(200.0, Bounds.Height - 54.0);
        double autoMaxH = Math.Max(36.0, Math.Min(150.0, Math.Floor(chatContentH * 0.25)));
        double expandedH = Math.Max(160.0, Math.Floor(chatContentH * 0.50));
        string txt = ComposerBox.Text ?? string.Empty;
        bool isMultiLine = !string.IsNullOrEmpty(txt)
            && (txt.Contains('\n')
                || (!_composerExpanded && ComposerBox.Bounds.Height > 44.0)
                || EstimateWrappedLines(txt, ComposerBox.Bounds.Width) > 1);
        bool showExpand = isMultiLine || _composerExpanded;
        ComposerExpandBtn.IsVisible = showExpand;
        ComposerBox.Padding = new Thickness(10, 7, showExpand ? 34 : 10, 7);

        UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
        if (_composerExpanded)
        {
            ComposerBox.MinHeight = expandedH;
            ComposerBox.MaxHeight = expandedH;
            ComposerBox.Height = expandedH;
            ComposerExpandBtn.Content = "⤡";
            ToolTip.SetTip(ComposerExpandBtn, s.CollapseComposer);
        }
        else
        {
            ComposerBox.Height = double.NaN;
            ComposerBox.MinHeight = 36.0;
            ComposerBox.MaxHeight = autoMaxH;
            ComposerExpandBtn.Content = "⤢";
            ToolTip.SetTip(ComposerExpandBtn, s.ExpandComposer);
        }
    }

    public void ScrollToBottomIfPinned()
    {
        if (_boundVm is { IsAtBottom: true })
        {
            OnScrollToBottomRequested();
        }
    }

    private void OnComposerKeyDown(object? sender, KeyEventArgs e)
    {
        if (_boundVm is null) return;

        // IME preedit guard: never submit while an IME is composing or processing keys.
        if (e.Key == Key.ImeProcessed || e.Key == Key.ImeConvert || e.Key == Key.ImeModeChange)
        {
            _imeComposing = true;
            return;
        }
        if (e.Key == Key.Escape)
        {
            bool wasComposing = _imeComposing;
            _imeComposing = false;
            if (!wasComposing && _composerExpanded)
            {
                _composerExpanded = false;
                UpdateComposerLayout();
                e.Handled = true;
            }
            return;
        }

        if ((e.Key == Key.Enter || e.Key == Key.Return) && !e.KeyModifiers.HasFlag(KeyModifiers.Shift))
        {
            if (_imeComposing)
            {
                _imeComposing = false;
                return;
            }
            string currentText = ComposerBox.Text ?? string.Empty;
            if (currentText.Length > 0 || _boundVm.HasPendingAttachments || _boundVm.HasPendingImage)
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
            if (WaylandClipboardHelper.IsWaylandSession)
            {
                e.Handled = true;
                _ = TryPasteImageFromClipboardAsync(ComposerBox, fallbackToTextBox: true);
            }
            else
            {
                _ = TryPasteImageFromClipboardAsync(ComposerBox, fallbackToTextBox: false);
            }
        }
    }

    private async Task TryPasteImageFromClipboardAsync(TextBox targetBox, bool fallbackToTextBox)
    {
        if (_boundVm is null) return;
        try
        {
            if (WaylandClipboardHelper.IsWaylandSession)
            {
                string? wlImg = await WaylandClipboardHelper.TryReadWaylandImageFileAsync();
                if (!string.IsNullOrEmpty(wlImg))
                {
                    _boundVm.AddPendingAttachment(wlImg);
                    return;
                }
            }
            else if (HostTopLevel?.Clipboard is { } clipboard)
            {
                string? saved = await ReadClipboardImageFileAsync(clipboard);
                if (!string.IsNullOrEmpty(saved))
                {
                    _boundVm.AddPendingAttachment(saved);
                    return;
                }
            }
        }
        catch { }

        if (fallbackToTextBox)
        {
            if (WaylandClipboardHelper.IsWaylandSession)
            {
                string? txt = await WaylandClipboardHelper.TryGetTextAsync(HostTopLevel?.Clipboard);
                if (!string.IsNullOrEmpty(txt))
                {
                    WaylandClipboardHelper.InsertTextIntoTextBox(targetBox, txt);
                }
            }
            else
            {
                targetBox.Paste();
            }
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
                if (!string.IsNullOrEmpty(lp) && File.Exists(lp))
                {
                    return lp;
                }
            }
        }
        return null;
    }

    private async void OnPickImageClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || HostTopLevel?.StorageProvider is not { } sp) return;
        try
        {
            IReadOnlyList<IStorageFile> files = await sp.OpenFilePickerAsync(new FilePickerOpenOptions
            {
                Title = _boundVm.Str.PickFile,
                AllowMultiple = true,
                FileTypeFilter =
                [
                    FilePickerFileTypes.All,
                    new FilePickerFileType("Images")
                    {
                        Patterns = ["*.png", "*.jpg", "*.jpeg", "*.webp", "*.gif", "*.bmp", "*.jxl", "*.heic", "*.heif", "*.avif"]
                    }
                ]
            });
            foreach (IStorageFile file in files)
            {
                if (file.TryGetLocalPath() is { Length: > 0 } localPath)
                {
                    _boundVm.AddPendingAttachment(localPath);
                }
            }
        }
        catch { }
    }

    private void AttachTextBoxContextMenu(TextBox box, bool isComposer)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();

            var undo = new MenuItem { Header = s.MenuUndo, IsEnabled = box.CanUndo };
            undo.Click += (_, _) => box.Undo();
            menu.Items.Add(undo);

            var redo = new MenuItem { Header = s.MenuRedo, IsEnabled = box.CanRedo };
            redo.Click += (_, _) => box.Redo();
            menu.Items.Add(redo);

            menu.Items.Add(new Separator());

            var cut = new MenuItem { Header = s.MenuCut };
            cut.Click += (_, _) =>
            {
                if (WaylandClipboardHelper.IsWaylandSession)
                {
                    if (WaylandClipboardHelper.CutSelectionFromTextBox(box) is { Length: > 0 } cutTxt)
                        _ = WaylandClipboardHelper.SetTextAsync(HostTopLevel?.Clipboard, cutTxt);
                }
                else box.Cut();
            };
            menu.Items.Add(cut);

            var copy = new MenuItem { Header = s.MenuCopy };
            copy.Click += (_, _) =>
            {
                if (WaylandClipboardHelper.IsWaylandSession)
                {
                    if (box.SelectedText is { Length: > 0 } sel)
                        _ = WaylandClipboardHelper.SetTextAsync(HostTopLevel?.Clipboard, sel);
                }
                else box.Copy();
            };
            menu.Items.Add(copy);

            var paste = new MenuItem { Header = s.MenuPaste };
            paste.Click += async (_, _) =>
            {
                if (isComposer) _ = TryPasteImageFromClipboardAsync(box, fallbackToTextBox: true);
                else if (WaylandClipboardHelper.IsWaylandSession)
                {
                    string? txt = await WaylandClipboardHelper.TryGetTextAsync(HostTopLevel?.Clipboard);
                    if (!string.IsNullOrEmpty(txt)) WaylandClipboardHelper.InsertTextIntoTextBox(box, txt);
                }
                else box.Paste();
            };
            menu.Items.Add(paste);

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
                del.Click += (_, _) => _boundVm?.RequestDeleteMessageCommand.Execute(row);
                menu.Items.Add(del);
            }
        };
        return menu;
    }

    private static string GetSelectedTextUnder(Control root)
    {
        foreach (Visual v in root.GetVisualDescendants())
            if (v is SelectableTextBlock stb && !string.IsNullOrEmpty(stb.SelectedText))
                return stb.SelectedText;
        return string.Empty;
    }

    private void OnMessageCardLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Border card && card.DataContext is MessageRow row)
            card.ContextMenu = BuildMessageContextMenu(row, card);
    }

    private void OnMessageCardDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Border card && card.DataContext is MessageRow row)
            card.ContextMenu = BuildMessageContextMenu(row, card);
    }

    private void OnMarkdownBodyLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is StackPanel panel) RenderMarkdownForPanel(panel);
    }

    private void OnMarkdownBodyDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is StackPanel panel) RenderMarkdownForPanel(panel);
    }

    private void RenderMarkdownForPanel(StackPanel panel)
    {
        if (panel.DataContext is not MessageRow row) return;
        UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
        var key = (row.EventIdHex, row.Body, s.Locale);
        if (panel.Tag is ValueTuple<string, string, string> prev && prev.Equals(key) && panel.Children.Count > 0)
            return;
        panel.Tag = key;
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
            if (v is StackPanel sp && sp.Name == "MarkdownBodyHost")
                RenderMarkdownForPanel(sp);
        UpdateScrollTelemetryNow();
        UpdateComposerLayout();
    }

    private void CopyToClipboard(string text, string bannerText)
    {
        _ = WaylandClipboardHelper.SetTextAsync(HostTopLevel?.Clipboard, text);
        if (_boundVm is not null) _boundVm.ActionBanner = bannerText;
    }

    public void PrepareForWorkspaceSwitch()
    {
        if (!_suppressScrollTracking && ChatScrollViewer.Viewport.Height > 2.0)
        {
            double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
            bool atBot = (_boundVm?.IsAtBottom ?? true) || maxY <= 2.0 || ChatScrollViewer.Offset.Y >= maxY - 24.0;
            _savedWorkspaceAtBottom = atBot;
            _savedWorkspaceFraction = (atBot || maxY <= 1.0)
                ? 1.0
                : Math.Clamp(ChatScrollViewer.Offset.Y / maxY, 0.0, 1.0);
        }
        _suppressScrollTracking = true;
    }

    public void RestoreAfterWorkspaceSwitch()
    {
        bool targetBottom = _savedWorkspaceAtBottom;
        double targetFrac = _savedWorkspaceFraction;
        Dispatcher.UIThread.Post(() =>
        {
            _programmaticScroll = true;
            try
            {
                ChatScrollViewer.UpdateLayout();
                double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
                ChatScrollViewer.Offset = targetBottom
                    ? new Vector(0, maxY)
                    : new Vector(0, Math.Clamp(targetFrac, 0.0, 1.0) * maxY);
            }
            finally
            {
                _programmaticScroll = false;
                _suppressScrollTracking = false;
                UpdateScrollTelemetryNow();
            }
        }, DispatcherPriority.Render);
    }

    private void OnChatScrollChanged(object? sender, ScrollChangedEventArgs e)
    {
        if (_programmaticScroll || _suppressScrollTracking || !IsVisible || ChatScrollViewer.Viewport.Height <= 2.0) return;
        double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
        if (Environment.TickCount64 < _programmaticBottomUntilMs)
        {
            if (maxY > 2.0 && ChatScrollViewer.Offset.Y < maxY - 24.0)
            {
                _programmaticScroll = true;
                try { ChatScrollViewer.Offset = new Vector(ChatScrollViewer.Offset.X, maxY); }
                finally { _programmaticScroll = false; }
            }
            else
            {
                _programmaticBottomUntilMs = 0;
            }
            return;
        }
        if (_boundVm is { IsAtBottom: true }
            && (Math.Abs(e.ViewportDelta.Y) > 0.5 || Math.Abs(e.ExtentDelta.Y) > 0.5))
        {
            if (Math.Abs(ChatScrollViewer.Offset.Y - maxY) > 1.5)
            {
                _programmaticScroll = true;
                try { ChatScrollViewer.Offset = new Vector(ChatScrollViewer.Offset.X, maxY); }
                finally { _programmaticScroll = false; }
                return;
            }
        }
        UpdateScrollTelemetryNow();
        if (_boundVm is { HasMoreMessages: true, IsLoadingOlderMessages: false }
            && ChatScrollViewer.Extent.Height > ChatScrollViewer.Viewport.Height + 60.0
            && ChatScrollViewer.Offset.Y <= 40.0)
        {
            _ = _boundVm.LoadOlderMessagesCommand.ExecuteAsync(null);
        }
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
                if (p.Y + b.Bounds.Height >= 4.0 && p.Y < bestTop)
                {
                    bestTop = p.Y;
                    best = row;
                }
            }
        }
        if (best is not null) return best;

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
        return new ChannelScrollState { AtBottom = atBottom, Fraction = frac, AnchorEventId = anchor };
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
                ChatScrollViewer.Offset = (saved is null || saved.AtBottom)
                    ? new Vector(0, maxY)
                    : new Vector(0, Math.Clamp(saved.Fraction, 0.0, 1.0) * maxY);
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
        _programmaticBottomUntilMs = Environment.TickCount64 + 280;
        SnapToBottomImmediate();
        Dispatcher.UIThread.Post(SnapToBottomImmediate, DispatcherPriority.Render);
    }

    private void SnapToBottomImmediate()
    {
        _programmaticScroll = true;
        try
        {
            ChatScrollViewer.UpdateLayout();
            double maxY = Math.Max(0.0, ChatScrollViewer.Extent.Height - ChatScrollViewer.Viewport.Height);
            ChatScrollViewer.Offset = new Vector(0, maxY);
        }
        finally
        {
            _programmaticScroll = false;
        }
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
