using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Media;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ui;

namespace WireLoom.Avalonia.Views;

/// <summary>
/// Pure read-only vector renderer for Yijie Xiangqi (9x10) and Gomoku (15x15).
/// Zero game rules or AI live here — renders strictly from Rust Core `GameStateSnapshot`.
/// </summary>
public sealed class GamesBoardControl : Control
{
    private GameStateSnapshot? _state;
    private int _selectedSq = -1;
    private Color _accentColor = Color.Parse(ThemeTokens.DefaultGraphiteHex);

    public event Action<int, int>? MoveRequested;

    public void UpdateState(GameStateSnapshot? state, Color accentColor)
    {
        _state = state;
        _accentColor = accentColor;
        _selectedSq = -1;
        InvalidateVisual();
    }

    public void UpdateAccent(Color accentColor)
    {
        _accentColor = accentColor;
        InvalidateVisual();
    }

    protected override void OnPointerPressed(PointerPressedEventArgs e)
    {
        base.OnPointerPressed(e);
        if (_state is null || _state.IsOver || _state.Thinking) return;
        if (!e.GetCurrentPoint(this).Properties.IsLeftButtonPressed) return;

        Point pt = e.GetPosition(this);
        bool flipped = _state.Flipped;
        bool isGomoku = string.Equals(_state.ActiveGame, "gomoku", StringComparison.OrdinalIgnoreCase);

        if (isGomoku)
        {
            double side = Math.Max(80.0, Math.Min(Bounds.Width, Bounds.Height));
            double ox = (Bounds.Width - side) * 0.5;
            double oy = (Bounds.Height - side) * 0.5;
            double pad = side * 0.055;
            double cell = (side - pad * 2.0) / 14.0;
            int col = (int)Math.Round((pt.X - (ox + pad)) / cell);
            int row = (int)Math.Round((pt.Y - (oy + pad)) / cell);
            if (col >= 0 && col < 15 && row >= 0 && row < 15)
            {
                int c = flipped ? 14 - col : col;
                int r = flipped ? 14 - row : row;
                int idx = r * 15 + c;
                if (idx >= 0 && idx < _state.GomokuBoard.Count && _state.GomokuBoard[idx] == 0)
                {
                    MoveRequested?.Invoke(idx, idx);
                }
            }
            return;
        }

        double xcell = Math.Max(16.0, Math.Min(Bounds.Width / 9.4, Bounds.Height / 10.4));
        double bw = xcell * 8.0;
        double bh = xcell * 9.0;
        double xox = (Bounds.Width - bw) * 0.5;
        double xoy = (Bounds.Height - bh) * 0.5;
        int col2 = (int)Math.Round((pt.X - xox) / xcell);
        int row2 = (int)Math.Round((pt.Y - xoy) / xcell);
        if (col2 < 0 || col2 >= 9 || row2 < 0 || row2 >= 10) return;

        int c2 = flipped ? 8 - col2 : col2;
        int r2 = flipped ? 9 - row2 : row2;
        int sq = r2 * 9 + c2;
        int pc = (sq >= 0 && sq < _state.XiangqiBoard.Count) ? _state.XiangqiBoard[sq] : 0;
        int turn = _state.SideToMove == 0 ? 1 : _state.SideToMove;
        bool ownPiece = pc != 0 && ((pc > 0 && turn > 0) || (pc < 0 && turn < 0));

        if (_selectedSq >= 0)
        {
            if (_selectedSq == sq)
            {
                _selectedSq = -1;
            }
            else if (ownPiece)
            {
                _selectedSq = sq;
            }
            else
            {
                int from = _selectedSq;
                _selectedSq = -1;
                MoveRequested?.Invoke(from, sq);
            }
        }
        else if (ownPiece)
        {
            _selectedSq = sq;
        }

        InvalidateVisual();
    }

