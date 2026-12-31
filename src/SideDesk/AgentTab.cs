using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk;

/// <summary>A wrapper and not a kind of TabViewItem: a derived one loses the control's own look.</summary>
sealed class AgentTab
{
    const double AroundText = 90;
    static readonly TextBlock Ruler = NewWord();

    readonly StateDot _dot = new();
    readonly AgentMark _mark = new();
    readonly TextBlock _word = NewWord();

    public AgentTab(string key)
    {
        Key = key;
        Item = new()
        {
            Tag = this,
            Header = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10, Margin = new(6, 0, 6, 0), Children = { _dot, _mark, _word } },
        };
        _mark.SizeChanged += (_, _) => Resized?.Invoke();
    }

    /// <summary>The logo arrives a moment after the tab.</summary>
    public event Action? Resized;

    public string Key { get; }
    public TabViewItem Item { get; }

    /// <summary>The tab's width with its state word, whether or not that is shown now.</summary>
    public double FullWidth
    {
        get
        {
            Ruler.Text = _word.Text;
            Ruler.Measure(new(double.PositiveInfinity, double.PositiveInfinity));
            return AroundText + _mark.ActualWidth + Ruler.DesiredSize.Width;
        }
    }

    public static AgentTab Of(object item) => (AgentTab)((TabViewItem)item).Tag;

    static TextBlock NewWord() => new() { Style = (Style)Application.Current.Resources["SecondaryCaption"], TextLineBounds = TextLineBounds.Tight, VerticalAlignment = VerticalAlignment.Center };

    public void Show(AgentView agent, bool inControl)
    {
        var state = inControl ? AgentState.You : agent.State;
        _dot.Show(state);
        _mark.Show(agent.Tool, agent.Name);
        _word.Text = StateDot.Word(state);
        AutomationProperties.SetName(Item, $"{agent.Name}, {_word.Text}");
        ToolTipService.SetToolTip(Item, $"{agent.Name}: {_word.Text}");
    }

    public void ShowWord(bool show) => _word.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
}
