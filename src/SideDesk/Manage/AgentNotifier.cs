using Microsoft.UI.Dispatching;
using Microsoft.Windows.AppNotifications;
using Microsoft.Windows.AppNotifications.Builder;
using SideDesk.Core;

namespace SideDesk.Manage;

/// <summary>One Windows notification for each agent that starts to need the user. Create and use it on the UI thread.</summary>
public sealed class AgentNotifier : IDisposable
{
    const string Group = "needs-you";

    readonly DispatcherQueue _ui = DispatcherQueue.GetForCurrentThread();
    readonly Action<string> _open, _takeOver;
    readonly HelpWatch _watch = new();
    readonly bool _ready;

    /// <param name="open">Gets the agent's key when the notification itself is clicked.</param>
    /// <param name="takeOver">Gets the agent's key when its "Take over" button is clicked.</param>
    public AgentNotifier(Action<string> open, Action<string> takeOver)
    {
        (_open, _takeOver) = (open, takeOver);
        if (!AppNotificationManager.IsSupported()) return;
        AppNotificationManager.Default.NotificationInvoked += OnInvoked;
        AppNotificationManager.Default.Register();
        _ready = true;
    }

    public void Update(DesktopSnapshot snapshot, bool appInFront)
    {
        var (show, remove) = _watch.Update(snapshot.Agents, appInFront);
        if (!_ready) return;
        foreach (var key in remove) _ = AppNotificationManager.Default.RemoveByTagAndGroupAsync(Tag(key), Group);
        foreach (var agent in show)
        {
            var builder = new AppNotificationBuilder()
                .AddArgument("open", agent.Key)
                .AddText($"{agent.Name} needs you")
                .AddText(agent.Help ?? agent.Detail)
                .AddButton(new AppNotificationButton("Take over").AddArgument("take", agent.Key))
                .AddButton(new AppNotificationButton("Later").AddArgument("later", ""))
                .SetTag(Tag(agent.Key))
                .SetGroup(Group);
            AppNotificationManager.Default.Show(builder.BuildNotification());
        }
    }

    /// <summary>Clicking it opens the main window.</summary>
    public void Tell(string title, string text)
    {
        if (_ready) AppNotificationManager.Default.Show(new AppNotificationBuilder().AddArgument("open", "").AddText(title).AddText(text).BuildNotification());
    }

    public void Dispose()
    {
        if (!_ready) return;
        AppNotificationManager.Default.NotificationInvoked -= OnInvoked;
        _ = AppNotificationManager.Default.RemoveByGroupAsync(Group);
        AppNotificationManager.Default.Unregister();
    }

    void OnInvoked(AppNotificationManager sender, AppNotificationActivatedEventArgs e)
    {
        if (e.Arguments.TryGetValue("open", out var key)) _ui.TryEnqueue(() => _open(key));
        else if (e.Arguments.TryGetValue("take", out key)) _ui.TryEnqueue(() => _takeOver(key));
    }

    // Windows limits a tag to 64 characters.
    static string Tag(string key) => key.Length <= 64 ? key : key[^64..];
}
