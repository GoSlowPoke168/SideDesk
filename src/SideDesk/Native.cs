using System.Runtime.InteropServices;

namespace SideDesk;

[StructLayout(LayoutKind.Sequential)]
struct RECT { public int Left, Top, Right, Bottom; }

[StructLayout(LayoutKind.Sequential)]
record struct POINT(int X, int Y);

[StructLayout(LayoutKind.Sequential)]
struct SIZE { public int Width, Height; }

[StructLayout(LayoutKind.Sequential)]
struct ThumbnailProperties
{
    public uint Flags;
    public RECT Destination, Source;
    public byte Opacity;
    [MarshalAs(UnmanagedType.Bool)] public bool Visible, ClientAreaOnly;
}

[StructLayout(LayoutKind.Sequential)]
struct BlendFunction { public byte Op, Flags, Alpha, Format; }

[StructLayout(LayoutKind.Sequential)]
struct BitmapInfo { public int Size, Width, Height; public short Planes, BitCount; public int Compression, ImageSize, XPerMeter, YPerMeter, Used, Important; }

delegate nint SubclassProc(nint window, uint message, nint wParam, nint lParam, nuint id, nuint data);

static class Native
{
    public const uint NoSize = 0x1, NoMove = 0x2, NoZOrder = 0x4, NoActivate = 0x10, ShowWindowFlag = 0x40, NoOwnerZOrder = 0x200, NoSendChanging = 0x400;
    public const nint Bottom = 1;

    [DllImport("dwmapi.dll")] public static extern int DwmRegisterThumbnail(nint destination, nint source, out nint thumbnail);
    [DllImport("dwmapi.dll")] public static extern int DwmUnregisterThumbnail(nint thumbnail);
    [DllImport("dwmapi.dll")] public static extern int DwmUpdateThumbnailProperties(nint thumbnail, in ThumbnailProperties properties);

    [DllImport("user32.dll")] public static extern bool SetWindowPos(nint window, nint after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(nint window, int command);
    [DllImport("user32.dll")] public static extern nint GetWindow(nint window, uint relation);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(nint window, ref POINT point);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(nint window, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetClientRect(nint window, out RECT rect);
    [DllImport("user32.dll")] public static extern bool SetLayeredWindowAttributes(nint window, uint key, byte alpha, uint flags);
    [DllImport("user32.dll", EntryPoint = "CreateWindowExW", CharSet = CharSet.Unicode)]
    public static extern nint CreateWindowEx(uint exStyle, string className, string? title, uint style, int x, int y, int width, int height, nint parent, nint menu, nint instance, nint parameter);
    [DllImport("user32.dll")] public static extern bool DestroyWindow(nint window);
    [DllImport("user32.dll")] public static extern bool UpdateLayeredWindow(nint window, nint screen, in POINT position, in SIZE size, nint source, in POINT origin, uint key, in BlendFunction blend, uint flags);
    [DllImport("user32.dll", EntryPoint = "LoadCursorW")] public static extern nint LoadCursor(nint instance, nint name);
    [DllImport("user32.dll")] public static extern nint CopyImage(nint image, uint type, int width, int height, uint flags);
    [DllImport("user32.dll")] public static extern bool DrawIconEx(nint dc, int x, int y, nint icon, int width, int height, uint step, nint brush, uint flags);
    [DllImport("user32.dll")] public static extern bool DestroyCursor(nint cursor);
    [DllImport("user32.dll")] public static extern uint GetDoubleClickTime();
    [DllImport("user32.dll")] public static extern int GetSystemMetricsForDpi(int index, uint dpi);
    [DllImport("user32.dll")] public static extern bool ReleaseCapture();
    [DllImport("user32.dll", EntryPoint = "SendMessageW")] public static extern nint SendMessage(nint window, uint message, nint wParam, nint lParam);
    [DllImport("user32.dll")] public static extern bool AllowSetForegroundWindow(int process);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(nint window);
    [DllImport("user32.dll")] public static extern nint GetForegroundWindow();

    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(nint window);
    [DllImport("wtsapi32.dll", SetLastError = true)] public static extern bool WTSEnableChildSessions(bool enable);

    [DllImport("gdi32.dll")] public static extern nint CreateCompatibleDC(nint dc);
    [DllImport("gdi32.dll")] public static extern bool DeleteDC(nint dc);
    [DllImport("gdi32.dll")] public static extern nint CreateDIBSection(nint dc, in BitmapInfo info, uint usage, out nint bits, nint section, uint offset);
    [DllImport("gdi32.dll")] public static extern nint SelectObject(nint dc, nint item);
    [DllImport("gdi32.dll")] public static extern bool DeleteObject(nint item);

    [DllImport("comctl32.dll")] public static extern bool SetWindowSubclass(nint window, SubclassProc proc, nuint id, nuint data);
    [DllImport("comctl32.dll")] public static extern nint DefSubclassProc(nint window, uint message, nint wParam, nint lParam);
}
