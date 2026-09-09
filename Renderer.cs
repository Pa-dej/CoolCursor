using System.Diagnostics;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace CoolCursor;

/// <summary>
/// Фоновый поток: опрашивает позицию курсора (~1000 Гц), строит траекторию,
/// сглаживает её сплайном Catmull-Rom и на частоте монитора рисует шлейф
/// в DIB-буфер, который отдаёт в UpdateLayeredWindow.
///
/// Режимы:
///  • Phosphor  — накопительный буфер: курсор впечатывается один раз в каждой пройденной
///                точке, буфер экспоненциально гаснет (см. DrawPhosphor);
///  • MotionBlur — хвост пересобирается из траектории каждый кадр;
///  • Trail      — лента по траектории.
/// </summary>
internal sealed class Renderer : IDisposable
{
    private readonly IntPtr _hwnd;
    private readonly CursorCapture _cursors = new();
    private volatile Settings _settings;
    private Thread? _thread;
    private volatile bool _running;

    // буфер вывода (compose): только bounding box того, что показываем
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
    private readonly List<PathPt> _seg = new(512);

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

    // ---- фосфор ----
    private IntPtr _accDib, _accBits;
    private int _accW, _accH, _accX, _accY;   // размер и экранное начало накопительного буфера
    private Bitmap? _accBmp;
    private Rectangle _accDirty;               // непустая область буфера (в координатах буфера)
    private int _stampedIdx;                   // отрезки траектории до этого индекса уже впечатаны
    private double _carry;                     // остаток расстояния до следующего штампа
    private readonly byte[] _lut = new byte[256];
    private double _lutFactor = -1;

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

    private volatile bool _cacheDirty;
    private double _lastCursorCheck;

