using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Xml.Linq;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SideDesk.Core;
using Windows.Graphics.Imaging;
using Windows.Management.Deployment;

namespace SideDesk;

/// <summary>Logos read from the user's own copy of each tool; SideDesk has none of its own.</summary>
static class ToolIcons
{
    static readonly Dictionary<(string Tool, int Pixels, bool Light), Task<ImageSource?>> Cache = [];

    /// <summary>The logo at exactly this many screen pixels, or null when the tool has none. UI thread only.</summary>
    public static Task<ImageSource?> GetAsync(AgentTool tool, int pixels, bool light) =>
        Cache.TryGetValue((tool.Id, pixels, light), out var known) ? known : Cache[(tool.Id, pixels, light)] = LoadAsync(tool, pixels, light);

    static readonly Dictionary<(string File, int Pixels), Task<ImageSource?>> Programs = [];

    /// <summary>The icon of any program, or null when it has none. UI thread only.</summary>
    public static Task<ImageSource?> OfProgramAsync(string file, int pixels) =>
        Programs.TryGetValue((file, pixels), out var known) ? known : Programs[(file, pixels)] = LoadProgramAsync(file, pixels);

    static readonly Dictionary<(string Place, int Pixels), Task<ImageSource?>> Apps = [];

    /// <summary>The icon that Windows shows for an app or a file, or null when it has none. UI thread only.</summary>
    public static Task<ImageSource?> OfAppAsync(string place, int pixels) =>
        Apps.TryGetValue((place, pixels), out var known) ? known : Apps[(place, pixels)] = LoadAppAsync(place, pixels);

    static async Task<ImageSource?> LoadAppAsync(string place, int pixels)
    {
        try
        {
            if (await Manage.AppsFolder.IconAsync(place, pixels) is not { } icon) return null;
            var source = new SoftwareBitmapSource();
            await source.SetBitmapAsync(SoftwareBitmap.CreateCopyFromBuffer(icon.Pixels.AsBuffer(), BitmapPixelFormat.Bgra8, icon.Width, icon.Height, BitmapAlphaMode.Premultiplied));
            return source;
        }
        catch (Exception) { return null; }
    }

    static async Task<ImageSource?> LoadProgramAsync(string file, int pixels)
    {
        try
        {
            if (await Task.Run(async () => FromFile(file) is { } data ? await FitAsync(data, pixels) : null) is not { } picture) return null;
            var source = new SoftwareBitmapSource();
            await source.SetBitmapAsync(picture);
            return source;
        }
        catch (Exception) { return null; }
    }

    static async Task<ImageSource?> LoadAsync(AgentTool tool, int pixels, bool light)
    {
        if (await Task.Run(() => ReadAsync(tool, pixels, light)) is not { } picture) return null;
        var source = new SoftwareBitmapSource();
        await source.SetBitmapAsync(picture);
        return source;
    }

    static async Task<SoftwareBitmap?> ReadAsync(AgentTool tool, int pixels, bool light)
    {
        foreach (var read in Sources(tool, pixels, light))
            try
            {
                if (read() is { } data) return await FitAsync(data, pixels);
            }
            // A logo that can't be read is the same as none.
            catch (Exception) { }
        return null;
    }

    static IEnumerable<Func<byte[]?>> Sources(AgentTool tool, int pixels, bool light)
    {
        foreach (var file in tool.Icons.Select(Environment.ExpandEnvironmentVariables)) yield return () => FromFile(file);
        if (tool.IconPackage is { } family) yield return () => FromPackage(family, pixels, light);
        yield return () => tool.Find() is { } program && !IsRuntime(program) ? FromFile(program) : null;
    }

    /// <summary>A tool packed into a runtime can still carry that runtime's icon and not its own.</summary>
    static bool IsRuntime(string program) => FileVersionInfo.GetVersionInfo(program).ProductName is "Bun" or "Node.js" or "Python";

    static byte[]? FromFile(string file) =>
        !File.Exists(file) ? null : file.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ? FromProgram(file) : File.ReadAllBytes(file);

