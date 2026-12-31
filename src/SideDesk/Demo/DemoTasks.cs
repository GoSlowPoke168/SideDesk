using SideDesk.Core;

namespace SideDesk.Demo;

/// <summary>Starts and stops nothing.</summary>
sealed class DemoTasks(DemoEngine engine, string scene) : ITaskRunner
{
    readonly List<AgentTask> _running = [new(Guid.NewGuid(), "claude", @"C:\Projects\trail-planner", "Drag a stop to a new place and check the distance.", DemoEngine.ClaudeProcess)];

    public IReadOnlyList<AgentTask> Running => _running;
    public IReadOnlyList<string> RecentFolders { get; } = [@"C:\Users\Public\Documents", @"C:\Users\Public\Pictures", @"C:\Users\Public\Music"];
    public event Action? Changed;

    public IReadOnlyList<AgentTool> Tools { get; } = scene == "none" ? [] : [.. AgentTools.All.Where(t => t.Program.Length > 0)];
    public AgentTask? Owning(ProcessRef agent) => _running.FirstOrDefault(t => t.Process == agent);

    public AgentTask Start(AgentTool tool, string folder, string prompt, string system = DeskSystem.Windows)
    {
        var task = new AgentTask(Guid.NewGuid(), tool.Id, folder, prompt, new(-_running.Count - 10, DateTime.UtcNow));
        _running.Add(task);
        Changed?.Invoke();
        return task;
    }

    public AgentTask Resume(AgentTool tool, AgentSession session)
    {
        engine.Recents.Opened(session);
        return Start(tool, session.Folder, "");
    }

    public Task StopAsync(ProcessRef agent)
    {
        _running.RemoveAll(t => t.Process == agent);
        engine.Remove(agent);
        Changed?.Invoke();
        return Task.CompletedTask;
    }
}
