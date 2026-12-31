using System.Diagnostics;
using System.Text;
using SideDesk.Core;

namespace SideDesk.Tests.Tasks;

/// <summary>A windowless program that records its arguments and waits, standing in for the AI tools.</summary>
public sealed class Dummy : IDisposable
{
    const string Source = """
        using System; using System.Diagnostics; using System.IO; using System.Linq; using System.Text; using System.Threading;
        static class P {
            static void Write(string name, string text) { File.WriteAllText(name + ".tmp", text); File.Move(name + ".tmp", name); }
            static void Main(string[] args) {
                if (File.Exists("spawn")) {
                    Directory.CreateDirectory("child");
                    Process.Start(new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName) { UseShellExecute = false, WorkingDirectory = Path.GetFullPath("child") });
                }
                Write("env", string.Join("\n", Environment.GetEnvironmentVariables().Keys.Cast<string>()));
                Write("args", string.Join("\n", args.Select(a => Convert.ToBase64String(Encoding.Unicode.GetBytes(a)))));
                Write("pid", Process.GetCurrentProcess().Id.ToString());
                for (var i = 0; i < 300 && !File.Exists("quit"); i++) Thread.Sleep(100);
            }
        }
        """;

    readonly List<Process> _seen = [];
    readonly List<TaskRunner> _runners = [];

    public string Root { get; } = Directory.CreateTempSubdirectory("sidedesk-tasks-").FullName;
    public string Exe => Program.Value;
    public string Data => Path.Combine(Root, "data");

    // Shared, because every new copy is scanned by the antivirus before it may start.
    static readonly Lazy<string> Program = new(() =>
    {
        var folder = Directory.CreateTempSubdirectory("sidedesk dummy ").FullName;
        AppDomain.CurrentDomain.ProcessExit += (_, _) => Delete(folder);
        var (source, exe) = (Path.Combine(folder, "dummy.cs"), Path.Combine(folder, "dummy agent.exe"));
        File.WriteAllText(source, Source);
        var csc = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), @"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
        using var build = Process.Start(new ProcessStartInfo(csc, ["/nologo", "/target:winexe", $"/out:{exe}", source]) { CreateNoWindow = true, RedirectStandardOutput = true })!;
        var output = build.StandardOutput.ReadToEnd();
        build.WaitForExit();
        return File.Exists(exe) ? exe : throw new InvalidOperationException(output);
    });

    public string Folder(string name = "project one", bool spawns = false)
    {
        var folder = Directory.CreateDirectory(Path.Combine(Root, name)).FullName;
        if (spawns) File.WriteAllText(Path.Combine(folder, "spawn"), "");
        return folder;
    }

    public TaskRunner Runner()
    {
        var runner = new TaskRunner(Data, _ => Exe);
        _runners.Add(runner);
        return runner;
    }

    public Process Track(int id)
    {
        var process = Process.GetProcessById(id);
        _ = process.SafeHandle;
        _seen.Add(process);
        return process;
    }

    public Process Running(string folder) => Track(int.Parse(Read(folder, "pid")));

    public static string[] Args(string folder) =>
        Read(folder, "args").Split('\n').Select(a => Encoding.Unicode.GetString(Convert.FromBase64String(a))).ToArray();

    public static string Read(string folder, string name)
    {
        var path = Path.Combine(folder, name);
        string? text = null;
        // The antivirus can hold a new file for a moment.
        Assert.True(SpinWait.SpinUntil(() => { try { text = File.ReadAllText(path); } catch (IOException) { } return text is not null; }, 10_000), $"{name} was not written");
        return text!;
    }

    public static ProcessRef Ref(Process process) => new(process.Id, process.StartTime.ToUniversalTime());

    public void Dispose()
    {
        foreach (var process in _seen)
        {
            if (!process.HasExited) process.Kill();
            process.WaitForExit(5000);
            process.Dispose();
        }
        SpinWait.SpinUntil(() => _runners.All(r => r.Running.Count == 0), 5000);
        Delete(Root);
    }

    static void Delete(string folder)
    {
        for (var i = 0; i < 20; i++)
            try { Directory.Delete(folder, true); return; }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Thread.Sleep(50); }
    }
}
