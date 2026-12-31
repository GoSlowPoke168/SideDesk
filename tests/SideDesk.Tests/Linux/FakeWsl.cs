using SideDesk.Core;
using SideDesk.Core.Linux;

namespace SideDesk.Tests.Linux;

/// <summary>A PC with WSL on it, without WSL. Each command gets the first answer whose text it contains.</summary>
sealed class FakeWsl
{
    public static readonly WslDistro Kali = new("kali-linux", true, 1000, @"C:\kali", "kali", "2026.1");
    public static readonly WslDistro Ubuntu = new("Ubuntu", true, 1000, @"C:\ubuntu", "ubuntu", "24.04");
    public static readonly WslFacts Ready = new(true, new(2, 5, 8, 0), true, false, false, true, true, true, "Ubuntu", [Kali, Ubuntu]);
    public static readonly WslFacts Fresh = Ready with { Installed = false, Version = null, Components = false, Hypervisor = false, Default = null, Distros = [] };

    readonly List<(string Part, Func<string, WslResult> Answer)> _answers = [];

    public WslFacts Facts { get; set; } = Ready;
    public List<string> Ran { get; } = [];
    public List<string> Elevated { get; } = [];
    public Action OnElevated { get; set; } = () => { };
    public long Free { get; set; } = 100L << 30;
    public LinuxSetup Setup => new(() => Facts, Run, (arguments, _) =>
    {
        Elevated.Add(string.Join(' ', arguments));
        OnElevated();
        return Task.FromResult(0);
    }, _ => Free);

    public FakeWsl On(string part, string output = "", int code = 0) => On(part, _ => new(code, output));
    public FakeWsl On(string part, Func<string, WslResult> answer) { _answers.Add((part, answer)); return this; }

    async Task<WslResult> Run(IReadOnlyList<string> arguments, string? input, Action<string>? line, CancellationToken cancel)
    {
        await Task.Yield();
        cancel.ThrowIfCancellationRequested();
        var command = string.Join(' ', arguments);
        Ran.Add(command);
        var result = _answers.FirstOrDefault(a => command.Contains(a.Part)).Answer?.Invoke(command) ?? throw new Xunit.Sdk.XunitException("Not expected: " + command);
        foreach (var text in result.Output.Split('\n')) line?.Invoke(text);
        return result;
    }

    public static string Has(params string[] programs) => string.Join('\n', programs.Select(p => "has " + p)) + "\nend\n";
}
