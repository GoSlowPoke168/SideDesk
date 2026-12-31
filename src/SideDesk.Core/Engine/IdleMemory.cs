using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

namespace SideDesk.Engine;

/// <summary>Lets programs that sit unused give their memory back to Windows. They keep running and take back what they need when used.</summary>
public static class IdleMemory
{
    static System.Threading.Timer? _timer;
    static readonly Dictionary<(int Id, DateTime Started), QuietProcess> Known = [];

    /// <param name="processes">Asked anew each time; disposed here.</param>
    public static void Watch(Func<IEnumerable<Process>> processes, int everyMs = 60_000) =>
        _timer ??= new(_ =>
        {
            // Saving memory is never worth ending the program for.
            try { Look(processes()); } catch (Exception) { }
            _timer!.Change(everyMs, Timeout.Infinite);
        }, null, everyMs, Timeout.Infinite);

    public static void WatchSelf() => Watch(() => [Process.GetCurrentProcess()]);

    /// <summary>Everything on the agent desktop, Windows' own programs included. Those of other accounts are skipped.</summary>
    public static IEnumerable<Process> OfThisSession()
    {
        using var self = Process.GetCurrentProcess();
        var session = self.SessionId;
        return Process.GetProcesses().Where(p => p.SessionId == session);
    }

    static void Look(IEnumerable<Process> processes)
    {
        var seen = new HashSet<(int, DateTime)>();
        foreach (var process in processes)
        {
            using (process)
            {
                try
                {
                    var key = (process.Id, process.StartTime);
                    seen.Add(key);
                    if (!Known.TryGetValue(key, out var quiet)) Known[key] = quiet = new();
                    if (!quiet.Look(process.TotalProcessorTime, process.WorkingSet64) || !SetProcessWorkingSetSize(process.Handle, -1, -1)) continue;
                    process.Refresh();
                    quiet.GaveBack(process.WorkingSet64);
                }
                catch (Exception e) when (e is Win32Exception or InvalidOperationException) { }
            }
        }
        foreach (var gone in Known.Keys.Where(k => !seen.Contains(k)).ToList()) Known.Remove(gone);
    }

    [DllImport("kernel32.dll")] static extern bool SetProcessWorkingSetSize(IntPtr process, nint min, nint max);
}
