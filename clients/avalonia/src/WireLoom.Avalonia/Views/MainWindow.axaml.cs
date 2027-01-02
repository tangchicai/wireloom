using System.Runtime.InteropServices;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Input.Platform;
using Avalonia.Interactivity;
using Avalonia.Platform.Storage;
using Avalonia.Threading;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ui;
using WireLoom.Avalonia.ViewModels;

namespace WireLoom.Avalonia.Views;

public partial class MainWindow : Window
{
    private MainWindowViewModel? _boundVm;
    private readonly ChatWorkspaceView _chatView = new();
    private bool _windowStateReady;
    private bool _windowStateRestored;
    private double _normalWinWidth = 1360.0;
    private double _normalWinHeight = 880.0;
    private double? _normalWinX;
    private double? _normalWinY;
    private CancellationTokenSource? _winSaveDebounceCts;

    public MainWindow()
    {
        InitializeComponent();
        if (OperatingSystem.IsLinux())
        {
            // Pure Wayland frameless CSD (Windows/macOS keep BorderOnly native shadow/resize without titlebar)
            WindowDecorations = global::Avalonia.Controls.WindowDecorations.None;
            LinuxResizeGrips.IsVisible = true;
        }

        Opened += (_, _) =>
        {
            RestoreWindowGeometryOnce();
            UpdateDiagnostics();
            ApplyLayoutFromVm();
            ReparentChatWorkspace();
            UpdateMaximizedEdgeState();
            Dispatcher.UIThread.Post(() => _windowStateReady = true, DispatcherPriority.Background);
        };
        PropertyChanged += (_, e) =>
        {
            if (e.Property == WindowStateProperty)
            {
                UpdateMaximizedEdgeState();
                CaptureAndScheduleWindowStateSave();
            }
        };
        ScalingChanged += (_, _) => UpdateDiagnostics();
        SizeChanged += (_, _) =>
        {
            UpdateDiagnostics();
            _chatView.ScrollToBottomIfPinned();
            CaptureAndScheduleWindowStateSave();
        };
        PositionChanged += (_, _) => CaptureAndScheduleWindowStateSave();
        Activated += (_, _) => _boundVm?.SetWindowActive(true);
        Deactivated += (_, _) => _boundVm?.SetWindowActive(false);
        Closing += (_, _) =>
        {
            FlushWindowStateOnClose();
            _boundVm?.PersistCurrentScrollState();
            PersistSplitSizes();
        };
        DataContextChanged += OnWindowDataContextChanged;

        AddHandler(KeyDownEvent, OnGlobalKeyDown, RoutingStrategies.Tunnel);

        ForzaDashControl.TelemetryHeaderUpdated += u => Dispatcher.UIThread.Post(() =>
        {
            _boundVm?.ApplyForzaHeaderTelemetry(u);
        });

        PttHoldButton.AddHandler(PointerPressedEvent, (_, _) => _ = _boundVm?.SetPttPressedAsync(true), RoutingStrategies.Tunnel);
        PttHoldButton.AddHandler(PointerReleasedEvent, (_, _) => _ = _boundVm?.SetPttPressedAsync(false), RoutingStrategies.Tunnel);
        PttHoldButton.PointerCaptureLost += (_, _) => _ = _boundVm?.SetPttPressedAsync(false);

        // Attach localized right-click ContextMenu to EVERY TextBox in MainWindow
        AttachTextBoxContextMenu(SidebarFilterBox);
        AttachTextBoxContextMenu(UploadPathBox);
        AttachTextBoxContextMenu(DisplayNameBox);
        AttachTextBoxContextMenu(PromptInputBox);
        AttachTextBoxContextMenu(ForzaCarOrdinalBox);
        AttachTextBoxContextMenu(ForzaCarNameBox);
        AttachTextBoxContextMenu(ForzaDriverIdBox);
        AttachTextBoxContextMenu(ForzaDriverAliasBox);

        LeftSidebarPane.SizeChanged += (_, _) => UpdateChannelsMaxHeight();

        PromptInputBox.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter && _boundVm is not null)
            {
                e.Handled = true;
                _ = _boundVm.SubmitPromptCommand.ExecuteAsync(null);
            }
            else if (e.Key == Key.Escape && _boundVm is not null)
            {
                e.Handled = true;
                _boundVm.CancelPromptCommand.Execute(null);
            }
        };
        UploadPathBox.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter && _boundVm is not null)
            {
                e.Handled = true;
                _ = _boundVm.PutFileCommand.ExecuteAsync(null);
            }
        };
        DisplayNameBox.KeyDown += (_, e) =>
        {
            if (e.Key == Key.Enter && _boundVm is not null)
            {
                e.Handled = true;
                _ = _boundVm.SaveDisplayNameCommand.ExecuteAsync(null);
            }
        };
    }

    private void OnWindowDataContextChanged(object? sender, EventArgs e)
    {
        if (_boundVm is not null)
        {
            _boundVm.ForzaShmUpdated -= OnForzaShmUpdated;
            _boundVm.ForzaDualPkChanged -= OnForzaDualPkChanged;
            _boundVm.ForzaRightModeChanged -= OnForzaRightModeChanged;
            _boundVm.ForzaChartWindowChanged -= OnForzaChartWindowChanged;
            _boundVm.WorkspaceChanged -= OnWorkspaceChanged;
            _boundVm.LayoutStateChanged -= ApplyLayoutFromVm;
            _boundVm.LanguageChanged -= OnLanguageChanged;
            _boundVm.AccentColorChanged -= ApplyAccentBrushResource;
        }

        _boundVm = DataContext as MainWindowViewModel;
        _chatView.DataContext = _boundVm;

        if (_boundVm is not null)
        {
            _boundVm.ForzaShmUpdated += OnForzaShmUpdated;
            _boundVm.ForzaDualPkChanged += OnForzaDualPkChanged;
            _boundVm.ForzaRightModeChanged += OnForzaRightModeChanged;
            _boundVm.ForzaChartWindowChanged += OnForzaChartWindowChanged;
            _boundVm.WorkspaceChanged += OnWorkspaceChanged;
            _boundVm.LayoutStateChanged += ApplyLayoutFromVm;
            _boundVm.LanguageChanged += OnLanguageChanged;
            _boundVm.AccentColorChanged += ApplyAccentBrushResource;
            _boundVm.SetWindowActive(IsActive);
            ForzaDashControl.SetStrings(_boundVm.Str);
            GamesWorkspace.BindViewModel(_boundVm);
            ApplyAccentBrushResource(_boundVm.AccentColor);
            ApplyLayoutFromVm();
            ReparentChatWorkspace();
            if (!_windowStateRestored && _boundVm.GetSavedWindowState() is { } earlySaved)
            {
                earlySaved.Sanitize();
                _normalWinWidth = earlySaved.Width;
                _normalWinHeight = earlySaved.Height;
                _normalWinX = earlySaved.X;
                _normalWinY = earlySaved.Y;
                Width = earlySaved.Width;
                Height = earlySaved.Height;
            }
        }
    }

    private void RestoreWindowGeometryOnce()
    {
        if (_windowStateRestored) return;
        _windowStateRestored = true;
        WindowStateModel? saved = _boundVm?.GetSavedWindowState();
        if (saved is null)
        {
            _normalWinWidth = Width > 640 ? Width : 1360.0;
            _normalWinHeight = Height > 480 ? Height : 880.0;
            return;
        }

        saved.Sanitize();
        if (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS())
        {
            var areas = new List<(double X, double Y, double W, double H)>();
            if (Screens?.Primary is { } prim)
            {
                double sc = prim.Scaling > 0.1 ? prim.Scaling : 1.0;
                PixelRect wa = prim.WorkingArea;
                areas.Add((wa.X / sc, wa.Y / sc, wa.Width / sc, wa.Height / sc));
            }
            if (Screens?.All is { } allScreens)
            {
                foreach (var scr in allScreens)
                {
                    if (scr.IsPrimary) continue;
                    double sc = scr.Scaling > 0.1 ? scr.Scaling : 1.0;
                    PixelRect wa = scr.WorkingArea;
                    areas.Add((wa.X / sc, wa.Y / sc, wa.Width / sc, wa.Height / sc));
                }
            }
            var (pos, w, h) = UiStateModel.ResolveWindowBounds(saved, areas);
            _normalWinWidth = w;
            _normalWinHeight = h;
            Width = w;
            Height = h;
            if (pos is { } p)
            {
                _normalWinX = p.X;
                _normalWinY = p.Y;
                double scale = RenderScaling > 0.1 ? RenderScaling : 1.0;
                Position = new PixelPoint((int)Math.Round(p.X * scale), (int)Math.Round(p.Y * scale));
            }
        }
        else
        {
            // Pure Wayland: only restore size & maximized state (never force global X/Y coordinates).
            _normalWinWidth = saved.Width;
            _normalWinHeight = saved.Height;
            _normalWinX = null;
            _normalWinY = null;
            Width = saved.Width;
            Height = saved.Height;
        }

        if (saved.Maximized)
        {
            WindowState = WindowState.Maximized;
        }
    }

    private WindowStateModel BuildCurrentWindowState()
    {
        bool isMax = WindowState == WindowState.Maximized;
        if (!isMax && WindowState == WindowState.Normal)
        {
            if (double.IsFinite(Width) && Width >= 640.0) _normalWinWidth = Width;
            if (double.IsFinite(Height) && Height >= 480.0) _normalWinHeight = Height;
            if (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS())
            {
                double scale = RenderScaling > 0.1 ? RenderScaling : 1.0;
                _normalWinX = Position.X / scale;
                _normalWinY = Position.Y / scale;
            }
            else
            {
                _normalWinX = null;
                _normalWinY = null;
            }
        }
        return new WindowStateModel
        {
            Width = _normalWinWidth,
            Height = _normalWinHeight,
            X = (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS()) ? _normalWinX : null,
            Y = (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS()) ? _normalWinY : null,
            Maximized = isMax
        };
    }

    private void CaptureAndScheduleWindowStateSave()
    {
        if (!_windowStateReady || _boundVm is null || WindowState == WindowState.Minimized) return;
        WindowStateModel next = BuildCurrentWindowState();
        _winSaveDebounceCts?.Cancel();
        _winSaveDebounceCts?.Dispose();
        var cts = new CancellationTokenSource();
        _winSaveDebounceCts = cts;
        _ = Task.Run(async () =>
        {
            try
            {
                await Task.Delay(400, cts.Token).ConfigureAwait(false);
                Dispatcher.UIThread.Post(() =>
                {
                    if (!cts.IsCancellationRequested)
                        _boundVm?.PersistWindowState(next);
                });
            }
            catch (OperationCanceledException) { }
        });
    }

    private void FlushWindowStateOnClose()
    {
        _winSaveDebounceCts?.Cancel();
        _winSaveDebounceCts?.Dispose();
        _winSaveDebounceCts = null;
        if (_boundVm is null || WindowState == WindowState.Minimized) return;
        _boundVm.PersistWindowState(BuildCurrentWindowState());
    }

    private static void ApplyAccentBrushResource(string hex)
    {
        ThemeTokens.FromHex(hex).ApplyToApplicationResources();
    }

    private void OnTitleBarPointerPressed(object? sender, PointerPressedEventArgs e)
    {
        var props = e.GetCurrentPoint(this).Properties;
        if (props.IsLeftButtonPressed && e.Source is Border or Grid or TextBlock)
        {
            BeginMoveDrag(e);
            return;
        }
        if (props.IsRightButtonPressed && e.Source is Border or Grid or TextBlock)
        {
            e.Handled = true;
            if (OperatingSystem.IsWindows())
            {
                ShowNativeWindowsSystemMenu();
            }
            else if (OperatingSystem.IsLinux())
            {
                ShowWaylandTitlebarMenu();
            }
            // macOS intentionally omits titlebar right-click system menu per platform convention.
        }
    }

    private void ShowWaylandTitlebarMenu()
    {
        UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
        bool isMax = WindowState == WindowState.Maximized;
        var flyout = new MenuFlyout();
        var restore = new MenuItem { Header = s.WinMenuRestore, IsEnabled = isMax };
        restore.Click += (_, _) =>
        {
            WindowState = WindowState.Normal;
            MaxIconNormal.IsVisible = true;
            MaxIconRestore.IsVisible = false;
        };
        var maximize = new MenuItem { Header = s.WinMenuMaximize, IsEnabled = !isMax };
        maximize.Click += (_, _) =>
        {
            WindowState = WindowState.Maximized;
            MaxIconNormal.IsVisible = false;
            MaxIconRestore.IsVisible = true;
        };
        var minimize = new MenuItem { Header = s.WinMenuMinimize };
        minimize.Click += (_, _) => WindowState = WindowState.Minimized;
        var close = new MenuItem { Header = s.WinMenuClose };
        close.Click += (_, _) => Close();
        flyout.Items.Add(restore);
        flyout.Items.Add(maximize);
        flyout.Items.Add(minimize);
        flyout.Items.Add(new Separator());
        flyout.Items.Add(close);
        flyout.ShowAt(TitleBarBorder, showAtPointer: true);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Win32Point { public int X; public int Y; }

    [DllImport("user32.dll")]
    private static extern IntPtr GetSystemMenu(IntPtr hWnd, bool bRevert);

    [DllImport("user32.dll")]
    private static extern bool EnableMenuItem(IntPtr hMenu, uint uIDEnableItem, uint uEnable);

    [DllImport("user32.dll")]
    private static extern bool GetCursorPos(out Win32Point lpPoint);

    [DllImport("user32.dll")]
    private static extern uint TrackPopupMenu(IntPtr hMenu, uint uFlags, int x, int y, int nReserved, IntPtr hWnd, IntPtr prcRect);

    [DllImport("user32.dll")]
    private static extern bool PostMessageW(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

    private void ShowNativeWindowsSystemMenu()
    {
        if (TryGetPlatformHandle()?.Handle is not { } hwnd || hwnd == IntPtr.Zero) return;
        IntPtr hMenu = GetSystemMenu(hwnd, false);
        if (hMenu == IntPtr.Zero) return;

        const uint MF_BYCOMMAND = 0x0000;
        const uint MF_ENABLED = 0x0000;
        const uint MF_GRAYED = 0x0001;
        const uint SC_RESTORE = 0xF120;
        const uint SC_SIZE = 0xF000;
        const uint SC_MOVE = 0xF010;
        const uint SC_MAXIMIZE = 0xF030;
        const uint TPM_RETURNCMD = 0x0100;
        const uint TPM_RIGHTBUTTON = 0x0002;
        const uint WM_SYSCOMMAND = 0x0112;

        bool isMax = WindowState == WindowState.Maximized;
        EnableMenuItem(hMenu, SC_RESTORE, MF_BYCOMMAND | (isMax ? MF_ENABLED : MF_GRAYED));
        EnableMenuItem(hMenu, SC_MAXIMIZE, MF_BYCOMMAND | (isMax ? MF_GRAYED : MF_ENABLED));
        EnableMenuItem(hMenu, SC_SIZE, MF_BYCOMMAND | (isMax ? MF_GRAYED : MF_ENABLED));
        EnableMenuItem(hMenu, SC_MOVE, MF_BYCOMMAND | (isMax ? MF_GRAYED : MF_ENABLED));

        if (!GetCursorPos(out Win32Point pt)) return;
        uint cmd = TrackPopupMenu(hMenu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.X, pt.Y, 0, hwnd, IntPtr.Zero);
        if (cmd != 0)
        {
            PostMessageW(hwnd, WM_SYSCOMMAND, (IntPtr)cmd, IntPtr.Zero);
        }
    }

    private void OnTitleBarDoubleTapped(object? sender, TappedEventArgs e)
    {
        if (e.Source is Border or Grid or TextBlock)
        {
            ToggleMaximize();
        }
    }

    private void OnMinimizeClicked(object? sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;
    private void OnMaximizeRestoreClicked(object? sender, RoutedEventArgs e) => ToggleMaximize();
    private void OnCloseClicked(object? sender, RoutedEventArgs e) => Close();

    private void ToggleMaximize()
    {
        WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;
        UpdateMaximizedEdgeState();
    }

    private void UpdateMaximizedEdgeState()
    {
        bool isMax = WindowState == WindowState.Maximized;
        MaxIconNormal.IsVisible = !isMax;
        MaxIconRestore.IsVisible = isMax;
        if (OperatingSystem.IsLinux())
        {
            // Hide 4px edge resize grips when maximized so x = screen_width - 1 directly hits right-edge scrollbars (Fitts's Law).
            LinuxResizeGrips.IsVisible = !isMax;
        }
    }

    private void OnLanguageChanged()
    {
        if (_boundVm is not null)
            ForzaDashControl.SetStrings(_boundVm.Str);
    }

    private void OnWorkspaceChanged(string _)
    {
        ApplyLayoutFromVm();
        ReparentChatWorkspace();
    }

    private void ReparentChatWorkspace()
    {
        if (_boundVm is null) return;
        _chatView.PrepareForWorkspaceSwitch();
        if (_boundVm.IsForzaWorkspace)
        {
            if (!ReferenceEquals(ForzaChatHost.Content, _chatView))
            {
                DailyChatHost.Content = null;
                GamesWorkspace.ChatHost.Content = null;
                ForzaChatHost.Content = _chatView;
            }
            _chatView.RestoreAfterWorkspaceSwitch();
        }
        else if (_boundVm.IsGamesWorkspace)
        {
            if (!ReferenceEquals(GamesWorkspace.ChatHost.Content, _chatView))
            {
                DailyChatHost.Content = null;
                ForzaChatHost.Content = null;
                GamesWorkspace.ChatHost.Content = _chatView;
            }
            _chatView.RestoreAfterWorkspaceSwitch();
        }
        else
        {
            if (!ReferenceEquals(DailyChatHost.Content, _chatView))
            {
                ForzaChatHost.Content = null;
                GamesWorkspace.ChatHost.Content = null;
                DailyChatHost.Content = _chatView;
            }
            if (_boundVm.IsChatWorkspace)
            {
                _chatView.RestoreAfterWorkspaceSwitch();
            }
        }
    }

    private void ApplyLayoutFromVm()
    {
        if (_boundVm is null) return;

        var leftCol = DailyGrid.ColumnDefinitions[0];
        var leftSplitCol = DailyGrid.ColumnDefinitions[1];
        var rightSplitCol = DailyGrid.ColumnDefinitions[3];
        var rightCol = DailyGrid.ColumnDefinitions[4];
        var fCol0 = ForzaGrid.ColumnDefinitions[0];
        var fCol2 = ForzaGrid.ColumnDefinitions[2];

        bool hideLeft = _boundVm.LeftPaneCollapsed || _boundVm.IsFullRightWorkspace;
        LeftSidebarPane.IsVisible = !hideLeft;
        DailyLeftSplitter.IsVisible = !hideLeft;
        leftCol.MinWidth = hideLeft ? 0 : 150;
        leftCol.MaxWidth = hideLeft ? 0 : 380;
        leftCol.Width = hideLeft ? new GridLength(0) : new GridLength(_boundVm.LeftPaneWidth);
        leftSplitCol.Width = hideLeft ? new GridLength(0) : new GridLength(6);
        UpdateChannelsMaxHeight();

        bool hideRight = _boundVm.RightPaneCollapsed || _boundVm.IsFullRightWorkspace;
        RightInspectorPane.IsVisible = !hideRight;
        DailyRightSplitter.IsVisible = !hideRight;
        rightCol.MinWidth = hideRight ? 0 : 280;
        rightCol.MaxWidth = hideRight ? 0 : 480;
        rightCol.Width = hideRight ? new GridLength(0) : new GridLength(_boundVm.RightPaneWidth);
        rightSplitCol.Width = hideRight ? new GridLength(0) : new GridLength(6);

        double ratio = Math.Clamp(_boundVm.ForzaSplitRatio, 0.45, 0.80);
        if (_boundVm.ForzaChatMirrored)
        {
            Grid.SetColumn(ForzaChatHostBorder, 0);
            Grid.SetColumn(ForzaStageHost, 2);
            fCol0.Width = new GridLength(1.0 - ratio, GridUnitType.Star);
            fCol2.Width = new GridLength(ratio, GridUnitType.Star);
        }
        else
        {
            Grid.SetColumn(ForzaStageHost, 0);
            Grid.SetColumn(ForzaChatHostBorder, 2);
            fCol0.Width = new GridLength(ratio, GridUnitType.Star);
            fCol2.Width = new GridLength(1.0 - ratio, GridUnitType.Star);
        }
    }

    private void UpdateChannelsMaxHeight()
    {
        double avail = LeftSidebarPane.Bounds.Height;
        if (avail < 200) avail = Math.Max(400, Bounds.Height - 90);
        // Channels auto-grow up to 40% of sidebar height, leaving >= 60% for Peers
        ChannelsScrollViewer.MaxHeight = Math.Max(76.0, avail * 0.40 - 62.0);
    }

    private void PersistSplitSizes()
    {
        if (_boundVm is null) return;
        double lw = !_boundVm.LeftPaneCollapsed && LeftSidebarPane.Bounds.Width >= 150
            ? LeftSidebarPane.Bounds.Width : _boundVm.LeftPaneWidth;
        double lh = _boundVm.LeftChannelsHeight;
        double rw = !_boundVm.RightPaneCollapsed && RightInspectorPane.Bounds.Width >= 280
            ? RightInspectorPane.Bounds.Width : _boundVm.RightPaneWidth;
        double fr = _boundVm.ForzaSplitRatio;
        if (ForzaGrid.Bounds.Width > 600 && ForzaStageHost.Bounds.Width > 200)
        {
            fr = ForzaStageHost.Bounds.Width / ForzaGrid.Bounds.Width;
        }
        _boundVm.SaveLayoutFromView(lw, lh, rw, fr);
    }

    private void OnSplitterDragCompleted(object? sender, VectorEventArgs e) => PersistSplitSizes();

    private void OnDailyLeftSplitterDoubleTapped(object? sender, TappedEventArgs e)
    {
        if (_boundVm is null) return;
        _boundVm.SaveLayoutFromView(250.0, _boundVm.LeftChannelsHeight, _boundVm.RightPaneWidth, _boundVm.ForzaSplitRatio);
        ApplyLayoutFromVm();
    }

    private void OnDailyRightSplitterDoubleTapped(object? sender, TappedEventArgs e)
    {
        if (_boundVm is null) return;
        _boundVm.SaveLayoutFromView(_boundVm.LeftPaneWidth, _boundVm.LeftChannelsHeight, 330.0, _boundVm.ForzaSplitRatio);
        ApplyLayoutFromVm();
    }

    private void OnLeftChannelsSplitterDoubleTapped(object? sender, TappedEventArgs e)
    {
        if (_boundVm is null) return;
        _boundVm.SaveLayoutFromView(_boundVm.LeftPaneWidth, 150.0, _boundVm.RightPaneWidth, _boundVm.ForzaSplitRatio);
        ApplyLayoutFromVm();
    }

    private void OnForzaSplitterDoubleTapped(object? sender, TappedEventArgs e)
    {
        if (_boundVm is null) return;
        _boundVm.SaveLayoutFromView(_boundVm.LeftPaneWidth, _boundVm.LeftChannelsHeight, _boundVm.RightPaneWidth, 0.66);
        ApplyLayoutFromVm();
    }

    private void OnGlobalKeyDown(object? sender, KeyEventArgs e)
    {
        if (_boundVm is null) return;
        if (_boundVm.IsLightboxOpen)
        {
            if (e.Key == Key.Escape) { _boundVm.CloseLightboxCommand.Execute(null); e.Handled = true; return; }
            if (e.Key == Key.Left) { _boundVm.LightboxPrevCommand.Execute(null); e.Handled = true; return; }
            if (e.Key == Key.Right) { _boundVm.LightboxNextCommand.Execute(null); e.Handled = true; return; }
        }
        if (e.Key == Key.Escape)
        {
            if (_boundVm.IsPromptOpen) { _boundVm.CancelPromptCommand.Execute(null); e.Handled = true; }
            else if (_boundVm.IsDangerOpen) { _boundVm.CancelDangerCommand.Execute(null); e.Handled = true; }
            return;
        }
        if (e.Key == Key.F5)
        {
            _ = _boundVm.RefreshAllCommand.ExecuteAsync(null);
            e.Handled = true;
            return;
        }
        bool ctrl = e.KeyModifiers.HasFlag(KeyModifiers.Control) || e.KeyModifiers.HasFlag(KeyModifiers.Meta);
        if (!ctrl) return;
        if (WaylandClipboardHelper.IsWaylandSession
            && !e.KeyModifiers.HasFlag(KeyModifiers.Alt)
            && !e.KeyModifiers.HasFlag(KeyModifiers.Shift))
        {
            object? focused = FocusManager?.GetFocusedElement() ?? e.Source;
            if (e.Key == Key.C)
            {
                if (focused is TextBox tb && tb.SelectedText is { Length: > 0 } tbSel)
                {
                    _ = WaylandClipboardHelper.SetTextAsync(Clipboard, tbSel);
                    e.Handled = true;
                    return;
                }
                if (focused is SelectableTextBlock stb && stb.SelectedText is { Length: > 0 } stbSel)
                {
                    _ = WaylandClipboardHelper.SetTextAsync(Clipboard, stbSel);
                    e.Handled = true;
                    return;
                }
            }
            else if (e.Key == Key.X && focused is TextBox cutTb && !cutTb.IsReadOnly)
            {
                if (WaylandClipboardHelper.CutSelectionFromTextBox(cutTb) is { Length: > 0 } cutTxt)
                {
                    _ = WaylandClipboardHelper.SetTextAsync(Clipboard, cutTxt);
                    e.Handled = true;
                    return;
                }
            }
            else if (e.Key == Key.V
                && focused is TextBox pasteTb
                && !pasteTb.IsReadOnly
                && !string.Equals(pasteTb.Name, "ComposerBox", StringComparison.Ordinal))
            {
                e.Handled = true;
                _ = PasteWaylandIntoTextBoxAsync(pasteTb);
                return;
            }
        }
        if (e.Key == Key.D1) { _ = _boundVm.SwitchWorkspaceCommand.ExecuteAsync("chat"); e.Handled = true; }
        else if (e.Key == Key.D2) { _ = _boundVm.SwitchWorkspaceCommand.ExecuteAsync("forza"); e.Handled = true; }
        else if (e.Key == Key.D3) { _ = _boundVm.SwitchWorkspaceCommand.ExecuteAsync("files"); e.Handled = true; }
        else if (e.Key == Key.OemComma) { _ = _boundVm.SwitchWorkspaceCommand.ExecuteAsync("settings"); e.Handled = true; }
        else if (e.Key == Key.B)
        {
            if (e.KeyModifiers.HasFlag(KeyModifiers.Shift)) _boundVm.ToggleRightPaneCommand.Execute(null);
            else _boundVm.ToggleLeftPaneCommand.Execute(null);
            e.Handled = true;
        }
    }

    private async Task PasteWaylandIntoTextBoxAsync(TextBox tb)
    {
        try
        {
            string? txt = await WaylandClipboardHelper.TryGetTextAsync(Clipboard);
            if (!string.IsNullOrEmpty(txt))
                WaylandClipboardHelper.InsertTextIntoTextBox(tb, txt);
        }
        catch { }
    }

    private void OnForzaShmUpdated(string path, bool streaming)
    {
        ForzaDashControl.UpdateState(path, streaming);
        if (streaming && !ForzaDashControl.IsEffectivelyVisible)
        {
            Dispatcher.UIThread.Post(() =>
            {
                if (_boundVm is { IsForzaWorkspace: true, ForzaStreaming: true })
                    ForzaDashControl.UpdateState(_boundVm.ForzaShmPath, true);
            }, DispatcherPriority.Loaded);
        }
    }

    private void OnForzaDualPkChanged(bool dualPk) => ForzaDashControl.SetDualPkMode(dualPk);
    private void OnForzaRightModeChanged(string mode) => ForzaDashControl.SetRightPanelMode(mode);
    private void OnForzaChartWindowChanged(int minutes) => ForzaDashControl.SetChartWindowMinutes(minutes);

    private void OnCopyVersionClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null) return;
        CopyToClipboard(_boundVm.FullVersionCopyText, _boundVm.Str.TextCopied);
    }

    private void OnCopyLatestInviteClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || string.IsNullOrEmpty(_boundVm.LastInviteOutput)) return;
        CopyToClipboard(_boundVm.LastInviteOutput, _boundVm.Str.TextCopied);
    }

    private void OnCopyRouteSnippetClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || string.IsNullOrEmpty(_boundVm.RouteDiagJson)) return;
        CopyToClipboard(_boundVm.RouteDiagJson, _boundVm.Str.CodeCopied);
    }

    private void OnQuickDiagnoseRoutesClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null) return;
        _ = _boundVm.SwitchWorkspaceCommand.ExecuteAsync("settings");
        _ = _boundVm.DiagnoseRoutesCommand.ExecuteAsync(null);
    }

    private async void OnPickAnyFileClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || StorageProvider is null) return;
        try
        {
            IReadOnlyList<IStorageFile> files = await StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
            {
                Title = _boundVm.Str.PickFile,
                AllowMultiple = false
            });
            if (files.Count > 0 && files[0].TryGetLocalPath() is { Length: > 0 } localPath)
                _boundVm.UploadPathInput = localPath;
        }
        catch { }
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

    private async void OnPickAvatarClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm is null || StorageProvider is null) return;
        try
        {
            IReadOnlyList<IStorageFile> files = await StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
            {
                Title = _boundVm.Str.UploadAvatar,
                AllowMultiple = false,
                FileTypeFilter =
                [
                    new FilePickerFileType("Images")
                    {
                        Patterns = ["*.png", "*.jpg", "*.jpeg", "*.webp", "*.gif", "*.bmp", "*.jxl", "*.heic", "*.heif", "*.avif"]
                    },
                    FilePickerFileTypes.All
                ]
            });
            if (files.Count > 0 && files[0].TryGetLocalPath() is { Length: > 0 } localPath)
                await _boundVm.SetAvatarAsync(localPath);
        }
        catch { }
    }

    private void CopyToClipboard(string text, string bannerText)
    {
        _ = WaylandClipboardHelper.SetTextAsync(Clipboard, text);
        if (_boundVm is not null) _boundVm.ActionBanner = bannerText;
    }

    private void AttachTextBoxContextMenu(TextBox box)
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
                        _ = WaylandClipboardHelper.SetTextAsync(Clipboard, cutTxt);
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
                        _ = WaylandClipboardHelper.SetTextAsync(Clipboard, sel);
                }
                else box.Copy();
            };
            menu.Items.Add(copy);
            var paste = new MenuItem { Header = s.MenuPaste };
            paste.Click += async (_, _) =>
            {
                if (WaylandClipboardHelper.IsWaylandSession)
                {
                    string? txt = await WaylandClipboardHelper.TryGetTextAsync(Clipboard);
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

    // Channel Right-Click Context Menu (Load older, Refresh, Rename, Manage -> Delete disabled on default channel)
    private void OnChannelRowLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Button b && b.DataContext is ChannelRow row) b.ContextMenu = BuildChannelMenu(row);
    }

    private void OnChannelRowDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Button b && b.DataContext is ChannelRow row) b.ContextMenu = BuildChannelMenu(row);
    }

    private ContextMenu BuildChannelMenu(ChannelRow ch)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();

            var older = new MenuItem { Header = s.LoadOlderMessages };
            older.Click += async (_, _) =>
            {
                if (_boundVm is null) return;
                if (!string.Equals(_boundVm.ActiveChannel, ch.Id, StringComparison.Ordinal))
                    await _boundVm.SelectChannelCommand.ExecuteAsync(ch.Id);
                await _boundVm.LoadOlderMessagesCommand.ExecuteAsync(null);
            };
            menu.Items.Add(older);

            var refresh = new MenuItem { Header = s.Refresh };
            refresh.Click += (_, _) => _ = _boundVm?.RefreshAllCommand.ExecuteAsync(null);
            menu.Items.Add(refresh);

            var rename = new MenuItem { Header = s.RenameChannel };
            rename.Click += (_, _) =>
            {
                _boundVm?.OpenRenameChannel(ch);
                Dispatcher.UIThread.Post(() => PromptInputBox.Focus());
            };
            menu.Items.Add(rename);

            menu.Items.Add(new Separator());

            var manageSub = new MenuItem { Header = s.ChannelManageSubmenu };
            var del = new MenuItem
            {
                Header = s.DeleteChannelBtn,
                IsEnabled = !ch.IsDefault,
                Foreground = ch.IsDefault ? null : global::Avalonia.Media.Brushes.LightCoral
            };
            if (ch.IsDefault)
            {
                ToolTip.SetTip(del, s.DefaultChannelNoDeleteTip);
                ToolTip.SetShowOnDisabled(del, true);
            }
            else
            {
                del.Click += (_, _) => _boundVm?.RequestDeleteChannel(ch);
            }
            manageSub.Items.Add(del);
            menu.Items.Add(manageSub);
        };
        return menu;
    }

    private void OnLightboxBackdropPressed(object? sender, PointerPressedEventArgs e)
    {
        if (ReferenceEquals(e.Source, sender))
        {
            _boundVm?.CloseLightboxCommand.Execute(null);
        }
    }

    private async void OnLightboxSaveOriginalClicked(object? sender, RoutedEventArgs e)
    {
        if (_boundVm?.CurrentLightboxImage is not { } img || StorageProvider is null) return;
        try
        {
            IStorageFile? dest = await StorageProvider.SaveFilePickerAsync(new FilePickerSaveOptions
            {
                Title = _boundVm.Str.LightboxSaveOriginal,
                SuggestedFileName = img.Filename
            });
            if (dest?.TryGetLocalPath() is { Length: > 0 } localPath)
            {
                _boundVm.SaveCurrentLightboxCopy(localPath);
            }
        }
        catch { }
    }

    // Peer Detail & Action Popover Menu (opens on BOTH left-click AND right-click)
    private void OnPeerCardLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Border b && b.DataContext is PeerRow row) b.ContextMenu = BuildPeerMenu(row);
    }
    private void OnPeerCardDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Border b && b.DataContext is PeerRow row) b.ContextMenu = BuildPeerMenu(row);
    }
    private void OnPeerCardPointerPressed(object? sender, PointerPressedEventArgs e)
    {
        if (sender is Border b && e.GetCurrentPoint(b).Properties.IsLeftButtonPressed && b.ContextMenu is { } menu)
        {
            e.Handled = true;
            menu.Open(b);
        }
    }
    private ContextMenu BuildPeerMenu(PeerRow peer)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();

            string epsDisplay = string.IsNullOrWhiteSpace(peer.EndpointsText) ? "-" : peer.EndpointsText;
            menu.Items.Add(new MenuItem { Header = $"{peer.Name} · {peer.StateText}", IsEnabled = false });
            menu.Items.Add(new MenuItem { Header = $"{s.PeerDetailLink}: {peer.LinkKindText} ({peer.MetricsText})", IsEnabled = false });
            menu.Items.Add(new MenuItem { Header = $"{s.PeerDetailEndpoint}: {epsDisplay}", IsEnabled = false });
            menu.Items.Add(new MenuItem { Header = $"{s.PeerDetailFingerprint}: {peer.Fingerprint}", IsEnabled = false });
            menu.Items.Add(new Separator());

            if (!string.IsNullOrWhiteSpace(peer.EndpointsText))
            {
                var cpAddr = new MenuItem { Header = s.CopyPeerAddress };
                cpAddr.Click += (_, _) => CopyToClipboard(peer.EndpointsText, s.TextCopied);
                menu.Items.Add(cpAddr);
            }

            var cp = new MenuItem { Header = s.CopyPeerInfo };
            cp.Click += (_, _) => CopyToClipboard($"{peer.Name} ({peer.Fingerprint}) {peer.EndpointsText}", s.TextCopied);
            menu.Items.Add(cp);
            if (peer.CanRemove)
            {
                var watch = new MenuItem { Header = s.WatchPeerScreen };
                watch.Click += (_, _) => _ = _boundVm?.WatchPeerScreenAsync(peer);
                menu.Items.Add(watch);
                var mix = new MenuItem { Header = s.PeerVoiceMix };
                mix.Click += (_, _) => { if (_boundVm is { RightPaneCollapsed: true }) _boundVm.ToggleRightPaneCommand.Execute(null); };
                menu.Items.Add(mix);
                menu.Items.Add(new Separator());
                var rm = new MenuItem { Header = s.RemovePeer };
                rm.Click += (_, _) => _boundVm?.RequestRemovePeerCommand.Execute(peer);
                menu.Items.Add(rm);
            }
        };
        return menu;
    }

    // File Context Menu
    private void OnFileCardLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Border b && b.DataContext is FileRow row) b.ContextMenu = BuildFileMenu(row);
    }
    private void OnFileCardDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Border b && b.DataContext is FileRow row) b.ContextMenu = BuildFileMenu(row);
    }
    private ContextMenu BuildFileMenu(FileRow file)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();
            var fetch = new MenuItem { Header = s.Fetch };
            fetch.Click += (_, _) => _ = _boundVm?.FetchFileCommand.ExecuteAsync(file);
            menu.Items.Add(fetch);
            var st = new MenuItem { Header = s.InspectFileStatus };
            st.Click += (_, _) => _ = _boundVm?.InspectFileStatusCommand.ExecuteAsync(file);
            menu.Items.Add(st);
            menu.Items.Add(new Separator());
            var del = new MenuItem { Header = s.DeleteFile };
            del.Click += (_, _) => _boundVm?.RequestDeleteFileCommand.Execute(file);
            menu.Items.Add(del);
        };
        return menu;
    }

    // Adapter Context Menu
    private void OnAdapterCardLoaded(object? sender, RoutedEventArgs e)
    {
        if (sender is Border b && b.DataContext is AdapterRow row) b.ContextMenu = BuildAdapterMenu(row);
    }
    private void OnAdapterCardDataContextChanged(object? sender, EventArgs e)
    {
        if (sender is Border b && b.DataContext is AdapterRow row) b.ContextMenu = BuildAdapterMenu(row);
    }
    private ContextMenu BuildAdapterMenu(AdapterRow adapter)
    {
        var menu = new ContextMenu();
        menu.Opening += (_, _) =>
        {
            UiStrings s = _boundVm?.Str ?? UiStrings.EnUs;
            menu.Items.Clear();
            if (!adapter.IsProxy)
            {
                var bind = new MenuItem { Header = s.Bind };
                bind.Click += (_, _) => _ = _boundVm?.SelectBindAdapterCommand.ExecuteAsync(adapter.Ipv4);
                menu.Items.Add(bind);
            }
            var ovWg = new MenuItem { Header = $"{s.OverrideAdapter} {s.AdapterKindWireguard}" };
            ovWg.Click += (_, _) => _ = _boundVm?.SetAdapterOverrideAsync(adapter.RawName, AdapterKind.WireguardTun);
            menu.Items.Add(ovWg);
            var ovLan = new MenuItem { Header = $"{s.OverrideAdapter} {s.AdapterKindLan}" };
            ovLan.Click += (_, _) => _ = _boundVm?.SetAdapterOverrideAsync(adapter.RawName, AdapterKind.PhysicalLan);
            menu.Items.Add(ovLan);
            var ovProxy = new MenuItem { Header = $"{s.OverrideAdapter} {s.AdapterKindProxy}" };
            ovProxy.Click += (_, _) => _ = _boundVm?.SetAdapterOverrideAsync(adapter.RawName, AdapterKind.ProxyTun);
            menu.Items.Add(ovProxy);
            var ovBridge = new MenuItem { Header = $"{s.OverrideAdapter} {s.AdapterKindBridge}" };
            ovBridge.Click += (_, _) => _ = _boundVm?.SetAdapterOverrideAsync(adapter.RawName, AdapterKind.VirtualBridge);
            menu.Items.Add(ovBridge);
            var clr = new MenuItem { Header = s.ClearOverride };
            clr.Click += (_, _) => _ = _boundVm?.SetAdapterOverrideAsync(adapter.RawName, AdapterKind.Unspecified);
            menu.Items.Add(clr);
        };
        return menu;
    }

    private void OnResizeGripPointerPressed(object? sender, PointerPressedEventArgs e)
    {
        if (!e.GetCurrentPoint(this).Properties.IsLeftButtonPressed || WindowState == WindowState.Maximized)
        {
            return;
        }

        if (sender is Control c && c.Tag is string tag && Enum.TryParse<WindowEdge>(tag, out var edge))
        {
            BeginResizeDrag(edge, e);
            e.Handled = true;
        }
    }
}
