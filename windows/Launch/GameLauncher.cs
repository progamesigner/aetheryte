using System.Diagnostics;

namespace Aetheryte.Windows;

internal sealed record GameLaunch(string Executable, string WorkingDir, IReadOnlyList<string> Args);

internal interface IRunningGame
{
    uint Pid { get; }

    /// <summary>The exit code, or -1 when it cannot be read.</summary>
    Task<int> WaitForExitAsync();

    /// <summary>Waits until the game creates a visible main window, or returns 0 on exit/timeout.</summary>
    Task<nint> WaitForWindowAsync(TimeSpan timeout, CancellationToken cancellationToken = default);
}

/// <summary>Starts the game process; tests pass one that never spawns anything.</summary>
internal interface IGameLauncher
{
    /// <summary>Throws when the process cannot be started.</summary>
    IRunningGame Start(GameLaunch launch);
}

internal sealed class ProcessGameLauncher : IGameLauncher
{
    public IRunningGame Start(GameLaunch launch)
    {
        // UseShellExecute breaks the game out of the MSIX package VFS context.
        var process = Process.Start(new ProcessStartInfo
        {
            FileName = launch.Executable,
            WorkingDirectory = launch.WorkingDir,
            Arguments = string.Join(" ", launch.Args.Select(a => a.Contains(' ') ? $"\"{a}\"" : a)),
            UseShellExecute = true,
        }) ?? throw new InvalidOperationException(Words.T("error.game_process"));
        return new RunningProcess(process);
    }

    private sealed class RunningProcess(Process process) : IRunningGame
    {
        public uint Pid { get; } = (uint)process.Id;

        public async Task<int> WaitForExitAsync()
        {
            try
            {
                using (process)
                {
                    await process.WaitForExitAsync();
                    return process.ExitCode;
                }
            }
            catch
            {
                // The process may have exited before monitoring attached.
                return -1;
            }
        }

        public async Task<nint> WaitForWindowAsync(TimeSpan timeout, CancellationToken cancellationToken = default)
        {
            var deadline = DateTime.UtcNow + timeout;
            try
            {
                while (!cancellationToken.IsCancellationRequested && !process.HasExited)
                {
                    process.Refresh();
                    if (process.MainWindowHandle is var hwnd && hwnd != 0) return hwnd;
                    if (DateTime.UtcNow >= deadline) break;
                    await Task.Delay(100, cancellationToken);
                }
            }
            catch (OperationCanceledException) { }
            catch (InvalidOperationException) { }
            return 0;
        }
    }
}
