using SideDesk;
using Windows.Graphics;

public class PopOutPlaceTests
{
    static readonly RectInt32 Area = new(0, 0, 1000, 700), First = new(700, 20, 280, 200);

    static List<RectInt32> Open(int count)
    {
        List<RectInt32> open = [First];
        while (open.Count < count) open.Add(PopOutPlace.Next(Area, First, open, 10));
        return open;
    }

    [Fact]
    public void Fills_the_column_then_the_next_one_to_the_left() =>
        Assert.Equal([First, new(700, 230, 280, 200), new(700, 440, 280, 200), new(410, 20, 280, 200), new(410, 230, 280, 200)], Open(5));

    [Fact]
    public void Uses_a_place_that_was_closed_again() =>
        Assert.Equal(new(700, 230, 280, 200), PopOutPlace.Next(Area, First, [First, new(700, 440, 280, 200)], 10));

    [Fact]
    public void Goes_up_from_the_bottom_corner() =>
        Assert.Equal(new(700, 280, 280, 200), PopOutPlace.Next(Area, new(700, 490, 280, 200), [new(700, 490, 280, 200)], 10));

    [Fact]
    public void Stays_on_the_screen_when_it_is_full() =>
        Assert.All(Open(14), p => Assert.True(p.X >= 0 && p.Y >= 0 && p.X + p.Width <= 1000 && p.Y + p.Height <= 700));
}
