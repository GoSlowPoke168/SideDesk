using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using SideDesk.Core;
using Windows.Graphics.Imaging;

namespace SideDesk.Demo;

enum DemoScene { Trail, Notes, SignIn, Terminal, Empty, LinuxEmpty }

/// <summary>A window of the engine's size and kind, invisible and click-through like it, with drawn agent screens.</summary>
sealed class DemoDesktop
{
    const uint LayeredTransparentToolNoActivate = 0x80000 | 0x20 | 0x80 | 0x8000000, Popup = 0x80000000;
    const int Width = 1440, Height = 900;
    static readonly RECT Bar = new() { Left = 170, Top = 808, Right = 430, Bottom = 814 };

    readonly ConcurrentQueue<(int Slot, DemoScene Scene)> _changes = new();
    readonly ConcurrentDictionary<int, DemoScene> _scenes = new();
    readonly TaskCompletionSource<nint> _made = new();
    volatile bool _closing;

    public DemoDesktop()
    {
        new Thread(Run) { IsBackground = true }.Start();
        Handle = _made.Task.Result;
    }

    public nint Handle { get; }

    public const int Room = 12;
    public static Tile TileOf(int slot) => new(120 + slot % 4 * 1560, 120 + slot / 4 * 1020, Width, Height);

    public void Put(int slot, DemoScene scene)
    {
        _scenes[slot] = scene;
        _changes.Enqueue((slot, scene));
    }

    public async Task<byte[]?> PictureAsync(int slot) => _scenes.TryGetValue(slot, out var scene) ? await File.ReadAllBytesAsync(FileOf(scene)) : null;

    public void Close() => _closing = true;

    public static string FileOf(DemoScene scene) => Path.Combine(AppContext.BaseDirectory, "Demo", scene.ToString().ToLowerInvariant() + ".png");

    void Run()
    {
        var pixels = Enum.GetValues<DemoScene>().ToDictionary(s => s, s => PixelsAsync(FileOf(s)).GetAwaiter().GetResult());
        var window = Native.CreateWindowEx(LayeredTransparentToolNoActivate, "Static", "SideDesk demo desktop", Popup, 0, 0, 100, 100, 0, 0, 0, 0);
        Native.SetLayeredWindowAttributes(window, 0, 0, 2);
        Native.SetWindowPos(window, Native.Bottom, 0, 0, 6360, 3228, Native.NoActivate | Native.NoSendChanging | Native.ShowWindowFlag);
        var dc = GetDC(window);
        var (empty, done) = (CreateSolidBrush(0xE2DED9), CreateSolidBrush(0x5C25C2));
        var info = new BitmapInfo { Size = Marshal.SizeOf<BitmapInfo>(), Width = Width, Height = -Height, Planes = 1, BitCount = 32 };
        _made.SetResult(window);

        while (!_closing)
        {
            while (PeekMessage(out var message, 0, 0, 0, 1)) DispatchMessage(message);
            while (_changes.TryDequeue(out var change))
            {
                var at = TileOf(change.Slot);
                SetDIBitsToDevice(dc, at.X, at.Y, Width, Height, 0, 0, 0, Height, pixels[change.Scene], info, 0);
            }
            // The bar moves all the time, so the smoothness of the live picture can be measured.
            var split = (int)(Motion.Now / 6000 % 1 * (Bar.Right - Bar.Left - 8)) + 4;
            foreach (var (slot, _) in _scenes.Where(s => s.Value == DemoScene.Trail))
            {
                var at = TileOf(slot);
                var middle = at.X + Bar.Left + split;
                FillRect(dc, new() { Left = at.X + Bar.Left + 4, Top = at.Y + Bar.Top, Right = middle, Bottom = at.Y + Bar.Bottom }, done);
                FillRect(dc, new() { Left = middle, Top = at.Y + Bar.Top, Right = at.X + Bar.Right - 4, Bottom = at.Y + Bar.Bottom }, empty);
            }
            Thread.Sleep(15);
        }
        Native.DestroyWindow(window);
    }

    static async Task<byte[]> PixelsAsync(string file)
    {
        using var stream = File.OpenRead(file).AsRandomAccessStream();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        var data = await decoder.GetPixelDataAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Ignore, new(), ExifOrientationMode.IgnoreExifOrientation, ColorManagementMode.DoNotColorManage);
        return data.DetachPixelData();
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Message { public nint Window; public uint Id; public nint WParam, LParam; public uint Time; public POINT At; }

    [DllImport("user32.dll", EntryPoint = "PeekMessageW")] static extern bool PeekMessage(out Message message, nint window, uint first, uint last, uint remove);
    [DllImport("user32.dll", EntryPoint = "DispatchMessageW")] static extern nint DispatchMessage(in Message message);
    [DllImport("user32.dll")] static extern nint GetDC(nint window);
    [DllImport("user32.dll")] static extern int FillRect(nint dc, in RECT rect, nint brush);
    [DllImport("gdi32.dll")] static extern nint CreateSolidBrush(uint color);
    [DllImport("gdi32.dll")] static extern int SetDIBitsToDevice(nint dc, int x, int y, int width, int height, int sourceX, int sourceY, uint start, uint lines, byte[] bits, in BitmapInfo info, uint usage);
}
