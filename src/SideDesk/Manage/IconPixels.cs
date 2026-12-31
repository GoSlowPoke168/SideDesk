namespace SideDesk.Manage;

static class IconPixels
{
    /// <summary>Shrinks BGRA pixels smoothly, each new one the average of the area it covers.</summary>
    /// <returns>Premultiplied pixels, which is what the screen needs.</returns>
    public static byte[] Fit(byte[] pixels, int width, int height, int newWidth, int newHeight)
    {
        var fit = new byte[newWidth * newHeight * 4];
        var (stepX, stepY) = ((double)width / newWidth, (double)height / newHeight);
        for (var y = 0; y < newHeight; y++)
            for (var x = 0; x < newWidth; x++)
            {
                var (left, top, right, bottom) = (x * stepX, y * stepY, (x + 1) * stepX, (y + 1) * stepY);
                double blue = 0, green = 0, red = 0, alpha = 0;
                for (var v = (int)top; v < Math.Min(height, bottom); v++)
                    for (var u = (int)left; u < Math.Min(width, right); u++)
                    {
                        var at = (v * width + u) * 4;
                        var part = pixels[at + 3] * (Math.Min(right, u + 1) - Math.Max(left, u)) * (Math.Min(bottom, v + 1) - Math.Max(top, v));
                        (blue, green, red, alpha) = (blue + pixels[at] * part, green + pixels[at + 1] * part, red + pixels[at + 2] * part, alpha + part);
                    }
                var area = stepX * stepY;
                var to = (y * newWidth + x) * 4;
                (fit[to], fit[to + 1], fit[to + 2], fit[to + 3]) = (Whole(blue / 255), Whole(green / 255), Whole(red / 255), Whole(alpha));

                byte Whole(double sum) => (byte)Math.Min(255, Math.Round(sum / area));
            }
        return fit;
    }
}
