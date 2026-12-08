using Microsoft.UI.Xaml;

namespace Aetheryte.Windows;

public partial class App : Application
{
    private Window? _window;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _window = new MainWindow(Environment.GetCommandLineArgs().Skip(1).ToArray());
        _window.Activate();
    }
}
