using System.ComponentModel;
using System.Text.Json;
using SideDesk.Engine;
using SideDesk.Core.Engine;

namespace SideDesk.Core;

/// <summary>Remembers each chat and each desktop of the user's own while it is there, so that it can be opened again once it is closed.</summary>
public sealed class Recents : IRecents
{
    const int Most = 10, LongestTitle = 120;

    /// <param name="Agent">Null for a desktop of the user's own.</param>
    /// <param name="Key">Null for a chat.</param>
    /// <param name="Gone">That desktop was closed, so the same key now means another one.</param>
    sealed record Entry(RecentDesk Desk, ProcessRef? Agent, string? Key, bool Gone = false);

    readonly Desktops _desktops;
    readonly ITaskRunner _tasks;
    readonly string _file;
    readonly Lock _gate = new();
    readonly List<Entry> _all;
    /// <summary>Just made, so a snapshot can still be without them.</summary>
    readonly HashSet<string> _fresh = [];
    /// <summary>The desktops of the last snapshot. One that was closed while the app was not running keeps its time.</summary>
    HashSet<string> _there = [];
    readonly HashSet<ProcessRef> _watched = [];
    IReadOnlyList<RecentDesk> _told;

    public event Action? Changed;

    public Recents(Desktops desktops, ITaskRunner tasks, string dataDir)
    {
        (_desktops, _tasks, _file) = (desktops, tasks, Path.Combine(dataDir, "recent.json"));
        _all = Load();
        foreach (var entry in _all) if (entry.Agent is { } agent) Watch(agent);
        _told = Closed;
        tasks.Changed += Tell;
        desktops.Opened += Opened;
        desktops.LookAgain().ContinueWith(_ =>
        {
            desktops.Changed += Look;
            Look(desktops.Current);
        }, TaskScheduler.Default);
    }

    public IReadOnlyList<RecentDesk> Closed
    {
        get
        {
            var systems = _desktops.Current.Systems;
            var open = _tasks.Running.Where(t => t.Session is not null).Select(t => (t.Tool, t.Session)).ToHashSet();
            lock (_gate)
                return [.. _all.Where(e => IsClosed(e) && CanOpen(e.Desk) && (e.Agent is null ? systems.Any(s => s.Id == e.Desk.System) : !open.Contains((e.Desk.Tool!, e.Desk.Session))))
                    .Select(e => e.Desk).OrderByDescending(d => d.LastUsed).Take(Most)];
        }
    }

    public void Remove(Guid id) => Change(() => Drop(e => e.Desk.Id == id));
    public void Clear() => Change(() => Drop(IsClosed));

    bool Drop(Predicate<Entry> which)
    {
        foreach (var entry in _all.FindAll(which))
            if (entry.Desk is { Tool: { } tool, Session.Id: { } chat }) ForgetApps(tool, chat);
        return _all.RemoveAll(which) > 0;
    }

