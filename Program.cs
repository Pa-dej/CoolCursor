namespace CoolCursor;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        using var mutex = new Mutex(true, "Local\\CoolCursor.SingleInstance", out bool first);
        if (!first)
        {
            MessageBox.Show("CoolCursor уже запущен — ищи иконку в трее.", "CoolCursor",
                MessageBoxButtons.OK, MessageBoxIcon.Information);
            return;
        }

        ApplicationConfiguration.Initialize();
        Application.Run(new TrayApp());
    }
}
