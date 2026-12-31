namespace SideDesk.Engine.Tests;

public sealed class EngineSwitchTests : IDisposable
{
    private readonly Folder folder = new();
    private readonly EngineSwitch turn;

    public EngineSwitchTests()
    {
        folder.AddStandIn();
        turn = new(folder.Path);
    }

    public void Dispose() => folder.Dispose();

    private string[] Asked() => File.ReadAllLines(Path.Combine(folder.Path, "asked.txt"));

    [Fact]
    public async Task EachRunsItsCommandWithoutAWindow()
    {
        (Func<Task> Act, string[] Arguments)[] all =
        [
            (turn.TurnOnWindows, ["up"]),
            (turn.TurnOffWindows, ["down"]),
            (() => turn.TurnOnLinux("Debian"), ["up", "linux", "Debian"]),
            (() => turn.TurnOffLinux("Debian"), ["down", "linux", "Debian"]),
            (turn.Tidy, ["tidy"]),
        ];
        foreach (var (act, arguments) in all)
        {
            await act();
            Assert.Equal(["no window", .. arguments], Asked());
        }
    }

    [Theory]
    [InlineData("My Linux")]
    [InlineData("a\" down all \"b")]
    [InlineData("ends with \\")]
    [InlineData("\\\" x")]
    [InlineData("日本 é")]
    public async Task ANameStaysOneArgument(string distro)
    {
        await turn.TurnOffLinux(distro);
        Assert.Equal(["no window", "down", "linux", distro], Asked());
    }

    [Theory]
    [InlineData("")]
    [InlineData(" ")]
    public async Task WithoutANameNothingRuns(string distro)
    {
        await Assert.ThrowsAsync<ArgumentException>(() => turn.TurnOffLinux(distro));
        Assert.False(File.Exists(Path.Combine(folder.Path, "asked.txt")));
    }

    [Theory]
    [InlineData("1|Linux „é 漢“ isn't there.\r\n", "Linux „é 漢“ isn't there.")]
    [InlineData("3|", "SideDeskCli.exe ended with code 3.")]
    public async Task AFailureIsSaidInItsWords(string answer, string message)
    {
        folder.Write("answer.txt", answer);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(turn.TurnOnWindows);
        Assert.Equal(message, error.Message);
    }

    [Fact]
    public async Task WordsWithoutAFailureAreNoError()
    {
        folder.Write("answer.txt", "0|by the way");
        await turn.TurnOnWindows();
    }

    [Fact]
    public async Task AProgramThatIsMissingIsAFailureToo()
    {
        var error = await Assert.ThrowsAsync<InvalidOperationException>(new EngineSwitch(Path.Combine(folder.Path, "none")).Tidy);
        Assert.Contains("SideDeskCli.exe couldn't be started", error.Message);
    }
}
