using Avalonia;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Markup.Xaml;
using WireLoom.Avalonia.Ipc;
using WireLoom.Avalonia.ViewModels;
using WireLoom.Avalonia.Views;

namespace WireLoom.Avalonia;

public partial class App : Application
{
    public override void Initialize()
    {
        AvaloniaXamlLoader.Load(this);
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
            string socketPath = ResolveSocketArg(desktop.Args) ?? WireLoomIpcClient.GetDefaultSocketPath();
            MainWindowViewModel vm = new(socketPath);
            MainWindow window = new() { DataContext = vm };
            desktop.MainWindow = window;
            desktop.Exit += (_, _) =>
            {
                try
                {
                    Task.Run(async () => await vm.DisposeAsync().ConfigureAwait(false))
                        .Wait(TimeSpan.FromMilliseconds(500));
                }
                catch
                {
                    // Best-effort cleanup on exit; never block UI shutdown.
                }
            };
            _ = vm.InitializeAsync();
        }

        base.OnFrameworkInitializationCompleted();
    }

    private static string? ResolveSocketArg(string[]? args)
    {
        if (args is null)
        {
            return null;
        }
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (string.Equals(args[i], "--socket", StringComparison.Ordinal))
            {
                return args[i + 1];
            }
        }
        return null;
    }
}