    public override void Render(DrawingContext ctx)
    {
        base.Render(ctx);
        if (Bounds.Width < 40 || Bounds.Height < 40) return;

        if (_state is null)
        {
            DrawCenteredText(ctx, "WireLoom Games", Bounds.Width * 0.5, Bounds.Height * 0.5, 14, Color.Parse("#8E929B"), FontWeight.SemiBold);
            return;
        }

        bool isGomoku = string.Equals(_state.ActiveGame, "gomoku", StringComparison.OrdinalIgnoreCase);
        if (isGomoku) RenderGomoku(ctx, _state);
        else RenderXiangqi(ctx, _state);
    }

    private void RenderGomoku(DrawingContext ctx, GameStateSnapshot st)
    {
        bool flipped = st.Flipped;
        double side = Math.Max(80.0, Math.Min(Bounds.Width, Bounds.Height));
        double ox = (Bounds.Width - side) * 0.5;
        double oy = (Bounds.Height - side) * 0.5;
        double pad = side * 0.055;
        double cell = (side - pad * 2.0) / 14.0;
        double gx0 = ox + pad;
        double gy0 = oy + pad;
        double span = cell * 14.0;

        // Matte neutral bezel + warm muted wood board
        ctx.FillRectangle(new SolidColorBrush(Color.Parse("#222222")), new Rect(ox - 4, oy - 4, side + 8, side + 8), 6);
        ctx.FillRectangle(new SolidColorBrush(Color.Parse("#CFAF7E")), new Rect(ox, oy, side, side), 4);

        var linePen = new Pen(new SolidColorBrush(Color.Parse("#4A3720")), 1.1);
        for (int i = 0; i < 15; i++)
        {
            double d = i * cell;
            ctx.DrawLine(linePen, new Point(gx0, gy0 + d), new Point(gx0 + span, gy0 + d));
            ctx.DrawLine(linePen, new Point(gx0 + d, gy0), new Point(gx0 + d, gy0 + span));
        }

        // Star points (Tengen + 4 corners)
        var starBrush = new SolidColorBrush(Color.Parse("#3A2A17"));
        double starR = Math.Max(2.5, cell * 0.12);
        ReadOnlySpan<(int c, int r)> stars = [(3, 3), (3, 11), (7, 7), (11, 3), (11, 11)];
        foreach (var (sc, sr) in stars)
        {
            ctx.DrawEllipse(starBrush, null, new Point(gx0 + sc * cell, gy0 + sr * cell), starR, starR);
        }

        // Forbidden markers (Pro Renju)
        if (st.GomokuForbiddenCells.Count > 0)
        {
            var forbPen = new Pen(new SolidColorBrush(Color.FromArgb(195, 220, 38, 38)), 1.6);
            double fz = cell * 0.20;
            foreach (int fc in st.GomokuForbiddenCells)
            {
                int r = fc / 15, c = fc % 15;
                double fx = gx0 + (flipped ? 14 - c : c) * cell;
                double fy = gy0 + (flipped ? 14 - r : r) * cell;
                ctx.DrawLine(forbPen, new Point(fx - fz, fy - fz), new Point(fx + fz, fy + fz));
                ctx.DrawLine(forbPen, new Point(fx + fz, fy - fz), new Point(fx - fz, fy + fz));
            }
        }

        // Stones
        var shadowBrush = new SolidColorBrush(Color.FromArgb(90, 0, 0, 0));
        var blackFill = new SolidColorBrush(Color.Parse("#161619"));
        var blackRim = new Pen(new SolidColorBrush(Color.FromArgb(60, 255, 255, 255)), 1.1);
        var whiteFill = new SolidColorBrush(Color.Parse("#F4F4F6"));
        var whiteRim = new Pen(new SolidColorBrush(Color.FromArgb(75, 0, 0, 0)), 1.1);
        double srStone = cell * 0.44;

        for (int idx = 0; idx < st.GomokuBoard.Count && idx < 225; idx++)
        {
            int v = st.GomokuBoard[idx];
            if (v == 0) continue;
            int r = idx / 15, c = idx % 15;
            double vx = gx0 + (flipped ? 14 - c : c) * cell;
            double vy = gy0 + (flipped ? 14 - r : r) * cell;
            ctx.DrawEllipse(shadowBrush, null, new Point(vx + 1.4, vy + 1.8), srStone, srStone);
            if (v > 0)
            {
                ctx.DrawEllipse(blackFill, blackRim, new Point(vx, vy), srStone, srStone);
                ctx.DrawEllipse(new SolidColorBrush(Color.FromArgb(40, 255, 255, 255)), null, new Point(vx - srStone * 0.28, vy - srStone * 0.28), srStone * 0.24, srStone * 0.18);
            }
            else
            {
                ctx.DrawEllipse(whiteFill, whiteRim, new Point(vx, vy), srStone, srStone);
            }
        }

        // Last move highlight
        if (st.GomokuMoves.Count > 0)
        {
            int lc = st.GomokuMoves[^1].Cell;
            int lr = lc / 15, lcol = lc % 15;
            double lx = gx0 + (flipped ? 14 - lcol : lcol) * cell;
            double ly = gy0 + (flipped ? 14 - lr : lr) * cell;
            double dotR = Math.Max(3.0, cell * 0.14);
            ctx.DrawEllipse(new SolidColorBrush(Color.Parse("#D97706")), null, new Point(lx, ly), dotR, dotR);
        }

        // AI Assist top candidate marker
        if (st.AssistAllowed && st.Candidates.Count > 0)
        {
            int tc = st.Candidates[0].ToSq;
            if (tc >= 0 && tc < 225)
            {
                int tr = tc / 15, tcol = tc % 15;
                double tx = gx0 + (flipped ? 14 - tcol : tcol) * cell;
                double ty = gy0 + (flipped ? 14 - tr : tr) * cell;
                ctx.DrawEllipse(null, new Pen(new SolidColorBrush(_accentColor), 2.5), new Point(tx, ty), srStone * 0.82, srStone * 0.82);
            }
        }

        // 5-in-a-row winning line highlight
        if (st.GomokuWinningLine.Count >= 2)
        {
            int w0 = st.GomokuWinningLine[0];
            int w1 = st.GomokuWinningLine[^1];
            Point p0 = new(gx0 + (flipped ? 14 - (w0 % 15) : (w0 % 15)) * cell, gy0 + (flipped ? 14 - (w0 / 15) : (w0 / 15)) * cell);
            Point p1 = new(gx0 + (flipped ? 14 - (w1 % 15) : (w1 % 15)) * cell, gy0 + (flipped ? 14 - (w1 / 15) : (w1 / 15)) * cell);
            ctx.DrawLine(new Pen(new SolidColorBrush(Color.Parse("#EF4444")), Math.Max(3.0, cell * 0.13), lineCap: PenLineCap.Round), p0, p1);
        }
    }

