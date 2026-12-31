using SideDesk.Core;

namespace SideDesk.Tests.Tasks;

public sealed class TaskRunnerTests : IDisposable
{
    static readonly AgentTool Claude = AgentTools.ById("claude")!, Codex = AgentTools.ById("codex")!;

    readonly Dummy _dummy = new();

    public void Dispose() => _dummy.Dispose();

    [Theory]
    [InlineData("Check that Pause works")]
    [InlineData("Say \"hello\" and 'bye'")]
    [InlineData("a; b & c | d > e < f ^ g")]
    [InlineData("100% of %PATH% and !x! and $env:TEMP `n $(whoami)")]
    [InlineData("first line\nsecond line\n\n- third")]
    [InlineData("ends with a backslash \\")]
    [InlineData("C:\\some folder\\\"quoted\\\\\" end")]
    [InlineData("  spaces and\ttabs  kept  ")]
    [InlineData("Größe ändern: 日本語 🙂")]
    [InlineData("* ? [a] {b}")]
    public void Prompt_arrives_unchanged(string prompt)
    {
        foreach (var tool in AgentTools.All.Where(t => t.Program.Length > 0))
        {
            var folder = _dummy.Folder(tool.Id);
            _dummy.Runner().Start(tool, folder, prompt);
            _dummy.Running(folder);
            Assert.Equal(tool.Arguments(prompt + TaskRunner.Note), Dummy.Args(folder));
            Assert.EndsWith(prompt + TaskRunner.Note, Dummy.Args(folder)[^1]);
        }
    }

    [Theory]
    [InlineData("claude", "fix the bug", new[] { "fix the bug" })]
    [InlineData("claude", "--help me", new[] { "--", "--help me" })]
    [InlineData("claude", "- one\n- two", new[] { "--", "- one\n- two" })]
    [InlineData("claude", "update", new[] { "update" })]
    [InlineData("codex", "fix the bug", new[] { "--no-daemon", "--", "fix the bug" })]
    [InlineData("codex", "review", new[] { "--no-daemon", "--", "review" })]
    [InlineData("codex", "--help", new[] { "--no-daemon", "--", "--help" })]
    [InlineData("antigravity", "--help", new[] { "--prompt-interactive=--help" })]
    [InlineData("opencode", "stats", new[] { "--standalone", "--prompt=stats" })]
    public void Prompt_is_never_read_as_an_option_or_command(string id, string prompt, string[] expected)
    {
        var folder = _dummy.Folder();
        _dummy.Runner().Start(AgentTools.ById(id)!, folder, prompt);
        _dummy.Running(folder);
        Assert.Equal([.. expected[..^1], expected[^1] + TaskRunner.Note], Dummy.Args(folder));
    }

    [Fact]
    public void An_agent_for_a_Linux_is_told_to_switch_to_it()
    {
        var folder = _dummy.Folder();
        _dummy.Runner().Start(Claude, folder, "hi there", "kali-linux");
        _dummy.Running(folder);
        var told = Dummy.Args(folder)[^1];
        Assert.StartsWith("hi there" + TaskRunner.Note[..^1], told);
        Assert.EndsWith("call switch_desktop with to \"linux\" and distro \"kali-linux\".)", told);
    }

    [Theory]
    [InlineData("claude", "a-1", new[] { "--resume", "a-1" })]
    [InlineData("claude", null, new[] { "--resume" })]
    [InlineData("codex", "a-1", new[] { "resume", "--no-daemon", "a-1" })]
    [InlineData("codex", null, new[] { "resume", "--no-daemon" })]
    [InlineData("antigravity", "a-1", new[] { "--conversation=a-1" })]
    [InlineData("opencode", "a-1", new[] { "--standalone", "--session=a-1" })]
    public void A_closed_session_is_opened_again(string id, string? session, string[] expected)
    {
        var folder = _dummy.Folder();
        var runner = _dummy.Runner();
        var task = runner.Resume(AgentTools.ById(id)!, new(session, folder));
        Assert.Equal(task.Process, Dummy.Ref(_dummy.Running(folder)));
        Assert.Equal(expected, Dummy.Args(folder));
        Assert.Equal([task], runner.Running);
        Assert.Equal(new AgentSession(session, folder), task.Session);
    }

