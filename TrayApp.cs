using System.Diagnostics;
using System.Drawing.Drawing2D;
using Microsoft.Win32;

namespace CoolCursor;

/// <summary>Иконка в трее, меню настроек, жизненный цикл оверлея.</summary>
internal sealed class TrayApp : ApplicationContext
{
    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string RunValue = "CoolCursor";

    private readonly Settings _settings;
    private readonly OverlayWindow _overlay;
    private readonly Renderer _renderer;
    private readonly NotifyIcon _tray;
    private readonly int _savedMouseTrails;

    public TrayApp()
    {
        _settings = Settings.Load();

        // Отключаем стандартный «след указателя» Windows (те самые клоны), запоминаем прежнее значение
        _savedMouseTrails = 0;
        Native.SystemParametersInfo(Native.SPI_GETMOUSETRAILS, 0, ref _savedMouseTrails, 0);
        if (_settings.DisableWindowsTrails && _savedMouseTrails > 1)
            Native.SystemParametersInfo(Native.SPI_SETMOUSETRAILS, 0, IntPtr.Zero, 0);

        _overlay = new OverlayWindow();
        _renderer = new Renderer(_overlay.Handle, _settings);
        _renderer.Start();

        _tray = new NotifyIcon
        {
            Icon = MakeIcon(),
            Text = Native.HasUiAccess() ? "CoolCursor (uiAccess)" : "CoolCursor",
            Visible = true,
            ContextMenuStrip = BuildMenu(),
        };
        _tray.DoubleClick += (_, _) => ToggleEnabled();

        SystemEvents.UserPreferenceChanged += (_, _) => _renderer.InvalidateCursorCache();
        _overlay.SettingsChanged += () => _renderer.InvalidateCursorCache();
        SystemEvents.DisplaySettingsChanged += (_, _) => _renderer.ApplySettings(_settings);
    }

    // ---------------- меню ----------------

    private ContextMenuStrip BuildMenu()
    {
        var menu = new ContextMenuStrip();
        menu.Opening += (_, _) => RefreshChecks(menu);

        menu.Items.Add(new ToolStripMenuItem("Включено", null, (_, _) => ToggleEnabled()) { Name = "enabled" });
        menu.Items.Add(new ToolStripSeparator());

        var mode = new ToolStripMenuItem("Режим") { Name = "mode" };
        mode.DropDownItems.Add(Radio("Motion blur (фосфор)", "mode", (int)EffectMode.Phosphor, v => _settings.Mode = (EffectMode)v));
        mode.DropDownItems.Add(Radio("Motion blur (классический)", "mode", (int)EffectMode.MotionBlur, v => _settings.Mode = (EffectMode)v));
        mode.DropDownItems.Add(Radio("Плавный шлейф", "mode", (int)EffectMode.Trail, v => _settings.Mode = (EffectMode)v));
        menu.Items.Add(mode);

        var dur = new ToolStripMenuItem("Длина шлейфа") { Name = "dur" };
        foreach (int ms in new[] { 50, 70, 90, 120, 160, 220, 300 })
            dur.DropDownItems.Add(Radio($"{ms} мс", "dur", ms, v => _settings.DurationMs = v));
        menu.Items.Add(dur);

        var inten = new ToolStripMenuItem("Интенсивность") { Name = "inten" };
        foreach (int p in new[] { 25, 40, 60, 80, 100 })
            inten.DropDownItems.Add(Radio($"{p} %", "inten", p, v => _settings.Intensity = v / 100.0));
        menu.Items.Add(inten);

        var dens = new ToolStripMenuItem("Плотность blur") { Name = "dens" };
        dens.DropDownItems.Add(Radio("Максимальная (шаг 1 px)", "dens", 1, v => _settings.SpacingPx = v));
        dens.DropDownItems.Add(Radio("Высокая (2 px)", "dens", 2, v => _settings.SpacingPx = v));
        dens.DropDownItems.Add(Radio("Средняя (4 px)", "dens", 4, v => _settings.SpacingPx = v));
        dens.DropDownItems.Add(Radio("Низкая (8 px)", "dens", 8, v => _settings.SpacingPx = v));
        menu.Items.Add(dens);

        var fps = new ToolStripMenuItem("Частота кадров") { Name = "fps" };
        fps.DropDownItems.Add(Radio("Авто (как у монитора)", "fps", 0, v => _settings.Fps = v));
        foreach (int f in new[] { 60, 120, 144, 165, 240 })
            fps.DropDownItems.Add(Radio($"{f} Гц", "fps", f, v => _settings.Fps = v));
        menu.Items.Add(fps);

        menu.Items.Add(new ToolStripMenuItem("Сглаживание траектории", null, (_, _) => { _settings.Smoothing = !_settings.Smoothing; Apply(); }) { Name = "smooth" });

        var lat = new ToolStripMenuItem("Компенсация задержки") { Name = "lat" };
        lat.DropDownItems.Add(Radio("Выкл", "lat", 0, v => _settings.LatencyCompensationMs = 0));
        lat.DropDownItems.Add(Radio("Авто (1 кадр)", "lat", -1, v => _settings.LatencyCompensationMs = -1));
        foreach (int ms in new[] { 4, 8, 12, 16, 24 })
            lat.DropDownItems.Add(Radio($"{ms} мс", "lat", ms, v => _settings.LatencyCompensationMs = v));
        menu.Items.Add(lat);

        var fs = new ToolStripMenuItem("Пауза в полноэкранных приложениях") { Name = "fs" };
        fs.DropDownItems.Add(Radio("Полноэкранное окно в фокусе (рекомендуется)", "fs", (int)FullscreenPause.Any, v => _settings.FullscreenPause = (FullscreenPause)v));
        fs.DropDownItems.Add(Radio("Только эксклюзивный D3D", "fs", (int)FullscreenPause.Exclusive, v => _settings.FullscreenPause = (FullscreenPause)v));
        fs.DropDownItems.Add(Radio("Никогда", "fs", (int)FullscreenPause.Off, v => _settings.FullscreenPause = (FullscreenPause)v));
        menu.Items.Add(fs);

        menu.Items.Add(new ToolStripSeparator());
        bool ui = Native.HasUiAccess();
        menu.Items.Add(new ToolStripMenuItem(ui ? "Поверх меню Пуск: да (uiAccess)" : "Поверх меню Пуск: нет (без uiAccess)")
        {
            Enabled = false,
            ToolTipText = Environment.ProcessPath,
        });
        menu.Items.Add(new ToolStripMenuItem("Запускать вместе с Windows", null, (_, _) => ToggleAutostart()) { Name = "autostart" });
        menu.Items.Add(new ToolStripMenuItem("Открыть settings.json", null, (_, _) => OpenSettingsFile()));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(new ToolStripMenuItem("Выход", null, (_, _) => ExitThread()));
        return menu;
    }

