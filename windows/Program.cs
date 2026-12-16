using System.Runtime.InteropServices;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;
using Windows.ApplicationModel.Activation;

namespace Aetheryte.Windows;

/// <summary>Keeps one launcher: a second start hands its arguments to the first one and exits.</summary>
public static partial class Program
{
    private const uint Infinite = 0xFFFFFFFF;

    [STAThread]
    private static int Main()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        var primary = AppInstance.FindOrRegisterForKey("main");
        if (!primary.IsCurrent)
        {
            Redirect(primary);
            return 0;
        }
        primary.Activated += (_, args) => App.Relaunch(LaunchArgs(args));
        Application.Start(_ignored =>
        {
            SynchronizationContext.SetSynchronizationContext(
                new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            _ = new App();
        });
        return 0;
    }

    /// <summary>Blocks without pumping into a XAML loop that this process never starts.</summary>
    private static void Redirect(AppInstance primary)
    {
        var args = AppInstance.GetCurrent().GetActivatedEventArgs();
        AllowSetForegroundWindow(primary.ProcessId);
        var done = CreateEventW(0, true, false, null);
        Task.Run(() =>
        {
            primary.RedirectActivationToAsync(args).AsTask().Wait();
            SetEvent(done);
        });
        CoWaitForMultipleObjects(0, Infinite, 1, [done], out _);
        CloseHandle(done);
    }

    private static string[] LaunchArgs(AppActivationArguments args) => args.Data switch
    {
        IProtocolActivatedEventArgs protocol => [protocol.Uri.AbsoluteUri],
        ILaunchActivatedEventArgs launch => SplitCommandLine(launch.Arguments),
        _ => [],
    };

    private static string[] SplitCommandLine(string commandLine)
    {
        if (string.IsNullOrWhiteSpace(commandLine)) return [];
        var argv = CommandLineToArgvW(commandLine, out var count);
        if (argv == 0) return [];
        try
        {
            var args = new string[count];
            for (var i = 0; i < count; i++)
            {
                args[i] = Marshal.PtrToStringUni(Marshal.ReadIntPtr(argv, i * IntPtr.Size)) ?? "";
            }
            // Some launches include the executable itself first.
            return args.Length > 0 && args[0].EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                ? args[1..]
                : args;
        }
        finally
        {
            LocalFree(argv);
        }
    }

    [LibraryImport("kernel32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CreateEventW(nint attributes, [MarshalAs(UnmanagedType.Bool)] bool manualReset,
        [MarshalAs(UnmanagedType.Bool)] bool initialState, string? name);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetEvent(nint handle);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseHandle(nint handle);

    [LibraryImport("kernel32.dll")]
    private static partial nint LocalFree(nint memory);

    [LibraryImport("ole32.dll")]
    private static partial int CoWaitForMultipleObjects(uint flags, uint timeout, uint count, nint[] handles,
        out uint index);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AllowSetForegroundWindow(uint processId);

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint CommandLineToArgvW(string commandLine, out int count);
}
