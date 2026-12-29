using Avalonia;
using Avalonia.Controls;
using Avalonia.Interactivity;
using Avalonia.Layout;
using Avalonia.Media;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ui;
using WireLoom.Avalonia.ViewModels;

namespace WireLoom.Avalonia.Views;

public partial class GamesWorkspaceView : UserControl
{
    private MainWindowViewModel? _vm;
    private GameStateSnapshot? _state;
    private int _activeTab;
    private bool _panelOpen = true;
    private bool _chatOpen = true;
    private bool _narrow;

    public ContentControl ChatHost => GamesChatHostControl;

    public GamesWorkspaceView()
    {
        InitializeComponent();
        BoardControl.MoveRequested += OnBoardMoveRequested;
        SizeChanged += (_, _) => UpdateResponsiveLayout();
    }

    public void BindViewModel(MainWindowViewModel? vm)
    {
        if (_vm is not null)
        {
            _vm.GameStateUpdated -= OnGameStateUpdated;
            _vm.LanguageChanged -= RefreshUi;
            _vm.AccentColorChanged -= OnAccentChanged;
        }
        _vm = vm;
        if (_vm is not null)
        {
            _vm.GameStateUpdated += OnGameStateUpdated;
            _vm.LanguageChanged += RefreshUi;
            _vm.AccentColorChanged += OnAccentChanged;
            _state = _vm.GameState;
        }
        RefreshUi();
    }

    private void OnAccentChanged(string _) => RefreshUi();

    private void OnGameStateUpdated(GameStateSnapshot snap)
    {
        _state = snap;
        RefreshUi();
    }

    private void SendAction(string action, string gameId = "", int fromSq = 0, int toSq = 0, int intArg = 0, bool boolArg = false, string textArg = "")
    {
        if (_vm is null) return;
        _ = _vm.SendGameActionAsync(new GameActionRequest
        {
            Action = action,
            GameId = gameId,
            ChannelId = _vm.ActiveChannel,
            FromSq = fromSq,
            ToSq = toSq,
            IntArg = intArg,
            BoolArg = boolArg,
            TextArg = textArg
        });
    }

    private void OnBoardMoveRequested(int fromSq, int toSq) => SendAction("make_move", fromSq: fromSq, toSq: toSq);

    private void OnSelectXiangqi(object? s, RoutedEventArgs e) => SendAction("select_game", gameId: "xiangqi");
    private void OnSelectGomoku(object? s, RoutedEventArgs e) => SendAction("select_game", gameId: "gomoku");
    private void OnModeAi(object? s, RoutedEventArgs e) => SendAction("set_mode", intArg: 0);
    private void OnModeLocal(object? s, RoutedEventArgs e) => SendAction("set_mode", intArg: 1);
    private void OnModeOnline(object? s, RoutedEventArgs e) => SendAction("set_mode", intArg: 2);
    private void OnVar0(object? s, RoutedEventArgs e) => SendAction("set_variant", intArg: 0);
    private void OnVar1(object? s, RoutedEventArgs e) => SendAction("set_variant", intArg: 1);
    private void OnVar2(object? s, RoutedEventArgs e) => SendAction("set_variant", intArg: 2);
    private void OnToggleSide(object? s, RoutedEventArgs e)
    {
        int cur = _state?.HumanSide ?? 1;
        SendAction("set_human_side", intArg: cur >= 0 ? -1 : 1);
    }
    private void OnLevelDown(object? s, RoutedEventArgs e) => SendAction("set_ai_level", intArg: Math.Max(1, (_state?.AiLevel ?? 5) - 1));
    private void OnLevelUp(object? s, RoutedEventArgs e) => SendAction("set_ai_level", intArg: Math.Min(10, (_state?.AiLevel ?? 5) + 1));
    private void OnToggleAutoAssist(object? s, RoutedEventArgs e) => SendAction("set_auto_assist", boolArg: !(_state?.AutoAssist ?? false));
    private void OnNewGame(object? s, RoutedEventArgs e) => SendAction("new_game");
    private void OnFlip(object? s, RoutedEventArgs e) => SendAction("flip_board");
    private void OnUndo(object? s, RoutedEventArgs e) => SendAction("undo");
    private void OnHint(object? s, RoutedEventArgs e) => SendAction("request_hint");
    private void OnPlayBest(object? s, RoutedEventArgs e) => SendAction("play_best_move");
    private void OnSave(object? s, RoutedEventArgs e) => SendAction("save_game");
    private void OnDraw(object? s, RoutedEventArgs e) => SendAction("offer_draw");
    private void OnResign(object? s, RoutedEventArgs e) => SendAction("resign");
    private void OnBackLive(object? s, RoutedEventArgs e) => SendAction("set_review_cursor", intArg: -1);
    private void OnToggleReview(object? s, RoutedEventArgs e) => SendAction((_state?.ReviewRunning ?? false) ? "cancel_review" : "start_review");
    private void OnCreateRoom(object? s, RoutedEventArgs e) => SendAction("create_online_room", intArg: _state?.HumanSide ?? 1);
    private void OnPostToChat(object? s, RoutedEventArgs e) => SendAction("send_summary_to_chat");
    private void OnLeaveRoom(object? s, RoutedEventArgs e) => SendAction("leave_online_room", textArg: _state?.ActiveRoomId ?? "");
    private void OnAcceptOffer(object? s, RoutedEventArgs e)
    {
        if ((_state?.PendingUndoFrom ?? 0) != 0) SendAction("respond_undo", boolArg: true);
        else if ((_state?.PendingDrawFrom ?? 0) != 0) SendAction("respond_draw", boolArg: true);
    }
    private void OnDeclineOffer(object? s, RoutedEventArgs e)
    {
        if ((_state?.PendingUndoFrom ?? 0) != 0) SendAction("respond_undo", boolArg: false);
        else if ((_state?.PendingDrawFrom ?? 0) != 0) SendAction("respond_draw", boolArg: false);
    }

