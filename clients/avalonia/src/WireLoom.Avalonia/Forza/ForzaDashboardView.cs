using System.Diagnostics;
using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;

namespace WireLoom.Avalonia.Forza;

/// <summary>
/// Dynamic-refresh-rate Forza telemetry dashboard control driven strictly by
/// <see cref="TopLevel.RequestAnimationFrame(Action{TimeSpan})"/> (60..360Hz/VRR, NEVER hardcoded 60fps).
/// Stops requesting frames immediately when idle or hidden -> 0.0% idle CPU.
/// </summary>
public sealed class ForzaDashboardView : Control
{
    private readonly ForzaShmReader _reader = new();
    private readonly ForzaTrackPoint[] _trackA = new ForzaTrackPoint[ForzaShmConstants.TrackPoints];
    private readonly ForzaTrackPoint[] _trackB = new ForzaTrackPoint[ForzaShmConstants.TrackPoints];
    private readonly ForzaTracePoint[] _trace = new ForzaTracePoint[ForzaShmConstants.TracePoints];
    private readonly ForzaGPoint[] _gTrail = new ForzaGPoint[ForzaShmConstants.GTrailPoints];

    private int _trackALen, _trackBLen, _traceLen, _gTrailLen;
    private float _minXa, _maxXa, _minZa, _maxZa, _minXb, _maxXb, _minZb, _maxZb;
    private bool _boundsAValid, _boundsBValid;
    private ForzaHeaderSnapshot _hdr;
    private ForzaDriverSnapshot _primary, _secondary;
    private bool _hasPrimary, _hasSecondary;
    private ulong _lastGen;
    private string _shmPath = string.Empty;
    private bool _streaming;
    private bool _dualPkMode;
    private bool _loopActive;

    private long _rateStartTs = Stopwatch.GetTimestamp();
    private int _vsyncFrames;
    private int _drawFrames;
    private double _vsyncHz;
    private double _drawHz;

    public event Action<string, string>? BadgesUpdated;

    private static readonly IBrush BgDark = new SolidColorBrush(Color.FromRgb(9, 12, 19));
    private static readonly IBrush CardBg = new SolidColorBrush(Color.FromRgb(16, 22, 34));
    private static readonly IPen BorderPen = new Pen(new SolidColorBrush(Color.FromRgb(36, 51, 74)), 1.0);
    private static readonly IBrush CyanBrush = new SolidColorBrush(Color.FromRgb(0, 217, 245));
    private static readonly IBrush BlueABrush = new SolidColorBrush(Color.FromRgb(56, 158, 255));
    private static readonly IBrush RedBBrush = new SolidColorBrush(Color.FromRgb(255, 76, 92));
    private static readonly IBrush GreenBrush = new SolidColorBrush(Color.FromRgb(36, 230, 133));
    private static readonly IBrush AmberBrush = new SolidColorBrush(Color.FromRgb(255, 184, 36));
    private static readonly IBrush LedOffBrush = new SolidColorBrush(Color.FromRgb(28, 36, 51));
    private static readonly IBrush TextHi = new SolidColorBrush(Color.FromRgb(242, 250, 255));
    private static readonly IBrush TextDim = new SolidColorBrush(Color.FromRgb(143, 168, 199));
    private static readonly IPen TrackBluePen = new Pen(BlueABrush, 2.0);
    private static readonly IPen TrackCyanPen = new Pen(CyanBrush, 2.0);
    private static readonly IPen TrackRedPen = new Pen(RedBBrush, 2.0);
    private static readonly IPen TraceRpmPen = new Pen(new SolidColorBrush(Color.FromArgb(170, 255, 184, 36)), 1.5);
    private static readonly IPen AttitudePen = new Pen(CyanBrush, 2.2);
    private static readonly Typeface MonoTypeface = new("JetBrains Mono, Cascadia Mono, DejaVu Sans Mono, Consolas, monospace");

