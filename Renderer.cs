using System.Diagnostics;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace CoolCursor;

/// <summary>
/// Фоновый поток: опрашивает позицию курсора (~1000 Гц), строит траекторию,
/// сглаживает её сплайном Catmull-Rom и на частоте монитора рисует шлейф
/// в небольшой DIB-буфер (только bounding box шлейфа), который отдаёт в
/// UpdateLayeredWindow.
/// </summary>
internal sealed class Renderer : IDisposable
{
    private readonly IntPtr _hwnd;
    private readonly CursorCapture _cursors = new();
    private volatile Settings _settings;
    private Thread? _thread;
    private volatile bool _running;

    // DIB-буфер
    private IntPtr _memDc;
    private IntPtr _dib;
    private IntPtr _oldBmp;
    private IntPtr _bits;
    private int _dibW, _dibH;
    private Bitmap? _surface;

    // сырые точки (позиция курсора при каждом опросе, только при движении)
    private struct Sample { public double T; public int X, Y; }
    private readonly List<Sample> _samples = new(2048);

    // сглаженная плотная траектория
    private struct PathPt { public double X, Y, T; }
    private readonly List<PathPt> _path = new(4096);

    // «призраки» — позиции копий курсора
    private struct Ghost { public int X, Y; public double T; }
    private readonly List<Ghost> _ghosts = new(1024);

    // кэш ImageAttributes по квантованной альфе (64 уровня)
    private readonly ImageAttributes?[] _alphaAttrs = new ImageAttributes?[65];

    private bool _visible;
    private double _lastTopmostKick;
    private int _fps;
    private IntPtr _hCursor;

    private const int MaxSamples = 3000;

    public Renderer(IntPtr hwnd, Settings settings)
    {
        _hwnd = hwnd;
        _settings = settings;
        _memDc = Native.CreateCompatibleDC(IntPtr.Zero);
        _fps = ResolveFps(settings);
    }

    public void ApplySettings(Settings s)
    {
        _settings = s;
        _fps = ResolveFps(s);
    }

    public void InvalidateCursorCache() => _cursors.Invalidate();

    public void Start()
    {
        if (_running) return;
        _running = true;
        _thread = new Thread(Loop) { IsBackground = true, Name = "CoolCursor.Render", Priority = ThreadPriority.AboveNormal };
        _thread.Start();
    }

    public void Stop()
    {
        _running = false;
        _thread?.Join(1000);
        _thread = null;
        HideWindow();
    }

    // ---------------- цикл ----------------

    private void Loop()
    {
        Native.timeBeginPeriod(1);
        var sw = Stopwatch.StartNew();
        double nextFrame = sw.Elapsed.TotalMilliseconds;
        try
        {
            while (_running)
            {
                double frame = 1000.0 / Math.Max(30, _fps);
                double now = sw.Elapsed.TotalMilliseconds;

                try
                {
                    bool ok = Poll(now);
                    if (now >= nextFrame)
                    {
                        if (ok) Render(now, frame); else HideWindow();
                        nextFrame += frame;
                        if (now - nextFrame > frame * 4) nextFrame = now + frame; // сильно отстали — не догоняем
                    }
                }
                catch { /* один кадр не удался — живём дальше */ }

                // ~1 кГц опрос; последние ~1.5 мс до кадра докручиваем spin-ом для точности
                double toFrame = nextFrame - sw.Elapsed.TotalMilliseconds;
                if (toFrame > 1.5) Thread.Sleep(1);
                else while (sw.Elapsed.TotalMilliseconds < nextFrame && _running) Thread.SpinWait(20);
            }
        }
        finally
        {
            Native.timeEndPeriod(1);
        }
    }

