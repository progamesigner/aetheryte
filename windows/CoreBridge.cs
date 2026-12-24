using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Aetheryte.Windows;

internal sealed partial class CoreBridge : ICore, IUpdateCore, IDisposable
{
    private const string LibraryName = "aetheryte_ffi";
    private nint _handle;

    /// <summary>The full version, prerelease included, from the core this app was built with.</summary>
    public static string Version { get; } = Marshal.PtrToStringUTF8(NativeVersion()) ?? "?";

    /// <summary>The interface's words in the language a request asks for; no network.</summary>
    public static string TextsJson(string requestJson) => TakeOwnedString(NativeTextsJson(requestJson));

    /// <summary>Every theme with its colours and drawings; no network.</summary>
    public static string ThemesJson() => TakeOwnedString(NativeThemesJson());

    /// <summary>Where a festival's motifs go in a main window of this layout; no network.</summary>
    public static string ThemeSpotsJson(string requestJson) => TakeOwnedString(NativeThemeSpotsJson(requestJson));

    public CoreBridge()
    {
        _handle = NativeCreate();
        if (_handle == 0)
        {
            throw new InvalidOperationException("Failed to initialize aetheryte_ffi.");
        }
    }

    public string StateJson() => TakeOwnedString(NativeStateJson(_handle));

    public string DispatchJson(string intentJson) =>
        TakeOwnedString(NativeDispatchJson(_handle, intentJson));

    public string LoginJson(string requestJson) =>
        TakeOwnedString(NativeLoginJson(requestJson));

    public string PrepareLaunchJson(string requestJson) =>
        TakeOwnedString(NativePrepareLaunchJson(requestJson));

    public static string LaunchGameJson(string requestJson) =>
        TakeOwnedString(NativeLaunchGameJson(requestJson));

    public string SyncPullJson(string specJson) => TakeOwnedString(NativeSyncPullJson(specJson));

    public string SyncPushJson(string specJson) => TakeOwnedString(NativeSyncPushJson(specJson));

    public string SyncResolveJson(string requestJson) =>
        TakeOwnedString(NativeSyncResolveJson(requestJson));

    public static string RegionLayoutJson(string requestJson) =>
        TakeOwnedString(NativeRegionLayoutJson(requestJson));

    /// <summary>The system credential store; may block while Windows asks for access.</summary>
    public static string SecretJson(string requestJson) => TakeOwnedString(NativeSecretJson(requestJson));

    public string DefaultGameDirJson(string requestJson) =>
        TakeOwnedString(NativeDefaultGameDirJson(requestJson));

    public string PatchCheckJson(string requestJson) =>
        TakeOwnedString(NativePatchCheckJson(requestJson));

    public string WorldsJson(string requestJson) => TakeOwnedString(NativeWorldsJson(requestJson));

    public string NewsJson(string requestJson) => TakeOwnedString(NativeNewsJson(requestJson));

    public string RegionLinksJson(string requestJson) =>
        TakeOwnedString(NativeRegionLinksJson(requestJson));

    /// <summary>Blocks until patching ends; <paramref name="onProgress"/> runs on the calling thread.</summary>
    public unsafe string PatchInstallJson(string requestJson, Action<string> onProgress)
    {
        var context = GCHandle.Alloc(onProgress);
        try
        {
            return TakeOwnedString(NativePatchInstallJson(requestJson, &OnEvent, GCHandle.ToIntPtr(context)));
        }
        finally
        {
            context.Free();
        }
    }

    public string UpdateCheckJson(string requestJson) => TakeOwnedString(NativeUpdateCheckJson(requestJson));

    /// <summary>Blocks until the download ends; <paramref name="onProgress"/> runs on the calling thread.</summary>
    public unsafe string UpdateDownloadJson(string requestJson, Action<string> onProgress)
    {
        var context = GCHandle.Alloc(onProgress);
        try
        {
            return TakeOwnedString(NativeUpdateDownloadJson(requestJson, &OnEvent, GCHandle.ToIntPtr(context)));
        }
        finally
        {
            context.Free();
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void OnEvent(nint json, nint context)
    {
        try
        {
            var handler = (Action<string>)GCHandle.FromIntPtr(context).Target!;
            handler(Marshal.PtrToStringUTF8(json) ?? string.Empty);
        }
        catch
        {
            // An exception must not unwind into Rust; a lost progress event is harmless.
        }
    }

    public void Dispose()
    {
        if (_handle != 0)
        {
            NativeDestroy(_handle);
            _handle = 0;
        }
    }

    private static string TakeOwnedString(nint ptr)
    {
        if (ptr == 0) return string.Empty;
        try
        {
            return Marshal.PtrToStringUTF8(ptr) ?? string.Empty;
        }
        finally
        {
            NativeFreeString(ptr);
        }
    }

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_version")]
    private static partial nint NativeVersion();

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_texts_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeTextsJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_themes_json")]
    private static partial nint NativeThemesJson();

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_theme_spots_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeThemeSpotsJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_create")]
    private static partial nint NativeCreate();

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_destroy")]
    private static partial void NativeDestroy(nint handle);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_state_json")]
    private static partial nint NativeStateJson(nint handle);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_dispatch_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeDispatchJson(nint handle, string intentJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_login_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeLoginJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_prepare_launch_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativePrepareLaunchJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_launch_game_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeLaunchGameJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_sync_pull_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeSyncPullJson(string specJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_sync_push_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeSyncPushJson(string specJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_sync_resolve_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeSyncResolveJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_region_layout_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeRegionLayoutJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_secret_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeSecretJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_default_game_dir_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeDefaultGameDirJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_patch_check_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativePatchCheckJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_worlds_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeWorldsJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_news_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeNewsJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_region_links_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeRegionLinksJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_patch_install_json", StringMarshalling = StringMarshalling.Utf8)]
    private static unsafe partial nint NativePatchInstallJson(
        string requestJson,
        delegate* unmanaged[Cdecl]<nint, nint, void> onProgress,
        nint context);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_update_check_json", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint NativeUpdateCheckJson(string requestJson);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_update_download_json", StringMarshalling = StringMarshalling.Utf8)]
    private static unsafe partial nint NativeUpdateDownloadJson(
        string requestJson,
        delegate* unmanaged[Cdecl]<nint, nint, void> onProgress,
        nint context);

    [LibraryImport(LibraryName, EntryPoint = "aetheryte_free_string")]
    private static partial void NativeFreeString(nint ptr);
}
