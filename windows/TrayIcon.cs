using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Aetheryte.Windows;

/// <summary>
/// Notification-area icon over Shell_NotifyIcon; WinUI 3 has none and NativeAOT rules out
/// reflection-based wrappers. Clicks arrive through a subclass of the main window. The icon lives
/// as long as the app.
/// </summary>
internal sealed unsafe partial class TrayIcon : IDisposable
{
    private const uint NimAdd = 0, NimModify = 1, NimDelete = 2;
    private const uint NifMessage = 0x1, NifIcon = 0x2, NifTip = 0x4, NifInfo = 0x10;
    private const uint NiifWarning = 0x2;
    private const uint CallbackMessage = 0x8000 + 0x41;
    private const uint WmLButtonUp = 0x0202, WmRButtonUp = 0x0205, WmNull = 0;
    private const uint TpmRightButton = 0x2, TpmNoNotify = 0x80, TpmReturnCmd = 0x100;
    private const uint MfGrayed = 0x1, MfSeparator = 0x800;
    private const nuint ToggleCommand = 1, QuitCommand = 2, StatusCommand = 3;
    private const nuint SubclassId = 0x4145;
    private const int SmCxSmIcon = 49;
    private const uint ImageIcon = 1, LrLoadFromFile = 0x10;

    private static TrayIcon? s_current;
    private static uint s_taskbarCreated;
    private readonly nint _hwnd;
    private readonly Action _toggle;
    private readonly Func<TrayMenu> _menu;
    private readonly Action _quit;
    private readonly nint _icon;
    private bool _visible;
    private string _tooltip = "Aetheryte";

    public TrayIcon(nint hwnd, Action toggle, Func<TrayMenu> menu, Action quit)
    {
        _hwnd = hwnd;
        _toggle = toggle;
        _menu = menu;
        _quit = quit;
        s_current = this;
        // Explorer broadcasts this after it restarts; every icon must then be added again.
        s_taskbarCreated = RegisterWindowMessageW("TaskbarCreated");
        // The small-icon size at the window's DPI picks the matching frame from the .ico.
        var size = GetSystemMetricsForDpi(SmCxSmIcon, GetDpiForWindow(hwnd));
        _icon = LoadImageW(0, MainWindow.AppIconPath, ImageIcon, size, size, LrLoadFromFile);
        SetWindowSubclass(hwnd, &WindowProc, SubclassId, 0);
    }

    /// <summary>Adds the icon, or updates its tooltip.</summary>
    public void Show(string tooltip)
    {
        if (_visible && tooltip == _tooltip) return;
        _tooltip = tooltip;
        var data = NewData(NifMessage | NifIcon | NifTip);
        data.uCallbackMessage = CallbackMessage;
        data.hIcon = _icon != 0 ? _icon : LoadIconW(0, 32512);
        Copy(tooltip, data.szTip, 128);
        _visible = Shell_NotifyIconW(_visible ? NimModify : NimAdd, &data) != 0 || _visible;
    }

    /// <summary>Shows a balloon, which Windows 10 and 11 present as a toast.</summary>
    public void Notify(string message)
    {
        if (!_visible) Show(_tooltip);
        var data = NewData(NifInfo);
        data.dwInfoFlags = NiifWarning;
        Copy("Aetheryte", data.szInfoTitle, 64);
        Copy(message, data.szInfo, 256);
        Shell_NotifyIconW(NimModify, &data);
    }

    public void Dispose()
    {
        if (_visible)
        {
            var data = NewData(0);
            Shell_NotifyIconW(NimDelete, &data);
            _visible = false;
        }
        RemoveWindowSubclass(_hwnd, &WindowProc, SubclassId);
        if (_icon != 0) DestroyIcon(_icon);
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
        if (s_current is { } tray)
        {
            if (msg == CallbackMessage && (uint)lParam == WmLButtonUp) tray._toggle();
            else if (msg == CallbackMessage && (uint)lParam == WmRButtonUp) tray.ShowMenu();
            else if (msg == s_taskbarCreated && msg != 0)
            {
                tray._visible = false;
                tray.Show(tray._tooltip);
            }
        }
        return DefSubclassProc(hwnd, msg, wParam, lParam);
    }

    /// <summary>Session status, show or hide, then quit (the window confirms).</summary>
    private void ShowMenu()
    {
        var items = _menu();
        GetCursorPos(out var point);
        var menu = CreatePopupMenu();
        if (items.Status is { } status) AppendMenuW(menu, MfGrayed, StatusCommand, status);
        AppendMenuW(menu, 0, ToggleCommand, items.ToggleLabel);
        AppendMenuW(menu, MfSeparator, 0, null);
        AppendMenuW(menu, 0, QuitCommand, TrayMenu.QuitLabel);
        // Without the foreground the menu would not close when the user clicks elsewhere.
        SetForegroundWindow(_hwnd);
        var command = (nuint)TrackPopupMenu(menu, TpmRightButton | TpmNoNotify | TpmReturnCmd, point.X, point.Y, 0, _hwnd, 0);
        DestroyMenu(menu);
        PostMessageW(_hwnd, WmNull, 0, 0);
        if (command == ToggleCommand) _toggle();
        else if (command == QuitCommand) _quit();
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct CursorPoint
    {
        public int X, Y;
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

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint RegisterWindowMessageW(string name);

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial nint LoadImageW(nint instance, string name, uint type, int cx, int cy, uint flags);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DestroyIcon(nint icon);

    [LibraryImport("user32.dll")]
    private static partial int GetSystemMetricsForDpi(int index, uint dpi);

    [LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(nint hwnd);

    [LibraryImport("comctl32.dll")]
    private static partial int SetWindowSubclass(
        nint hwnd, delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nuint, nuint, nint> proc,
        nuint id, nuint data);

    [LibraryImport("comctl32.dll")]
    private static partial int RemoveWindowSubclass(
        nint hwnd, delegate* unmanaged[Stdcall]<nint, uint, nuint, nint, nuint, nuint, nint> proc,
        nuint id);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetCursorPos(out CursorPoint point);

    [LibraryImport("user32.dll")]
    private static partial nint CreatePopupMenu();

    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AppendMenuW(nint menu, uint flags, nuint id, string? text);

    [LibraryImport("user32.dll")]
    private static partial int TrackPopupMenu(nint menu, uint flags, int x, int y, int reserved, nint hwnd, nint rect);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DestroyMenu(nint menu);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint hwnd);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PostMessageW(nint hwnd, uint msg, nuint wParam, nint lParam);

    [LibraryImport("comctl32.dll")]
    private static partial nint DefSubclassProc(nint hwnd, uint msg, nuint wParam, nint lParam);
}