    /// <summary>The package's logo without a plate behind it, drawn for the theme.</summary>
    static byte[]? FromPackage(string family, int pixels, bool light)
    {
        if (new PackageManager().FindPackagesForUser("", family).FirstOrDefault()?.InstalledPath is not { } folder) return null;
        var logo = XDocument.Load(Path.Combine(folder, "AppxManifest.xml")).Descendants().Attributes("Square44x44Logo").FirstOrDefault()?.Value;
        if (logo is null) return null;
        var (place, name) = (Path.Combine(folder, Path.GetDirectoryName(logo)!), Path.GetFileNameWithoutExtension(logo));
        var file = Directory.GetFiles(place, $"{name}.targetsize-*_altform-{(light ? "lightunplated" : "unplated")}.png")
            .Select(f => (File: f, Size: int.Parse(Path.GetFileName(f)[(name.Length + ".targetsize-".Length)..].Split('_')[0])))
            .OrderBy(f => Distance(f.Size, pixels)).Select(f => f.File).FirstOrDefault();
        return file is null ? null : File.ReadAllBytes(file);
    }

    /// <summary>The program's first icon as the contents of an .ico file, or null when it has none.</summary>
    static byte[]? FromProgram(string file)
    {
        const int icon = 3, iconGroup = 14;
        var module = LoadLibraryExW(file, 0, 0x22);                                // as data only
        if (module == 0) return null;
        try
        {
            byte[]? group = null;
            EnumResourceNamesW(module, iconGroup, (_, _, name, _) => { group = Read(name, iconGroup); return false; }, 0);
            if (group is null) return null;
            // An entry in a program is 14 bytes and ends with a resource id; in a file it is 16 and ends with an offset.
            var entries = Enumerable.Range(0, BitConverter.ToUInt16(group, 4)).Select(i => group.AsMemory(6 + i * 14, 14)).ToList();
            var deepest = entries.Max(e => Depth(e));
            var frames = entries.Where(e => Depth(e) == deepest)
                .Select(e => (Head: e[..8], Data: Read(BitConverter.ToUInt16(e.Span[12..]), icon))).Where(f => f.Data is not null).ToList();
            using var ico = new MemoryStream();
            using var write = new BinaryWriter(ico);
            write.Write((ushort)0);
            write.Write((ushort)1);
            write.Write((ushort)frames.Count);
            var at = 6 + frames.Count * 16;
            foreach (var (head, data) in frames)
            {
                write.Write(head.Span);
                write.Write(data!.Length);
                write.Write(at);
                at += data.Length;
            }
            foreach (var (_, data) in frames) write.Write(data!);
            return ico.ToArray();
        }
        finally { FreeLibrary(module); }

        static int Depth(ReadOnlyMemory<byte> entry) => BitConverter.ToUInt16(entry.Span[6..]);

        byte[]? Read(nint name, nint type)
        {
            var found = FindResourceW(module, name, type);
            if (found == 0) return null;
            var data = new byte[SizeofResource(module, found)];
            Marshal.Copy(LockResource(LoadResource(module, found)), data, 0, data.Length);
            return data;
        }
    }

    static async Task<SoftwareBitmap> FitAsync(byte[] data, int pixels)
    {
        using var stream = new MemoryStream(data).AsRandomAccessStream();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        var frames = new List<BitmapFrame>();
        for (uint i = 0; i < decoder.FrameCount; i++) frames.Add(await decoder.GetFrameAsync(i));
        var frame = frames.MinBy(f => Distance((int)f.PixelWidth, pixels))!;
        var scale = (double)pixels / Math.Max(frame.PixelWidth, frame.PixelHeight);
        var fit = new BitmapTransform
        {
            ScaledWidth = (uint)Math.Max(1, Math.Round(frame.PixelWidth * scale)), ScaledHeight = (uint)Math.Max(1, Math.Round(frame.PixelHeight * scale)),
            InterpolationMode = BitmapInterpolationMode.Fant,
        };
        return await frame.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied, fit, ExifOrientationMode.RespectExifOrientation, ColorManagementMode.DoNotColorManage);
    }

    /// <summary>Orders sizes: the exact one, then the next larger, and smaller ones last.</summary>
    static int Distance(int size, int wanted) => size >= wanted ? size - wanted : 10_000 - size;

    delegate bool ResourceName(nint module, nint type, nint name, nint data);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern nint LoadLibraryExW(string file, nint reserved, uint flags);
    [DllImport("kernel32.dll")] static extern bool FreeLibrary(nint module);
    [DllImport("kernel32.dll")] static extern bool EnumResourceNamesW(nint module, nint type, ResourceName each, nint data);
    [DllImport("kernel32.dll")] static extern nint FindResourceW(nint module, nint name, nint type);
    [DllImport("kernel32.dll")] static extern int SizeofResource(nint module, nint found);
    [DllImport("kernel32.dll")] static extern nint LoadResource(nint module, nint found);
    [DllImport("kernel32.dll")] static extern nint LockResource(nint loaded);
}