    private ToolStripMenuItem Radio(string text, string group, int value, Action<int> apply)
    {
        var item = new ToolStripMenuItem(text) { Tag = value };
        item.Click += (_, _) => { apply(value); Apply(); };
        item.Name = $"{group}:{value}";
        return item;
    }

    private void RefreshChecks(ContextMenuStrip menu)
    {
        ((ToolStripMenuItem)menu.Items["enabled"]!).Checked = _settings.Enabled;
        ((ToolStripMenuItem)menu.Items["autostart"]!).Checked = IsAutostartEnabled();
        Check(menu, "mode", (int)_settings.Mode);
        Check(menu, "dur", _settings.DurationMs);
        Check(menu, "inten", (int)Math.Round(_settings.Intensity * 100));
        Check(menu, "dens", _settings.SpacingPx);
        Check(menu, "fps", _settings.Fps);
        ((ToolStripMenuItem)menu.Items["smooth"]!).Checked = _settings.Smoothing;
        Check(menu, "lat", _settings.LatencyCompensationMs < 0 ? -1 : (int)Math.Round(_settings.LatencyCompensationMs));
        Check(menu, "fs", (int)_settings.FullscreenPause);
    }

    private static void Check(ContextMenuStrip menu, string group, int value)
    {
        var parent = (ToolStripMenuItem)menu.Items[group]!;
        foreach (ToolStripItem it in parent.DropDownItems)
            if (it is ToolStripMenuItem mi) mi.Checked = (int)mi.Tag! == value;
    }

    // ---------------- действия ----------------

    private void Apply()
    {
        _settings.Clamp();
        _settings.Save();
        _renderer.ApplySettings(_settings);
    }

    private void ToggleEnabled()
    {
        _settings.Enabled = !_settings.Enabled;
        Apply();
    }

    private void OpenSettingsFile()
    {
        _settings.Save();
        try { Process.Start(new ProcessStartInfo(Settings.FilePath) { UseShellExecute = true }); } catch { }
    }

    private static bool IsAutostartEnabled()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(RunKey);
            return key?.GetValue(RunValue) is string;
        }
        catch { return false; }
    }

    private static void ToggleAutostart()
    {
        try
        {
            using var key = Registry.CurrentUser.CreateSubKey(RunKey);
            if (key.GetValue(RunValue) is string) key.DeleteValue(RunValue, false);
            else key.SetValue(RunValue, $"\"{Environment.ProcessPath}\"");
        }
        catch { }
    }

    // ---------------- иконка ----------------

    /// <summary>Рисуем иконку кодом: стрелка курсора с синим шлейфом.</summary>
    private static Icon MakeIcon()
    {
        using var bmp = new Bitmap(32, 32);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.Clear(Color.Transparent);

            // шлейф
            for (int i = 4; i >= 1; i--)
            {
                int a = 40 + (4 - i) * 35;
                using var b = new SolidBrush(Color.FromArgb(a, 70, 150, 255));
                DrawArrow(g, b, null, 6 - i * 2, 6 - i * 2 + i * 3);
            }
            // сама стрелка
            using var white = new SolidBrush(Color.White);
            using var outline = new Pen(Color.Black, 1.5f) { LineJoin = LineJoin.Round };
            DrawArrow(g, white, outline, 8, 8);
        }
        return Icon.FromHandle(bmp.GetHicon());
    }

    private static void DrawArrow(Graphics g, Brush fill, Pen? outline, int ox, int oy)
    {
        var pts = new PointF[]
        {
            new(ox, oy), new(ox, oy + 17), new(ox + 4.5f, oy + 13), new(ox + 7.5f, oy + 20),
            new(ox + 10.5f, oy + 18.5f), new(ox + 7.5f, oy + 12), new(ox + 13, oy + 12),
        };
        g.FillPolygon(fill, pts);
        if (outline != null) g.DrawPolygon(outline, pts);
    }

    // ---------------- завершение ----------------

    protected override void ExitThreadCore()
    {
        _tray.Visible = false;
        _renderer.Dispose();
        _overlay.Dispose();
        if (_settings.DisableWindowsTrails && _savedMouseTrails > 1)
            Native.SystemParametersInfo(Native.SPI_SETMOUSETRAILS, _savedMouseTrails, IntPtr.Zero, 0);
        _tray.Dispose();
        base.ExitThreadCore();
    }
}
