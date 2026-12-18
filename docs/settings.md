# Settings reference

CoolCursor reads `%APPDATA%\CoolCursor\settings.json` at startup. Choose **Open settings.json** in the tray menu, then exit CoolCursor before editing. Save the file and launch the app again.

The [parser](../src/settings.rs) accepts comments, trailing commas and mixed-case field names. Mode names are case-insensitive. CoolCursor writes PascalCase keys and named modes. See the [sample inputs and expected settings](../tests/settings.jsonl).

| Field | Default | Values |
| --- | --- | --- |
| `Enabled` | true | Show or hide the effect |
| `Mode` | Phosphor | MotionBlur (0), Trail (1), Phosphor (2), Monkey (3), Kitty (5), Strobe (6) |
| `StrobeIntervalMs` | 16 | 6–50 ms between marks |
| `KittyThresholdPx` | 20 | 1–500 pixels in 16 ms |
| `KittyDecayMs` | 180 | 40–1000 ms |
| `MonkeyStrength` | 50 | 0–300 percent |
| `FullscreenPause` | Any | Off (0), Exclusive (1), Any (2) |
| `DurationMs` | 300 | 10–2000 ms |
| `Intensity` | 0.4 | 0–1 |
| `SpacingPx` | 1 | 1–32 pixels between cursor copies |
| `TrailWidth` | 6 | 1–64 pixels |
| `TrailColor` | `#E6F0FF` | `#RRGGBB` for Ribbon, Kitty and Strobe |
| `Fps` | 0 | 0 for automatic selection or 30–500 frames per second |
| `LatencyCompensationMs` | −1 | Negative for automatic prediction, 0 to disable or up to 50 ms |
| `Smoothing` | true | Smooth the path in Phosphor, Classic Motion Blur and Ribbon |
| `DisableWindowsTrails` | true | Suspend Windows pointer trails until normal exit |

CoolCursor clamps numbers to the nearest supported value. It fills missing fields with defaults. If it cannot parse the file, it uses all defaults. The retired mode 4 maps to Phosphor.

**Start with Windows** controls the `CoolCursor` entry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
