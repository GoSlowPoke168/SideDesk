using System.Runtime.InteropServices;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Windows.Graphics;

namespace SideDesk;

/// <summary>SideDesk's icon next to the clock. A click opens the main window, a right click the menu.</summary>
sealed partial class Tray : IDisposable
{
    const uint Clicked = 0x8001, Add = 0, Modify = 1, Delete = 2, SetVersion = 4, HasMessage = 1, HasIcon = 2, HasTip = 0x84;
    const int Select = 0x400, KeySelect = 0x401, ContextMenu = 0x7B, SmallIcon = 49;
    static readonly uint TaskbarCreated = RegisterWindowMessage("TaskbarCreated");

    readonly nint _window, _icon;
    readonly Action _open, _stop;
    readonly SubclassProc _listen;
    string _tip = "SideDesk";
    Window? _menuWindow;
    MenuFlyout? _menu;

    /// <param name="window">The main window, which gets the icon's messages, also while it is hidden.</param>
    public Tray(nint window, Action open, Action stop)
    {
        (_window, _open, _stop, _listen) = (window, open, stop, Listen);
        var size = Native.GetSystemMetricsForDpi(SmallIcon, Native.GetDpiForWindow(window));
        _icon = LoadImage(0, Path.Combine(AppContext.BaseDirectory, "Assets", "SideDesk.ico"), 1, size, size, 0x10);
        Native.SetWindowSubclass(window, _listen, 2, 0);
        Show();
    }

    public void Say(string tip)
    {
        if (tip == _tip) return;
        _tip = tip;
        Send(Modify, HasTip);
    }

    public void Dispose()
    {
        Send(Delete, 0);
        _menuWindow?.Close();
        DestroyIcon(_icon);
    }

    void Show()
    {
        Send(Add, HasMessage | HasIcon | HasTip);
        Send(SetVersion, 0);
    }

    nint Listen(nint window, uint message, nint wParam, nint lParam, nuint id, nuint data)
    {
        // Explorer has started again and knows no icons.
        if (message == TaskbarCreated) Show();
        else if (message == Clicked)
        {
            if ((int)(lParam & 0xFFFF) is Select or KeySelect) _open();
            else if ((int)(lParam & 0xFFFF) == ContextMenu) OpenMenu((short)(wParam & 0xFFFF), (short)((wParam >> 16) & 0xFFFF));
        }
        return Native.DefSubclassProc(window, message, wParam, lParam);
    }

    /// <summary>The app's own menu needs a window to belong to: one that can't be seen, at the mouse.</summary>
    internal void OpenMenu(int x, int y, bool active = true)
    {
        if (_menuWindow is null)
        {
            _menuWindow = new() { Content = new Grid(), Title = "SideDesk menu" };
            var presenter = (OverlappedPresenter)_menuWindow.AppWindow.Presenter;
            presenter.SetBorderAndTitleBar(false, false);
            presenter.IsAlwaysOnTop = true;
            _menuWindow.AppWindow.IsShownInSwitchers = false;
            var handle = WinRT.Interop.WindowNative.GetWindowHandle(_menuWindow);
            SetWindowLongPtr(handle, -20, GetWindowLongPtr(handle, -20) | 0x80000);
            Native.SetLayeredWindowAttributes(handle, 0, 0, 2);
            _menu = new() { ShouldConstrainToRootBounds = false };
            _menu.Items.Add(Item("Open SideDesk", "\uE8A7", _open));
            _menu.Items.Add(new MenuFlyoutSeparator());
            _menu.Items.Add(Item("Quit SideDesk", "\uE7E8", _stop));
            _menu.Closed += (_, _) => _menuWindow.AppWindow.Hide();
        }
        _menuWindow.AppWindow.MoveAndResize(new RectInt32(x, y, 1, 1));
        _menuWindow.AppWindow.Show(active);
        if (active) { _menuWindow.Activate(); Native.SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(_menuWindow)); }
        var root = (FrameworkElement)_menuWindow.Content;
        if (root.IsLoaded) Drop(); else root.Loaded += (_, _) => Drop();

        void Drop() => _menu!.ShowAt(root, new FlyoutShowOptions { Placement = FlyoutPlacementMode.TopEdgeAlignedLeft });
    }

    static MenuFlyoutItem Item(string text, string glyph, Action act)
    {
        var item = new MenuFlyoutItem { Text = text, Icon = new FontIcon { Glyph = glyph } };
        item.Click += (_, _) => act();
        return item;
    }

    void Send(uint what, uint flags)
    {
        var data = new IconData { Size = Marshal.SizeOf<IconData>(), Window = _window, Id = 1, Flags = flags, Message = Clicked, Icon = _icon, Tip = _tip, Version = 4, Info = "", InfoTitle = "" };
        Shell_NotifyIcon(what, data);
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct IconData
    {
        public int Size;
        public nint Window;
        public uint Id, Flags, Message;
        public nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string Info;
        public uint Version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string InfoTitle;
        public uint InfoFlags;
        public Guid Item;
        public nint BalloonIcon;
    }

    [DllImport("shell32.dll", EntryPoint = "Shell_NotifyIconW", CharSet = CharSet.Unicode)] static extern bool Shell_NotifyIcon(uint what, in IconData data);
    [DllImport("user32.dll", EntryPoint = "RegisterWindowMessageW", CharSet = CharSet.Unicode)] static extern uint RegisterWindowMessage(string name);
    [DllImport("user32.dll", EntryPoint = "LoadImageW", CharSet = CharSet.Unicode)] static extern nint LoadImage(nint instance, string file, uint type, int width, int height, uint flags);
    [DllImport("user32.dll")] static extern bool DestroyIcon(nint icon);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] static extern nint GetWindowLongPtr(nint window, int index);
    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW")] static extern nint SetWindowLongPtr(nint window, int index, nint value);
}
