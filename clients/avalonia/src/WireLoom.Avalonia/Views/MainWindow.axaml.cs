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

        // Tunnel KeyDown on composer: Enter sends ONLY when Shift is not pressed and text is not composing.
        ComposerBox.AddHandler(KeyDownEvent, OnComposerKeyDown, RoutingStrategies.Tunnel);
        ComposerBox.AddHandler(TextInputEvent, OnTextInputLogged, RoutingStrategies.Tunnel);
        ImeSingleBox.AddHandler(TextInputEvent, OnTextInputLogged, RoutingStrategies.Tunnel);
        ImeMultiBox.AddHandler(TextInputEvent, OnTextInputLogged, RoutingStrategies.Tunnel);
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
            // When IME composition is active in Avalonia, TextInputMethodClient owns Enter;
            // we only intercept bare Enter to send when not composing.
            if (ComposerBox.Text is { Length: > 0 })
            {
                e.Handled = true;
                _ = vm.SendMessageCommand.ExecuteAsync(null);
            }
        }
    }

    private void OnTextInputLogged(object? sender, TextInputEventArgs e)
    {
        if (DataContext is not MainWindowViewModel vm || string.IsNullOrEmpty(e.Text))
        {
            return;
        }

        vm.ImeCommitCount++;
        vm.LogImeEvent($"COMMIT: \"{e.Text}\"");
    }
}