    private void RenderXiangqi(DrawingContext ctx, GameStateSnapshot st)
    {
        bool flipped = st.Flipped;
        double xcell = Math.Max(16.0, Math.Min(Bounds.Width / 9.4, Bounds.Height / 10.4));
        double bw = xcell * 8.0;
        double bh = xcell * 9.0;
        double xox = (Bounds.Width - bw) * 0.5;
        double xoy = (Bounds.Height - bh) * 0.5;
        double mgn = xcell * 0.58;

        // Matte frame + subdued parchment wood
        ctx.FillRectangle(new SolidColorBrush(Color.Parse("#242424")), new Rect(xox - mgn - 4, xoy - mgn - 4, bw + (mgn + 4) * 2, bh + (mgn + 4) * 2), 6);
        ctx.FillRectangle(new SolidColorBrush(Color.Parse("#D8C39E")), new Rect(xox - mgn, xoy - mgn, bw + mgn * 2, bh + mgn * 2), 4);

        var gridPen = new Pen(new SolidColorBrush(Color.Parse("#5C4428")), 1.2);
        var outerPen = new Pen(new SolidColorBrush(Color.Parse("#4A351E")), 2.0);
        ctx.DrawRectangle(null, outerPen, new Rect(xox - 3, xoy - 3, bw + 6, bh + 6));

        for (int r = 0; r < 10; r++)
        {
            ctx.DrawLine(gridPen, new Point(xox, xoy + r * xcell), new Point(xox + bw, xoy + r * xcell));
        }
        for (int c = 0; c < 9; c++)
        {
            double xx = xox + c * xcell;
            if (c == 0 || c == 8)
            {
                ctx.DrawLine(gridPen, new Point(xx, xoy), new Point(xx, xoy + bh));
            }
            else
            {
                ctx.DrawLine(gridPen, new Point(xx, xoy), new Point(xx, xoy + 4 * xcell));
                ctx.DrawLine(gridPen, new Point(xx, xoy + 5 * xcell), new Point(xx, xoy + bh));
            }
        }

        // Palaces
        ctx.DrawLine(gridPen, new Point(xox + 3 * xcell, xoy), new Point(xox + 5 * xcell, xoy + 2 * xcell));
        ctx.DrawLine(gridPen, new Point(xox + 5 * xcell, xoy), new Point(xox + 3 * xcell, xoy + 2 * xcell));
        ctx.DrawLine(gridPen, new Point(xox + 3 * xcell, xoy + 7 * xcell), new Point(xox + 5 * xcell, xoy + 9 * xcell));
        ctx.DrawLine(gridPen, new Point(xox + 5 * xcell, xoy + 7 * xcell), new Point(xox + 3 * xcell, xoy + 9 * xcell));

        // Chu River / Han Border
        Color riverInk = Color.Parse("#6E5333");
        DrawCenteredText(ctx, flipped ? "汉 界" : "楚 河", xox + 2.0 * xcell, xoy + 4.5 * xcell, xcell * 0.40, riverInk, FontWeight.Bold);
        DrawCenteredText(ctx, flipped ? "楚 河" : "汉 界", xox + 6.0 * xcell, xoy + 4.5 * xcell, xcell * 0.40, riverInk, FontWeight.Bold);

        // Last move markers
        if (st.XiangqiMoves.Count > 0)
        {
            var last = st.XiangqiMoves[^1];
            var lastPen = new Pen(new SolidColorBrush(Color.FromArgb(200, 217, 119, 6)), 2.2);
            foreach (int msq in new[] { last.FromSq, last.ToSq })
            {
                if (msq >= 0 && msq < 90)
                {
                    double mx = xox + (flipped ? 8 - (msq % 9) : (msq % 9)) * xcell;
                    double my = xoy + (flipped ? 9 - (msq / 9) : (msq / 9)) * xcell;
                    ctx.DrawEllipse(null, lastPen, new Point(mx, my), xcell * 0.46, xcell * 0.46);
                }
            }
        }

        // Selected square ring
        if (_selectedSq >= 0 && _selectedSq < 90)
        {
            double sx = xox + (flipped ? 8 - (_selectedSq % 9) : (_selectedSq % 9)) * xcell;
            double sy = xoy + (flipped ? 9 - (_selectedSq / 9) : (_selectedSq / 9)) * xcell;
            ctx.DrawEllipse(null, new Pen(new SolidColorBrush(Color.Parse("#22C55E")), 2.8), new Point(sx, sy), xcell * 0.47, xcell * 0.47);
        }

        // Pieces
        var shadowBrush = new SolidColorBrush(Color.FromArgb(80, 0, 0, 0));
        double pr = xcell * 0.42;
        for (int sq = 0; sq < st.XiangqiBoard.Count && sq < 90; sq++)
        {
            int pc = st.XiangqiBoard[sq];
            if (pc == 0) continue;
            int r = sq / 9, c = sq % 9;
            double cx = xox + (flipped ? 8 - c : c) * xcell;
            double cy = xoy + (flipped ? 9 - r : r) * xcell;
            bool isRed = pc > 0;
            bool isHid = Math.Abs(pc) < 10;

            ctx.DrawEllipse(shadowBrush, null, new Point(cx + 1.2, cy + 1.8), pr, pr);
            Color fillCol = isHid ? (isRed ? Color.Parse("#5A2323") : Color.Parse("#25282E")) : Color.Parse("#F5EBD6");
            Color inkCol = isHid ? Color.Parse("#F5EBD6") : (isRed ? Color.Parse("#B91C1C") : Color.Parse("#18181B"));
            ctx.DrawEllipse(new SolidColorBrush(fillCol), new Pen(new SolidColorBrush(inkCol), 1.8), new Point(cx, cy), pr, pr);
            ctx.DrawEllipse(null, new Pen(new SolidColorBrush(Color.FromArgb(75, inkCol.R, inkCol.G, inkCol.B)), 0.9), new Point(cx, cy), pr * 0.84, pr * 0.84);

            DrawCenteredText(ctx, XqPieceChar(pc), cx, cy, xcell * 0.44, inkCol, FontWeight.Bold);

            if (isHid && st.Variant == 1)
            {
                string corner = XqSlotCorner(sq, isRed);
                if (!string.IsNullOrEmpty(corner))
                {
                    DrawCenteredText(ctx, corner, cx + pr * 0.48, cy - pr * 0.46, Math.Max(8.0, xcell * 0.21), Color.Parse("#FDE68A"), FontWeight.Bold);
                }
            }
        }

        // Top AI Candidate Preview Arrow
        if (st.AssistAllowed && st.Candidates.Count > 0)
        {
            var c0 = st.Candidates[0];
            if (c0.FromSq >= 0 && c0.ToSq >= 0 && c0.FromSq < 90 && c0.ToSq < 90)
            {
                Point p0 = new(xox + (flipped ? 8 - (c0.FromSq % 9) : (c0.FromSq % 9)) * xcell, xoy + (flipped ? 9 - (c0.FromSq / 9) : (c0.FromSq / 9)) * xcell);
                Point p1 = new(xox + (flipped ? 8 - (c0.ToSq % 9) : (c0.ToSq % 9)) * xcell, xoy + (flipped ? 9 - (c0.ToSq / 9) : (c0.ToSq / 9)) * xcell);
                var arrowBrush = new SolidColorBrush(Color.FromArgb(220, _accentColor.R, _accentColor.G, _accentColor.B));
                ctx.DrawLine(new Pen(arrowBrush, 4.0, lineCap: PenLineCap.Round), p0, p1);
                ctx.DrawEllipse(arrowBrush, null, p1, 6.0, 6.0);
            }
        }
    }

