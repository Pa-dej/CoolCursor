using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace CoolCursor;

/// <summary>Готовое к отрисовке изображение курсора (premultiplied alpha) + hotspot.</summary>
internal sealed class CursorSprite : IDisposable
{
    public required Bitmap Image { get; init; }
    public int Width => Image.Width;
    public int Height => Image.Height;
    public int HotX { get; init; }
    public int HotY { get; init; }
    /// <summary>Полностью прозрачный курсор — так некоторые приложения «прячут» указатель.</summary>
    public bool IsEmpty { get; init; }

    public void Dispose() => Image.Dispose();
}

/// <summary>
/// Превращает HCURSOR в bitmap с честной альфой.
/// Трюк: рисуем курсор через DrawIconEx на чёрном и на белом фоне.
/// onBlack = a*c (уже premultiplied), onWhite = a*c + (1-a)*255 → a = 1 - (onWhite - onBlack)/255.
/// Работает и для 32-битных курсоров с альфой, и для монохромных (стрелка/I-beam с XOR-маской).
/// </summary>
internal sealed class CursorCapture : IDisposable
{
    private readonly Dictionary<IntPtr, CursorSprite?> _cache = new();
    private const int MaxCache = 48;

    public CursorSprite? Get(IntPtr hCursor)
    {
        if (hCursor == IntPtr.Zero) return null;
        if (_cache.TryGetValue(hCursor, out var sprite)) return sprite;

        if (_cache.Count >= MaxCache)
        {
            foreach (var s in _cache.Values) s?.Dispose();
            _cache.Clear();
        }

        sprite = Render(hCursor);
        _cache[hCursor] = sprite;
        return sprite;
    }

    /// <summary>Сбросить кэш (например, если пользователь сменил тему курсора).</summary>
    public void Invalidate()
    {
        foreach (var s in _cache.Values) s?.Dispose();
        _cache.Clear();
    }

    /// <summary>
    /// Windows при смене схемы/цвета указателя подменяет картинку внутри того же HCURSOR,
    /// поэтому хэндл как ключ кэша ненадёжен. Перерисовываем курсор заново и, если пиксели
    /// отличаются от закэшированных, заменяем спрайт. Возвращает true, если спрайт обновился.
    /// </summary>
    public bool RefreshIfChanged(IntPtr hCursor)
    {
        if (hCursor == IntPtr.Zero || !_cache.TryGetValue(hCursor, out var old)) return false;
        var fresh = Render(hCursor);
        if (fresh == null) return false;
        if (old != null && SamePixels(old.Image, fresh.Image) && old.HotX == fresh.HotX && old.HotY == fresh.HotY)
        {
            fresh.Dispose();
            return false;
        }
        old?.Dispose();
        _cache[hCursor] = fresh;
        return true;
    }

    private static unsafe bool SamePixels(Bitmap a, Bitmap b)
    {
        if (a.Width != b.Width || a.Height != b.Height) return false;
        var rect = new Rectangle(0, 0, a.Width, a.Height);
        var da = a.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        var db = b.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppPArgb);
        try
        {
            int row = a.Width * 4;
            for (int y = 0; y < a.Height; y++)
            {
                var ra = new ReadOnlySpan<byte>((byte*)da.Scan0 + y * da.Stride, row);
                var rb = new ReadOnlySpan<byte>((byte*)db.Scan0 + y * db.Stride, row);
                if (!ra.SequenceEqual(rb)) return false;
            }
            return true;
        }
        finally
        {
            a.UnlockBits(da);
            b.UnlockBits(db);
        }
    }

    private static unsafe CursorSprite? Render(IntPtr hCursor)
    {
        if (!Native.GetIconInfo(hCursor, out var ii)) return null;
        try
        {
            IntPtr hbm = ii.hbmColor != IntPtr.Zero ? ii.hbmColor : ii.hbmMask;
            if (hbm == IntPtr.Zero) return null;
            if (Native.GetObject(hbm, Marshal.SizeOf<Native.BITMAP>(), out var bm) == 0) return null;

            int w = bm.bmWidth;
            int h = bm.bmHeight;
            if (ii.hbmColor == IntPtr.Zero) h /= 2; // монохромный курсор: маска AND над XOR, высота двойная
            if (w <= 0 || h <= 0 || w > 512 || h > 512) return null;

            using var onBlack = DrawOn(hCursor, w, h, Color.Black);
            using var onWhite = DrawOn(hCursor, w, h, Color.White);

            var result = new Bitmap(w, h, PixelFormat.Format32bppPArgb);
            var rect = new Rectangle(0, 0, w, h);
            var db = onBlack.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
            var dw = onWhite.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
            var dr = result.LockBits(rect, ImageLockMode.WriteOnly, PixelFormat.Format32bppPArgb);
            int maxAlpha = 0;
            try
            {
                for (int y = 0; y < h; y++)
                {
                    byte* pb = (byte*)db.Scan0 + y * db.Stride;
                    byte* pw = (byte*)dw.Scan0 + y * dw.Stride;
                    byte* pr = (byte*)dr.Scan0 + y * dr.Stride;
                    for (int x = 0; x < w; x++, pb += 4, pw += 4, pr += 4)
                    {
                        // BGRA
                        int diff = ((pw[0] - pb[0]) + (pw[1] - pb[1]) + (pw[2] - pb[2])) / 3;
                        if (diff < -8)
                        {
                            // Инвертирующая (XOR) область — в оригинале она «выворачивает» фон.
                            // Рисуем её как тёмно-серую полупрозрачную, чтобы было видно на любом фоне.
                            const byte a = 200, c = 56;
                            pr[0] = pr[1] = pr[2] = (byte)(c * a / 255);
                            pr[3] = a;
                        }
                        else
                        {
                            int alpha = 255 - Math.Clamp(diff, 0, 255);
                            // onBlack уже premultiplied по построению
                            pr[0] = (byte)Math.Min(pb[0], alpha);
                            pr[1] = (byte)Math.Min(pb[1], alpha);
                            pr[2] = (byte)Math.Min(pb[2], alpha);
                            pr[3] = (byte)alpha;
                        }
                        if (pr[3] > maxAlpha) maxAlpha = pr[3];
                    }
                }
            }
            finally
            {
                onBlack.UnlockBits(db);
                onWhite.UnlockBits(dw);
                result.UnlockBits(dr);
            }

            return new CursorSprite { Image = result, HotX = ii.xHotspot, HotY = ii.yHotspot, IsEmpty = maxAlpha < 8 };
        }
        finally
        {
            if (ii.hbmMask != IntPtr.Zero) Native.DeleteObject(ii.hbmMask);
            if (ii.hbmColor != IntPtr.Zero) Native.DeleteObject(ii.hbmColor);
        }
    }

    private static Bitmap DrawOn(IntPtr hCursor, int w, int h, Color bg)
    {
        var bmp = new Bitmap(w, h, PixelFormat.Format32bppRgb);
        using var g = Graphics.FromImage(bmp);
        g.Clear(bg);
        IntPtr hdc = g.GetHdc();
        try
        {
            Native.DrawIconEx(hdc, 0, 0, hCursor, w, h, 0, IntPtr.Zero, Native.DI_NORMAL);
        }
        finally
        {
            g.ReleaseHdc(hdc);
        }
        return bmp;
    }

    public void Dispose() => Invalidate();
}
