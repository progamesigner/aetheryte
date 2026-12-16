using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Aetheryte.Windows;

/// <summary>
/// Notification-area icon over Shell_NotifyIcon; WinUI 3 has none and NativeAOT rules out
/// reflection-based wrappers. Clicks arrive through a subclass of the main window.
/// </summary>
internal sealed unsafe partial class TrayIcon : IDisposable
{
    private const uint NimAdd = 0, NimModify = 1, NimDelete = 2;
    private const uint NifMessage = 0x1, NifIcon = 0x2, NifTip = 0x4, NifInfo = 0x10;
    private const uint NiifWarning = 0x2;
    private const uint CallbackMessage = 0x8000 + 0x41;
    private const uint WmLButtonUp = 0x0202;
    private const nuint SubclassId = 0x4145;

    private static TrayIcon? s_current;
    private readonly nint _hwnd;
    private readonly Action _clicked;
    private bool _visible;

    public TrayIcon(nint hwnd, Action clicked)
    {
        _hwnd = hwnd;
        _clicked = clicked;
        s_current = this;
        SetWindowSubclass(hwnd, &WindowProc, SubclassId, 0);
    }

    public void Show(string tooltip)
    {
        var data = NewData(NifMessage | NifIcon | NifTip);
        data.uCallbackMessage = CallbackMessage;
        data.hIcon = LoadIconW(0, 32512);
        Copy(tooltip, data.szTip, 128);
        _visible = Shell_NotifyIconW(_visible ? NimModify : NimAdd, &data) != 0 || _visible;
    }

    /// <summary>Shows a balloon, which Windows 10 and 11 present as a toast.</summary>
    public void Notify(string message)
    {
        if (!_visible) Show("Aetheryte");
        var data = NewData(NifInfo);
        data.dwInfoFlags = NiifWarning;
        Copy("Aetheryte", data.szInfoTitle, 64);
        Copy(message, data.szInfo, 256);
        Shell_NotifyIconW(NimModify, &data);
    }

    public void Hide()
    {
        if (!_visible) return;
        var data = NewData(0);
        Shell_NotifyIconW(NimDelete, &data);
        _visible = false;
    }

    public void Dispose()
    {
        Hide();
        RemoveWindowSubclass(_hwnd, &WindowProc, SubclassId);
        if (s_current == this) s_current = null;
    }

    private NotifyIconData NewData(uint flags) => new()
    {
        cbSize = (uint)sizeof(NotifyIconData),
        hWnd = _hwnd,
        uID = 1,
        uFlags = flags,
    };

    private static void Copy(string text, char* dest, int capacity)
    {
        var length = Math.Min(text.Length, capacity - 1);
        text.AsSpan(0, length).CopyTo(new Span<char>(dest, capacity));
        dest[length] = '\0';
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvStdcall)])]
    private static nint WindowProc(nint hwnd, uint msg, nuint wParam, nint lParam, nuint id, nuint data)
    {
        if (msg == CallbackMessage && (uint)lParam == WmLButtonUp) s_current?._clicked();
        return DefSubclassProc(hwnd, msg, wParam, lParam);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct NotifyIconData
    {
        public uint cbSize;
        public nint hWnd;
        public uint uID;
        public uint uFlags;
        public uint uCallbackMessage;
        public nint hIcon;
        public fixed char szTip[128];
        public uint dwState;
        public uint dwStateMask;
        public fixed char szInfo[256];
        public uint uTimeoutOrVersion;
        public fixed char szInfoTitle[64];
        public uint dwInfoFlags;
        public Guid guidItem;
        public nint hBalloonIcon;
    }

    [LibraryImport("shell32.dll")]
    private static partial int Shell_NotifyIconW(uint message, NotifyIconData* data);

    [LibraryImport("user32.dll")]
    private static partial nint LoadIconW(nint instance, nint name);

    [LibraryImport("comctl32.dll")]
    private static partial int SetWindowSubclass(
        nint hwnd, delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nuint, nuint, nint> proc,
        nuint id, nuint data);

    [LibraryImport("comctl32.dll")]
    private static partial int RemoveWindowSubclass(
        nint hwnd, delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nuint, nuint, nint> proc,
        nuint id);

    [LibraryImport("comctl32.dll")]
    private static partial nint DefSubclassProc(nint hwnd, uint msg, nuint wParam, nint lParam);
}
