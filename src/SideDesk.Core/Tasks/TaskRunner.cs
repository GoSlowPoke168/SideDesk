using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace SideDesk.Core;

/// <summary>Starts AI tools in a terminal window of their own, and remembers which ones it started.</summary>
public sealed class TaskRunner : ITaskRunner
{
    sealed record Saved(List<AgentTask> Tasks, List<string> Folders);

    const int RecentLimit = 8;
    const int TooLong = 206;

    /// <summary>Added to every task, or a tool would open apps the way it usually does: on the user's own desktop.</summary>
    public const string Note = "\n\n(From SideDesk: open and use every app, browser or other window only through the sidedesk tools, on the agent desktop, never on my own desktop. If you need one and don't have those tools, tell me to click Connect in SideDesk.)";

    /// <summary>A tool starts out on Windows, so for a Linux it has to switch first.</summary>
    public static string NoteFor(string system) => system == DeskSystem.Windows ? Note
        : Note[..^1] + $" Work on the Linux desktop in {system}: before any other sidedesk tool, call switch_desktop with to \"linux\" and distro \"{system}\".)";

    readonly string _file;
    readonly Func<AgentTool, string?> _find;
    readonly Lock _gate = new();
    readonly List<AgentTask> _tasks = [];
    readonly List<string> _folders = [];

    public event Action? Changed;

    /// <param name="find">Where a program is, or null when it isn't installed. Replaced in tests.</param>
    public TaskRunner(string dataDir, Func<AgentTool, string?>? find = null)
    {
        _file = Path.Combine(dataDir, "tasks.json");
        _find = find ?? (tool => tool.Find());
        var saved = Load();
        _folders.AddRange(saved.Folders);
        foreach (var task in saved.Tasks)
            if (TryOpen(task.Process) is { } process)
            {
                lock (_gate) _tasks.Add(task);
                Watch(task, process);
            }
    }

    public IReadOnlyList<AgentTask> Running { get { lock (_gate) return [.. _tasks]; } }

    /// <summary>Folders of earlier tasks, newest first.</summary>
    public IReadOnlyList<string> RecentFolders { get { lock (_gate) return [.. _folders]; } }

    public IReadOnlyList<AgentTool> Tools => [.. AgentTools.All.Where(t => t.Program.Length > 0 && _find(t) is not null)];

    public AgentTask Start(AgentTool tool, string folder, string prompt, string system = DeskSystem.Windows) => Start(tool, folder, prompt, tool.Arguments(prompt + NoteFor(system)));

    public AgentTask Resume(AgentTool tool, AgentSession session) =>
        Start(tool, session.Folder, "", tool.Resume?.Invoke(session.Id) ?? throw new InvalidOperationException($"{tool.Name} can't open a closed chat again."), session);

    AgentTask Start(AgentTool tool, string folder, string prompt, string[] arguments, AgentSession? session = null)
    {
        var program = _find(tool) ?? throw new InvalidOperationException($"{tool.Name} isn't installed on this PC.");
        if (!Directory.Exists(folder)) throw new InvalidOperationException("That folder doesn't exist.");

        // SideDesk has no console, so Windows gives the program a terminal window of its own.
        var info = new ProcessStartInfo(program) { WorkingDirectory = folder, UseShellExecute = false };
        foreach (var argument in arguments) info.ArgumentList.Add(argument);
        UserEnvironment.Apply(info);

        Process process;
        try { process = Process.Start(info)!; }
        catch (Win32Exception e) when (e.NativeErrorCode == TooLong)
        {
            throw new InvalidOperationException("That task is too long to start with. Shorten it, then add the rest in the terminal.", e);
        }
        catch (Win32Exception e) { throw new InvalidOperationException($"Windows couldn't start {tool.Name}: {e.Message}", e); }

        var task = new AgentTask(Guid.NewGuid(), tool.Id, folder, prompt, new ProcessRef(process.Id, process.StartTime.ToUniversalTime()), session);
        lock (_gate)
        {
            _tasks.Add(task);
            _folders.RemoveAll(f => f.Equals(folder, StringComparison.OrdinalIgnoreCase));
            _folders.Insert(0, folder);
            if (_folders.Count > RecentLimit) _folders.RemoveRange(RecentLimit, _folders.Count - RecentLimit);
            Save();
        }
        Changed?.Invoke();
        Watch(task, process);
        return task;
    }

    public AgentTask? Owning(ProcessRef agent)
    {
        var tasks = Running;
        if (tasks.Count == 0) return null;
        if (tasks.FirstOrDefault(t => t.Process == agent) is { } exact) return exact;
        var process = TryOpen(agent);
        var name = process?.ProcessName;
        while (process is not null)
        {
            var parent = Parent(process);
            process.Dispose();
            process = parent;
            if (parent is null) break;
            // A launcher and its program share a name. Anything else above is another agent, which must keep running.
            if (parent.ProcessName != name) { parent.Dispose(); break; }
            var id = new ProcessRef(parent.Id, parent.StartTime.ToUniversalTime());
            if (tasks.FirstOrDefault(t => t.Process == id) is { } task) { parent.Dispose(); return task; }
        }
        return null;
    }

    public Task StopAsync(ProcessRef agent) => Task.Run(async () =>
    {
        using var process = Open(Owning(agent)?.Process ?? agent);
        if (process is null) return;
        try { process.Kill(entireProcessTree: true); }
        // Refused when SideDesk itself was started by this agent.
        catch (InvalidOperationException) { process.Kill(); }
        catch (AggregateException) when (process.WaitForExit(1000)) { }
        await process.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(10));
    });

    void Watch(AgentTask task, Process process)
    {
        process.Exited += (_, _) =>
        {
            process.Dispose();
            lock (_gate)
            {
                _tasks.Remove(task);
                Save();
            }
            Changed?.Invoke();
        };
        process.EnableRaisingEvents = true;
    }

    Saved Load()
    {
        try { return JsonSerializer.Deserialize<Saved>(File.ReadAllText(_file)) ?? new([], []); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return new([], []); }
    }

    // A list that can't be saved only matters after a restart, so it never gets in the way of a running task.
    void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_file)!);
            File.WriteAllText(_file + ".new", JsonSerializer.Serialize(new Saved(_tasks, _folders)));
            File.Move(_file + ".new", _file, overwrite: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    /// <summary>The process only if it is still the same one. The open handle keeps its id from being reused.</summary>
    internal static Process? Open(ProcessRef wanted)
    {
        Process process;
        try { process = Process.GetProcessById(wanted.Id); }
        catch (ArgumentException) { return null; }
        try
        {
            _ = process.SafeHandle;
            if (process.StartTime.ToUniversalTime() == wanted.StartedUtc && !process.HasExited) return process;
        }
        catch (InvalidOperationException) { }
        process.Dispose();
        return null;
    }

    static Process? TryOpen(ProcessRef wanted)
    {
        try { return Open(wanted); }
        catch (Win32Exception) { return null; }
    }

    static Process? Parent(Process process)
    {
        try
        {
            if (NtQueryInformationProcess(process.Handle, 0, out var basics, Marshal.SizeOf<Basics>(), out _) != 0) return null;
            var parent = Process.GetProcessById((int)basics.Parent);
            if (parent.StartTime <= process.StartTime) return parent;
            parent.Dispose();
            return null;
        }
        catch (Exception e) when (e is ArgumentException or InvalidOperationException or Win32Exception) { return null; }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Basics { public nint Status, Peb, Affinity, Priority, Id, Parent; }

    [DllImport("ntdll.dll")]
    static extern int NtQueryInformationProcess(nint process, int kind, out Basics info, int size, out int needed);
}