    public void SetDualPkMode(bool on)
    {
        _dualPkMode = on;
        InvalidateVisual();
    }

    public void UpdateState(string shmPath, bool streaming)
    {
        if (!string.IsNullOrWhiteSpace(shmPath))
            _shmPath = shmPath;
        _streaming = streaming;
        if (streaming && IsVisible)
            EnsureFrameLoop();
        else
        {
            _vsyncHz = 0;
            _drawHz = 0;
            _lastGen = 0;
            PollShm();
            InvalidateVisual();
            BadgesUpdated?.Invoke("IDLE", _hasPrimary ? $"PI {_primary.CarPi} · {_primary.CarName}" : "—");
        }
    }

    private void EnsureFrameLoop()
    {
        if (_loopActive) return;
        var top = TopLevel.GetTopLevel(this);
        if (top == null) return;
        _loopActive = true;
        _rateStartTs = Stopwatch.GetTimestamp();
        top.RequestAnimationFrame(OnAnimationFrame);
    }

    private void OnAnimationFrame(TimeSpan _)
    {
        if (!_streaming || !IsVisible)
        {
            _loopActive = false;
            _vsyncHz = 0;
            _drawHz = 0;
            BadgesUpdated?.Invoke("IDLE", _hasPrimary ? $"PI {_primary.CarPi} · {_primary.CarName}" : "—");
            InvalidateVisual();
            return;
        }

        bool drew = PollShm();
        if (drew) InvalidateVisual();

        _vsyncFrames++;
        if (drew) _drawFrames++;
        long nowTs = Stopwatch.GetTimestamp();
        double elapsed = (double)(nowTs - _rateStartTs) / Stopwatch.Frequency;
        if (elapsed >= 0.5)
        {
            double vh = _vsyncFrames / elapsed;
            double dh = _drawFrames / elapsed;
            _vsyncHz = _vsyncHz < 0.1 ? vh : _vsyncHz * 0.35 + vh * 0.65;
            _drawHz = _drawHz < 0.1 ? dh : _drawHz * 0.35 + dh * 0.65;
            _vsyncFrames = 0;
            _drawFrames = 0;
            _rateStartTs = nowTs;
            string car = _hasPrimary ? $"PI {_primary.CarPi} · {(string.IsNullOrEmpty(_primary.CarName) ? $"#{_primary.CarOrdinal}" : _primary.CarName)}" : "—";
            BadgesUpdated?.Invoke($"LIVE | VSync {_vsyncHz:0} | Draw {_drawHz:0} | UDP {_hdr.UdpHz:0} Hz", car);
        }

        var top = TopLevel.GetTopLevel(this);
        if (top != null)
            top.RequestAnimationFrame(OnAnimationFrame);
        else
            _loopActive = false;
    }

    private bool PollShm()
    {
        if (!_reader.IsOpen && !string.IsNullOrEmpty(_shmPath))
            _reader.Open(_shmPath);
        if (!_reader.IsOpen) return false;
        ulong g = _reader.CurrentGeneration();
        if (g == _lastGen && _lastGen != 0) return false;
        _lastGen = g;
        _hdr = _reader.ReadHeader();
        _hasPrimary = _reader.ReadDriver((int)_hdr.PrimaryIdx, out _primary);
        _hasSecondary = _hdr.SecondaryIdx != uint.MaxValue && _reader.ReadDriver((int)_hdr.SecondaryIdx, out _secondary);
        if (_hasPrimary)
        {
            _trackALen = _reader.ReadTrack(false, _trackA, out _minXa, out _maxXa, out _minZa, out _maxZa, out _boundsAValid);
            _traceLen = _reader.ReadTrace(_trace);
            _gTrailLen = _reader.ReadGTrail(_gTrail);
        }
        else
        {
            _trackALen = _traceLen = _gTrailLen = 0;
        }
        _trackBLen = _hasSecondary
            ? _reader.ReadTrack(true, _trackB, out _minXb, out _maxXb, out _minZb, out _maxZb, out _boundsBValid)
            : 0;
        return true;
    }

