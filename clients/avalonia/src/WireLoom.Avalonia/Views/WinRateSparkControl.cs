using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using WireLoom.Avalonia.Ui;

namespace WireLoom.Avalonia.Views;

/// <summary>
/// Pure vector win-rate sparkline for game review & live evaluation history.
/// </summary>
public sealed class WinRateSparkControl : Control
{
    private double[] _curve = [];
    private Color _accentColor = Color.Parse(ThemeTokens.DefaultGraphiteHex);

    public void UpdateCurve(IReadOnlyList<double> curve, Color accentColor)
    {
        _curve = [.. curve];
        _accentColor = accentColor;
        InvalidateVisual();
    }

    public override void Render(DrawingContext ctx)
    {
        base.Render(ctx);
        double w = Bounds.Width;
        double h = Bounds.Height;
        if (w < 10 || h < 10) return;

        ctx.FillRectangle(new SolidColorBrush(Color.Parse("#121212")), new Rect(0, 0, w, h), 4);
        ctx.DrawLine(new Pen(new SolidColorBrush(Color.FromArgb(40, 255, 255, 255)), 1.0), new Point(0, h * 0.5), new Point(w, h * 0.5));

        if (_curve.Length < 2) return;

        var geo = new StreamGeometry();
        using (var gc = geo.Open())
        {
            for (int i = 0; i < _curve.Length; i++)
            {
                double x = (double)i / (_curve.Length - 1) * w;
                double v = Math.Clamp(_curve[i], 0.0, 1.0);
                double y = (1.0 - v) * (h - 8.0) + 4.0;
                if (i == 0) gc.BeginFigure(new Point(x, y), false);
                else gc.LineTo(new Point(x, y));
            }
        }
        ctx.DrawGeometry(null, new Pen(new SolidColorBrush(_accentColor), 2.0, lineJoin: PenLineJoin.Round), geo);
    }
}