    private void OnTabAssist(object? s, RoutedEventArgs e) { _activeTab = 0; UpdateTabVisibility(); }
    private void OnTabMoves(object? s, RoutedEventArgs e) { _activeTab = 1; UpdateTabVisibility(); }
    private void OnTabReview(object? s, RoutedEventArgs e) { _activeTab = 2; UpdateTabVisibility(); }
    private void OnTabSaves(object? s, RoutedEventArgs e) { _activeTab = 3; UpdateTabVisibility(); }

    private void OnTogglePanel(object? s, RoutedEventArgs e)
    {
        _panelOpen = !_panelOpen;
        if (_narrow && _panelOpen) _chatOpen = false;
        UpdateResponsiveLayout();
    }

    private void OnToggleChat(object? s, RoutedEventArgs e)
    {
        _chatOpen = !_chatOpen;
        if (_narrow && _chatOpen) _panelOpen = false;
        UpdateResponsiveLayout();
    }

    private void UpdateResponsiveLayout()
    {
        _narrow = Bounds.Width > 10 && Bounds.Width < 1120;
        bool showChat = _chatOpen;
        bool showPanel = _panelOpen && (!_narrow || !_chatOpen);
        SidePanelBorder.IsVisible = showPanel;
        GamesChatBorder.IsVisible = showChat;
        GamesChatBorder.Width = _narrow ? 284 : 330;
        StyleToggleButtons();
    }

    private void StyleToggleButtons()
    {
        ThemeTokens tok = _vm?.Theme ?? ThemeTokens.FromHex(ThemeTokens.DefaultGraphiteHex);
        ApplyChipStyle(BtnTogglePanel, SidePanelBorder.IsVisible, tok);
        ApplyChipStyle(BtnToggleChat, GamesChatBorder.IsVisible, tok);
    }

    private static void ApplyChipStyle(Button btn, bool active, ThemeTokens tok)
    {
        btn.Background = SolidColorBrush.Parse(active ? tok.AccentPrimary : tok.BgL3);
        btn.Foreground = SolidColorBrush.Parse(active ? tok.AccentFg : tok.TextSecondary);
        btn.BorderThickness = new Thickness(0);
    }