    private static string XqPieceChar(int pc)
    {
        int mag = Math.Abs(pc);
        if (mag < 10) return "暗";
        int typ = mag - 10;
        string[] red = ["", "帅", "仕", "相", "马", "车", "炮", "兵"];
        string[] blk = ["", "将", "士", "象", "马", "车", "炮", "卒"];
        if (typ < 1 || typ >= red.Length) return "";
        return pc > 0 ? red[typ] : blk[typ];
    }

    private static string XqSlotCorner(int sq, bool isRed)
    {
        int[] back = [5, 4, 3, 2, 1, 2, 3, 4, 5];
        int typ = 0;
        if (sq < 9) typ = back[sq];
        else if (sq >= 81) typ = back[sq - 81];
        else if (sq is 19 or 25 or 64 or 70) typ = 6;
        else if ((sq >= 27 && sq <= 35 && (sq - 27) % 2 == 0) || (sq >= 54 && sq <= 62 && (sq - 54) % 2 == 0)) typ = 7;
        string[] red = ["", "帅", "仕", "相", "马", "车", "炮", "兵"];
        string[] blk = ["", "将", "士", "象", "马", "车", "炮", "卒"];
        if (typ < 1 || typ >= red.Length) return "";
        return isRed ? red[typ] : blk[typ];
    }

    private static void DrawCenteredText(DrawingContext ctx, string text, double cx, double cy, double fontSize, Color color, FontWeight weight)
    {
        var ft = new FormattedText(
            text,
            CultureInfo.CurrentUICulture,
            FlowDirection.LeftToRight,
            new Typeface(FontFamily.Default, FontStyle.Normal, weight),
            fontSize,
            new SolidColorBrush(color));
        ctx.DrawText(ft, new Point(cx - ft.Width * 0.5, cy - ft.Height * 0.5));
    }
}
