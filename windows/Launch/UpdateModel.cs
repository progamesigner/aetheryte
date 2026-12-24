using System.Diagnostics;
using System.Globalization;
using System.Text.Json;

namespace Aetheryte.Windows;

/// <summary>The core's update calls; both block on the network.</summary>
internal interface IUpdateCore
{
    string UpdateCheckJson(string requestJson);

    /// <summary>Blocks until the download ends; <paramref name="onProgress"/> runs on the calling thread.</summary>
    string UpdateDownloadJson(string requestJson, Action<string> onProgress);
}

/// <summary>Starts the downloaded installer; the launcher exits right after.</summary>
internal interface IInstallerRunner
{
    void Run(string setupPath, bool relaunch);
}

/// <summary>Inno Setup without any window: it closes the launcher if needed and reopens it on request.</summary>
internal sealed class InnoSetupRunner : IInstallerRunner
{
    public void Run(string setupPath, bool relaunch)
    {
        var arguments = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS";
        Process.Start(new ProcessStartInfo(setupPath, relaunch ? arguments + " /relaunch=1" : arguments)
        {
            UseShellExecute = false,
        });
    }
}

/// <summary>A newer launcher, from the core's signed update manifest.</summary>
internal sealed record UpdateInfo(
    string Version, string NotesUrl, IReadOnlyDictionary<string, IReadOnlyList<string>> Notes, string? FileJson, long Size)
{
    /// <summary>The notes in this language, else in the first one there is.</summary>
    public IReadOnlyList<string> Highlights(string language) =>
        Notes.TryGetValue(language, out var own) ? own
            : Notes.OrderBy(note => note.Key, StringComparer.Ordinal).Select(note => note.Value).FirstOrDefault() ?? [];
}

internal enum UpdateStage
{
    None,
    Available,
    Downloading,
    /// <summary>Downloaded and verified: installs on restart or quit.</summary>
    Ready,
}

/// <summary>The title bar's update pill and its flyout: checks, downloads and installs on quit.</summary>
internal sealed class UpdateModel
{
    private const string LastCheckKey = "lastUpdateCheck";

    private readonly IUpdateCore _core;
    private readonly IInstallerRunner _runner;
    private readonly ISettingsStore _settings;
    private readonly Func<DateTimeOffset> _now;
    private readonly string _fileKey;
    private readonly string _cacheDir;
    private readonly SynchronizationContext? _context;
    private string? _setupPath;
    private bool _handedOff;

    public UpdateModel(
        IUpdateCore core,
        IInstallerRunner runner,
        ISettingsStore settings,
        string fileKey,
        string cacheDir,
        string currentVersion,
        bool portable,
        Func<DateTimeOffset>? now = null)
    {
        _core = core;
        _runner = runner;
        _settings = settings;
        _now = now ?? (() => DateTimeOffset.Now);
        LastChecked = DateTimeOffset.TryParse(
            settings.GetString(LastCheckKey), CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var at)
            ? at
            : null;
        _fileKey = fileKey;
        _cacheDir = cacheDir;
        CurrentVersion = currentVersion;
        Portable = portable;
        _context = SynchronizationContext.Current;
    }

    public event Action? Changed;

    public UpdateStage Stage { get; private set; }
    public UpdateInfo? Info { get; private set; }
    public long Downloaded { get; private set; }
    public Message? Failure { get; private set; }
    /// <summary>"稍後" folds the pill to an icon until the next launch.</summary>
    public bool Collapsed { get; private set; }
    public string CurrentVersion { get; }
    /// <summary>A portable copy has no installer to run: the release page has its zip.</summary>
    public bool Portable { get; }

    public bool Checking { get; private set; }
    /// <summary>The last check that read a verified manifest; kept across launches.</summary>
    public DateTimeOffset? LastChecked { get; private set; }
    /// <summary>This session's failed check, as the core's kind; cleared by the next good one.</summary>
    public string? CheckFailure { get; private set; }
    public DateTimeOffset? LastAttempt { get; private set; }

    public double Fraction => Info is { Size: > 0 } info ? Math.Min(1, (double)Downloaded / info.Size) : 0;

    /// <summary>Asks the core once; the pill stays hidden on a failure, which About explains.</summary>
    public async Task CheckAsync()
    {
        if (Stage != UpdateStage.None || Checking) return;
        Checking = true;
        Changed?.Invoke();
        var request = Json.Object(w => w.WriteString("file", _fileKey));
        var reply = await Task.Run(() => _core.UpdateCheckJson(request));
        Checking = false;
        LastAttempt = _now();
        CheckFailure = FailureKind(reply);
        if (CheckFailure is null)
        {
            LastChecked = LastAttempt;
            _settings.SetString(LastCheckKey, LastChecked.Value.ToUniversalTime().ToString("O", CultureInfo.InvariantCulture));
        }
        if (Stage == UpdateStage.None && Parse(reply) is { } info)
        {
            Info = info;
            Stage = UpdateStage.Available;
        }
        Changed?.Invoke();
    }