    private void UpdateTabVisibility()
    {
        TabAssistPane.IsVisible = _activeTab == 0;
        TabMovesPane.IsVisible = _activeTab == 1;
        TabReviewPane.IsVisible = _activeTab == 2;
        TabSavesPane.IsVisible = _activeTab == 3;
        ThemeTokens tok = _vm?.Theme ?? ThemeTokens.FromHex(ThemeTokens.DefaultGraphiteHex);
        ApplyChipStyle(TabAssistBtn, _activeTab == 0, tok);
        ApplyChipStyle(TabMovesBtn, _activeTab == 1, tok);
        ApplyChipStyle(TabReviewBtn, _activeTab == 2, tok);
        ApplyChipStyle(TabSavesBtn, _activeTab == 3, tok);
    }

    public void RefreshUi()
    {
        UiStrings tr = _vm?.Str ?? UiStrings.EnUs;
        ThemeTokens tok = _vm?.Theme ?? ThemeTokens.FromHex(ThemeTokens.DefaultGraphiteHex);
        Color accentCol = Color.Parse(tok.AccentPrimary);
        GameStateSnapshot st = _state ?? new GameStateSnapshot
        {
            ActiveGame = "xiangqi",
            AiLevel = 5,
            HumanSide = 1,
            SideToMove = 1,
            AssistAllowed = true,
            FirstWinRate = 0.5,
            ReviewCursor = -1
        };

        bool isGomoku = string.Equals(st.ActiveGame, "gomoku", StringComparison.OrdinalIgnoreCase);

        // Localized Labels
        BtnXiangqi.Content = tr.GameXiangqi;
        BtnGomoku.Content = tr.GameGomoku;
        BtnModeAi.Content = tr.GameModeAi;
        BtnModeLocal.Content = tr.GameModeLocal;
        BtnModeOnline.Content = tr.GameModeOnline;
        BtnVar0.Content = isGomoku ? tr.GmFreestyle : tr.XqNormal;
        BtnVar1.Content = isGomoku ? tr.GmRenju : tr.XqSemiBlind;
        BtnVar2.Content = tr.XqFullBlind;
        BtnVar2.IsVisible = !isGomoku;
        BtnSide.Content = isGomoku
            ? (st.HumanSide >= 0 ? tr.GameSideBlack : tr.GameSideWhite)
            : (st.HumanSide >= 0 ? tr.GameSideRed : tr.GameSideBlack);
        TxtLevel.Text = $"Lv.{(st.AiLevel > 0 ? st.AiLevel : 5)}";
        BtnAutoAssist.Content = tr.GameAutoAssist;
        BtnAutoAssist.IsEnabled = st.AssistAllowed;
        BtnTogglePanel.Content = tr.GameTogglePanel;
        BtnToggleChat.Content = tr.GameToggleChat;

        BtnCreateRoom.Content = tr.GameOnlineInvite;
        BtnPostToChat.Content = tr.GameSendToChat;
        BtnLeaveRoom.Content = tr.GameOnlineLeave;
        BtnAcceptOffer.Content = tr.ConfirmAction;
        BtnDeclineOffer.Content = tr.Cancel;

        BtnNewGame.Content = tr.GameNew;
        BtnFlip.Content = tr.GameFlip;
        BtnUndo.Content = tr.GameUndo;
        BtnHint.Content = tr.GameHint;
        BtnHint.IsEnabled = st.AssistAllowed;
        BtnSave.Content = tr.GameSave;
        BtnDraw.Content = tr.GameDraw;
        BtnResign.Content = tr.GameResign;

        TabAssistBtn.Content = tr.GameTabAssist;
        TabMovesBtn.Content = tr.GameTabMoves;
        TabReviewBtn.Content = tr.GameTabReview;
        TabSavesBtn.Content = tr.GameTabSaves;
        TxtAntiCheat.Text = tr.GameAntiCheat;
        BtnAssistHint.Content = tr.GameHint;
        BtnPlayBest.Content = tr.GamePlayBest;
        BtnBackLive.Content = tr.GameLiveBoard;
        BtnStartReview.Content = st.ReviewRunning ? tr.GameCancelReview : tr.GameStartReview;
        BtnSaveNow.Content = tr.GameSave;

        // Chip styles (Pure Neutral Obsidian + Accent)
        ApplyChipStyle(BtnXiangqi, !isGomoku, tok);
        ApplyChipStyle(BtnGomoku, isGomoku, tok);
        ApplyChipStyle(BtnModeAi, st.PlayMode == 0, tok);
        ApplyChipStyle(BtnModeLocal, st.PlayMode == 1, tok);
        ApplyChipStyle(BtnModeOnline, st.PlayMode == 2, tok);
        ApplyChipStyle(BtnVar0, st.Variant == 0, tok);
        ApplyChipStyle(BtnVar1, st.Variant == 1, tok);
        ApplyChipStyle(BtnVar2, st.Variant == 2, tok);
        ApplyChipStyle(BtnSide, false, tok);
        ApplyChipStyle(BtnAutoAssist, st.AutoAssist && st.AssistAllowed, tok);
        ApplyChipStyle(BtnHint, st.AssistAllowed, tok);
        ApplyChipStyle(BtnAssistHint, true, tok);
        ApplyChipStyle(BtnCreateRoom, true, tok);
        ApplyChipStyle(BtnStartReview, true, tok);
        ApplyChipStyle(BtnSaveNow, true, tok);
        ApplyChipStyle(BtnBackLive, true, tok);
        ApplyChipStyle(BtnAcceptOffer, true, tok);

        // Status pill
        string statusText = st.IsOver
            ? $"⚑ {st.Reason}"
            : st.Thinking
                ? $"⏳ {tr.GameThinking}"
                : st.InCheck
                    ? $"⚡ {tr.GameInCheck}"
                    : isGomoku
                        ? (st.SideToMove >= 0 ? $"● {tr.GameSideBlack}" : $"○ {tr.GameSideWhite}")
                        : (st.SideToMove >= 0 ? tr.GameSideRed : tr.GameSideBlack);
        TxtStatus.Text = statusText;
        TxtStatus.Foreground = SolidColorBrush.Parse((st.IsOver || st.InCheck) ? "#F59E0B" : tok.TextPrimary);

        // Online bar & rooms
        OnlineBar.IsVisible = st.PlayMode == 2 || st.ChannelRooms.Count > 0;
        BtnLeaveRoom.IsVisible = !string.IsNullOrEmpty(st.ActiveRoomId);
        RoomsStrip.Children.Clear();
        foreach (GameRoomSummaryProto rm in st.ChannelRooms)
        {
            var pill = new Border
            {
                Background = SolidColorBrush.Parse(tok.BgL3),
                CornerRadius = new CornerRadius(6),
                Padding = new Thickness(7, 3)
            };
            var row = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 5, VerticalAlignment = VerticalAlignment.Center };
            string gLabel = rm.GameId == "gomoku" ? tr.GameGomoku : tr.GameXiangqi;
            row.Children.Add(new TextBlock
            {
                Text = $"{gLabel} {(string.IsNullOrEmpty(rm.FirstPlayerName) ? "?" : rm.FirstPlayerName)} vs {(string.IsNullOrEmpty(rm.SecondPlayerName) ? "?" : rm.SecondPlayerName)}",
                FontSize = 10.5,
                Foreground = SolidColorBrush.Parse(tok.TextPrimary),
                VerticalAlignment = VerticalAlignment.Center
            });
            string rid = rm.RoomId;
            var joinBtn = new Button { Content = tr.GameOnlineJoin, FontSize = 10, Padding = new Thickness(6, 2) };
            joinBtn.Click += (_, _) => SendAction("join_online_room", intArg: 1, textArg: rid);
            var watchBtn = new Button { Content = tr.GameOnlineWatch, FontSize = 10, Padding = new Thickness(6, 2) };
            watchBtn.Click += (_, _) => SendAction("join_online_room", intArg: 0, textArg: rid);
            row.Children.Add(joinBtn);
            row.Children.Add(watchBtn);
            pill.Child = row;
            RoomsStrip.Children.Add(pill);
        }