    public override void Render(DrawingContext ctx)
    {
        double w = Bounds.Width;
        double h = Bounds.Height;
        if (w < 60 || h < 60) return;

        ctx.DrawRectangle(BgDark, null, new Rect(0, 0, w, h));
        if (!_hasPrimary)
        {
            ctx.DrawRectangle(CardBg, BorderPen, new Rect(16, 16, w - 32, h - 32), 8, 8);
            DrawText(ctx, "Forza Telemetry Idle (0% CPU) — Start UDP (5300/5555) or Demo", w * 0.5 - 220, h * 0.5 - 10, 14, CyanBrush);
            return;
        }

        const double pad = 10, shiftH = 18, gap = 10;
        DrawShiftBar(ctx, pad, pad, w - pad * 2, shiftH, in _primary);
        double topY = pad + shiftH + 10;
        double bodyH = Math.Max(140, h - topY - pad);

        if (_dualPkMode && _hasSecondary)
        {
            double bh = 48;
            ctx.DrawRectangle(CardBg, BorderPen, new Rect(pad, topY, w - pad * 2, bh), 8, 8);
            bool imp = _hdr.UseImperial;
            float sa = imp ? _primary.SpeedMph : _primary.SpeedKph;
            float sb = imp ? _secondary.SpeedMph : _secondary.SpeedKph;
            double ratio = Math.Clamp(((sa - sb) / 60.0) * 0.5 + 0.5, 0.05, 0.95);
            double bw = w - pad * 2 - 24;
            ctx.DrawRectangle(BlueABrush, null, new Rect(pad + 12, topY + 30, bw * ratio, 10));
            ctx.DrawRectangle(RedBBrush, null, new Rect(pad + 12 + bw * ratio, topY + 30, bw * (1 - ratio), 10));
            DrawText(ctx, $"A: {_primary.Name} ({sa:0})", pad + 12, topY + 8, 12, BlueABrush);
            DrawText(ctx, $"B: {_secondary.Name} ({sb:0})", w - pad - 180, topY + 8, 12, RedBBrush);

            double y2 = topY + bh + gap;
            double ch = (bodyH - bh - gap * 2) * 0.52;
            double hw = (w - pad * 2 - gap) * 0.5;
            DrawGauge(ctx, pad, y2, hw, ch, in _primary, imp, BlueABrush);
            DrawGauge(ctx, pad + hw + gap, y2, hw, ch, in _secondary, imp, RedBBrush);
            double y3 = y2 + ch + gap;
            double botH = bodyH - bh - ch - gap * 2;
            DrawTrack(ctx, pad, y3, (w - pad * 2) * 0.52, botH, true);
            DrawTrace(ctx, pad + (w - pad * 2) * 0.52 + gap, y3, (w - pad * 2) * 0.48 - gap, botH, imp);
            return;
        }

        double r1h = bodyH * 0.58;
        double r2h = bodyH - r1h - gap;
        double r2y = topY + r1h + gap;
        double c1w = (w - pad * 2) * 0.34;
        double c2w = (w - pad * 2) * 0.33;
        double c3w = (w - pad * 2) - c1w - c2w - gap * 2;
        DrawGauge(ctx, pad, topY, c1w, r1h, in _primary, _hdr.UseImperial, CyanBrush);
        DrawTires(ctx, pad + c1w + gap, topY, c2w, r1h, in _primary);
        double rt = r1h * 0.62;
        DrawGMeter(ctx, pad + c1w + c2w + gap * 2, topY, c3w, rt, in _primary);
        DrawPedals(ctx, pad + c1w + c2w + gap * 2, topY + rt + gap * 0.6, c3w, r1h - rt - gap * 0.6, in _primary);

        double mw = (w - pad * 2) * 0.36;
        double tw = (w - pad * 2) * 0.42;
        double aw = (w - pad * 2) - mw - tw - gap * 2;
        DrawTrack(ctx, pad, r2y, mw, r2h, false);
        DrawTrace(ctx, pad + mw + gap, r2y, tw, r2h, _hdr.UseImperial);
        DrawAttitude(ctx, pad + mw + tw + gap * 2, r2y, aw, r2h, in _primary);
    }

