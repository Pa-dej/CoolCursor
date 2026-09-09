using System.Text.Json;
using System.Text.Json.Serialization;

namespace CoolCursor;

public enum EffectMode
{
    /// <summary>Копии курсора вдоль траектории, хвост пересобирается каждый кадр.</summary>
    MotionBlur,
    /// <summary>Плавная затухающая лента за курсором.</summary>
    Trail,
    /// <summary>
    /// «Фосфор»: курсор впечатывается в накопительный буфер один раз в каждой пройденной точке,
    /// буфер экспоненциально гаснет. Между кадрами меняется только яркость, а не положение
    /// элементов — временно связный motion blur без мерцания решётки копий.
    /// </summary>
    Phosphor,
}

public enum FullscreenPause
{
    /// <summary>Никогда не останавливаться.</summary>
    Off,
    /// <summary>
    /// Пауза при эксклюзивном полноэкранном Direct3D. Осторожно: с «оптимизациями полноэкранного
    /// режима» Windows такие игры на деле идут через DWM (оверлей виден), а система всё равно
    /// сообщает «эксклюзив» — поэтому по умолчанию выключено.
    /// </summary>
    Exclusive,
    /// <summary>Пауза при любом полноэкранном приложении, включая borderless.</summary>
    Any,
}

/// <summary>Настройки приложения. Хранятся в %AppData%\CoolCursor\settings.json.</summary>
public sealed class Settings
{
    public bool Enabled { get; set; } = true;

    [JsonConverter(typeof(JsonStringEnumConverter))]
    public EffectMode Mode { get; set; } = EffectMode.Phosphor;

    /// <summary>Сколько миллисекунд живёт шлейф.</summary>
    public int DurationMs { get; set; } = 300;

    /// <summary>Максимальная непрозрачность шлейфа у самого курсора, 0..1.</summary>
    public double Intensity { get; set; } = 0.4;

    /// <summary>Шаг между копиями курсора в пикселях (меньше — плотнее и «жирнее» blur).</summary>
    public int SpacingPx { get; set; } = 1;

    /// <summary>Частота кадров оверлея. 0 — авто (частота обновления монитора).</summary>
    public int Fps { get; set; } = 0;

    /// <summary>Толщина ленты в режиме Trail, px.</summary>
    public int TrailWidth { get; set; } = 6;

    /// <summary>Цвет ленты в режиме Trail (#RRGGBB).</summary>
    public string TrailColor { get; set; } = "#E6F0FF";

    /// <summary>Сглаживать траекторию сплайном (Catmull-Rom).</summary>
    public bool Smoothing { get; set; } = true;

    /// <summary>
    /// На сколько миллисекунд экстраполировать голову шлейфа по скорости курсора,
    /// чтобы компенсировать задержку композитора. -1 — авто (один кадр), 0 — выключено.
    /// </summary>
    public double LatencyCompensationMs { get; set; } = -1;

    /// <summary>Когда останавливать рендер в полноэкранных приложениях.</summary>
    [JsonConverter(typeof(JsonStringEnumConverter))]
    public FullscreenPause FullscreenPause { get; set; } = FullscreenPause.Off;

    /// <summary>Отключать ли стандартный «след указателя» Windows (те самые клоны).</summary>
    public bool DisableWindowsTrails { get; set; } = true;

    // ---------- сохранение / загрузка ----------

    public static string Directory =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "CoolCursor");

    public static string FilePath => Path.Combine(Directory, "settings.json");

    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        WriteIndented = true,
        PropertyNameCaseInsensitive = true,
        AllowTrailingCommas = true,
        ReadCommentHandling = JsonCommentHandling.Skip,
    };

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath))
            {
                var s = JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath), JsonOpts);
                if (s != null) { s.Clamp(); return s; }
            }
        }
        catch { /* битый файл — берём дефолты */ }
        return new Settings();
    }

    public void Save()
    {
        try
        {
            System.IO.Directory.CreateDirectory(Directory);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, JsonOpts));
        }
        catch { /* не критично */ }
    }

    public void Clamp()
    {
        DurationMs = Math.Clamp(DurationMs, 10, 2000);
        Intensity = Math.Clamp(Intensity, 0.0, 1.0);
        SpacingPx = Math.Clamp(SpacingPx, 1, 32);
        Fps = Fps == 0 ? 0 : Math.Clamp(Fps, 30, 500);
        TrailWidth = Math.Clamp(TrailWidth, 1, 64);
        LatencyCompensationMs = LatencyCompensationMs < 0 ? -1 : Math.Min(LatencyCompensationMs, 50);
    }
}