        // Pending Undo/Draw banner
        bool hasOffer = st.PendingUndoFrom != 0 || st.PendingDrawFrom != 0;
        PendingOfferBar.IsVisible = hasOffer;
        if (hasOffer)
        {
            int fromSide = st.PendingUndoFrom != 0 ? st.PendingUndoFrom : st.PendingDrawFrom;
            string who = fromSide > 0
                ? (string.IsNullOrEmpty(st.FirstPlayerName) ? "P1" : st.FirstPlayerName)
                : (string.IsNullOrEmpty(st.SecondPlayerName) ? "P2" : st.SecondPlayerName);
            TxtPendingOffer.Text = st.PendingUndoFrom != 0 ? $"{who} · {tr.GameUndo}?" : $"{who} · {tr.GameDraw}?";
        }

        // Opponent / Self info strips
        string p1 = string.IsNullOrEmpty(st.FirstPlayerName) ? (isGomoku ? tr.GameSideBlack : tr.GameSideRed) : st.FirstPlayerName;
        string p2 = string.IsNullOrEmpty(st.SecondPlayerName) ? (isGomoku ? tr.GameSideWhite : tr.GameSideBlack) : st.SecondPlayerName;
        TxtOpponentInfo.Text = isGomoku
            ? $"○ {p2} ({st.GomokuWhiteCount})"
            : $"{p2} · {st.XiangqiBlackRevealed} / {st.XiangqiBlackHidden}";
        TxtSelfInfo.Text = isGomoku
            ? $"● {p1} ({st.GomokuBlackCount})"
            : $"{p1} · {st.XiangqiRedRevealed} / {st.XiangqiRedHidden}";
        TxtNotice.Text = st.Notice ?? string.Empty;

