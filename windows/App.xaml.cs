using Microsoft.UI.Xaml;

namespace Aetheryte.Windows;

public partial class App : Application
{
    private static MainWindow? s_window;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        s_window = new MainWindow(Environment.GetCommandLineArgs().Skip(1).ToArray());
        s_window.Activate();
    }

    /// <summary>Runs on a background thread when a second launch redirects to this process.</summary>
    internal static void Relaunch(string[] args)
    {
        var window = s_window;
        window?.DispatcherQueue.TryEnqueue(() => window.Relaunch(args));
    }
}