    private static void DrawShiftBar(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        float rpmNorm = d.MaxRpm > 1 ? Math.Clamp(d.Rpm / d.MaxRpm, 0, 1.05f) : 0;
        double gap = 4;
        double cw = Math.Max(2, (w - gap * 23) / 24);
        for (int i = 0; i < 24; i++)
        {
            float frac = (i + 0.5f) / 24f;
            IBrush br = (rpmNorm >= frac && d.IsRaceOn)
                ? (frac < 0.65f ? GreenBrush : frac < 0.86f ? AmberBrush : RedBBrush)
                : LedOffBrush;
            ctx.DrawRectangle(br, null, new Rect(x + i * (cw + gap), y, cw, h));
        }
    }

    private static void DrawGauge(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d, bool imperial, IBrush accent)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        float rpmNorm = d.MaxRpm > 1 ? Math.Clamp(d.Rpm / d.MaxRpm, 0, 1) : 0;
        double cx = x + w * 0.5, cy = y + h * 0.48, r = Math.Max(32, Math.Min(w, h) * 0.35);
        DrawArc(ctx, cx, cy, r, 150, 240, new Pen(LedOffBrush, 10));
        var arcCol = rpmNorm > 0.88f ? RedBBrush : rpmNorm > 0.72f ? AmberBrush : accent;
        DrawArc(ctx, cx, cy, r, 150, 240 * rpmNorm, new Pen(arcCol, 10));
        float spd = imperial ? d.SpeedMph : d.SpeedKph;
        DrawText(ctx, $"{spd:0}", cx - 32, cy - 26, 34, TextHi);
        DrawText(ctx, imperial ? "mph" : "km/h", cx - 16, cy + 14, 11, TextDim);
        DrawText(ctx, d.GearText, cx - 8, cy + 32, 22, accent);
        DrawText(ctx, $"RPM {d.Rpm:0}/{d.MaxRpm:0}", x + 10, y + h - 22, 10, TextDim);
    }

    private static void DrawTires(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        string[] lbls = ["FL", "FR", "RL", "RR"];
        float[] temps = [d.TireTempC0, d.TireTempC1, d.TireTempC2, d.TireTempC3];
        float[] slips = [d.TireSlip0, d.TireSlip1, d.TireSlip2, d.TireSlip3];
        float[] susps = [d.TireSusp0, d.TireSusp1, d.TireSusp2, d.TireSusp3];
        double tw = (w - 30) * 0.5, th = Math.Max(36, (h - 86) * 0.5);
        for (int i = 0; i < 4; i++)
        {
            double tx = x + 10 + (i % 2) * (tw + 10);
            double ty = y + 24 + (i / 2) * (th + 8);
            var c = TireColor(temps[i]);
            ctx.DrawRectangle(new SolidColorBrush(Color.FromArgb(48, c.R, c.G, c.B)), new Pen(new SolidColorBrush(c), 1.2), new Rect(tx, ty, tw, th), 6, 6);
            DrawText(ctx, $"{lbls[i]} {temps[i]:0}°C", tx + 6, ty + 6, 10, TextHi);
            DrawText(ctx, $"Slip {slips[i]:0.00}", tx + 6, ty + 22, 9, TextDim);
            double sh = (th - 8) * Math.Clamp(susps[i], 0, 1);
            ctx.DrawRectangle(new SolidColorBrush(c), null, new Rect(tx + tw - 8, ty + th - 4 - sh, 4, sh));
        }
        DrawText(ctx, $"{d.PowerHp:0} HP | {d.TorqueNm:0} Nm | {d.BoostBar:0.00} bar | Fuel {d.Fuel * 100:0}%", x + 10, y + h - 22, 10, CyanBrush);
    }

    private void DrawGMeter(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, $"G-Force ({d.PeakG:0.00}G)", x + 8, y + 6, 10, TextDim);
        double cx = x + w * 0.5, cy = y + h * 0.56, r = Math.Max(18, Math.Min(w, h) * 0.35);
        ctx.DrawEllipse(null, BorderPen, new Point(cx, cy), r, r);
        ctx.DrawEllipse(null, BorderPen, new Point(cx, cy), r * 0.5, r * 0.5);
        for (int i = 0; i < _gTrailLen; i++)
        {
            byte a = (byte)(180 * (i + 1) / Math.Max(1, _gTrailLen));
            double px = cx + Math.Clamp(_gTrail[i].GLat / 2.5f, -1, 1) * r;
            double py = cy - Math.Clamp(_gTrail[i].GLong / 2.5f, -1, 1) * r;
            ctx.DrawEllipse(new SolidColorBrush(Color.FromArgb(a, 0, 217, 245)), null, new Point(px, py), 2.2, 2.2);
        }
        double dx = cx + Math.Clamp(d.GLat / 2.5f, -1, 1) * r;
        double dy = cy - Math.Clamp(d.GLong / 2.5f, -1, 1) * r;
        ctx.DrawEllipse(AmberBrush, null, new Point(dx, dy), 5, 5);
    }

    private static void DrawPedals(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        float[] vals = [d.Throttle, d.Brake, d.Clutch, d.Handbrake];
        IBrush[] cols = [GreenBrush, RedBBrush, AmberBrush, CyanBrush];
        string[] lbls = ["T", "B", "C", "H"];
        double bw = Math.Max(12, (w - 40) / 4), bh = Math.Max(16, h - 30);
        for (int i = 0; i < 4; i++)
        {
            double bx = x + 12 + i * (bw + 6);
            ctx.DrawRectangle(LedOffBrush, null, new Rect(bx, y + 10, bw, bh));
            double fh = bh * Math.Clamp(vals[i], 0, 1);
            ctx.DrawRectangle(cols[i], null, new Rect(bx, y + 10 + bh - fh, bw, fh));
            DrawText(ctx, lbls[i], bx + bw * 0.35, y + h - 16, 9, TextDim);
        }
    }

    private void DrawTrack(DrawingContext ctx, double x, double y, double w, double h, bool dual)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        if (!_boundsAValid || _trackALen < 2) return;
        float minX = _minXa, maxX = _maxXa, minZ = _minZa, maxZ = _maxZa;
        if (dual && _boundsBValid)
        {
            minX = Math.Min(minX, _minXb); maxX = Math.Max(maxX, _maxXb);
            minZ = Math.Min(minZ, _minZb); maxZ = Math.Max(maxZ, _maxZb);
        }
        double sx = Math.Max(10, maxX - minX), sz = Math.Max(10, maxZ - minZ);
        double sc = Math.Min((w - 28) / sx, (h - 24) / sz);
        Point Map(float px, float pz) => new(x + w * 0.5 + (px - (minX + maxX) * 0.5) * sc, y + h * 0.5 + (pz - (minZ + maxZ) * 0.5) * sc);
        DrawPoly(ctx, _trackA, _trackALen, Map, dual ? TrackBluePen : TrackCyanPen);
        ctx.DrawEllipse(dual ? BlueABrush : GreenBrush, null, Map(_primary.PosX, _primary.PosZ), 4.5, 4.5);
        if (dual && _hasSecondary && _trackBLen >= 2)
        {
            DrawPoly(ctx, _trackB, _trackBLen, Map, TrackRedPen);
            ctx.DrawEllipse(RedBBrush, null, Map(_secondary.PosX, _secondary.PosZ), 4.5, 4.5);
        }
    }

    private void DrawTrace(DrawingContext ctx, double x, double y, double w, double h, bool imperial)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        if (_traceLen < 2) return;
        double gx = x + 10, gy = y + 12, gw = w - 20, gh = h - 24;
        float maxSpd = imperial ? 240f : 380f;
        var spGeo = new StreamGeometry();
        var rpmGeo = new StreamGeometry();
        using (var sc = spGeo.Open())
        using (var rc = rpmGeo.Open())
        {
            for (int i = 0; i < _traceLen; i++)
            {
                double px = gx + gw * (i / (double)(_traceLen - 1));
                float sv = imperial ? _trace[i].SpeedKph * 0.621371f : _trace[i].SpeedKph;
                double sy = gy + gh * (1 - Math.Clamp(sv / maxSpd, 0, 1));
                double ry = gy + gh * (1 - Math.Clamp(_trace[i].RpmNorm, 0, 1));
                if (i == 0) { sc.BeginFigure(new Point(px, sy), false); rc.BeginFigure(new Point(px, ry), false); }
                else { sc.LineTo(new Point(px, sy)); rc.LineTo(new Point(px, ry)); }
            }
        }
        ctx.DrawGeometry(null, TraceRpmPen, rpmGeo);
        ctx.DrawGeometry(null, TrackCyanPen, spGeo);
    }

    private static void DrawAttitude(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        double cx = x + w * 0.5, cy = y + h * 0.52, r = Math.Max(18, Math.Min(w, h) * 0.30);
        ctx.DrawEllipse(null, BorderPen, new Point(cx, cy), r, r);
        double roll = d.RollDeg * Math.PI / 180.0;
        double po = Math.Clamp(d.PitchDeg / 30.0f, -1, 1) * r * 0.6;
        ctx.DrawLine(AttitudePen,
            new Point(cx - Math.Cos(roll) * r * 0.9, cy + po - Math.Sin(roll) * r * 0.9),
            new Point(cx + Math.Cos(roll) * r * 0.9, cy + po + Math.Sin(roll) * r * 0.9));
    }

    private static void DrawArc(DrawingContext ctx, double cx, double cy, double r, double startDeg, double sweepDeg, IPen pen)
    {
        if (sweepDeg <= 0.5) return;
        const int steps = 32;
        var geo = new StreamGeometry();
        using (var g = geo.Open())
        {
            for (int i = 0; i <= steps; i++)
            {
                double a = (startDeg + sweepDeg * (i / (double)steps)) * Math.PI / 180.0;
                var pt = new Point(cx + Math.Cos(a) * r, cy + Math.Sin(a) * r);
                if (i == 0) g.BeginFigure(pt, false); else g.LineTo(pt);
            }
        }
        ctx.DrawGeometry(null, pen, geo);
    }

    private static void DrawPoly(DrawingContext ctx, ForzaTrackPoint[] pts, int len, Func<float, float, Point> map, IPen pen)
    {
        var geo = new StreamGeometry();
        using (var g = geo.Open())
        {
            for (int i = 0; i < len; i++)
            {
                var pt = map(pts[i].X, pts[i].Z);
                if (i == 0) g.BeginFigure(pt, false); else g.LineTo(pt);
            }
        }
        ctx.DrawGeometry(null, pen, geo);
    }

    private static Color TireColor(float c) => c < 60 ? Color.FromRgb(72, 143, 245) : c < 85 ? Color.FromRgb(46, 204, 158) : c < 105 ? Color.FromRgb(242, 173, 46) : Color.FromRgb(242, 71, 82);

    private static void DrawText(DrawingContext ctx, string text, double x, double y, double size, IBrush brush)
    {
        var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, MonoTypeface, size, brush);
        ctx.DrawText(ft, new Point(x, y));
    }

    protected override void OnDetachedFromVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnDetachedFromVisualTree(e);
        _streaming = false;
        _reader.Dispose();
    }
}
