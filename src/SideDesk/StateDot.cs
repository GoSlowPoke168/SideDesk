using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Shapes;
using SideDesk.Core;

namespace SideDesk;

/// <summary>Filled while an agent works or the user has control, yellow when it needs the user, an outline when idle.</summary>
public sealed partial class StateDot : UserControl
{
    readonly Ellipse _dot = new() { Width = 9, Height = 9 };
    AgentState? _state;

    public StateDot()
    {
        Content = _dot;
        VerticalAlignment = VerticalAlignment.Center;
        IsTabStop = false;
    }

    public void Show(AgentState state)
    {
        if (state == _state) return;
        _state = state;
        _dot.Style = (Style)Application.Current.Resources[state switch { AgentState.NeedsYou => "DotCaution", AgentState.Idle => "DotIdle", _ => "DotAccent" }];
    }

    public static string Word(AgentState state) => state switch
    {
        AgentState.Working => "Working", AgentState.NeedsYou => "Needs you", AgentState.You => "You", _ => "Idle",
    };
}
