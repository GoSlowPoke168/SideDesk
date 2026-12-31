using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using SideDesk.Core;

namespace SideDesk.Manage;

/// <summary>Windows' own list of apps, the one behind the Start menu.</summary>
static class AppsFolder
{
    public static Task<IReadOnlyList<InstalledApp>> ListAsync()
    {
        var done = new TaskCompletionSource<IReadOnlyList<InstalledApp>>();
        // The shell's objects need a thread of this kind.
        var thread = new Thread(() =>
        {
            try { done.SetResult(InstalledApp.Offer(Read())); }
            catch (Exception x) { done.SetException(x); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return done.Task;
    }

    static List<InstalledApp> Read()
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application")!)!;
        var apps = new List<InstalledApp>();
        foreach (var item in shell.NameSpace("shell:AppsFolder").Items())
            apps.Add(new((string)item.Path, (string)item.Name, item.ExtendedProperty("System.Link.TargetParsingPath") as string, item.ExtendedProperty("System.Link.Arguments") as string));
        return apps;
    }

    /// <summary>The user's default browser and its name, or null when Windows doesn't say.</summary>
    public static (string? Program, string Name) Browser()
    {
        const int executable = 2;
        var path = new StringBuilder(1024);
        var length = (uint)path.Capacity;
        if (AssocQueryStringW(0, executable, "https", "open", path, ref length) != 0 || !File.Exists(path.ToString())) return (null, "");
        return (path.ToString(), FileVersionInfo.GetVersionInfo(path.ToString()).FileDescription is { Length: > 0 } name ? name : "Browser");
    }

    /// <summary>Where a shortcut file leads; null when it holds no path.</summary>
    public static (string Target, string Args)? Shortcut(string file)
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell")!)!;
        var link = shell.CreateShortcut(file);
        return (string)link.TargetPath is { Length: > 0 } target ? (target, (string)link.Arguments) : null;
    }

    static readonly Lazy<BlockingCollection<Action>> IconWork = new(() =>
    {
        var work = new BlockingCollection<Action>(new ConcurrentQueue<Action>());
        var thread = new Thread(() => { foreach (var next in work.GetConsumingEnumerable()) next(); }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return work;
    });

    /// <summary>The icon that Windows shows for a file or an entry of this list, as rows of premultiplied BGRA from the top.</summary>
    public static Task<(byte[] Pixels, int Width, int Height)?> IconAsync(string place, int size)
    {
        var done = new TaskCompletionSource<(byte[] Pixels, int Width, int Height)?>(TaskCreationOptions.RunContinuationsAsynchronously);
        // One after another: asked for several at once, Windows sometimes gives a blank program's icon instead.
        IconWork.Value.Add(() => { try { done.SetResult(Icon(place, size)); } catch (Exception x) { done.SetException(x); } });
        return done.Task;
    }

    static (byte[] Pixels, int Width, int Height)? Icon(string place, int size)
    {
        const int iconOnly = 0x4, pending = unchecked((int)0x8000000A);
        // Windows shrinks its icons roughly, and some have no larger drawing than 48.
        var drawn = size <= 48 ? 48 : 256;
        SHCreateItemFromParsingName(place, 0, typeof(IShellItemImageFactory).GUID, out var factory);
        int result;
        nint bitmap;
        // Windows may still be preparing the icon the first time.
        for (var tries = 0; (result = factory.GetImage(new() { Width = drawn, Height = drawn }, iconOnly, out bitmap)) == pending && tries < 40; tries++) Thread.Sleep(50);
        if (result != 0) return null;
        var screen = GetDC(0);
        try
        {
            var head = new BitmapInfo { Size = 40 };
            GetDIBits(screen, bitmap, 0, 0, null, ref head, 0);
            (head.Height, head.Planes, head.Bits, head.Compression) = (-Math.Abs(head.Height), 1, 32, 0);
            var pixels = new byte[head.Width * -head.Height * 4];
            return GetDIBits(screen, bitmap, 0, (uint)-head.Height, pixels, ref head, 0) == 0 ? null : (IconPixels.Fit(pixels, head.Width, -head.Height, size, size), size, size);
        }
        finally { ReleaseDC(0, screen); DeleteObject(bitmap); }
    }

    [StructLayout(LayoutKind.Sequential)] struct Extent { public int Width, Height; }

    [StructLayout(LayoutKind.Sequential)]
    struct BitmapInfo
    {
        public int Size, Width, Height;
        public short Planes, Bits;
        public int Compression, ImageSize, X, Y, Used, Important;
        public int Mask1, Mask2, Mask3, Mask4;
    }

    [ComImport, Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellItemImageFactory { [PreserveSig] int GetImage(Extent size, int flags, out nint bitmap); }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void SHCreateItemFromParsingName(string path, nint context, in Guid kind, out IShellItemImageFactory item);
    [DllImport("shlwapi.dll", CharSet = CharSet.Unicode)] static extern int AssocQueryStringW(int flags, int what, string association, string verb, StringBuilder result, ref uint length);
    [DllImport("user32.dll")] static extern nint GetDC(nint window);
    [DllImport("user32.dll")] static extern int ReleaseDC(nint window, nint dc);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(nint item);
    [DllImport("gdi32.dll")] static extern int GetDIBits(nint dc, nint bitmap, uint start, uint lines, byte[]? pixels, ref BitmapInfo info, uint usage);
}
