using System.Runtime.InteropServices;

namespace Aetheryte.Windows;

internal static unsafe partial class RecycleBin
{
    private const uint Delete = 3;
    private const ushort Silent = 0x4, NoConfirmation = 0x10, AllowUndo = 0x40, NoErrorUi = 0x400, WantNukeWarning = 0x4000;

    [StructLayout(LayoutKind.Sequential)]
    private struct Operation
    {
        public nint Window;
        public uint Function;
        public char* From;
        public char* To;
        public ushort Flags;
        public int Aborted;
        public nint NameMappings;
        public char* ProgressTitle;
    }

    [LibraryImport("shell32.dll", EntryPoint = "SHFileOperationW")]
    private static partial int SHFileOperation(Operation* operation);

    /// <summary>Moves a folder to the Recycle Bin; Windows asks first if it could only delete it for good.</summary>
    public static void Send(string folder, nint window)
    {
        // The API takes a list of paths that ends with an empty one.
        fixed (char* from = folder + "\0")
        {
            var operation = new Operation
            {
                Window = window,
                Function = Delete,
                From = from,
                Flags = Silent | NoConfirmation | AllowUndo | NoErrorUi | WantNukeWarning,
            };
            var result = SHFileOperation(&operation);
            if (result != 0) throw new IOException(Words.T("profile.bin_refused", ("code", $"{result:X}")));
            if (operation.Aborted != 0) throw new IOException(Words.T("common.cancelled"));
        }
    }
}
