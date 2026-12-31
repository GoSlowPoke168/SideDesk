using System.Diagnostics;

namespace SideDesk.Engine.Tests;

/// <summary>A test's own folder, with the stand-in for SideDeskCli.exe when it is wanted.</summary>
public sealed class Folder : IDisposable
{
    private readonly List<Process> engines = [];

    public string Name { get; } = $"sidedesk link é {Guid.NewGuid():N}";

    public string Path { get; }

    public EngineLink Link { get; }

    public Folder()
    {
        Path = System.IO.Path.Combine(System.IO.Path.GetTempPath(), Name);
        Directory.CreateDirectory(Path);
        Link = new() { DataFolder = Path, WindowsPipe = Name, LinuxPipePrefix = Name + "-" };
    }

    public string Write(string file, string text)
    {
        file = System.IO.Path.Combine(Path, file);
        File.WriteAllText(file, text);
        return file;
    }

    public void AddStandIn()
    {
        foreach (var file in Directory.GetFiles(AppContext.BaseDirectory, "SideDeskCli.*"))
            File.Copy(file, System.IO.Path.Combine(Path, System.IO.Path.GetFileName(file)), true);
    }

    /// <summary>The stand-in under another name, which only waits. Its id.</summary>
    public int Start(string name)
    {
        AddStandIn();
        var program = System.IO.Path.Combine(Path, name);
        File.Copy(System.IO.Path.Combine(Path, "SideDeskCli.exe"), program, true);
        var start = new ProcessStartInfo(program, ["wait"]) { CreateNoWindow = true, RedirectStandardInput = true };
        engines.Add(Process.Start(start)!);
        return engines[^1].Id;
    }

    /// <summary>Ends those that <see cref="Start"/> started. Their ids stay taken while this folder is there.</summary>
    public void End()
    {
        foreach (var engine in engines.Where(engine => !engine.HasExited))
        {
            engine.Kill();
            engine.WaitForExit();
        }
    }

    public void Dispose()
    {
        End();
        engines.ForEach(engine => engine.Dispose());
        for (var tries = 100; ; tries--)
        {
            try
            {
                Directory.Delete(Path, true);
                return;
            }
            // Windows keeps the file of a program that was just ended for a moment.
            catch (Exception e) when (tries > 0 && e is IOException or UnauthorizedAccessException)
            {
                Thread.Sleep(20);
            }
        }
    }
}