        // Vector Board
        BoardControl.UpdateState(st, accentCol);

        // Tab 0: AI Assist
        AntiCheatBanner.IsVisible = !st.AssistAllowed;
        AssistBody.IsVisible = st.AssistAllowed;
        if (st.AssistAllowed)
        {
            double wrPct = Math.Round(Math.Clamp(st.FirstWinRate, 0.0, 1.0) * 100.0);
            TxtWinRate.Text = $"{(isGomoku ? tr.GameSideBlack : tr.GameSideRed)} {wrPct:0}%  {st.AdvantageText}";
            WinRateBar.Value = wrPct;
            TxtEvalStats.Text = st.EvalElapsedMs > 0 || st.EvalSamples > 0
                ? $"d={st.EvalDepth:F1} · worlds={st.EvalSamples} · nodes={st.EvalNodes} · {st.EvalElapsedMs}ms"
                : string.Empty;

            CandidatesList.Children.Clear();
            for (int i = 0; i < st.Candidates.Count; i++)
            {
                GameCandidateProto c = st.Candidates[i];
                int cFrom = c.FromSq, cTo = c.ToSq;
                var btn = new Button
                {
                    Content = $"#{i + 1} {c.Label}  ({Math.Round(c.WinRate * 100.0):0}%)",
                    FontSize = 11,
                    Padding = new Thickness(8, 4),
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Left
                };
                btn.Click += (_, _) => SendAction("make_move", fromSq: cFrom, toSq: cTo);
                CandidatesList.Children.Add(btn);
            }

            if (st.PrincipalVariation.Count > 0)
            {
                TxtPvHeader.Text = tr.GamePvLabel;
                TxtPvHeader.IsVisible = true;
                TxtPvBody.Text = string.Join(" → ", st.PrincipalVariation.Select(p => p.Label));
                TxtPvBody.IsVisible = true;
            }
            else
            {
                TxtPvHeader.IsVisible = false;
                TxtPvBody.IsVisible = false;
            }
        }

        // Tab 1: Moves
        BtnBackLive.IsVisible = st.ReviewCursor >= 0;
        MovesList.Children.Clear();
        if (isGomoku)
        {
            if (st.GomokuMoves.Count == 0)
            {
                MovesList.Children.Add(new TextBlock { Text = tr.GameNoMoves, FontSize = 11, Foreground = SolidColorBrush.Parse(tok.TextMuted) });
            }
            for (int i = 0; i < st.GomokuMoves.Count; i++)
            {
                var mv = st.GomokuMoves[i];
                int ply = i + 1;
                var btn = new Button
                {
                    Content = $"{ply}. {(mv.Side > 0 ? "●" : "○")} {mv.Coord}",
                    FontSize = 11,
                    Padding = new Thickness(8, 3),
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Left
                };
                btn.Click += (_, _) => SendAction("set_review_cursor", intArg: ply);
                MovesList.Children.Add(btn);
            }
        }
        else
        {
            if (st.XiangqiMoves.Count == 0)
            {
                MovesList.Children.Add(new TextBlock { Text = tr.GameNoMoves, FontSize = 11, Foreground = SolidColorBrush.Parse(tok.TextMuted) });
            }
            for (int i = 0; i < st.XiangqiMoves.Count; i++)
            {
                var mv = st.XiangqiMoves[i];
                int ply = i + 1;
                var btn = new Button
                {
                    Content = $"{ply}. {(mv.Side > 0 ? "红" : "黑")} {mv.ChineseNotation}",
                    FontSize = 11,
                    Padding = new Thickness(8, 3),
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Left
                };
                btn.Click += (_, _) => SendAction("set_review_cursor", intArg: ply);
                MovesList.Children.Add(btn);
            }
        }

