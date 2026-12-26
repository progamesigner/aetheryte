using System.Collections.Concurrent;
using System.Text.Json.Nodes;

namespace Aetheryte.Windows.Tests;

/// <summary>Answers like the Rust core and records every call; nothing touches the disk or network.</summary>
internal sealed class FakeCore : ICore
{
    private readonly ConcurrentQueue<string> _intents = new();
    private readonly object _lock = new();

    public bool ThrowOnLogin { get; set; }
    public bool LoginOk { get; set; } = true;
    public string? Profile { get; set; } = "raider";
    public string? DefaultDir { get; set; }
    public string PullReply { get; set; } = """{"ok":true,"result":{"outcome":"up_to_date"}}""";
    public List<string> PushReplies { get; set; } = ["""{"ok":true,"result":{"outcome":"pushed","snapshot":"s"}}"""];
    public string ResolveReply { get; set; } = """{"ok":true,"result":{"outcome":"pushed","snapshot":"m"}}""";
    public List<string> CheckReplies { get; set; } =
        ["""{"ok":true,"result":{"needs_patch":false,"installed":{"game":"2026.11.05.0000.0000"},"patches":[],"total_bytes":0}}"""];
    public string InstallReply { get; set; } = """{"ok":true}""";
    public string PrepareReply { get; set; } =
        """{"ok":true,"launch":{"executable":"C:\\game\\ffxiv_dx11.exe","working_dir":"C:\\game","args":["DEV.TestSID=SID"]}}""";
    /// <summary>When set, the login call blocks until the test releases it.</summary>
    public ManualResetEventSlim? LoginGate { get; set; }
    /// <summary>When set, preparing the game launch blocks until the test releases it.</summary>
    public ManualResetEventSlim? PrepareGate { get; set; }
    /// <summary>When set, the update check blocks until the test releases it.</summary>
    public ManualResetEventSlim? CheckGate { get; set; }

    public List<string> PatchCalls { get; } = [];
    public List<bool> InstallGames { get; } = [];
    public List<string> SyncCalls { get; } = [];
    public JsonObject? LastSpec { get; private set; }
    public JsonObject? LastResolve { get; private set; }
    public JsonObject? LastPrepare { get; private set; }

    public IReadOnlyList<JsonObject> Intents => _intents.Select(i => (JsonObject)JsonNode.Parse(i)!).ToList();

    public IReadOnlyList<string> IntentTypes => Intents.Select(i => (string)i["type"]!).ToList();

    public string StateJson() => Profile is null
        ? """{"state":"checking_update"}"""
        : $$"""{"state":"checking_update","profile":"{{Profile}}"}""";

    public string DispatchJson(string intentJson)
    {
        _intents.Enqueue(intentJson);
        return """{"ok":true}""";
    }

    public string LoginJson(string requestJson)
    {
        LoginGate?.Wait(TimeSpan.FromSeconds(5));
        if (ThrowOnLogin) throw new InvalidOperationException("Login failed");
        return LoginReply();
    }

    private string LoginReply() => LoginOk
        ? """{"ok":true,"session":{"session_id":"SID","remain_seconds":1,"subscription_type":2}}"""
        : """{"ok":false,"error":"bad otp"}""";

    public string PrepareLaunchJson(string requestJson)
    {
        LastPrepare = (JsonObject)JsonNode.Parse(requestJson)!;
        PrepareGate?.Wait(TimeSpan.FromSeconds(5));
        return PrepareReply;
    }

    /// <summary>When set, a pull blocks until the test releases it.</summary>
    public ManualResetEventSlim? PullGate { get; set; }

    public string SyncPullJson(string specJson)
    {
        var reply = PullReply;
        var result = Sync("pull", specJson, reply);
        PullGate?.Wait(TimeSpan.FromSeconds(5));
        return result;
    }

    public string SyncPushJson(string specJson)
    {
        string reply;
        lock (_lock)
        {
            reply = PushReplies[0];
            if (PushReplies.Count > 1) PushReplies.RemoveAt(0);
        }
        return Sync("push", specJson, reply);
    }

    public string SyncResolveJson(string requestJson)
    {
        LastResolve = (JsonObject)JsonNode.Parse(requestJson)!;
        return Sync("resolve", requestJson, ResolveReply);
    }

    public string DefaultGameDirJson(string requestJson) => DefaultDir is null
        ? """{"ok":true,"result":null}"""
        : new JsonObject { ["ok"] = true, ["result"] = DefaultDir }.ToJsonString();

    public string PatchCheckJson(string requestJson)
    {
        CheckGate?.Wait(TimeSpan.FromSeconds(5));
        lock (_lock)
        {
            PatchCalls.Add("check");
            var reply = CheckReplies[0];
            if (CheckReplies.Count > 1) CheckReplies.RemoveAt(0);
            return reply;
        }
    }

    public string PatchInstallJson(string requestJson, Action<string> onProgress)
    {
        lock (_lock)
        {
            PatchCalls.Add("install");
            InstallGames.Add((bool)JsonNode.Parse(requestJson)!["install_game"]!);
        }
        onProgress("""{"stage":"downloading","index":0,"count":1,"name":"D.patch","downloaded":5,"total":10}""");
        return InstallReply;
    }

    public string WorldsJson(string requestJson) =>
        """{"ok":true,"result":[{"name":"伊弗利特","status":1,"can_create":true},{"name":"鳳凰","status":0,"can_create":false}]}""";

    public string NewsJson(string requestJson) => """{"ok":false,"error":"parse failed"}""";

    public string RegionLinksJson(string requestJson) =>
        """{"ok":true,"result":{"member":"https://www.ffxiv.com.tw/web/member/account.aspx","store":"javascript:alert(1)","upgrade":"http://example.com","news":"https://www.ffxiv.com.tw/web/news/"}}""";

    private string Sync(string call, string json, string reply)
    {
        lock (_lock)
        {
            SyncCalls.Add(call);
            LastSpec = (JsonObject)JsonNode.Parse(json)!;
        }
        return reply;
    }
}

/// <summary>Keeps settings in memory so test runs leave no config file behind.</summary>
internal sealed class MemorySettings : ISettingsStore
{
    private readonly Dictionary<string, JsonNode> _values = [];

    /// <summary>Makes every save fail, as a read-only or full disk would.</summary>
    public bool FailWrites { get; set; }

    public JsonNode? GetNode(string key) => _values.TryGetValue(key, out var value) ? value.DeepClone() : null;

    public bool SetNode(string key, JsonNode? value)
    {
        if (FailWrites) return false;
        if (value is null) _values.Remove(key);
        else _values[key] = value.DeepClone();
        return true;
    }
}

/// <summary>Never spawns a process; the game "exits" when the test says so.</summary>
internal sealed class FakeLauncher : IGameLauncher
{
    public TaskCompletionSource<int> Exit { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
    public nint WindowHandle { get; set; }
    public GameLaunch? LastLaunch { get; private set; }
    public bool Throws { get; set; }

    /// <summary>Exits right away with 0 unless a test needs the game to keep running.</summary>
    public FakeLauncher(bool exitAtOnce = true)
    {
        if (exitAtOnce) Exit.SetResult(0);
    }

    public IRunningGame Start(GameLaunch launch)
    {
        if (Throws) throw new InvalidOperationException("spawn failed");
        LastLaunch = launch;
        return new Running(Exit.Task, WindowHandle);
    }

    private sealed class Running(Task<int> exit, nint windowHandle) : IRunningGame
    {
        public uint Pid => 42;

        public Task<int> WaitForExitAsync() => exit;

        public Task<nint> WaitForWindowAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
            Task.FromResult(windowHandle);
    }
}