    /// <summary>What the chat had open, which the engine's side keeps so that it can open it again.</summary>
    void ForgetApps(string tool, string chat)
    {
        try { File.Delete(Path.Combine(Path.GetDirectoryName(_file)!, "chats", $"{tool}-{chat}.json")); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    static bool IsClosed(Entry entry) => entry.Agent is { } agent ? !Alive(agent) : entry.Gone;
    static bool CanOpen(RecentDesk desk) => desk.Session is { } chat ? AgentTools.ById(desk.Tool)?.Resume?.Invoke(chat.Id) is not null : desk.Full || desk.Apps.Count > 0;

    static bool Alive(ProcessRef agent)
    {
        try { using var process = TaskRunner.Open(agent); return process is not null; }
        // Running as administrator.
        catch (Win32Exception) { return true; }
    }

    void Look(DesktopSnapshot now) => Change(() =>
    {
        var changed = false;
        foreach (var chat in now.Agents.Where(a => a is { Own: false, Tool: not null, Session: not null, Agent: not null }).DistinctBy(a => a.Agent)) changed |= SeeChat(chat);
        foreach (var own in now.Agents.Where(a => a.Own)) changed |= SeeOwn(own);
        for (var i = 0; i < _all.Count; i++)
        {
            if (_all[i] is not { Key: { } key, Gone: false } entry || _fresh.Contains(key) || now.Agents.Any(a => a.Key == key)) continue;
            // An engine that is starting or has stopped answering can still have it.
            if (now.Systems.FirstOrDefault(s => s.Id == entry.Desk.System)?.State is DesktopState.Starting or DesktopState.WaitingForPassword or DesktopState.Failed) continue;
            _all[i] = entry with { Gone = true, Desk = _there.Contains(key) ? entry.Desk with { LastUsed = DateTimeOffset.Now } : entry.Desk };
            changed = true;
        }
        _there = [.. now.Agents.Where(a => a.Own).Select(a => a.Key)];
        return changed;
    });

    bool SeeChat(AgentView view)
    {
        var (session, agent) = (view.Session!, view.Agent!.Value);
        var same = _all.Where(e => e.Agent is { } other && e.Desk is { Session: { } chat } desk && desk.Tool == view.Tool
            && (other == agent || (session.Id is null ? chat == session && !Alive(other) : chat.Id == session.Id))).ToList();
        if (same is [var only] && only.Agent == agent && only.Desk.Session == session && only.Desk.Name == view.Name && only.Desk.System == view.System) return Touch(only);

        var title = Line(_tasks.Owning(agent)?.Prompt) ?? same.FirstOrDefault(e => e.Desk.Session == session)?.Desk.Title ?? FolderName(session.Folder);
        _all.RemoveAll(same.Contains);
        _all.Add(new(new(same.FirstOrDefault()?.Desk.Id ?? Guid.NewGuid(), view.Name, view.Tool, session, view.System, title, DateTimeOffset.Now, []), agent, null));
        Watch(agent);
        return true;
    }

    bool SeeOwn(AgentView view)
    {
        if (Own(view.Key) is not { } entry) { _all.Add(New(view.System, view.Key, view.Name)); return true; }
        if (entry.Desk.Name == view.Name) return Touch(entry);
        _all[_all.IndexOf(entry)] = entry with { Desk = entry.Desk with { Name = view.Name } };
        return true;
    }

    void Opened(string system, string key, AppChoice? app, bool full)
    {
        if (app is not null && _desktops.Current.Agents.Any(a => a.Key == key && !a.Own)) return;
        Change(() =>
        {
            var entry = Own(key);
            if (entry is not null && app is null)
            {
                _all[_all.IndexOf(entry)] = entry with { Gone = true };
                entry = null;
            }
            if (entry is null)
            {
                _all.Add(entry = New(system, key, AgentWords.OwnName(_desktops.Current.Systems.First(s => s.Id == system).Title, key), full));
                _fresh.Add(key);
                _desktops.LookAgain().ContinueWith(_ =>
                {
                    lock (_gate) _fresh.Remove(key);
                    Look(_desktops.Current);
                }, TaskScheduler.Default);
            }
            if (app is null || entry.Desk.Apps.Any(a => a.Start == app.Start)) return true;
            IReadOnlyList<AppChoice> apps = [.. entry.Desk.Apps, app];
            _all[_all.IndexOf(entry)] = entry with { Desk = entry.Desk with { Apps = apps, Title = string.Join(", ", apps.Select(a => a.Name)), LastUsed = DateTimeOffset.Now } };
            return true;
        });
    }

    Entry? Own(string key) => _all.Find(e => e.Key == key && !e.Gone);
    static Entry New(string system, string key, string name, bool full = false) => new(new(Guid.NewGuid(), name, null, null, system, full ? "Full desktop" : "", DateTimeOffset.Now, [], full), null, key);

    /// <summary>Not more than once a minute, because each time is written to the disk.</summary>
    bool Touch(Entry entry)
    {
        if (DateTimeOffset.Now - entry.Desk.LastUsed < TimeSpan.FromMinutes(1)) return false;
        _all[_all.IndexOf(entry)] = entry with { Desk = entry.Desk with { LastUsed = DateTimeOffset.Now } };
        return true;
    }

    static string? Line(string? prompt)
    {
        var line = prompt?.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries).FirstOrDefault();
        return line is { Length: > LongestTitle } ? line[..(LongestTitle - 1)].TrimEnd() + "\u2026" : line;
    }

    static string FolderName(string folder) => Path.GetFileName(Path.TrimEndingDirectorySeparator(folder)) is { Length: > 0 } name ? name : folder;

    void Watch(ProcessRef agent)
    {
        if (!_watched.Add(agent)) return;
        try
        {
            if (TaskRunner.Open(agent) is not { } process) return;
            process.Exited += (_, _) =>
            {
                process.Dispose();
                Change(() =>
                {
                    for (var i = 0; i < _all.Count; i++)
                        if (_all[i].Agent == agent) _all[i] = _all[i] with { Desk = _all[i].Desk with { LastUsed = DateTimeOffset.Now } };
                    return true;
                });
            };
            process.EnableRaisingEvents = true;
        }
        catch (Win32Exception) { }
    }

    void Change(Func<bool> change)
    {
        lock (_gate)
            if (change())
            {
                var closed = _all.Where(IsClosed).OrderByDescending(e => e.Desk.LastUsed).ToList();
                var kept = closed.Where(e => CanOpen(e.Desk)).Take(Most).ToHashSet();
                _all.RemoveAll(e => closed.Contains(e) && !kept.Contains(e));
                Save();
            }
        Tell();
    }

    void Tell()
    {
        var closed = Closed;
        lock (_gate)
        {
            if (closed.SequenceEqual(_told)) return;
            _told = closed;
        }
        Changed?.Invoke();
    }

    List<Entry> Load()
    {
        try
        {
            var all = JsonSerializer.Deserialize<List<Entry?>>(File.ReadAllText(_file)) ?? [];
            return [.. all.OfType<Entry>().Where(e => e.Desk is { Name: not null, System: not null, Title: not null, Apps: not null } desk && (e.Agent is null ? e.Key is not null : desk is { Tool: not null, Session.Folder: not null }))];
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return []; }
    }

    // As with the tasks: a list that can't be saved only matters after a restart.
    void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_file)!);
            File.WriteAllText(_file + ".new", JsonSerializer.Serialize(_all));
            File.Move(_file + ".new", _file, overwrite: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
