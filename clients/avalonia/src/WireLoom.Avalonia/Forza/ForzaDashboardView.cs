using System.Diagnostics;
using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using WireLoom.Avalonia.Ui;

namespace WireLoom.Avalonia.Forza;

public sealed record ForzaHeaderTelemetryUpdate(
    string CarClassText,
    string CarClassBgHex,
    string CarPiText,
    string CarTitle,
    string CarSpecsText,
    int CarOrdinal,
    string PrimaryDriverId,
    string PrimaryDriverName,
    string RacePosText,
    string LapText,
    string FuelText,
    string DistText,
    string LiveStatusText,
    string LiveStatusBgHex,
    string RateBadgeText,
    IReadOnlyList<ForzaDriverSummary> Drivers);

/// <summary>
/// Dynamic-refresh-rate Forza motorsport dashboard driven strictly by
/// <see cref="TopLevel.RequestAnimationFrame(Action{TimeSpan})"/> (60..360Hz/VRR, NEVER hardcoded 60fps).
/// Zero per-frame Pen/Brush/array allocations via pre-cached static LUTs.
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
    private string _rightPanelMode = "split"; // "split" | "map" | "chart" | "pro"
    private int _chartWindowMinutes = 1;      // 1 | 5 | 10
    private bool _loopActive;
    private UiStrings _str = UiStrings.EnUs;

    private long _rateStartTs = Stopwatch.GetTimestamp();
    private long _lastHeaderEmitTs;
    private uint _lastAutoResetSeq;
    private long _autoResetHintUntilMs;
    private int _vsyncFrames;
    private int _drawFrames;
    private double _vsyncHz;
    private double _drawHz;

    public event Action<ForzaHeaderTelemetryUpdate>? TelemetryHeaderUpdated;

    private static readonly IBrush BgDark = new SolidColorBrush(Color.FromRgb(9, 12, 19));
    private static readonly IBrush CardBg = new SolidColorBrush(Color.FromRgb(16, 22, 34));
    private static readonly IBrush SubCardBg = new SolidColorBrush(Color.FromRgb(11, 17, 29));
    private static readonly IPen BorderPen = new Pen(new SolidColorBrush(Color.FromRgb(36, 51, 74)), 1.0);
    private static readonly IPen GridPen = new Pen(new SolidColorBrush(Color.FromArgb(60, 100, 116, 139)), 1.0);
    private static readonly IBrush CyanBrush = new SolidColorBrush(Color.FromRgb(0, 217, 245));
    private static readonly IBrush BlueABrush = new SolidColorBrush(Color.FromRgb(56, 158, 255));
    private static readonly IBrush RedBBrush = new SolidColorBrush(Color.FromRgb(255, 76, 92));
    private static readonly IBrush GreenBrush = new SolidColorBrush(Color.FromRgb(36, 230, 133));
    private static readonly IBrush AmberBrush = new SolidColorBrush(Color.FromRgb(255, 184, 36));
    private static readonly IBrush LimeBrush = new SolidColorBrush(Color.FromRgb(200, 255, 46));
    private static readonly IBrush LedOffBrush = new SolidColorBrush(Color.FromRgb(28, 36, 51));
    private static readonly IBrush TextHi = new SolidColorBrush(Color.FromRgb(242, 250, 255));
    private static readonly IBrush TextDim = new SolidColorBrush(Color.FromRgb(143, 168, 199));

    // Pre-cached RPM Pens (zero per-frame Pen allocation!)
    private static readonly IPen RpmBgPen = new Pen(LedOffBrush, 9.0);
    private static readonly IPen RpmCyanPen = new Pen(CyanBrush, 9.0);
    private static readonly IPen RpmRedPen = new Pen(RedBBrush, 9.0);
    private static readonly IPen RpmBluePen = new Pen(BlueABrush, 9.0);
    private static readonly IPen RpmAmberPen = new Pen(AmberBrush, 9.0);

    // Pre-cached 4-tier tire temperature LUTs (zero per-frame Brush/Pen allocation!)
    private static readonly IBrush[] TireBarBrushes =
    [
        new SolidColorBrush(Color.FromRgb(72, 143, 245)),
        new SolidColorBrush(Color.FromRgb(46, 204, 158)),
        new SolidColorBrush(Color.FromRgb(242, 173, 46)),
        new SolidColorBrush(Color.FromRgb(242, 71, 82))
    ];
    private static readonly IBrush[] TireFills =
    [
        new SolidColorBrush(Color.FromArgb(46, 72, 143, 245)),
        new SolidColorBrush(Color.FromArgb(46, 46, 204, 158)),
        new SolidColorBrush(Color.FromArgb(46, 242, 173, 46)),
        new SolidColorBrush(Color.FromArgb(46, 242, 71, 82))
    ];
    private static readonly IPen[] TirePens =
    [
        new Pen(TireBarBrushes[0], 1.2),
        new Pen(TireBarBrushes[1], 1.2),
        new Pen(TireBarBrushes[2], 1.2),
        new Pen(TireBarBrushes[3], 1.2)
    ];

    // Pre-cached 64-entry G-trail alpha brush LUT
    private static readonly IBrush[] GTrailBrushes = BuildGTrailBrushes();
    private static IBrush[] BuildGTrailBrushes()
    {
        var arr = new IBrush[ForzaShmConstants.GTrailPoints];
        for (int i = 0; i < arr.Length; i++)
        {
            byte a = (byte)(185 * (i + 1) / arr.Length);
            arr[i] = new SolidColorBrush(Color.FromArgb(a, 0, 217, 245));
        }
        return arr;
    }

    private static readonly IBrush[] PedalBrushes = [GreenBrush, RedBBrush, AmberBrush, CyanBrush];
    private static readonly IPen TrackBluePen = new Pen(BlueABrush, 2.2);
    private static readonly IPen TrackCyanPen = new Pen(CyanBrush, 2.2);
    private static readonly IPen TrackRedPen = new Pen(RedBBrush, 2.2);
    private static readonly IPen TraceRpmPen = new Pen(new SolidColorBrush(Color.FromArgb(180, 255, 184, 36)), 1.5);
    private static readonly IPen TraceThrPen = new Pen(new SolidColorBrush(Color.FromArgb(145, 36, 230, 133)), 1.2);
    private static readonly IPen AttitudePen = new Pen(CyanBrush, 2.4);
    private static readonly Typeface MonoTypeface = new("JetBrains Mono, Cascadia Mono, DejaVu Sans Mono, Consolas, monospace");

    public void SetStrings(UiStrings strings)
    {
        _str = strings;
        InvalidateVisual();
    }

    public void SetDualPkMode(bool on)
    {
        _dualPkMode = on;
        InvalidateVisual();
    }

    public void SetRightPanelMode(string mode)
    {
        _rightPanelMode = mode;
        InvalidateVisual();
    }

    public void SetChartWindowMinutes(int minutes)
    {
        _chartWindowMinutes = Math.Clamp(minutes, 1, 10);
        InvalidateVisual();
    }

    public void UpdateState(string shmPath, bool streaming)
    {
        if (!string.IsNullOrWhiteSpace(shmPath))
            _shmPath = shmPath;
        _streaming = streaming;
        if (streaming && IsEffectivelyVisible)
        {
            EnsureFrameLoop();
        }
        else
        {
            _vsyncHz = 0;
            _drawHz = 0;
            _lastGen = 0;
            PollShm();
            InvalidateVisual();
            EmitHeaderSnapshot();
        }
    }

    protected override void OnAttachedToVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnAttachedToVisualTree(e);
        if (_streaming && IsEffectivelyVisible)
            EnsureFrameLoop();
    }

    private void EnsureFrameLoop()
    {
        if (_loopActive) return;
        var top = TopLevel.GetTopLevel(this);
        if (top == null) return;
        _loopActive = true;
        _rateStartTs = Stopwatch.GetTimestamp();
        _lastHeaderEmitTs = 0;
        top.RequestAnimationFrame(OnAnimationFrame);
    }

    private void OnAnimationFrame(TimeSpan _)
    {
        if (!_streaming || !IsEffectivelyVisible)
        {
            _loopActive = false;
            _vsyncHz = 0;
            _drawHz = 0;
            EmitHeaderSnapshot();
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
        }

        if (_lastHeaderEmitTs == 0 || (double)(nowTs - _lastHeaderEmitTs) / Stopwatch.Frequency >= 0.25)
        {
            _lastHeaderEmitTs = nowTs;
            EmitHeaderSnapshot();
        }

        var top = TopLevel.GetTopLevel(this);
        if (top != null)
            top.RequestAnimationFrame(OnAnimationFrame);
        else
            _loopActive = false;
    }

    private void EmitHeaderSnapshot()
    {
        var drivers = _reader.IsOpen ? _reader.ReadActiveDrivers(_hdr.PrimaryIdx) : (IReadOnlyList<ForzaDriverSummary>)Array.Empty<ForzaDriverSummary>();
        if (!_hasPrimary)
        {
            TelemetryHeaderUpdated?.Invoke(new ForzaHeaderTelemetryUpdate(
                "--", "#334155", "---",
                "FORZA TELEMETRY",
                "FH6 :5555 / FH5 :5300 UDP · 0% Idle CPU",
                0, string.Empty, string.Empty,
                "--", "--", "--%", "0.00 km",
                _streaming ? "AWAITING UDP" : "IDLE",
                "#334155",
                "UDP 0Hz · VSync --",
                drivers));
            return;
        }

        bool imp = _hdr.UseImperial;
        string carTitle = !string.IsNullOrEmpty(_primary.CarName)
            ? _primary.CarName
            : (_primary.CarOrdinal > 0 ? $"Car #{_primary.CarOrdinal}" : "Forza Vehicle");
        string cyl = _primary.Cylinders > 0 ? $" · {_primary.Cylinders}cyl" : "";
        string gameTag = string.IsNullOrEmpty(_primary.GameName) ? "" : $" · {_primary.GameName}";
        string specs = $"{_primary.PowerHp:0} HP · {_primary.TorqueNm:0} Nm · {_primary.DrivetrainText}{cyl}{gameTag}";
        string pos = _primary.RacePosition > 0 ? $"P{_primary.RacePosition}" : "--";
        string lap = _primary.LapNumber >= 0 ? $"{_primary.LapNumber + 1}" : "--";
        string fuel = $"{Math.Clamp(_primary.Fuel * 100f, 0f, 100f):0}%";
        double distVal = imp ? _primary.DistanceM * 0.000621371 : _primary.DistanceM / 1000.0;
        string dist = $"{distVal:0.00} {(imp ? "mi" : "km")}";

        string liveText;
        string liveBg;
        if (!_streaming)
        {
            liveText = "IDLE";
            liveBg = "#334155";
        }
        else if (_primary.IsDemo)
        {
            liveText = string.IsNullOrEmpty(_primary.GameName) ? "DEMO" : $"DEMO · {_primary.GameName}";
            liveBg = "#B45309";
        }
        else if (_primary.IsRaceOn)
        {
            liveText = string.IsNullOrEmpty(_primary.GameName) ? "LIVE" : $"LIVE · {_primary.GameName}";
            liveBg = "#15803D";
        }
        else
        {
            liveText = "PAUSED";
            liveBg = "#0369A1";
        }

        double inHz = _primary.DriverHz > 0.5 ? _primary.DriverHz : _hdr.UdpHz;
        bool hintActive = _autoResetHintUntilMs > Environment.TickCount64;
        if (!hintActive) _autoResetHintUntilMs = 0;
        string rateBadge = hintActive
            ? $"UDP {inHz:0}Hz · VSync {_vsyncHz:0}fps · Draw {_drawHz:0} · {_str.ForzaAutoResetTriggered}"
            : $"UDP {inHz:0}Hz · VSync {_vsyncHz:0}fps · Draw {_drawHz:0}";

        TelemetryHeaderUpdated?.Invoke(new ForzaHeaderTelemetryUpdate(
            _primary.CarClassText,
            _primary.CarClassColorHex,
            _primary.CarPi > 0 ? _primary.CarPi.ToString(CultureInfo.InvariantCulture) : "---",
            carTitle,
            specs,
            _primary.CarOrdinal,
            _primary.Id,
            _primary.Name,
            pos,
            lap,
            fuel,
            dist,
            liveText,
            liveBg,
            rateBadge,
            drivers));
    }

    private bool PollShm()
    {
        if (!_reader.IsOpen && !string.IsNullOrEmpty(_shmPath))
            _reader.Open(_shmPath);
        if (!_reader.IsOpen) return false;
        ulong g = _reader.CurrentGeneration();
        if (g == 0 && !string.IsNullOrEmpty(_shmPath))
        {
            _reader.Close();
            if (!_reader.Open(_shmPath)) return false;
            g = _reader.CurrentGeneration();
        }
        if (g == _lastGen && _lastGen != 0) return false;
        _lastGen = g;
        _hdr = _reader.ReadHeader();
        if (_hdr.AutoResetSeq != _lastAutoResetSeq)
        {
            if (_hdr.AutoResetSeq > 0)
            {
                _autoResetHintUntilMs = Environment.TickCount64 + 4000;
                _lastHeaderEmitTs = 0; // force immediate header refresh for transient hint
            }
            _lastAutoResetSeq = _hdr.AutoResetSeq;
        }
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
            ctx.DrawRectangle(CardBg, BorderPen, new Rect(14, 14, w - 28, h - 28), 10, 10);
            DrawTextCentered(ctx, _str.ForzaWaitingSignal, w * 0.5, h * 0.5 - 14, 15, CyanBrush);
            DrawTextCentered(ctx, _str.ForzaWaitingHint, w * 0.5, h * 0.5 + 14, 11.5, TextDim);
            return;
        }

        const double pad = 10, shiftH = 16, gap = 8;
        DrawShiftBar(ctx, pad, pad, w - pad * 2, shiftH, in _primary);
        double topY = pad + shiftH + 8;
        double bodyH = Math.Max(160, h - topY - pad);

        if (_dualPkMode && _hasSecondary)
        {
            RenderDualPkWorkspace(ctx, pad, topY, w - pad * 2, bodyH, gap);
            return;
        }

        double innerW = w - pad * 2;
        double c0w = Math.Max(175, innerW * 0.26);
        double c1w = Math.Max(220, innerW * 0.39);
        double c2w = Math.Max(160, innerW - c0w - c1w - gap * 2);

        double gH = bodyH * 0.44;
        DrawGMeter(ctx, pad, topY, c0w, gH, in _primary);
        DrawDynamicsCard(ctx, pad, topY + gH + gap, c0w, bodyH - gH - gap, in _primary, _hdr.UseImperial);

        double c1x = pad + c0w + gap;
        double gaugeH = bodyH * 0.45;
        double tireH = bodyH * 0.35;
        double pedalH = bodyH - gaugeH - tireH - gap * 2;
        DrawGauge(ctx, c1x, topY, c1w, gaugeH, in _primary, _hdr.UseImperial, CyanBrush, RpmCyanPen);
        DrawTires(ctx, c1x, topY + gaugeH + gap, c1w, tireH, in _primary);
        DrawPedalsAndSteer(ctx, c1x, topY + gaugeH + tireH + gap * 2, c1w, pedalH, in _primary);

        double c2x = c1x + c1w + gap;
        switch (_rightPanelMode)
        {
            case "map":
                DrawTrack(ctx, c2x, topY, c2w, bodyH, false);
                break;
            case "chart":
                DrawTrace(ctx, c2x, topY, c2w, bodyH, _hdr.UseImperial);
                break;
            case "pro":
                DrawAttitudeProLab(ctx, c2x, topY, c2w, bodyH, in _primary, _hdr.UseImperial);
                break;
            default:
                double mapH = bodyH * 0.50;
                DrawTrack(ctx, c2x, topY, c2w, mapH, false);
                DrawTrace(ctx, c2x, topY + mapH + gap, c2w, bodyH - mapH - gap, _hdr.UseImperial);
                break;
        }
    }

    private void RenderDualPkWorkspace(DrawingContext ctx, double x, double y, double w, double h, double gap)
    {
        bool imp = _hdr.UseImperial;
        string unit = imp ? "mph" : "km/h";
        float sa = imp ? _primary.SpeedMph : _primary.SpeedKph;
        float sb = imp ? _secondary.SpeedMph : _secondary.SpeedKph;
        float delta = sa - sb;
        double dx = _primary.PosX - _secondary.PosX;
        double dy = _primary.PosY - _secondary.PosY;
        double dz = _primary.PosZ - _secondary.PosZ;
        double spacingM = Math.Sqrt(dx * dx + dy * dy + dz * dz);

        double bh = 54;
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, bh), 8, 8);
        double ratio = Math.Clamp((delta / 60.0) * 0.5 + 0.5, 0.06, 0.94);
        double bw = w - 24;
        ctx.DrawRectangle(RedBBrush, null, new Rect(x + 12, y + 34, bw * ratio, 10));
        ctx.DrawRectangle(BlueABrush, null, new Rect(x + 12 + bw * ratio, y + 34, bw * (1 - ratio), 10));
        DrawText(ctx, $"A {_primary.Name} · {sa:0} {unit}", x + 12, y + 9, 11.5, RedBBrush);
        DrawTextCentered(ctx, $"Δ {(delta >= 0 ? "+" : "")}{delta:0.0} {unit}  |  {spacingM:0.0} m", x + w * 0.5, y + 16, 11.5, LimeBrush);
        DrawTextRight(ctx, $"B {_secondary.Name} · {sb:0} {unit}", x + w - 12, y + 9, 11.5, BlueABrush);

        double y2 = y + bh + gap;
        double remH = h - bh - gap;
        double leftW = w * 0.56;
        double rightW = w - leftW - gap;

        double gaugeH = remH * 0.60;
        double hw = (leftW - gap) * 0.5;
        DrawGauge(ctx, x, y2, hw, gaugeH, in _primary, imp, RedBBrush, RpmRedPen);
        DrawGauge(ctx, x + hw + gap, y2, hw, gaugeH, in _secondary, imp, BlueABrush, RpmBluePen);
        DrawPedalsAndSteer(ctx, x, y2 + gaugeH + gap, hw, remH - gaugeH - gap, in _primary);
        DrawPedalsAndSteer(ctx, x + hw + gap, y2 + gaugeH + gap, hw, remH - gaugeH - gap, in _secondary);

        double rx = x + leftW + gap;
        double mapH = remH * 0.60;
        DrawTrack(ctx, rx, y2, rightW, mapH, true);
        DrawTrace(ctx, rx, y2 + mapH + gap, rightW, remH - mapH - gap, imp);
    }

    private static void DrawShiftBar(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        float rpmNorm = d.MaxRpm > 1 ? Math.Clamp(d.Rpm / d.MaxRpm, 0, 1.05f) : 0;
        double gap = 3.5;
        double cw = Math.Max(2, (w - gap * 23) / 24);
        for (int i = 0; i < 24; i++)
        {
            float frac = (i + 0.5f) / 24f;
            IBrush br = (rpmNorm >= frac && d.IsRaceOn)
                ? (frac < 0.65f ? GreenBrush : frac < 0.86f ? AmberBrush : RedBBrush)
                : LedOffBrush;
            ctx.DrawRectangle(br, null, new Rect(x + i * (cw + gap), y, cw, h), 2, 2);
        }
    }

    private static void DrawGauge(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d, bool imperial, IBrush accent, IPen accentPen)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        float rpmNorm = d.MaxRpm > 1 ? Math.Clamp(d.Rpm / d.MaxRpm, 0, 1) : 0;
        double cx = x + w * 0.5, cy = y + h * 0.49;
        double r = Math.Max(28, Math.Min(w * 0.37, h * 0.39));
        DrawArc(ctx, cx, cy, r, 145, 250, RpmBgPen);
        IPen arcPen = rpmNorm > 0.88f ? RpmRedPen : rpmNorm > 0.72f ? RpmAmberPen : accentPen;
        DrawArc(ctx, cx, cy, r, 145, 250 * rpmNorm, arcPen);

        float spd = imperial ? d.SpeedMph : d.SpeedKph;
        DrawTextCentered(ctx, $"{spd:0}", cx, cy - 10, 32, TextHi);
        DrawTextCentered(ctx, imperial ? "mph" : "km/h", cx, cy + 16, 10.5, TextDim);
        DrawTextCentered(ctx, d.GearText, cx, cy + 36, 20, accent);

        DrawText(ctx, $"RPM {d.Rpm:0}/{d.MaxRpm:0}", x + 10, y + h - 20, 10, TextDim);
        DrawTextRight(ctx, $"{d.BoostBar:0.00} bar", x + w - 10, y + h - 20, 10, CyanBrush);
    }

    private void DrawDynamicsCard(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d, bool imperial)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, _str.ForzaTimingDynamics, x + 10, y + 7, 10, TextDim);

        double rowY = y + 24;
        double step = Math.Max(16, (h - 54) / 7.0);
        string unit = imperial ? "mph" : "km/h";
        float topSpd = imperial ? d.TopSpeedKph * 0.621371f : d.TopSpeedKph;

        string accelLabel = imperial ? "0-60 mph" : "0-100";
        string accelVal = d.AccelResultS > 0.01f
            ? $"{d.AccelResultS:0.00}s"
            : (d.AccelPhase == 2 ? "RUN..." : (d.AccelPhase == 1 ? "READY" : "--"));

        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaTopSpeed, $"{topSpd:0.0} {unit}", LimeBrush); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, accelLabel, accelVal, CyanBrush); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaPeakG, $"{d.PeakG:0.00} G", AmberBrush); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaDriftPeak, $"{Math.Abs(d.DriftDeg):0.0}° / {d.PeakDriftDeg:0.0}°", CyanBrush); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaAirCurPeak, $"{d.AirCurrentS:0.00}s / {d.AirBestS:0.00}s", TextHi); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaBestLap, ForzaDriverSnapshot.FormatLapTime(d.BestLapS), GreenBrush); rowY += step;
        DrawKvRow(ctx, x + 10, rowY, w - 20, _str.ForzaCurLap, ForzaDriverSnapshot.FormatLapTime(d.CurrentLapS), TextHi);

        double py = y + h - 22;
        double px = x + 10;
        px += DrawPill(ctx, px, py, "ABS", d.AbsLock, RedBBrush) + 5;
        px += DrawPill(ctx, px, py, "SPIN", d.WheelSpin, AmberBrush) + 5;
        px += DrawPill(ctx, px, py, "AIR", d.IsAirborne, CyanBrush) + 5;
        DrawPill(ctx, px, py, "HIT", d.ImpactActive, RedBBrush);
    }

    private static void DrawKvRow(DrawingContext ctx, double x, double y, double w, string k, string v, IBrush vBrush)
    {
        DrawText(ctx, k, x, y, 9.5, TextDim);
        DrawTextRight(ctx, v, x + w, y, 10, vBrush);
    }

    private static double DrawPill(DrawingContext ctx, double x, double y, string label, bool active, IBrush color)
    {
        double pw = label.Length * 7.2 + 12;
        ctx.DrawRectangle(active ? color : SubCardBg, active ? null : BorderPen, new Rect(x, y, pw, 16), 4, 4);
        DrawText(ctx, label, x + 6, y + 2, 9.5, active ? BgDark : TextDim);
        return pw;
    }

    private void DrawTires(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, _str.ForzaTiresTitle, x + 10, y + 6, 9.5, TextDim);
        double tw = (w - 28) * 0.5;
        double th = Math.Max(32, (h - 52) * 0.5);
        for (int i = 0; i < 4; i++)
        {
            double tx = x + 10 + (i % 2) * (tw + 8);
            double ty = y + 22 + (i / 2) * (th + 6);
            string lbl = i switch { 0 => _str.ForzaFl, 1 => _str.ForzaFr, 2 => _str.ForzaRl, _ => _str.ForzaRr };
            float temp = i switch { 0 => d.TireTempC0, 1 => d.TireTempC1, 2 => d.TireTempC2, _ => d.TireTempC3 };
            float slip = i switch { 0 => d.TireSlip0, 1 => d.TireSlip1, 2 => d.TireSlip2, _ => d.TireSlip3 };
            float susp = i switch { 0 => d.TireSusp0, 1 => d.TireSusp1, 2 => d.TireSusp2, _ => d.TireSusp3 };
            float wear = i switch { 0 => d.TireWear0, 1 => d.TireWear1, 2 => d.TireWear2, _ => d.TireWear3 };
            int tier = TireTier(temp);
            ctx.DrawRectangle(TireFills[tier], TirePens[tier], new Rect(tx, ty, tw, th), 6, 6);
            DrawText(ctx, $"{lbl} {temp:0}°C", tx + 6, ty + 4, 10, TextHi);
            string sub = d.HasWear ? $"S:{slip:0.00} W:{wear * 100:0}%" : $"S:{slip:0.00}";
            DrawText(ctx, sub, tx + 6, ty + 18, 9, TextDim);
            double sh = Math.Max(2, (th - 8) * Math.Clamp(susp, 0, 1));
            ctx.DrawRectangle(TireBarBrushes[tier], null, new Rect(tx + tw - 8, ty + th - 4 - sh, 4, sh));
        }
        DrawText(ctx, $"{d.PowerHp:0} HP · {d.TorqueNm:0} Nm · {_str.ForzaFuel} {d.Fuel * 100:0}%", x + 10, y + h - 18, 9.5, CyanBrush);
    }

    private void DrawGMeter(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, $"G ({d.GLat:+0.00;-0.00} / {d.GLong:+0.00;-0.00}G)", x + 10, y + 6, 9.5, TextDim);
        double cx = x + w * 0.5, cy = y + h * 0.55;
        double r = Math.Max(20, Math.Min(w * 0.37, h * 0.37));
        ctx.DrawEllipse(SubCardBg, BorderPen, new Point(cx, cy), r, r);
        ctx.DrawEllipse(null, GridPen, new Point(cx, cy), r * 0.5, r * 0.5);
        ctx.DrawLine(GridPen, new Point(cx - r, cy), new Point(cx + r, cy));
        ctx.DrawLine(GridPen, new Point(cx, cy - r), new Point(cx, cy + r));
        int len = Math.Min(_gTrailLen, GTrailBrushes.Length);
        for (int i = 0; i < len; i++)
        {
            int lutIdx = Math.Clamp((i + 1) * GTrailBrushes.Length / Math.Max(1, len) - 1, 0, GTrailBrushes.Length - 1);
            double px = cx + Math.Clamp(_gTrail[i].GLat / 2.5f, -1, 1) * r;
            double py = cy - Math.Clamp(_gTrail[i].GLong / 2.5f, -1, 1) * r;
            ctx.DrawEllipse(GTrailBrushes[lutIdx], null, new Point(px, py), 2.2, 2.2);
        }
        double dx = cx + Math.Clamp(d.GLat / 2.5f, -1, 1) * r;
        double dy = cy - Math.Clamp(d.GLong / 2.5f, -1, 1) * r;
        ctx.DrawEllipse(AmberBrush, null, new Point(dx, dy), 5, 5);
    }

    private void DrawPedalsAndSteer(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        double sx = x + 10, sy = y + 8, sw = w - 20, sh = 8;
        ctx.DrawRectangle(LedOffBrush, null, new Rect(sx, sy, sw, sh), 3, 3);
        double mid = sx + sw * 0.5;
        double steerFrac = Math.Clamp(d.Steer, -1f, 1f);
        if (steerFrac >= 0)
            ctx.DrawRectangle(CyanBrush, null, new Rect(mid, sy, sw * 0.5 * steerFrac, sh), 3, 3);
        else
            ctx.DrawRectangle(CyanBrush, null, new Rect(mid + sw * 0.5 * steerFrac, sy, sw * 0.5 * (-steerFrac), sh), 3, 3);

        double barTop = sy + sh + 8;
        double bh = Math.Max(14, h - (barTop - y) - 18);
        double bw = Math.Max(14, (w - 44) / 4.0);
        for (int i = 0; i < 4; i++)
        {
            float val = i switch { 0 => d.Throttle, 1 => d.Brake, 2 => d.Clutch, _ => d.Handbrake };
            string lbl = i switch { 0 => _str.ForzaThr, 1 => _str.ForzaBrk, 2 => _str.ForzaClu, _ => _str.ForzaHbk };
            double bx = x + 10 + i * (bw + 8);
            ctx.DrawRectangle(LedOffBrush, null, new Rect(bx, barTop, bw, bh), 3, 3);
            double fh = bh * Math.Clamp(val, 0, 1);
            if (fh > 0.5)
                ctx.DrawRectangle(PedalBrushes[i], null, new Rect(bx, barTop + bh - fh, bw, fh), 3, 3);
            DrawTextCentered(ctx, lbl, bx + bw * 0.5, barTop + bh + 8, 9, TextDim);
        }
    }

    private void DrawTrack(DrawingContext ctx, double x, double y, double w, double h, bool dual)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, dual ? _str.ForzaDualTrackTitle : _str.ForzaTrackTitle, x + 10, y + 6, 9.5, TextDim);
        if (!_boundsAValid || _trackALen < 2) return;
        float minX = _minXa, maxX = _maxXa, minZ = _minZa, maxZ = _maxZa;
        if (dual && _boundsBValid)
        {
            minX = Math.Min(minX, _minXb); maxX = Math.Max(maxX, _maxXb);
            minZ = Math.Min(minZ, _minZb); maxZ = Math.Max(maxZ, _maxZb);
        }
        double sx = Math.Max(10, maxX - minX), sz = Math.Max(10, maxZ - minZ);
        double sc = Math.Min((w - 28) / sx, (h - 36) / sz);
        double cy = y + 14 + (h - 14) * 0.5;
        Point Map(float px, float pz) => new(x + w * 0.5 + (px - (minX + maxX) * 0.5) * sc, cy + (pz - (minZ + maxZ) * 0.5) * sc);
        DrawPoly(ctx, _trackA, _trackALen, Map, dual ? TrackRedPen : TrackCyanPen);
        ctx.DrawEllipse(dual ? RedBBrush : GreenBrush, null, Map(_primary.PosX, _primary.PosZ), 4.8, 4.8);
        if (dual && _hasSecondary && _trackBLen >= 2)
        {
            DrawPoly(ctx, _trackB, _trackBLen, Map, TrackBluePen);
            ctx.DrawEllipse(BlueABrush, null, Map(_secondary.PosX, _secondary.PosZ), 4.8, 4.8);
        }
    }

    private void DrawTrace(DrawingContext ctx, double x, double y, double w, double h, bool imperial)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, $"SPEED / RPM / THR ({_chartWindowMinutes}m)", x + 10, y + 6, 9.5, TextDim);
        if (_traceLen < 2) return;

        float latestT = _trace[_traceLen - 1].TSec;
        float windowSec = _chartWindowMinutes * 60f;
        int startIdx = 0;
        for (int i = 0; i < _traceLen; i++)
        {
            if (latestT - _trace[i].TSec <= windowSec)
            {
                startIdx = i;
                break;
            }
        }
        int span = _traceLen - startIdx;
        if (span < 2) return;

        double gx = x + 10, gy = y + 22, gw = w - 20, gh = h - 32;
        ctx.DrawLine(GridPen, new Point(gx, gy + gh * 0.25), new Point(gx + gw, gy + gh * 0.25));
        ctx.DrawLine(GridPen, new Point(gx, gy + gh * 0.50), new Point(gx + gw, gy + gh * 0.50));
        ctx.DrawLine(GridPen, new Point(gx, gy + gh * 0.75), new Point(gx + gw, gy + gh * 0.75));

        float maxSpd = imperial ? 240f : 380f;
        var spGeo = new StreamGeometry();
        var rpmGeo = new StreamGeometry();
        var thrGeo = new StreamGeometry();
        using (var sc = spGeo.Open())
        using (var rc = rpmGeo.Open())
        using (var tc = thrGeo.Open())
        {
            for (int i = 0; i < span; i++)
            {
                ref readonly ForzaTracePoint tp = ref _trace[startIdx + i];
                double px = gx + gw * (i / (double)(span - 1));
                float sv = imperial ? tp.SpeedKph * 0.621371f : tp.SpeedKph;
                double sy = gy + gh * (1 - Math.Clamp(sv / maxSpd, 0, 1));
                double ry = gy + gh * (1 - Math.Clamp(tp.RpmNorm, 0, 1));
                double ty = gy + gh * (1 - Math.Clamp(tp.Throttle, 0, 1));
                if (i == 0)
                {
                    sc.BeginFigure(new Point(px, sy), false);
                    rc.BeginFigure(new Point(px, ry), false);
                    tc.BeginFigure(new Point(px, ty), false);
                }
                else
                {
                    sc.LineTo(new Point(px, sy));
                    rc.LineTo(new Point(px, ry));
                    tc.LineTo(new Point(px, ty));
                }
            }
        }
        ctx.DrawGeometry(null, TraceThrPen, thrGeo);
        ctx.DrawGeometry(null, TraceRpmPen, rpmGeo);
        ctx.DrawGeometry(null, TrackCyanPen, spGeo);
    }

    private void DrawAttitudeProLab(DrawingContext ctx, double x, double y, double w, double h, in ForzaDriverSnapshot d, bool imperial)
    {
        ctx.DrawRectangle(CardBg, BorderPen, new Rect(x, y, w, h), 8, 8);
        DrawText(ctx, _str.ForzaProLabTitle, x + 10, y + 6, 9.5, TextDim);

        double cx = x + w * 0.5, cy = y + h * 0.34;
        double r = Math.Max(28, Math.Min(w * 0.34, h * 0.24));
        ctx.DrawEllipse(SubCardBg, BorderPen, new Point(cx, cy), r, r);
        ctx.DrawEllipse(null, GridPen, new Point(cx, cy), r * 0.5, r * 0.5);
        double roll = d.RollDeg * Math.PI / 180.0;
        double po = Math.Clamp(d.PitchDeg / 30.0f, -1, 1) * r * 0.65;
        ctx.DrawLine(AttitudePen,
            new Point(cx - Math.Cos(roll) * r * 0.9, cy + po - Math.Sin(roll) * r * 0.9),
            new Point(cx + Math.Cos(roll) * r * 0.9, cy + po + Math.Sin(roll) * r * 0.9));
        ctx.DrawLine(GridPen, new Point(cx - 10, cy), new Point(cx + 10, cy));

        double ry = cy + r + 16;
        double step = 18;
        DrawKvRow(ctx, x + 12, ry, w - 24, "PITCH / ROLL", $"{d.PitchDeg:+0.0;-0.0}° / {d.RollDeg:+0.0;-0.0}°", CyanBrush); ry += step;
        DrawKvRow(ctx, x + 12, ry, w - 24, "YAW", $"{d.YawDeg:0.0}°", TextHi); ry += step;
        DrawKvRow(ctx, x + 12, ry, w - 24, "DRIFT", $"{d.DriftDeg:+0.0;-0.0}°", AmberBrush); ry += step;
        DrawKvRow(ctx, x + 12, ry, w - 24, "BALANCE", $"{d.Balance:+0.00;-0.00}", LimeBrush); ry += step;
        DrawKvRow(ctx, x + 12, ry, w - 24, "VERT G", $"{d.GVert:+0.00;-0.00} G", TextHi); ry += step;
        string elev = imperial ? $"{d.PosY * 3.28084f:0.0} ft" : $"{d.PosY:0.0} m";
        DrawKvRow(ctx, x + 12, ry, w - 24, "ALTITUDE", elev, TextDim);
    }

    private static void DrawArc(DrawingContext ctx, double cx, double cy, double r, double startDeg, double sweepDeg, IPen pen)
    {
        if (sweepDeg <= 0.5) return;
        const int steps = 36;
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

    private static int TireTier(float c) => c < 60 ? 0 : c < 85 ? 1 : c < 105 ? 2 : 3;

    private static void DrawText(DrawingContext ctx, string text, double x, double y, double size, IBrush brush)
    {
        var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, MonoTypeface, size, brush);
        ctx.DrawText(ft, new Point(x, y));
    }

    private static void DrawTextCentered(DrawingContext ctx, string text, double cx, double cy, double size, IBrush brush)
    {
        var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, MonoTypeface, size, brush);
        ctx.DrawText(ft, new Point(cx - ft.Width * 0.5, cy - ft.Height * 0.5));
    }

    private static void DrawTextRight(DrawingContext ctx, string text, double rx, double y, double size, IBrush brush)
    {
        var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, MonoTypeface, size, brush);
        ctx.DrawText(ft, new Point(rx - ft.Width, y));
    }

    protected override void OnDetachedFromVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnDetachedFromVisualTree(e);
        _streaming = false;
        _reader.Dispose();
    }
}
