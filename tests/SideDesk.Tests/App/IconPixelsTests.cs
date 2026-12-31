using SideDesk.Manage;

public class IconPixelsTests
{
    [Fact]
    public void Soft_edges_become_premultiplied() => Assert.Equal([100, 50, 0, 128], IconPixels.Fit([200, 100, 0, 128], 1, 1, 1, 1));

    [Fact]
    public void Clear_pixels_do_not_tint_what_is_next_to_them() => Assert.Equal([0, 0, 128, 128], IconPixels.Fit([0, 0, 255, 255, 255, 255, 255, 0], 2, 1, 1, 1));

    [Theory]
    [InlineData(48, 30)]
    [InlineData(48, 20)]
    [InlineData(48, 48)]
    public void A_plain_area_keeps_its_color(int from, int to)
    {
        byte[] color = [10, 200, 30, 255];
        var fit = IconPixels.Fit([.. Enumerable.Repeat(color, from * from).SelectMany(p => p)], from, from, to, to);
        Assert.Equal(to * to * 4, fit.Length);
        Assert.All(fit.Chunk(4), p => Assert.Equal(color, p));
    }
}
