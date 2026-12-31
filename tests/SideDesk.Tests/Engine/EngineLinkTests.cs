using System.IO.Pipes;

namespace SideDesk.Engine.Tests;

public sealed class EngineLinkTests : IDisposable
{
    private readonly Folder folder = new();

    private EngineLink Link => folder.Link;

    public void Dispose() => folder.Dispose();

    private static string Json(int id, string state, string distro = "null") =>
        $$"""{"pid":{{id}},"parentSession":1,"state":"{{state}}","detail":null,"width":1680,"height":1188,"hwnd":77,"distro":{{distro}},"full":true}""";

    [Fact]
    public void NamesAreThoseOfTheEngine()
    {
        var link = new EngineLink();
        var data = Path.Combine(Environment.GetEnvironmentVariable("LOCALAPPDATA")!, "SideDesk");
        Assert.Equal(data, link.DataFolder);
        Assert.Equal(("sidedesk-agent", "sidedesk-linux-ubuntu-24.04"), (link.WindowsPipe, link.LinuxPipe("Ubuntu-24.04")));
        Assert.Equal(Path.Combine(data, "host.json"), link.WindowsStateFile);
        Assert.Equal(Path.Combine(data, "linux-debian.json"), link.LinuxStateFile("Debian"));
        Assert.Equal(Path.Combine(data, "linux-debian.jpg"), link.LinuxWallpaperFile("Debian"));
        Assert.Equal("SideDesk.View", EngineLink.ViewMessage);
    }

    [Fact]
    public void AStateFileIsRead()
    {
        Assert.Null(Link.Windows());
        folder.Write("host.json", """{"pid":5,"parentSession":2,"state":"error","problem":"lost","detail":"No é.","width":1680,"height":1188,"hwnd":2147480001}""");
        var state = Link.Windows()!;
        Assert.Equal(new EngineState(5, 2, "error", "No é.", "lost", 1680, 1188, 2147480001, null, false, state.Written), state);
        Assert.InRange(state.Written, DateTime.UtcNow.AddMinutes(-1), DateTime.UtcNow.AddMinutes(1));
        Assert.Null(EngineState.Read(folder.Write("host.json", Json(5, "logged-in")))!.Problem);
        Assert.Null(EngineState.Read(Path.Combine(folder.Path, "no folder", "host.json")));
    }

    [Theory]
    [InlineData("")]
    [InlineData("""{"pid":5,"state":"logg""")]
    [InlineData("[]")]
    [InlineData("null")]
    [InlineData("""{"state":"logged-in"}""")]
    [InlineData("""{"pid":"5","state":"logged-in"}""")]
    [InlineData("""{"pid":5}""")]
    public void OneThatIsNotWholeIsNone(string text) => Assert.Null(EngineState.Read(folder.Write("host.json", text)));

    [Fact]
    public async Task OneThatIsLockedForAMomentIsReadAfterwards()
    {
        var file = folder.Write("host.json", Json(5, "connecting"));
        var gone = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.None);
        var reading = Task.Run(Link.Windows);
        await Task.Delay(100);
        Assert.False(reading.IsCompleted);
        gone.Dispose();
        Assert.Equal("connecting", (await reading)?.State);
    }

    [Fact]
    public async Task OneThatIsBeingReplacedIsAlwaysThere()
    {
        folder.Write("host.json", Json(1, "connecting"));
        var writing = Task.Run(() =>
        {
            for (var n = 2; n < 300; n++)
            {
                var next = folder.Write("next", Json(n, "connecting"));
                for (var isDone = false; !isDone;)
                {
                    try
                    {
                        File.Move(next, Link.WindowsStateFile, true);
                        isDone = true;
                    }
                    catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                    {
                        Thread.Sleep(1);
                    }
                }
            }
        });
        while (!writing.IsCompleted)
            Assert.NotNull(Link.Windows());
        await writing;
        Assert.Equal(299, Link.Windows()?.ProcessId);
    }

    [Theory]
    [InlineData("SideDeskEngine.exe", true)]
    [InlineData("sidedeskengine.old-1.exe", true)]
    [InlineData("Other.exe", false)]
    public void AHostIsAliveByItsProcessAndName(string program, bool isAlive)
    {
        folder.Write("host.json", Json(folder.Start(program), "logged-in"));
        Assert.Equal((isAlive, isAlive), (Link.Windows()!.IsAlive(), Link.IsAnyOn()));
        folder.End();
        Assert.Equal((false, false), (Link.Windows()!.IsAlive(), Link.IsAnyOn()));
    }

    [Fact]
    public void ALinuxMustHaveBegunBeforeItsFileWasWritten()
    {
        var id = folder.Start("SideDeskEngine.exe");
        var file = folder.Write("linux-debian.json", Json(id, "logged-in", "\"Debian\""));
        Assert.True(Link.Linux("DEBIAN")!.IsAlive());
        var started = System.Diagnostics.Process.GetProcessById(id).StartTime.ToUniversalTime();
        File.SetLastWriteTimeUtc(file, started.AddMilliseconds(-16));
        Assert.True(Link.Linux("Debian")!.IsAlive());
        File.SetLastWriteTimeUtc(file, started.AddSeconds(-1));
        Assert.False(Link.Linux("Debian")!.IsAlive());
        // For Windows, the name is enough.
        File.SetLastWriteTimeUtc(folder.Write("host.json", Json(id, "logged-in")), DateTime.UtcNow.AddMinutes(-1));
        Assert.True(Link.Windows()!.IsAlive());
    }

    [Fact]
    public void LinuxesAreKnownRunningOrReady()
    {
        static string[] Names(IEnumerable<EngineState> states) => [.. states.Select(state => state.Distro!)];
        Assert.Empty(new EngineLink { DataFolder = Path.Combine(folder.Path, "none") }.KnownLinux());
        var id = folder.Start("SideDeskEngine.exe");
        folder.Write("linux-arch.json", Json(id, "logged-in", "\"Arch\""));
        folder.Write("linux-debian.json", Json(id, "logged-in", "\"Debian\""));
        folder.Write("linux-kali.json", Json(id, "starting", "\"kali\""));
        folder.Write("linux-old.json", Json(int.MaxValue, "logged-in", "\"Old\""));
        folder.Write("linux-half.json", "{");
        folder.Write("linux-debian.jpg", "");
        folder.Write("host.json", Json(id, "stopped"));
        NamedPipeServerStream Pipe(string name) => new(Link.LinuxPipe(name), PipeDirection.InOut, 1, PipeTransmissionMode.Byte, PipeOptions.CurrentUserOnly);
        using var debian = Pipe("Debian");
        using var kali = Pipe("kali");
        Assert.Equal(["Arch", "Debian", "kali", "Old"], Names(Link.KnownLinux()));
        Assert.Equal(["Arch", "Debian", "kali"], Names(Link.RunningLinux()));
        Assert.Equal(["Debian"], Names(Link.ReadyLinux()));
        Assert.True(Link.IsAnyOn());
    }

    [Theory]
    [InlineData("connecting", true)]
    [InlineData("credentials", true)]
    [InlineData("disconnected", true)]
    [InlineData("stopped", false)]
    [InlineData("error", false)]
    public void OneThatIsEndingIsNotOn(string state, bool isOn)
    {
        folder.Write("host.json", Json(folder.Start("SideDeskEngine.exe"), state));
        Assert.Equal(isOn, Link.IsAnyOn());
    }

    [Fact]
    public void AskingWindowsChangesNothing() =>
        Assert.Equal(EngineLink.AreChildSessionsAllowed(), EngineLink.AreChildSessionsAllowed());
}