        // Tab 2: Review
        var curve = st.ReviewSummary is { FirstWinRateCurve.Count: >= 2 }
            ? (IReadOnlyList<double>)st.ReviewSummary.FirstWinRateCurve
            : st.WinRateHistory;
        SparkControl.UpdateCurve(curve, accentCol);
        if (st.ReviewRunning)
        {
            TxtReviewSummary.Text = $"{st.ReviewDonePlies} / {st.ReviewTotalPlies}";
        }
        else if (st.ReviewSummary is { TotalPlies: > 0 } rs)
        {
            TxtReviewSummary.Text = $"Acc {rs.AccuracyPercent}% · Good {rs.GoodCount} · OK {rs.OkCount} · Inacc {rs.InaccuracyCount} · Blunder {rs.BlunderCount}";
        }
        else
        {
            TxtReviewSummary.Text = string.Empty;
        }

        ReviewPliesList.Children.Clear();
        if (st.ReviewSummary is not null)
        {
            string[] grades = tr.Locale == UiLocale.ZhHans ? ["好手", "稳健", "缓手", "失误"] : ["Good", "OK", "Inacc", "Blunder"];
            foreach (GameMoveGradeProto p in st.ReviewSummary.Plies)
            {
                int ply = p.PlyIndex;
                string gText = p.Grade >= 0 && p.Grade < grades.Length ? grades[p.Grade] : "";
                var btn = new Button
                {
                    Content = $"{ply}. {p.MoveLabel} [{gText}]",
                    FontSize = 11,
                    Padding = new Thickness(8, 3),
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Left
                };
                btn.Click += (_, _) => SendAction("set_review_cursor", intArg: ply);
                ReviewPliesList.Children.Add(btn);
            }
        }

        // Tab 3: Saves
        SavesList.Children.Clear();
        if (st.Saves.Count == 0)
        {
            SavesList.Children.Add(new TextBlock { Text = tr.GameNoSaves, FontSize = 11, Foreground = SolidColorBrush.Parse(tok.TextMuted) });
        }
        foreach (GameSaveSummary sv in st.Saves)
        {
            string saveId = sv.Id;
            var grid = new Grid { ColumnDefinitions = ColumnDefinitions.Parse("*,Auto,Auto"), ColumnSpacing = 4 };
            grid.Children.Add(new TextBlock
            {
                Text = sv.Title,
                FontSize = 11,
                Foreground = SolidColorBrush.Parse(tok.TextPrimary),
                VerticalAlignment = VerticalAlignment.Center,
                TextTrimming = TextTrimming.CharacterEllipsis
            });
            var loadBtn = new Button { Content = tr.GameLoad, FontSize = 10.5, Padding = new Thickness(7, 2) };
            loadBtn.Click += (_, _) => SendAction("load_save", textArg: saveId);
            Grid.SetColumn(loadBtn, 1);
            var delBtn = new Button { Content = tr.Delete, FontSize = 10.5, Padding = new Thickness(7, 2), Foreground = SolidColorBrush.Parse("#FCA5A5") };
            delBtn.Click += (_, _) => SendAction("delete_save", textArg: saveId);
            Grid.SetColumn(delBtn, 2);
            grid.Children.Add(loadBtn);
            grid.Children.Add(delBtn);
            SavesList.Children.Add(grid);
        }

        UpdateTabVisibility();
        UpdateResponsiveLayout();
    }
}
