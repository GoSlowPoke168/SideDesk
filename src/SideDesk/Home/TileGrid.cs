using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace SideDesk.Home;

/// <summary>Equal columns, as many as fit.</summary>
sealed partial class TileGrid : Panel
{
    double _least = 340;

    public double Gap { get; init; } = 20;

    /// <summary>The least width of a column; without a limit there is only one.</summary>
    public double Least { get => _least; set { if (value == _least) return; _least = value; InvalidateMeasure(); } }

    /// <summary>No empty columns, so that a few children fill the width.</summary>
    public bool Fill { get; init; }

    (int Columns, double Width) Fit(double width)
    {
        var fits = double.IsInfinity(Least) ? 1 : Math.Max(1, (int)((width + Gap) / (Least + Gap)));
        var columns = Fill ? Math.Clamp(Shown.Count, 1, fits) : fits;
        return (columns, Math.Max(0, Math.Floor((width - Gap * (columns - 1)) / columns)));
    }

    List<UIElement> Shown => [.. Children.Where(c => c.Visibility == Visibility.Visible)];

    protected override Size MeasureOverride(Size room)
    {
        var (columns, width) = Fit(room.Width);
        foreach (var child in Children) child.Measure(new(width, double.PositiveInfinity));
        var rows = Shown.Chunk(columns).Select(r => r.Max(c => c.DesiredSize.Height)).ToList();
        return new(room.Width, rows.Sum() + Gap * Math.Max(0, rows.Count - 1));
    }

    protected override Size ArrangeOverride(Size room)
    {
        var (columns, width) = Fit(room.Width);
        double top = 0;
        foreach (var row in Shown.Chunk(columns))
        {
            var height = row.Max(c => c.DesiredSize.Height);
            for (var i = 0; i < row.Length; i++) row[i].Arrange(new(i * (width + Gap), top, width, height));
            top += height + Gap;
        }
        return room;
    }
}

/// <summary>As high as a desktop of its width.</summary>
sealed partial class DeskShape : Grid
{
    protected override Size MeasureOverride(Size room)
    {
        var size = new Size(room.Width, Math.Floor(room.Width / 1.6));
        base.MeasureOverride(size);
        return size;
    }
}
