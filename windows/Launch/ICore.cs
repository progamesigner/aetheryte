namespace Aetheryte.Windows;

/// <summary>The Rust core's JSON calls; <see cref="CoreBridge"/> is the real one and tests pass a fake.</summary>
internal interface ICore
{
    string StateJson();
    string DispatchJson(string intentJson);
    string LoginJson(string requestJson);
    string PrepareLaunchJson(string requestJson);
    string SyncPullJson(string specJson);
    string SyncPushJson(string specJson);
    string SyncResolveJson(string requestJson);
    string DefaultGameDirJson(string requestJson);
    string PatchCheckJson(string requestJson);

    /// <summary>Blocks until patching ends; <paramref name="onProgress"/> runs on the calling thread.</summary>
    string PatchInstallJson(string requestJson, Action<string> onProgress);

    string WorldsJson(string requestJson);
    string NewsJson(string requestJson);
    string RegionLinksJson(string requestJson);
}