    /// <summary>Сбросить кэш спрайтов (выполняется на потоке рендера при следующем кадре).</summary>
    public void InvalidateCursorCache() => _cacheDirty = true;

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
            ResetTrack();
            if (!s.Enabled) FreeAccum();
            return false;
        }
        _hCursor = ci.hCursor;

        // приложение «спрятало» курсор, подменив его прозрачным — считаем скрытым
        if (_cursors.Get(ci.hCursor) is { IsEmpty: true })
        {
            ResetTrack();
            return false;
        }

        // эксклюзивный полноэкран: оверлей там всё равно не виден, а наше окно может выбить игру из этого режима
        if (now - _lastFullscreenCheck > 250)
        {
            _lastFullscreenCheck = now;
            _fullscreenPaused = IsFullscreenPause(s.FullscreenPause);
        }
        if (_fullscreenPaused)
        {
            ResetTrack();
            return false;
        }

        int cx = ci.ptScreenPos.X, cy = ci.ptScreenPos.Y;
        if (_samples.Count == 0 || _samples[^1].X != cx || _samples[^1].Y != cy)
        {
            _samples.Add(new Sample { T = now, X = cx, Y = cy });
            if (_samples.Count > MaxSamples) DropSamples(_samples.Count - MaxSamples);
        }
        return true;
    }

    private double _lastFullscreenCheck;
    private bool _fullscreenPaused;

    private bool IsFullscreenPause(FullscreenPause mode)
    {
        if (mode == FullscreenPause.Off) return false;
        if (Native.SHQueryUserNotificationState(out int state) == 0 && state == Native.QUNS_RUNNING_D3D_FULL_SCREEN)
            return true;
        return mode == FullscreenPause.Any && IsForegroundFullscreenWindow();
    }

    private static readonly System.Text.StringBuilder ClassBuf = new(64);

    /// <summary>
    /// В фокусе окно без рамки, ровно накрывающее свой монитор (эксклюзивный полноэкран или borderless).
    /// Снаружи эти случаи не различить, поэтому считаем оба «не можем нарисовать».
    /// </summary>
    private bool IsForegroundFullscreenWindow()
    {
        IntPtr fg = Native.GetForegroundWindow();
        if (fg == IntPtr.Zero || fg == _hwnd || fg == Native.GetDesktopWindow() || fg == Native.GetShellWindow()) return false;

        ClassBuf.Clear();
        Native.GetClassName(fg, ClassBuf, ClassBuf.Capacity);
        string cls = ClassBuf.ToString();
        // рабочий стол, обои, панель задач, Пуск и прочие оболочечные окна — не игры
        if (cls is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd"
                or "Windows.UI.Core.CoreWindow" or "ApplicationFrameWindow" or "XamlExplorerHostIslandWindow")
            return false;

        int style = Native.GetWindowLong(fg, Native.GWL_STYLE);
        if ((style & Native.WS_CAPTION) == Native.WS_CAPTION) return false; // обычное окно с заголовком (даже развёрнутое)

        if (!Native.GetWindowRect(fg, out var r)) return false;
        IntPtr mon = Native.MonitorFromWindow(fg, Native.MONITOR_DEFAULTTONEAREST);
        var mi = new Native.MONITORINFO { cbSize = Marshal.SizeOf<Native.MONITORINFO>() };
        if (mon == IntPtr.Zero || !Native.GetMonitorInfo(mon, ref mi)) return false;
        var m = mi.rcMonitor;
        return r.Left <= m.Left && r.Top <= m.Top && r.Right >= m.Right && r.Bottom >= m.Bottom;
    }

    private unsafe void ResetTrack()
    {
        _samples.Clear();
        _stampedIdx = 0;
        _carry = 0;
        // курсор спрятали — гасим накопленный хвост сразу, чтобы он не «всплыл» при возврате
        if (_accDib != IntPtr.Zero && !_accDirty.IsEmpty)
        {
            var d = _accDirty;
            byte* basePtr = (byte*)_accBits;
            for (int y = d.Top; y < d.Bottom; y++)
                new Span<byte>(basePtr + ((long)y * _accW + d.Left) * 4, d.Width * 4).Clear();
            _accDirty = Rectangle.Empty;
        }
    }

    private void DropSamples(int count)
    {
        _samples.RemoveRange(0, count);
        _stampedIdx = Math.Max(0, _stampedIdx - count);
    }

    private void Render(double now, double frameMs)
    {
        var s = _settings;

        // кэш спрайтов: сброс по событию системы + периодическая сверка пикселей,
        // потому что Windows меняет картинку курсора внутри того же HCURSOR
        if (_cacheDirty) { _cacheDirty = false; _cursors.Invalidate(); }
        else if (now - _lastCursorCheck > 500)
        {
            _lastCursorCheck = now;
            _cursors.RefreshIfChanged(_hCursor);
        }

        // выкидываем устаревшие точки; одну «за порогом» оставляем, чтобы дорисовать отрезок к ней
        double cutoff = now - s.DurationMs;
        int drop = 0;
        while (drop < _samples.Count - 1 && _samples[drop].T < cutoff) drop++;
        if (drop > 1) DropSamples(drop - 1);

        bool drawn;
        if (s.Mode == EffectMode.Phosphor)
        {
            drawn = DrawPhosphor(now, s, frameMs);
        }
        else
        {
            if (_accDib != IntPtr.Zero) FreeAccum();
            if (_samples.Count < 2) { HideWindow(); return; }
            BuildPath(now, s, frameMs);
            drawn = s.Mode == EffectMode.Trail ? DrawTrail(now, s) : DrawMotionBlur(now, s, _hCursor);
        }

        if (!drawn) HideWindow();
        else if (now - _lastTopmostKick > 1000)
        {
            _lastTopmostKick = now;
            Native.SetWindowPos(_hwnd, Native.HWND_TOPMOST, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOACTIVATE);
        }
    }

    // ---------------- предсказание головы ----------------

    /// <summary>
    /// Dead reckoning с учётом поворота. Мышь отчитывается реже, чем мы опрашиваем (125–1000 Гц),
    /// поэтому последняя точка почти всегда «устарела» на 0–8 мс. Предсказываем от неё
    /// на (её возраст + задержка композитора) вперёд; направление скорости поворачиваем на
    /// измеренную угловую скорость, чтобы на дугах голова шла по дуге, а не по касательной.
    /// </summary>
    private bool PredictHead(double now, Settings s, double frameMs, out double hx, out double hy, out double ht)
    {
        int n = _samples.Count;
        var last = _samples[n - 1];
        hx = last.X; hy = last.Y; ht = last.T;

        double lead = s.LatencyCompensationMs < 0 ? frameMs : s.LatencyCompensationMs;
        double staleness = now - last.T;
        const double maxStale = 30; // если отчётов нет дольше — мышь остановилась, предсказание гасим
        if (lead <= 0 || staleness >= maxStale) return false;

        int j = n - 1;
        while (j > 0 && last.T - _samples[j - 1].T < 20) j--;
        if (n - j < 3) return false;

        int mid = (j + n - 1) / 2;
        var a = _samples[j]; var m1 = _samples[mid];
        double dt = last.T - a.T;
        if (dt <= 0.2) return false;

        double vx = (last.X - a.X) / dt, vy = (last.Y - a.Y) / dt;
        double speed = Math.Sqrt(vx * vx + vy * vy);
        if (speed <= 0.05) return false; // < 50 px/с

        double omega = 0;
        double u1x = m1.X - a.X, u1y = m1.Y - a.Y, u2x = last.X - m1.X, u2y = last.Y - m1.Y;
        double l1 = u1x * u1x + u1y * u1y, l2 = u2x * u2x + u2y * u2y;
        if (l1 > 1 && l2 > 1)
        {
            double ang = Math.Atan2(u1x * u2y - u1y * u2x, u1x * u2x + u1y * u2y);
            double dtHalf = 0.5 * dt;
            if (dtHalf > 0.2) omega = Math.Clamp(ang / dtHalf, -0.05, 0.05); // рад/мс
        }

        double damp = 1.0 - staleness / maxStale;
        double horizon = (staleness + lead) * damp;
        if (speed * horizon > 250) horizon = 250 / speed;
        if (horizon <= 0) return false;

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
        hx = px0; hy = py0; ht = last.T + horizon;
        return true;
    }

    // ---------------- сплайн ----------------

    /// <summary>
    /// Добавляет в list точки центростремительного Catmull-Rom от p1 (включительно) до p2 (исключительно).
    /// p0 и p3 — соседи; время интерполируется линейно между t1 и t2.
    /// </summary>
    private static void AddCurve(double x0, double y0, double x1, double y1, double x2, double y2, double x3, double y3,
                                 double tA, double tB, bool smooth, List<PathPt> list)
    {
        double chord = Dist(x1, y1, x2, y2);
        int steps = smooth ? Math.Clamp((int)Math.Ceiling(chord / 2.0), 1, 96) : 1;
        if (steps == 1)
        {
            list.Add(new PathPt { X = x1, Y = y1, T = tA });
            return;
        }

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

            list.Add(new PathPt { X = cx, Y = cy, T = tA + (tB - tA) * u });
        }
    }

    /// <summary>Плотная сглаженная ломаная по всем сырым точкам + предсказанная голова (для MotionBlur/Trail).</summary>
    private void BuildPath(double now, Settings s, double frameMs)
    {
        _path.Clear();
        int n = _samples.Count;

        PredictHead(now, s, frameMs, out double headX, out double headY, out double headT);

        int m = n + 1;
        Span<double> px = m <= 4096 ? stackalloc double[m] : new double[m];
        Span<double> py = m <= 4096 ? stackalloc double[m] : new double[m];
        Span<double> pt = m <= 4096 ? stackalloc double[m] : new double[m];
        for (int i = 0; i < n; i++) { px[i] = _samples[i].X; py[i] = _samples[i].Y; pt[i] = _samples[i].T; }
        px[n] = headX; py[n] = headY; pt[n] = headT;
        if (Math.Abs(headX - px[n - 1]) < 0.5 && Math.Abs(headY - py[n - 1]) < 0.5) m = n; // голова совпала — не дублируем

        for (int i = 0; i < m - 1; i++)
        {
            double x0, y0, x3, y3;
            if (i == 0) { x0 = 2 * px[0] - px[1]; y0 = 2 * py[0] - py[1]; } else { x0 = px[i - 1]; y0 = py[i - 1]; }
            if (i + 2 >= m) { x3 = 2 * px[m - 1] - px[m - 2]; y3 = 2 * py[m - 1] - py[m - 2]; } else { x3 = px[i + 2]; y3 = py[i + 2]; }
            AddCurve(x0, y0, px[i], py[i], px[i + 1], py[i + 1], x3, y3, pt[i], pt[i + 1], s.Smoothing && m >= 3, _path);
        }
        _path.Add(new PathPt { X = px[m - 1], Y = py[m - 1], T = pt[m - 1] });
    }

    private static double Dist(double x0, double y0, double x1, double y1)
    {
        double dx = x1 - x0, dy = y1 - y0;
        return Math.Sqrt(dx * dx + dy * dy);
    }

    /// <summary>Идёт по ломаной от начала к концу и кладёт призраки через spacing px; carry — остаток до следующего.</summary>
    private void WalkForward(List<PathPt> pts, ref double carry, double spacing, List<Ghost> outGhosts)
    {
        for (int i = 1; i < pts.Count; i++)
        {
            var p0 = pts[i - 1]; var p1 = pts[i];
            double dx = p1.X - p0.X, dy = p1.Y - p0.Y;
            double len = Math.Sqrt(dx * dx + dy * dy);
            if (len < 1e-6) continue;
            double d = carry;
            while (d <= len)
            {
                double t = d / len;
                outGhosts.Add(new Ghost
                {
                    X = (int)Math.Round(p0.X + dx * t),
                    Y = (int)Math.Round(p0.Y + dy * t),
                    T = p0.T + (p1.T - p0.T) * t,
                });
                d += spacing;
            }
            carry = d - len;
        }
    }

    // ---------------- фосфор ----------------

    /// <summary>
    /// Накопительный рендер. Каждый кадр:
    ///  1) буфер гаснет: все каналы умножаются на k = 0.04^(frame/Duration) (через LUT);
    ///  2) отрезки траектории, для которых уже есть следующая точка (нужна для сплайна),
    ///     впечатываются в буфер один раз, с шагом SpacingPx и альфой, уже учитывающей их возраст;
    ///  3) последний отрезок и предсказанная голова рисуются поверх временно — в буфер не попадают,
    ///     чтобы промахи прогноза не «прилипали».
    /// Между кадрами положение ничего не меняет, только яркость → нет мерцания решётки копий.
    /// </summary>
    private bool DrawPhosphor(double now, Settings s, double frameMs)
    {
        var sprite = _cursors.Get(_hCursor);
        if (sprite == null) return false;
        if (!EnsureAccum()) return false;

        int n = _samples.Count;
        double spacing = s.SpacingPx;
        // нормировка: n наложенных копий дают суммарную непрозрачность Intensity, а не заливку
        double overlapPow = Math.Clamp(spacing / Math.Max(8, sprite.Width), 0.02, 1.0);
        double aFull = 1.0 - Math.Pow(1.0 - s.Intensity, overlapPow);

        // 1. затухание
        if (!_accDirty.IsEmpty) Decay(frameMs, s.DurationMs);

        // 2. постоянные штампы
        if (n >= 2)
        {
            double staleness = now - _samples[n - 1].T;
            // последний отрезок можно впечатать без «следующей точки», если мышь встала
            int stampUpTo = staleness > 20 ? n - 1 : n - 2;
            if (_stampedIdx < stampUpTo)
            {
                _ghosts.Clear();
                for (int i = _stampedIdx; i < stampUpTo; i++)
                {
                    _seg.Clear();
                    double x0, y0, x3, y3;
                    if (i == 0) { x0 = 2.0 * _samples[0].X - _samples[1].X; y0 = 2.0 * _samples[0].Y - _samples[1].Y; }
                    else { x0 = _samples[i - 1].X; y0 = _samples[i - 1].Y; }
                    if (i + 2 >= n) { x3 = 2.0 * _samples[n - 1].X - _samples[n - 2].X; y3 = 2.0 * _samples[n - 1].Y - _samples[n - 2].Y; }
                    else { x3 = _samples[i + 2].X; y3 = _samples[i + 2].Y; }
                    AddCurve(x0, y0, _samples[i].X, _samples[i].Y, _samples[i + 1].X, _samples[i + 1].Y, x3, y3,
                             _samples[i].T, _samples[i + 1].T, s.Smoothing, _seg);
                    _seg.Add(new PathPt { X = _samples[i + 1].X, Y = _samples[i + 1].Y, T = _samples[i + 1].T });
                    WalkForward(_seg, ref _carry, spacing, _ghosts);
                }
                _stampedIdx = stampUpTo;

                if (_ghosts.Count > 0)
                {
                    using var g = Graphics.FromImage(_accBmp!);
                    SetupFast(g);
                    var bounds = Rectangle.Empty;
                    foreach (var gh in _ghosts)
                    {
                        int level = AlphaLevel(aFull, now - gh.T, s.DurationMs);
                        if (level <= 0) continue;
                        var dst = new Rectangle(gh.X - sprite.HotX - _accX, gh.Y - sprite.HotY - _accY, sprite.Width, sprite.Height);
                        dst.Intersect(new Rectangle(0, 0, _accW, _accH));
                        if (dst.IsEmpty) continue;
                        g.DrawImage(sprite.Image, new Rectangle(gh.X - sprite.HotX - _accX, gh.Y - sprite.HotY - _accY, sprite.Width, sprite.Height),
                                    0, 0, sprite.Width, sprite.Height, GraphicsUnit.Pixel, GetAlphaAttrs(level));
                        bounds = bounds.IsEmpty ? dst : Rectangle.Union(bounds, dst);
                    }
                    if (!bounds.IsEmpty) _accDirty = _accDirty.IsEmpty ? bounds : Rectangle.Union(_accDirty, bounds);
                }
            }
        }

        // 3. временная голова: от последнего впечатанного сэмпла через последний сэмпл к прогнозу
        _ghosts.Clear();
        if (n >= 1 && _stampedIdx <= n - 1)
        {
            _seg.Clear();
            double hx = 0, hy = 0, ht = 0;
            bool hasHead = n >= 2 && PredictHead(now, s, frameMs, out hx, out hy, out ht);
            int i0 = _stampedIdx;
            if (i0 < n - 1)
            {
                // отрезок последний сэмпл-1 → последний сэмпл, сосед справа — прогноз или зеркало
                double x0, y0;
                if (i0 == 0) { x0 = 2.0 * _samples[0].X - _samples[1].X; y0 = 2.0 * _samples[0].Y - _samples[1].Y; }
                else { x0 = _samples[i0 - 1].X; y0 = _samples[i0 - 1].Y; }
                double x3 = hasHead ? hx : 2.0 * _samples[n - 1].X - _samples[n - 2].X;
                double y3 = hasHead ? hy : 2.0 * _samples[n - 1].Y - _samples[n - 2].Y;
                AddCurve(x0, y0, _samples[i0].X, _samples[i0].Y, _samples[n - 1].X, _samples[n - 1].Y, x3, y3,
                         _samples[i0].T, _samples[n - 1].T, s.Smoothing, _seg);
            }
            _seg.Add(new PathPt { X = _samples[n - 1].X, Y = _samples[n - 1].Y, T = _samples[n - 1].T });
            if (hasHead)
            {
                // отрезок последний сэмпл → прогноз (сосед слева — предыдущий сэмпл, справа — зеркало)
                double x0 = _samples[n - 2].X, y0 = _samples[n - 2].Y;
                double x3 = 2 * hx - _samples[n - 1].X, y3 = 2 * hy - _samples[n - 1].Y;
                _seg.RemoveAt(_seg.Count - 1);
                AddCurve(x0, y0, _samples[n - 1].X, _samples[n - 1].Y, hx, hy, x3, y3, _samples[n - 1].T, ht, s.Smoothing, _seg);
                _seg.Add(new PathPt { X = hx, Y = hy, T = ht });
            }
            double carry = _carry; // локальная копия: временные призраки не двигают фазу штампов
            WalkForward(_seg, ref carry, spacing, _ghosts);
        }

        // 4. compose: область буфера + временные призраки
        var screenDirty = _accDirty.IsEmpty ? Rectangle.Empty : new Rectangle(_accDirty.X + _accX, _accDirty.Y + _accY, _accDirty.Width, _accDirty.Height);
        var ghostBounds = Rectangle.Empty;
        foreach (var gh in _ghosts)
        {
            var r = new Rectangle(gh.X - sprite.HotX, gh.Y - sprite.HotY, sprite.Width, sprite.Height);
            ghostBounds = ghostBounds.IsEmpty ? r : Rectangle.Union(ghostBounds, r);
        }
        var R = screenDirty.IsEmpty ? ghostBounds : ghostBounds.IsEmpty ? screenDirty : Rectangle.Union(screenDirty, ghostBounds);
        if (R.IsEmpty) return false;
        R.Inflate(1, 1);

        if (!EnsureSurface(R.Width, R.Height)) return false;
        ClearSurface(R.Height);
        if (!screenDirty.IsEmpty) CopyAccum(screenDirty, R);

        if (_ghosts.Count > 0)
        {
            using var g = Graphics.FromImage(_surface!);
            SetupFast(g);
            foreach (var gh in _ghosts)
            {
                int level = AlphaLevel(aFull, now - gh.T, s.DurationMs);
                if (level <= 0) continue;
                var dst = new Rectangle(gh.X - sprite.HotX - R.X, gh.Y - sprite.HotY - R.Y, sprite.Width, sprite.Height);
                g.DrawImage(sprite.Image, dst, 0, 0, sprite.Width, sprite.Height, GraphicsUnit.Pixel, GetAlphaAttrs(level));
            }
        }

        Present(R.X, R.Y, R.Width, R.Height);
        return true;
    }

    /// <summary>Уровень альфы (0..64) с учётом возраста: та же экспонента, что и у затухания буфера.</summary>
    private static int AlphaLevel(double aFull, double ageMs, double durationMs)
    {
        if (ageMs < 0) ageMs = 0;
        double a = aFull * Math.Pow(0.04, ageMs / durationMs);
        return (int)Math.Round(a * 64);
    }

    private static void SetupFast(Graphics g)
    {
        g.CompositingMode = CompositingMode.SourceOver;
        g.CompositingQuality = CompositingQuality.HighSpeed;
        g.InterpolationMode = InterpolationMode.NearestNeighbor;
        g.SmoothingMode = SmoothingMode.None;
        g.PixelOffsetMode = PixelOffsetMode.Half;
    }

    private bool EnsureAccum()
    {
        var vs = SystemInformation.VirtualScreen;
        if (vs.Width <= 0 || vs.Height <= 0) return false;
        if (_accDib != IntPtr.Zero && vs.Width == _accW && vs.Height == _accH && vs.X == _accX && vs.Y == _accY) return true;

        FreeAccum();
        var bmi = new Native.BITMAPINFO
        {
            bmiHeader = new Native.BITMAPINFOHEADER
            {
                biSize = Marshal.SizeOf<Native.BITMAPINFOHEADER>(),
                biWidth = vs.Width,
                biHeight = -vs.Height,
                biPlanes = 1,
                biBitCount = 32,
                biCompression = Native.BI_RGB,
            }
        };
        _accDib = Native.CreateDIBSection(IntPtr.Zero, ref bmi, Native.DIB_RGB_COLORS, out _accBits, IntPtr.Zero, 0);
        if (_accDib == IntPtr.Zero) return false;
        _accW = vs.Width; _accH = vs.Height; _accX = vs.X; _accY = vs.Y;
        _accBmp = new Bitmap(_accW, _accH, _accW * 4, PixelFormat.Format32bppPArgb, _accBits);
        _accDirty = Rectangle.Empty;
        _stampedIdx = Math.Max(0, _samples.Count - 1); // старое движение не перештамповываем
        _carry = 0;
        return true;
    }

    private void FreeAccum()
    {
        _accBmp?.Dispose();
        _accBmp = null;
        if (_accDib != IntPtr.Zero) { Native.DeleteObject(_accDib); _accDib = IntPtr.Zero; }
        _accDirty = Rectangle.Empty;
        _accW = _accH = 0;
    }

    /// <summary>Умножает все каналы в непустой области на k и ужимает область до выживших пикселей.</summary>
    private unsafe void Decay(double frameMs, double durationMs)
    {
        double factor = Math.Pow(0.04, frameMs / durationMs);
        if (factor != _lutFactor)
        {
            for (int v = 0; v < 256; v++) _lut[v] = (byte)(v * factor); // усечение вниз — доходит до нуля
            _lutFactor = factor;
        }

        var d = _accDirty;
        int minX = int.MaxValue, minY = int.MaxValue, maxX = -1, maxY = -1;
        byte* basePtr = (byte*)_accBits;
        fixed (byte* lut = _lut)
        {
            for (int y = d.Top; y < d.Bottom; y++)
            {
                byte* p = basePtr + (long)y * _accW * 4 + (long)d.Left * 4;
                for (int x = d.Left; x < d.Right; x++, p += 4)
                {
                    byte a = p[3];
                    if (a == 0) continue;
                    byte a2 = lut[a];
                    if (a2 < 2) { *(uint*)p = 0; continue; }
                    p[0] = lut[p[0]]; p[1] = lut[p[1]]; p[2] = lut[p[2]]; p[3] = a2;
                    if (x < minX) minX = x;
                    if (x > maxX) maxX = x;
                    if (y < minY) minY = y;
                    if (y > maxY) maxY = y;
                }
            }
        }
        _accDirty = maxX < 0 ? Rectangle.Empty : Rectangle.FromLTRB(minX, minY, maxX + 1, maxY + 1);
    }

    /// <summary>Копирует область накопительного буфера (экранные координаты src) в compose-буфер с началом R.</summary>
    private unsafe void CopyAccum(Rectangle src, Rectangle R)
    {
        var inter = Rectangle.Intersect(src, R);
        if (inter.IsEmpty) return;
        int rowBytes = inter.Width * 4;
        byte* accBase = (byte*)_accBits;
        byte* dstBase = (byte*)_bits;
        for (int y = 0; y < inter.Height; y++)
        {
            byte* s = accBase + ((long)(inter.Y - _accY + y) * _accW + (inter.X - _accX)) * 4;
            byte* dPtr = dstBase + ((long)(inter.Y - R.Y + y) * _dibW + (inter.X - R.X)) * 4;
            Buffer.MemoryCopy(s, dPtr, rowBytes, rowBytes);
        }
    }

    // ---------------- motion blur (классический) ----------------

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
            SetupFast(gfx);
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

    /// <summary>Раскладывает призраки вдоль сглаженной траектории с шагом SpacingPx от головы назад.</summary>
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
        double carry = spacing;
        for (int i = _path.Count - 1; i > 0; i--)
        {
            var p1 = _path[i];
            var p0 = _path[i - 1];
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
        level = Math.Clamp(level, 1, 64);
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
        if (w <= 0 || h <= 0 || w > 16384 || h > 16384) return false;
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
        FreeAccum();
        if (_memDc != IntPtr.Zero) { Native.DeleteDC(_memDc); _memDc = IntPtr.Zero; }
        foreach (var a in _alphaAttrs) a?.Dispose();
        _cursors.Dispose();
    }
}
