using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using WireLoom.Avalonia.ViewModels;

namespace WireLoom.Avalonia.Views;

public partial class MainWindow : Window
{
    public MainWindow()
    {
        InitializeComponent();

        Opened += (_, _) => UpdateDiagnostics();
        ScalingChanged += (_, _) => UpdateDiagnostics();
        SizeChanged += (_, _) => UpdateDiagnostics();

        // Tunnel KeyDown on composer: Enter sends ONLY when Shift is not pressed.
        ComposerBox.AddHandler(KeyDownEvent, OnComposerKeyDown, RoutingStrategies.Tunnel);
    }

    private void UpdateDiagnostics()
    {
        if (DataContext is not MainWindowViewModel vm)
        {
            return;
        }

        string platform = OperatingSystem.IsLinux()
            ? (Environment.GetEnvironmentVariable("WAYLAND_DISPLAY") is { Length: > 0 } ? "Linux Wayland" : "Linux X11")
            : OperatingSystem.IsWindows() ? "Windows Win32" : "Desktop";
        vm.UpdateScalingDiagnostics(RenderScaling, Bounds.Width, Bounds.Height, platform);
    }

    private void OnComposerKeyDown(object? sender, KeyEventArgs e)
    {
        if (DataContext is not MainWindowViewModel vm)
        {
            return;
        }

        if (e.Key == Key.Enter && !e.KeyModifiers.HasFlag(KeyModifiers.Shift))
        {
            if (ComposerBox.Text is { Length: > 0 })
            {
                e.Handled = true;
                _ = vm.SendMessageCommand.ExecuteAsync(null);
            }
        }
    }
}
