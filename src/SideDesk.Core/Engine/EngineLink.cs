using System.IO;
using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.Win32.SafeHandles;

namespace SideDesk.Engine;

/// <summary>Where the engines are found and how they are doing. Nothing here turns one on or off.</summary>
public sealed class EngineLink
{
    /// <summary>For RegisterWindowMessage. Sent to <see cref="EngineState.Window"/>: wParam is the viewer's window, lParam 1 or 0.</summary>
    public const string ViewMessage = "SideDesk.View";

    public string DataFolder { get; init; } = Path.Combine(LocalAppData(), "SideDesk");

    public string WindowsPipe { get; init; } = "sidedesk-agent";

    /// <summary>A Linux's pipe is this and its name in lower case.</summary>
    public string LinuxPipePrefix { get; init; } = "sidedesk-linux-";

    public string WindowsStateFile => Path.Combine(DataFolder, "host.json");

    public string LinuxPipe(string distro) => LinuxPipePrefix + distro.ToLowerInvariant();

    public string LinuxStateFile(string distro) => Path.Combine(DataFolder, $"linux-{distro.ToLowerInvariant()}.json");

    public string LinuxWallpaperFile(string distro) => Path.Combine(DataFolder, $"linux-{distro.ToLowerInvariant()}.jpg");

    /// <summary>Null when it has never been on.</summary>
    public EngineState? Windows() => EngineState.Read(WindowsStateFile);

    /// <summary>Null when it has never been on, and for a moment while it is being turned on.</summary>
    public EngineState? Linux(string distro) => EngineState.Read(LinuxStateFile(distro));

    /// <summary>Every Linux that has been on.</summary>
    public IReadOnlyList<EngineState> KnownLinux()
    {
        if (!Directory.Exists(DataFolder))
            return [];
        var files = Directory.GetFiles(DataFolder, "linux-*.json").Order(StringComparer.OrdinalIgnoreCase);
        return [.. files.Select(EngineState.Read).OfType<EngineState>().Where(state => state.Distro is not null)];
    }

    /// <summary>Those whose engine runs, ready or not.</summary>
    public IReadOnlyList<EngineState> RunningLinux() => [.. KnownLinux().Where(state => state.IsAlive())];

    /// <summary>Those that can be used now. Waits up to half a second for each that is on but doesn't answer.</summary>
    public IReadOnlyList<EngineState> ReadyLinux() =>
        [.. RunningLinux().Where(state => state.State == "logged-in" && IsReachable(LinuxPipe(state.Distro!)))];

    /// <summary>Whether any desktop is on or being turned on, also while it waits for the user to sign in.</summary>
    public bool IsAnyOn() => Windows()?.IsOn() == true || KnownLinux().Any(state => state.IsOn());

    /// <summary>Whether Windows allows a second desktop.</summary>
    public static bool AreChildSessionsAllowed() => WTSIsChildSessionsEnabled(out var enabled) && enabled;

    private static bool IsReachable(string pipe)
    {
        try
        {
            using var client = OwnPipe.Client(pipe);
            client.Connect(500);
            OwnPipe.Check(client);
            return true;
        }
        catch (Exception e) when (e is TimeoutException or IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    /// <summary>As the engine finds it: the variable goes first.</summary>
    private static string LocalAppData() =>
        Environment.GetEnvironmentVariable("LOCALAPPDATA") is { } set && Path.IsPathFullyQualified(set)
            ? set
            : Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);

    [DllImport("wtsapi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool WTSIsChildSessionsEnabled([MarshalAs(UnmanagedType.Bool)] out bool enabled);
}

/// <summary>What an engine says about itself in its state file.</summary>
/// <param name="State">connecting, credentials, connected, logged-in, disconnected, stopped or error; for a Linux starting, logged-in,
/// error or stopped.</param>
/// <param name="Detail">A sentence for the user.</param>
/// <param name="Problem">What went wrong, as a code such as wrong-password.</param>
/// <param name="Window">The window that shows the desktops, 0 when there is none.</param>
/// <param name="Distro">Null for Windows.</param>
/// <param name="Full">Whether desktops of this Linux can have a taskbar and menu.</param>
/// <param name="Written">When the file was last written, in UTC.</param>
public sealed record EngineState(
    int ProcessId, int ParentSession, string State, string? Detail, string? Problem, int Width, int Height, nint Window, string? Distro, bool Full,
    DateTime Written)
{
    private const string Program = "SideDeskEngine";
    private const uint StillActive = 259;
    private const uint QueryLimitedInformation = 0x1000;
    /// <summary>The time of a file can lie some ms before that of a process which began earlier.</summary>
    private static readonly TimeSpan ClockStep = TimeSpan.FromMilliseconds(100);

    /// <summary>Null when the file isn't there or isn't whole. Waits up to half a second when it can't be read.</summary>
    public static EngineState? Read(string file)
    {
        for (var tries = 25; ; tries--)
        {
            try
            {
                using var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                var written = File.GetLastWriteTimeUtc(stream.SafeFileHandle);
                using var reader = new StreamReader(stream);
                return Parse(reader.ReadToEnd(), written);
            }
            catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException)
            {
                return null;
            }
            // Somebody replaces or scans it, which must not look like a dead host.
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                if (tries == 0)
                    return null;
                Thread.Sleep(20);
            }
        }
    }

    /// <summary>Whether the engine that wrote this still runs.</summary>
    public bool IsAlive()
    {
        using var process = OpenProcess(QueryLimitedInformation, false, ProcessId);
        if (process.IsInvalid || !GetExitCodeProcess(process, out var code) || code != StillActive)
            return false;
        var path = new char[32768];
        var length = path.Length;
        // After an update it is called something like SideDeskEngine.old-1.exe.
        if (!QueryFullProcessImageName(process, 0, path, ref length)
            || !Path.GetFileName(path.AsSpan(0, length)).StartsWith(Program, StringComparison.OrdinalIgnoreCase))
            return false;
        // The Windows engine has the same name, so the id can be that of a younger one.
        return Distro is null
            || GetProcessTimes(process, out var started, out _, out _, out _) && DateTime.FromFileTimeUtc(started) <= Written + ClockStep;
    }

    /// <summary>Whether it is on or being turned on.</summary>
    public bool IsOn() => State is not ("stopped" or "error") && IsAlive();

    private static EngineState? Parse(string text, DateTime written)
    {
        try
        {
            using var json = JsonDocument.Parse(text);
            var all = json.RootElement;
            string? Text(string name) => all.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String ? value.GetString() : null;
            long Number(string name) => all.TryGetProperty(name, out var value) && value.TryGetInt64(out var number) ? number : 0;
            if (Text("state") is not { } state || (int)Number("pid") is not (> 0 and var id))
                return null;
            var full = all.TryGetProperty("full", out var value) && value.ValueKind == JsonValueKind.True;
            return new(id, (int)Number("parentSession"), state, Text("detail"), Text("problem"), (int)Number("width"), (int)Number("height"),
                (nint)Number("hwnd"), Text("distro"), full, written);
        }
        // The second is for a value of another kind than expected.
        catch (Exception e) when (e is JsonException or InvalidOperationException)
        {
            return null;
        }
    }

    [DllImport("kernel32.dll")]
    private static extern SafeProcessHandle OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, int id);

    [DllImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetExitCodeProcess(SafeProcessHandle process, out uint code);

    [DllImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool GetProcessTimes(SafeProcessHandle process, out long started, out long ended, out long kernel, out long user);

    [DllImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool QueryFullProcessImageName(SafeProcessHandle process, uint flags, [Out] char[] path, ref int length);
}
