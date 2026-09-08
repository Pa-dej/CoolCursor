namespace CoolCursor;

/// <summary>
/// Прозрачное click-through окно поверх всего. Содержимое задаётся через UpdateLayeredWindow,
/// поэтому WM_PAINT ему не нужен. Создаётся на UI-потоке (нужен message loop).
/// </summary>
internal sealed class OverlayWindow : NativeWindow, IDisposable
{
    public OverlayWindow()
    {
        var cp = new CreateParams
        {
            Caption = "CoolCursor Overlay",
            Style = Native.WS_POPUP,
            ExStyle = Native.WS_EX_LAYERED | Native.WS_EX_TRANSPARENT | Native.WS_EX_TOOLWINDOW
                    | Native.WS_EX_NOACTIVATE | Native.WS_EX_TOPMOST,
            X = 0, Y = 0, Width = 1, Height = 1,
            Parent = IntPtr.Zero,
        };
        CreateHandle(cp);
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == Native.WM_NCHITTEST)
        {
            m.Result = (IntPtr)Native.HTTRANSPARENT; // мышь всегда проходит насквозь
            return;
        }
        base.WndProc(ref m);
    }

    public void Dispose()
    {
        if (Handle != IntPtr.Zero) DestroyHandle();
    }
}