    [Fact]
    public void Says_why_a_closed_session_cannot_be_opened()
    {
        var runner = _dummy.Runner();
        string Words(AgentTool tool, AgentSession session) => Assert.Throws<InvalidOperationException>(() => runner.Resume(tool, session)).Message;
        Assert.Equal("Antigravity can't open a closed chat again.", Words(AgentTools.ById("antigravity")!, new(null, _dummy.Folder())));
        Assert.Equal("That folder doesn't exist.", Words(Claude, new("a", Path.Combine(_dummy.Root, "gone"))));
    }

    [Fact]
    public void Another_sessions_variables_are_not_passed_on()
    {
        Environment.SetEnvironmentVariable("CLAUDE_CODE_SIDEDESK_TEST", "1");
        Environment.SetEnvironmentVariable("NO_COLOR", "1");
        try
        {
            var folder = _dummy.Folder();
            _dummy.Runner().Start(Claude, folder, "hi there");
            _dummy.Running(folder);
            var names = Dummy.Read(folder, "env").Split('\n');
            Assert.DoesNotContain("CLAUDE_CODE_SIDEDESK_TEST", names);
            Assert.DoesNotContain("NO_COLOR", names);
            Assert.Contains("USERPROFILE", names);
            Assert.Contains(names, n => n.Equals("Path", StringComparison.OrdinalIgnoreCase));
        }
        finally
        {
            Environment.SetEnvironmentVariable("CLAUDE_CODE_SIDEDESK_TEST", null);
            Environment.SetEnvironmentVariable("NO_COLOR", null);
        }
    }

    [Fact]
    public async Task Stop_ends_the_task_and_its_children_only()
    {
        var folder = _dummy.Folder(spawns: true);
        var other = _dummy.Folder("other");
        var runner = _dummy.Runner();
        var task = runner.Start(Claude, folder, "hi there");
        runner.Start(Codex, other, "hi there");
        var (parent, child, bystander) = (_dummy.Running(folder), _dummy.Running(Path.Combine(folder, "child")), _dummy.Running(other));

        await runner.StopAsync(task.Process);

        Assert.True(parent.WaitForExit(5000));
        Assert.True(child.WaitForExit(5000));
        Assert.False(bystander.HasExited);
        Assert.True(SpinWait.SpinUntil(() => runner.Running.Count == 1, 5000));
    }