    /// <summary>Снять текущую позицию курсора. false — рисовать нечего/нельзя.</summary>
    private bool Poll(double now)
    {
        var s = _settings;
        var ci = new Native.CURSORINFO { cbSize = Marshal.SizeOf<Native.CURSORINFO>() };
        if (!s.Enabled || !Native.GetCursorInfo(ref ci) || (ci.flags & Native.CURSOR_SHOWING) == 0)
        {
            _samples.Clear();
            return false;
        }
        _hCursor = ci.hCursor;

        int cx = ci.ptScreenPos.X, cy = ci.ptScreenPos.Y;
        if (_samples.Count == 0 || _samples[^1].X != cx || _samples[^1].Y != cy)
        {
            _samples.Add(new Sample { T = now, X = cx, Y = cy });
            if (_samples.Count > MaxSamples) _samples.RemoveRange(0, _samples.Count - MaxSamples);
        }
        return true;
    }

    private void Render(double now, double frameMs)
    {
        var s = _settings;

        // выкидываем устаревшие точки; одну «за порогом» оставляем, чтобы дорисовать отрезок к ней
        double cutoff = now - s.DurationMs;
        int drop = 0;
        while (drop < _samples.Count - 1 && _samples[drop].T < cutoff) drop++;
        if (drop > 1) _samples.RemoveRange(0, drop - 1);

        if (_samples.Count < 2) { HideWindow(); return; }

        BuildPath(now, s, frameMs);

        bool drawn = s.Mode == EffectMode.Trail
            ? DrawTrail(now, s)
            : DrawMotionBlur(now, s, _hCursor);

        if (!drawn) HideWindow();
        else if (now - _lastTopmostKick > 1000)
        {
            _lastTopmostKick = now;
            Native.SetWindowPos(_hwnd, Native.HWND_TOPMOST, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
        }
    }

    // ---------------- траектория ----------------

    /// <summary>
    /// Строит плотную сглаженную ломаную по сырым точкам.
    /// Голова траектории экстраполируется по скорости на LatencyCompensationMs вперёд —
    /// это компенсирует задержку композитора (аппаратный курсор двигается мгновенно,
    /// а слоистое окно показывается на кадр позже, из-за чего при рывках хвост «отрывается»).
    /// </summary>
    private void BuildPath(double now, Settings s, double frameMs)
    {
        _path.Clear();
        int n = _samples.Count;

        // --- предсказание головы (dead reckoning с учётом поворота) ---
        // Мышь отчитывается реже, чем мы опрашиваем (125–1000 Гц), поэтому последняя точка
        // почти всегда «устарела» на 0–8 мс. Предсказываем непрерывно: от последней точки
        // на (её возраст + задержка композитора) вперёд. Направление скорости поворачиваем
        // на измеренную угловую скорость, чтобы на дугах голова шла по дуге, а не по касательной.
        var last = _samples[n - 1];
        double headX = last.X, headY = last.Y, headT = last.T;
        double lead = s.LatencyCompensationMs < 0 ? frameMs : s.LatencyCompensationMs;
        double staleness = now - last.T;
        const double maxStale = 30; // если отчётов нет дольше — мышь остановилась, предсказание гасим
        if (lead > 0 && staleness < maxStale)
        {
            // окно ~20 мс, минимум 3 точки
            int j = n - 1;
            while (j > 0 && last.T - _samples[j - 1].T < 20) j--;
            if (n - j >= 3)
            {
                int mid = (j + n - 1) / 2;
                var a = _samples[j]; var m1 = _samples[mid];
                double dt = last.T - a.T;
                if (dt > 0.2)
                {
                    // средняя скорость по окну
                    double vx = (last.X - a.X) / dt, vy = (last.Y - a.Y) / dt;
                    double speed = Math.Sqrt(vx * vx + vy * vy);

                    // угловая скорость: поворот вектора скорости между первой и второй половиной окна
                    double u1x = m1.X - a.X, u1y = m1.Y - a.Y, u2x = last.X - m1.X, u2y = last.Y - m1.Y;
                    double omega = 0;
                    double l1 = u1x * u1x + u1y * u1y, l2 = u2x * u2x + u2y * u2y;
                    if (l1 > 1 && l2 > 1)
                    {
                        double ang = Math.Atan2(u1x * u2y - u1y * u2x, u1x * u2x + u1y * u2y);
                        double dtHalf = 0.5 * (last.T - a.T);
                        if (dtHalf > 0.2) omega = Math.Clamp(ang / dtHalf, -0.05, 0.05); // рад/мс
                    }

                    // горизонт: возраст последнего отчёта + задержка, плавно гаснет к maxStale
                    double damp = 1.0 - staleness / maxStale;
                    double horizon = (staleness + lead) * damp;
                    if (speed * horizon > 250) horizon = 250 / speed; // не улетаем при рывке

                    if (speed > 0.05 && horizon > 0) // > 50 px/с
                    {
                        // интегрируем по дуге небольшими шагами
                        const int steps = 6;
                        double h = horizon / steps;
                        double px0 = last.X, py0 = last.Y, cvx = vx, cvy = vy;
                        double cs = Math.Cos(omega * h), sn = Math.Sin(omega * h);
                        for (int k = 0; k < steps; k++)
                        {
                            px0 += cvx * h; py0 += cvy * h;
                            double nvx = cvx * cs - cvy * sn, nvy = cvx * sn + cvy * cs;
                            cvx = nvx; cvy = nvy;
                        }
                        headX = px0; headY = py0; headT = last.T + horizon;
                    }
                }
            }
        }

        // массив опорных точек: сырые + предсказанная голова
        int m = n + 1;
        Span<double> px = m <= 4096 ? stackalloc double[m] : new double[m];
        Span<double> py = m <= 4096 ? stackalloc double[m] : new double[m];
        Span<double> pt = m <= 4096 ? stackalloc double[m] : new double[m];
        for (int i = 0; i < n; i++) { px[i] = _samples[i].X; py[i] = _samples[i].Y; pt[i] = _samples[i].T; }
        px[n] = headX; py[n] = headY; pt[n] = headT;
        if (Math.Abs(headX - px[n - 1]) < 0.5 && Math.Abs(headY - py[n - 1]) < 0.5) m = n; // голова совпала — не дублируем

        if (!s.Smoothing || m < 3)
        {
            for (int i = 0; i < m; i++) _path.Add(new PathPt { X = px[i], Y = py[i], T = pt[i] });
            return;
        }

        // --- центростремительный Catmull-Rom ---
        for (int i = 0; i < m - 1; i++)
        {
            // соседи; на концах — зеркальные фантомные точки
            double x0, y0, x3, y3;
            if (i == 0) { x0 = 2 * px[0] - px[1]; y0 = 2 * py[0] - py[1]; } else { x0 = px[i - 1]; y0 = py[i - 1]; }
            if (i + 2 >= m) { x3 = 2 * px[m - 1] - px[m - 2]; y3 = 2 * py[m - 1] - py[m - 2]; } else { x3 = px[i + 2]; y3 = py[i + 2]; }
            double x1 = px[i], y1 = py[i], x2 = px[i + 1], y2 = py[i + 1];

            double chord = Dist(x1, y1, x2, y2);
            int steps = Math.Clamp((int)Math.Ceiling(chord / 2.0), 1, 96);
            if (steps == 1)
            {
                _path.Add(new PathPt { X = x1, Y = y1, T = pt[i] });
                continue;
            }

            // узлы (alpha = 0.5)
            double t0 = 0;
            double t1 = t0 + Math.Max(Math.Sqrt(Dist(x0, y0, x1, y1)), 1e-3);
            double t2 = t1 + Math.Max(Math.Sqrt(chord), 1e-3);
            double t3 = t2 + Math.Max(Math.Sqrt(Dist(x2, y2, x3, y3)), 1e-3);

            for (int k = 0; k < steps; k++)
            {
                double u = (double)k / steps;
                double t = t1 + (t2 - t1) * u;

                double a1x = (t1 - t) / (t1 - t0) * x0 + (t - t0) / (t1 - t0) * x1;
                double a1y = (t1 - t) / (t1 - t0) * y0 + (t - t0) / (t1 - t0) * y1;
                double a2x = (t2 - t) / (t2 - t1) * x1 + (t - t1) / (t2 - t1) * x2;
                double a2y = (t2 - t) / (t2 - t1) * y1 + (t - t1) / (t2 - t1) * y2;
                double a3x = (t3 - t) / (t3 - t2) * x2 + (t - t2) / (t3 - t2) * x3;
                double a3y = (t3 - t) / (t3 - t2) * y2 + (t - t2) / (t3 - t2) * y3;
                double b1x = (t2 - t) / (t2 - t0) * a1x + (t - t0) / (t2 - t0) * a2x;
                double b1y = (t2 - t) / (t2 - t0) * a1y + (t - t0) / (t2 - t0) * a2y;
                double b2x = (t3 - t) / (t3 - t1) * a2x + (t - t1) / (t3 - t1) * a3x;
                double b2y = (t3 - t) / (t3 - t1) * a2y + (t - t1) / (t3 - t1) * a3y;
                double cx = (t2 - t) / (t2 - t1) * b1x + (t - t1) / (t2 - t1) * b2x;
                double cy = (t2 - t) / (t2 - t1) * b1y + (t - t1) / (t2 - t1) * b2y;

                _path.Add(new PathPt { X = cx, Y = cy, T = pt[i] + (pt[i + 1] - pt[i]) * u });
            }
        }
        _path.Add(new PathPt { X = px[m - 1], Y = py[m - 1], T = pt[m - 1] });
    }

    private static double Dist(double x0, double y0, double x1, double y1)
    {
        double dx = x1 - x0, dy = y1 - y0;
        return Math.Sqrt(dx * dx + dy * dy);
    }

    // ---------------- motion blur ----------------

    private bool DrawMotionBlur(double now, Settings s, IntPtr hCursor)
    {
        var sprite = _cursors.Get(hCursor);
        if (sprite == null) return false;

        BuildGhosts(now, s);
        if (_ghosts.Count == 0) return false;

        int minX = int.MaxValue, minY = int.MaxValue, maxX = int.MinValue, maxY = int.MinValue;
        foreach (var g in _ghosts)
        {
            if (g.X < minX) minX = g.X;
            if (g.X > maxX) maxX = g.X;
            if (g.Y < minY) minY = g.Y;
            if (g.Y > maxY) maxY = g.Y;
        }
        int originX = minX - sprite.HotX - 1;
        int originY = minY - sprite.HotY - 1;
        int w = (maxX - minX) + sprite.Width + 2;
        int h = (maxY - minY) + sprite.Height + 2;

        if (!EnsureSurface(w, h)) return false;
        ClearSurface(h);

        using (var gfx = Graphics.FromImage(_surface!))
        {
            gfx.CompositingMode = CompositingMode.SourceOver;
            gfx.CompositingQuality = CompositingQuality.HighSpeed;
            gfx.InterpolationMode = InterpolationMode.NearestNeighbor;
            gfx.SmoothingMode = SmoothingMode.None;
            gfx.PixelOffsetMode = PixelOffsetMode.Half;

            // Чтобы n наложенных копий давали суммарную непрозрачность A, а не «заливку»,
            // каждая копия получает a = 1 - (1 - A)^(spacing / width).
            double overlapPow = Math.Clamp((double)s.SpacingPx / Math.Max(8, sprite.Width), 0.02, 1.0);

            foreach (var g in _ghosts)
            {
                double f = 1.0 - (now - g.T) / s.DurationMs;
                if (f <= 0) continue;
                if (f > 1) f = 1;
                f = f * f * (3 - 2 * f); // smoothstep — мягче хвост
                double A = s.Intensity * f;
                double a = 1.0 - Math.Pow(1.0 - A, overlapPow);
                int level = (int)Math.Round(a * 64);
                if (level <= 0) continue;

                var dst = new Rectangle(g.X - sprite.HotX - originX, g.Y - sprite.HotY - originY, sprite.Width, sprite.Height);
                gfx.DrawImage(sprite.Image, dst, 0, 0, sprite.Width, sprite.Height, GraphicsUnit.Pixel, GetAlphaAttrs(level));
            }
        }

        Present(originX, originY, w, h);
        return true;
    }

    /// <summary>Равномерно раскладывает «призраки» вдоль сглаженной траектории с шагом SpacingPx,
    /// начиная от головы (текущей/предсказанной позиции курсора) назад во времени.</summary>
    private void BuildGhosts(double now, Settings s)
    {
        _ghosts.Clear();
        double spacing = s.SpacingPx;

        double total = 0;
        for (int i = _path.Count - 1; i > 0; i--)
            total += Dist(_path[i].X, _path[i].Y, _path[i - 1].X, _path[i - 1].Y);
        const int maxGhosts = 600;
        if (total / spacing > maxGhosts) spacing = total / maxGhosts;

        double cutoff = now - s.DurationMs;
        double carry = spacing; // расстояние до следующего призрака
        for (int i = _path.Count - 1; i > 0; i--)
        {
            var p1 = _path[i];     // новее
            var p0 = _path[i - 1]; // старее
            double dx = p0.X - p1.X, dy = p0.Y - p1.Y;
            double len = Math.Sqrt(dx * dx + dy * dy);
            if (len < 1e-6) continue;

            double d = carry;
            while (d <= len)
            {
                double t = d / len;
                double time = p1.T + (p0.T - p1.T) * t;
                if (time < cutoff) return;
                _ghosts.Add(new Ghost
                {
                    X = (int)Math.Round(p1.X + dx * t),
                    Y = (int)Math.Round(p1.Y + dy * t),
                    T = time,
                });
                d += spacing;
            }
            carry = d - len;
            if (p0.T < cutoff) return;
        }
    }

    private ImageAttributes GetAlphaAttrs(int level)
    {
        var a = _alphaAttrs[level];
        if (a != null) return a;
        a = new ImageAttributes();
        a.SetColorMatrix(new ColorMatrix { Matrix33 = level / 64f }, ColorMatrixFlag.Default, ColorAdjustType.Bitmap);
        _alphaAttrs[level] = a;
        return a;
    }

    // ---------------- trail ----------------

    private bool DrawTrail(double now, Settings s)
    {
        if (_path.Count < 2) return false;
        int half = s.TrailWidth / 2 + 2;
        double minX = double.MaxValue, minY = double.MaxValue, maxX = double.MinValue, maxY = double.MinValue;
        foreach (var p in _path)
        {
            if (p.X < minX) minX = p.X;
            if (p.X > maxX) maxX = p.X;
            if (p.Y < minY) minY = p.Y;
            if (p.Y > maxY) maxY = p.Y;
        }
        int originX = (int)Math.Floor(minX) - half, originY = (int)Math.Floor(minY) - half;
        int w = (int)Math.Ceiling(maxX) - originX + half, h = (int)Math.Ceiling(maxY) - originY + half;
        if (!EnsureSurface(w, h)) return false;
        ClearSurface(h);

        Color baseColor;
        try { baseColor = ColorTranslator.FromHtml(s.TrailColor); } catch { baseColor = Color.White; }

        using (var gfx = Graphics.FromImage(_surface!))
        {
            gfx.SmoothingMode = SmoothingMode.AntiAlias;
            gfx.CompositingQuality = CompositingQuality.HighSpeed;

            // группируем точки в отрезки ~4 px, чтобы не создавать Pen на каждый пиксель
            int lastAlpha = -1; float lastWidth = -1; Pen? pen = null;
            try
            {
                for (int i = 1; i < _path.Count; i++)
                {
                    var p0 = _path[i - 1];
                    var p1 = _path[i];
                    double f = 1.0 - (now - p1.T) / s.DurationMs;
                    if (f <= 0) continue;
                    if (f > 1) f = 1;
                    f = f * f * (3 - 2 * f);
                    int alpha = (int)(255 * s.Intensity * f);
                    float width = (float)Math.Max(1.0, s.TrailWidth * f);
                    if (pen == null || alpha != lastAlpha || Math.Abs(width - lastWidth) > 0.25f)
                    {
                        pen?.Dispose();
                        pen = new Pen(Color.FromArgb(alpha, baseColor), width)
                        { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round };
                        lastAlpha = alpha; lastWidth = width;
                    }
                    gfx.DrawLine(pen, (float)(p0.X - originX), (float)(p0.Y - originY), (float)(p1.X - originX), (float)(p1.Y - originY));
                }
            }
            finally { pen?.Dispose(); }
        }

        Present(originX, originY, w, h);
        return true;
    }

    // ---------------- поверхность и вывод ----------------

    private bool EnsureSurface(int w, int h)
    {
        if (w <= 0 || h <= 0 || w > 8192 || h > 8192) return false;
        if (_dib != IntPtr.Zero && w <= _dibW && h <= _dibH) return true;

        int nw = Math.Max(_dibW, (w + 63) & ~63);
        int nh = Math.Max(_dibH, (h + 63) & ~63);
        FreeSurface();

        var bmi = new Native.BITMAPINFO
        {
            bmiHeader = new Native.BITMAPINFOHEADER
            {
                biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(),
                biWidth = nw,
                biHeight = -nh, // top-down
                biPlanes = 1,
                biBitCount = 32,
                biCompression = Native.BI_RGB,
            }
        };
        _dib = Native.CreateDIBSection(IntPtr.Zero, ref bmi, Native.DIB_RGB_COLORS, out _bits, IntPtr.Zero, 0);
        if (_dib == IntPtr.Zero) return false;
        _oldBmp = Native.SelectObject(_memDc, _dib);
        _dibW = nw; _dibH = nh;
        _surface = new Bitmap(nw, nh, nw * 4, PixelFormat.Format32bppPArgb, _bits);
        return true;
    }

    private unsafe void ClearSurface(int h)
    {
        long bytes = (long)_dibW * 4 * Math.Min(h, _dibH);
        new Span<byte>((void*)_bits, (int)bytes).Clear();
    }

    private void Present(int x, int y, int w, int h)
    {
        Native.GdiFlush();
        var ptDst = new Native.POINT(x, y);
        var size = new Native.SIZE(w, h);
        var ptSrc = new Native.POINT(0, 0);
        var blend = new Native.BLENDFUNCTION
        {
            BlendOp = Native.AC_SRC_OVER, BlendFlags = 0, SourceConstantAlpha = 255, AlphaFormat = Native.AC_SRC_ALPHA,
        };
        Native.UpdateLayeredWindow(_hwnd, IntPtr.Zero, ref ptDst, ref size, _memDc, ref ptSrc, 0, ref blend, Native.ULW_ALPHA);

        if (!_visible)
        {
            Native.ShowWindow(_hwnd, Native.SW_SHOWNOACTIVATE);
            _visible = true;
        }
    }

    private void HideWindow()
    {
        if (!_visible) return;
        Native.ShowWindow(_hwnd, Native.SW_HIDE);
        _visible = false;
    }

    private void FreeSurface()
    {
        _surface?.Dispose();
        _surface = null;
        if (_dib != IntPtr.Zero)
        {
            Native.SelectObject(_memDc, _oldBmp);
            Native.DeleteObject(_dib);
            _dib = IntPtr.Zero;
        }
        _dibW = _dibH = 0;
    }

    private static int ResolveFps(Settings s)
    {
        if (s.Fps > 0) return s.Fps;
        return Math.Clamp(DetectRefreshRate(), 60, 360);
    }

    /// <summary>Максимальная частота обновления среди всех мониторов.</summary>
    private static int DetectRefreshRate()
    {
        int best = 60;
        try
        {
            foreach (var screen in Screen.AllScreens)
            {
                var dm = new Native.DEVMODE { dmSize = (short)Marshal.SizeOf<Native.DEVMODE>() };
                if (Native.EnumDisplaySettings(screen.DeviceName, Native.ENUM_CURRENT_SETTINGS, ref dm)
                    && dm.dmDisplayFrequency > best)
                    best = dm.dmDisplayFrequency;
            }
        }
        catch { }
        return best;
    }

    public void Dispose()
    {
        Stop();
        FreeSurface();
        if (_memDc != IntPtr.Zero) { Native.DeleteDC(_memDc); _memDc = IntPtr.Zero; }
        foreach (var a in _alphaAttrs) a?.Dispose();
        _cursors.Dispose();
    }
}