    /// <summary>Null when the core read a verified manifest, newer or not; else why it could not.</summary>
    internal static string? FailureKind(string reply)
    {
        try
        {
            using var doc = JsonDocument.Parse(reply);
            var root = doc.RootElement;
            if (!Json.IsOk(root)) return Json.String(root, "kind") ?? "unknown";
            if (!root.TryGetProperty("result", out var result) || result.ValueKind == JsonValueKind.Null) return null;
            return Parse(reply) is null ? "format" : null;
        }
        catch (JsonException)
        {
            return "format";
        }
    }

    internal static UpdateInfo? Parse(string reply)
    {
        try
        {
            using var doc = JsonDocument.Parse(reply);
            var root = doc.RootElement;
            if (!Json.IsOk(root) || !root.TryGetProperty("result", out var result)
                || result.ValueKind != JsonValueKind.Object) return null;
            if (Json.String(result, "version") is not { } version) return null;
            var highlights = new Dictionary<string, IReadOnlyList<string>>();
            if (result.TryGetProperty("notes", out var notes) && notes.ValueKind == JsonValueKind.Object)
            {
                foreach (var lines in notes.EnumerateObject().Where(lines => lines.Value.ValueKind == JsonValueKind.Array))
                {
                    highlights[lines.Name] = [.. lines.Value.EnumerateArray()
                        .Where(l => l.ValueKind == JsonValueKind.String).Select(l => l.GetString()!)];
                }
            }
            string? fileJson = null;
            long size = 0;
            if (result.TryGetProperty("file", out var file) && file.ValueKind == JsonValueKind.Object)
            {
                fileJson = file.GetRawText();
                size = Json.Long(file, "size");
            }
            return new UpdateInfo(version, Json.String(result, "notes_url") ?? "", highlights, fileJson, size);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    /// <summary>Downloads and verifies the installer; any failure returns to <see cref="UpdateStage.Available"/>.</summary>
    public async Task DownloadAsync()
    {
        if (Stage != UpdateStage.Available || Portable || Info is not { } info) return;
        if (info.FileJson is not { } fileJson)
        {
            Failure = Message.Key("update.no_file");
            Changed?.Invoke();
            return;
        }
        Failure = null;
        Collapsed = false;
        Downloaded = 0;
        Stage = UpdateStage.Downloading;
        Changed?.Invoke();

        var dest = Path.Combine(_cacheDir, "updates", $"aetheryte-{info.Version}-{_fileKey}.exe");
        var request = Json.Object(w =>
        {
            w.WritePropertyName("file");
            w.WriteRawValue(fileJson);
            w.WriteString("dest", dest);
        });
        var reply = await Task.Run(() =>
        {
            Directory.CreateDirectory(Path.GetDirectoryName(dest)!);
            return _core.UpdateDownloadJson(request, progress => Post(() => Advance(progress)));
        });
        bool ok;
        try
        {
            using var doc = JsonDocument.Parse(reply);
            ok = Json.IsOk(doc.RootElement);
        }
        catch (JsonException)
        {
            ok = false;
        }
        if (ok)
        {
            // Progress arrives through the context and may land after this; the file is whole now.
            Downloaded = info.Size;
            _setupPath = dest;
            Stage = UpdateStage.Ready;
        }
        else
        {
            Stage = UpdateStage.Available;
            Failure = Message.Key("update.download_failed");
        }
        Changed?.Invoke();
    }

    private void Advance(string progress)
    {
        if (Stage != UpdateStage.Downloading) return;
        try
        {
            using var doc = JsonDocument.Parse(progress);
            Downloaded = Json.Long(doc.RootElement, "downloaded");
        }
        catch (JsonException)
        {
            return;
        }
        Changed?.Invoke();
    }

    private void Post(Action action)
    {
        if (_context is null) action();
        else _context.Post(_ => action(), null);
    }

    public void Later()
    {
        Collapsed = true;
        Changed?.Invoke();
    }

    /// <summary>Starts the installer, which reopens the launcher; the caller exits right after.</summary>
    public void Restart() => HandOff(relaunch: true);

    /// <summary>A downloaded update installs when the launcher quits, without reopening it.</summary>
    public void InstallOnQuit() => HandOff(relaunch: false);

    private void HandOff(bool relaunch)
    {
        if (_handedOff || Stage != UpdateStage.Ready || _setupPath is null) return;
        _handedOff = true;
        try
        {
            _runner.Run(_setupPath, relaunch);
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or IOException)
        {
            // The launcher still exits; the next launch offers the update again.
        }
    }
}