    [Fact]
    public async Task Stop_ends_a_process_the_user_started()
    {
        var folder = _dummy.Folder();
        using var started = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(_dummy.Exe) { WorkingDirectory = folder })!;
        var process = _dummy.Running(folder);
        var runner = _dummy.Runner();
        Assert.Null(runner.Owning(Dummy.Ref(process)));
        await runner.StopAsync(Dummy.Ref(process));
        Assert.True(process.HasExited);
    }

    [Theory]
    [InlineData(1)]
    [InlineData(-1)]
    [InlineData(TimeSpan.TicksPerHour)]
    public async Task Wrong_start_time_never_stops_a_process(long ticks)
    {
        var folder = _dummy.Folder();
        var runner = _dummy.Runner();
        var task = runner.Start(Claude, folder, "hi there");
        var process = _dummy.Running(folder);

        await runner.StopAsync(task.Process with { StartedUtc = task.Process.StartedUtc.AddTicks(ticks) });

        Assert.False(process.WaitForExit(500));
        Assert.Single(runner.Running);
    }

    [Fact]
    public void Owning_finds_the_task_from_the_process_or_its_child()
    {
        var folder = _dummy.Folder(spawns: true);
        var runner = _dummy.Runner();
        var task = runner.Start(Claude, folder, "hi there");
        var (parent, child) = (_dummy.Running(folder), _dummy.Running(Path.Combine(folder, "child")));

        Assert.Equal(task, runner.Owning(Dummy.Ref(parent)));
        Assert.Equal(task, runner.Owning(Dummy.Ref(child)));
        Assert.Null(runner.Owning(Dummy.Ref(child) with { StartedUtc = DateTime.UtcNow }));
        Assert.Null(runner.Owning(new ProcessRef(Environment.ProcessId, System.Diagnostics.Process.GetCurrentProcess().StartTime.ToUniversalTime())));
    }

    [Fact]
    public void Running_tasks_survive_an_app_restart_and_dead_ones_are_dropped()
    {
        var (alive, dead) = (_dummy.Folder("alive"), _dummy.Folder("dead"));
        var first = _dummy.Runner();
        var kept = first.Start(Claude, alive, "keep \"this\"\nplease");
        first.Start(Codex, dead, "drop this");
        _dummy.Running(alive);
        var gone = _dummy.Running(dead);
        gone.Kill();
        gone.WaitForExit();

        Assert.Equal([kept], _dummy.Runner().Running);
    }

    [Fact]
    public void A_reused_process_id_is_not_taken_for_a_task()
    {
        var folder = _dummy.Folder();
        var task = _dummy.Runner().Start(Claude, folder, "hi there");
        _dummy.Running(folder);
        var file = Path.Combine(_dummy.Data, "tasks.json");
        var text = File.ReadAllText(file);
        var stamp = task.Process.StartedUtc.ToString("yyyy-MM-ddTHH:mm:ss");
        Assert.Contains(stamp, text);
        File.WriteAllText(file, text.Replace(stamp, task.Process.StartedUtc.AddDays(-1).ToString("yyyy-MM-ddTHH:mm:ss")));

        Assert.Empty(_dummy.Runner().Running);
    }

    [Fact]
    public void A_damaged_file_is_ignored()
    {
        Directory.CreateDirectory(_dummy.Data);
        File.WriteAllText(Path.Combine(_dummy.Data, "tasks.json"), "{ not json");
        Assert.Empty(_dummy.Runner().Running);
    }

    [Fact]
    public void Changed_is_raised_on_start_and_when_the_task_ends()
    {
        var folder = _dummy.Folder();
        var runner = _dummy.Runner();
        var count = 0;
        runner.Changed += () => Interlocked.Increment(ref count);
        runner.Start(Claude, folder, "hi there");
        Assert.Equal(1, count);
        var process = _dummy.Running(folder);
        File.WriteAllText(Path.Combine(folder, "quit"), "");
        process.WaitForExit();
        Assert.True(SpinWait.SpinUntil(() => count == 2, 5000));
        Assert.Empty(runner.Running);
    }

    [Fact]
    public void Recent_folders_are_newest_first_without_repeats_and_survive_a_restart()
    {
        var (a, b) = (_dummy.Folder("a"), _dummy.Folder("b"));
        var runner = _dummy.Runner();
        foreach (var folder in new[] { a, b, a.ToUpperInvariant() })
        {
            var task = runner.Start(Claude, folder, "hi there");
            _dummy.Track(task.Process.Id);
        }
        Assert.Equal([a.ToUpperInvariant(), b], _dummy.Runner().RecentFolders);
    }

    [Fact]
    public void Failures_say_what_went_wrong()
    {
        var missing = new TaskRunner(_dummy.Data, _ => null);
        Assert.Empty(missing.Tools);
        Assert.Equal("Codex isn't installed on this PC.", Assert.Throws<InvalidOperationException>(() => missing.Start(Codex, _dummy.Root, "hi")).Message);

        var runner = _dummy.Runner();
        Assert.Equal("That folder doesn't exist.", Assert.Throws<InvalidOperationException>(() => runner.Start(Claude, Path.Combine(_dummy.Root, "nope"), "hi")).Message);
        Assert.StartsWith("That task is too long", Assert.Throws<InvalidOperationException>(() => runner.Start(Claude, _dummy.Folder(), new string('x', 40_000))).Message);
        Assert.Empty(runner.Running);
    }
}
