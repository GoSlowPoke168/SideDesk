using System.Runtime.InteropServices;

namespace SideDesk.Live;

/// <summary>The agent's pointer, in a small click-through window because the live picture covers everything in the app's own.</summary>
sealed class PointerOverlay(nint owner) : IDisposable
{
    const uint Layered = 0x80000, Transparent = 0x20, ToolWindow = 0x80, NoActivateStyle = 0x8000000, Popup = 0x80000000;
    const nint ArrowCursor = 32512;

    nint _window;
    int _size;
    bool _shown;

    /// <summary>Puts the pointer's tip at a point in the owner's client area.</summary>
    public void Show(int x, int y, int size)
    {
        var at = new POINT { X = x, Y = y };
        Native.ClientToScreen(owner, ref at);
        if (_window == 0) _window = Native.CreateWindowEx(Layered | Transparent | ToolWindow | NoActivateStyle, "Static", null, Popup, at.X, at.Y, size, size, owner, 0, 0, 0);
        if (size != _size) Draw(at, _size = size);
        var flags = Native.NoSize | Native.NoActivate | Native.NoOwnerZOrder;
        // Placed right above its owner, so it never floats over other apps.
        if (_shown) Native.SetWindowPos(_window, 0, at.X, at.Y, 0, 0, flags | Native.NoZOrder);
        else Native.SetWindowPos(_window, Native.GetWindow(owner, 3), at.X, at.Y, 0, 0, flags | Native.ShowWindowFlag);
        _shown = true;
    }

    public void Hide()
    {
        if (!_shown) return;
        _shown = false;
        Native.ShowWindow(_window, 0);
    }

    void Draw(POINT at, int size)
    {
        var dc = Native.CreateCompatibleDC(0);
        var info = new BitmapInfo { Size = Marshal.SizeOf<BitmapInfo>(), Width = size, Height = -size, Planes = 1, BitCount = 32 };
        var bitmap = Native.CreateDIBSection(dc, info, 0, out _, 0, 0);
        var old = Native.SelectObject(dc, bitmap);
        // A copy made from the pointer's own picture of this size, so it is sharp and follows the user's pointer theme.
        var cursor = Native.CopyImage(Native.LoadCursor(0, ArrowCursor), 2, size, size, 0x4000);
        Native.DrawIconEx(dc, 0, 0, cursor, size, size, 0, 0, 3);
        Native.UpdateLayeredWindow(_window, 0, at, new SIZE { Width = size, Height = size }, dc, default, 0, new BlendFunction { Alpha = 255, Format = 1 }, 2);
        Native.DestroyCursor(cursor);
        Native.SelectObject(dc, old);
        Native.DeleteObject(bitmap);
        Native.DeleteDC(dc);
    }

    public void Dispose()
    {
        if (_window != 0) Native.DestroyWindow(_window);
        _window = 0;
        _shown = false;
    }
}
