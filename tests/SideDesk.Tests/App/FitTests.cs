using SideDesk.Live;
public class FitTests
{
    [Theory] [InlineData(1.0)] [InlineData(1.25)] [InlineData(1.5)] [InlineData(1.75)] [InlineData(2.0)]
    public void Fills_one_side_and_stays_inside(double s)
    {
        foreach (var (w, h) in new[] { (1376.0, 800.0), (696.0, 408.0), (420.0, 700.0) })
        {
            var r = Fit.Picture(12, 112, w, h, s);
            Assert.InRange(r.Width / (double)r.Height, 1.595, 1.605);
            Assert.True(r.X >= Math.Floor(12 * s) && r.X + r.Width <= Math.Ceiling((12 + w) * s) && r.Y >= Math.Floor(112 * s) && r.Y + r.Height <= Math.Ceiling((112 + h) * s));
            Assert.True(r.Width >= w * s - 2 || r.Height >= h * s - 2);
        }
    }
    [Fact] public void No_room_is_empty() => Assert.Equal(0, Fit.Picture(0, 0, 0, 50, 1.5).Width);
}
