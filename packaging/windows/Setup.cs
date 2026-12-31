// RemoteManagerIntegriert-Setup.exe / Uninstall.exe (gleiche Quelle; Uninstall mit /define:UNINSTALLER).
// Installation pro Benutzer, ohne Administratorrechte, nach %LOCALAPPDATA%\Programs\RemoteManagerIntegriert.
// Optionen: /S = still (Standardwerte), /D=<Ordner>, /NOSTART, /NODESKTOP, /NOSTARTMENU
// Fassung ohne RustDesk: /define:OHNE_RUSTDESK. Gleicher Ordner und gleicher Eintrag unter „Apps“ – die eine Fassung ersetzt die andere.
// Der Tresor (%APPDATA%\RemoteManagerIntegriert) wird weder von der Installation noch von der Deinstallation angefasst.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Remote Manager Integriert Setup")]
[assembly: AssemblyProduct("Remote Manager Integriert")]
[assembly: AssemblyVersion("0.0.0.0")]
[assembly: AssemblyFileVersion("0.0.0.0")]

static class Setup
{
    public const string Version = "0.0.0";
    const string AppName = "Remote Manager Integriert";
#if OHNE_RUSTDESK
    public const string Edition = " (ohne RustDesk)", Kinds = "RDP- und SSH-Verbindungen verwalten";
#else
    public const string Edition = "", Kinds = "RDP-, SSH- und RustDesk-Verbindungen verwalten";
#endif
    // Zum Prüfen der Updates (docs\UPDATE.md §5): eigener Ordner und eigener Eintrag, berührt nichts von einer echten Installation
#if UPDATETEST
    const string Folder = "RemoteManagerIntegriert-Updatetest";
#else
    const string Folder = "RemoteManagerIntegriert";
#endif
    const string MainExe = "remote-manager-integriert.exe";
    const string UninstallKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\" + Folder;
    // Alles, was die Installation in den Programmordner legt – nur das entfernt die Deinstallation wieder
    static readonly string[] Files = { MainExe, "remote-manager-integriert-ssh.exe", "remote-manager-integriert-cli.exe", "README.md", "LICENSE", "Uninstall.exe" };
    static readonly string[] Folders = { "docs", "licenses" };

    public static string DefaultDir
    {
        get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", Folder); }
    }
    static string VaultDir
    {
        get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), Folder); }
    }
    static string LocalDir
    {
        get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), Folder); }
    }
    // Nur eigene Namen: die Verknüpfungen des Remote Managers ohne RustDesk („Remote Manager.lnk“) bleiben unberührt.
    // Zweiter Name, falls unter dem ersten schon die Verknüpfung eines anderen Programms liegt.
    static readonly string[] LinkNames = { "Remote Manager Integriert.lnk", "Remote Manager Integriert (2).lnk" };
    static readonly Environment.SpecialFolder[] LinkFolders = { Environment.SpecialFolder.Programs, Environment.SpecialFolder.DesktopDirectory };

    [STAThread]
    static int Main(string[] args)
    {
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        bool silent = Has(args, "/S");
#if UNINSTALLER
        return RunUninstall(args, silent);
#else
        string dir = DefaultDir;
        foreach (string a in args) if (a.StartsWith("/D=", StringComparison.OrdinalIgnoreCase)) dir = a.Substring(3).Trim(new[] { '"' });
        var opts = new Options { Dir = dir, StartMenu = !Has(args, "/NOSTARTMENU"), Desktop = !Has(args, "/NODESKTOP"), Start = !Has(args, "/NOSTART") };
        if (silent)
        {
            try { Install(opts, s => { }); return 0; }
            catch (Exception e) { Console.Error.WriteLine(e.Message); return 1; }
        }
        Application.Run(new SetupForm(opts));
        return 0;
#endif
    }

    static bool Has(string[] args, string flag)
    {
        foreach (string a in args) if (string.Equals(a, flag, StringComparison.OrdinalIgnoreCase)) return true;
        return false;
    }

    /// Läuft das Hauptfenster aus diesem Ordner? Es wird nie von hier aus beendet: dort könnten Eingaben offen sein.
    static bool IsRunning(string dir)
    {
        string exe = Path.Combine(dir, MainExe);
        bool found = false;
        foreach (var p in Process.GetProcessesByName(Path.GetFileNameWithoutExtension(MainExe)))
        {
            try { if (string.Equals(p.MainModule.FileName, exe, StringComparison.OrdinalIgnoreCase)) found = true; }
            catch { }
            finally { p.Dispose(); }
        }
        return found;
    }

    static void RequireClosed(string dir)
    {
        if (IsRunning(dir)) throw new Exception("Remote Manager Integriert läuft noch. Bitte zuerst beenden und dann erneut versuchen.");
    }

    /// Datei entfernen. Laufende Programme (z. B. der SSH-Helfer einer offenen Sitzung) lassen sich nicht löschen, wohl aber
    /// umbenennen – so läuft die Sitzung weiter; den Rest räumt die nächste Installation weg.
    static void RemoveFile(string path)
    {
        if (!File.Exists(path)) return;
        try { File.Delete(path); }
        catch (Exception)
        {
            File.Move(path, path + ".alt-" + Guid.NewGuid().ToString("N").Substring(0, 8));
        }
    }

    static void RemoveLeftovers(string dir)
    {
        if (!Directory.Exists(dir)) return;
        foreach (string old in Directory.GetFiles(dir, "remote-manager-integriert*.exe.alt-*")) { try { File.Delete(old); } catch { } }
    }

    /// Ziel einer vorhandenen Verknüpfung, sonst null
    static string LinkTarget(string lnk)
    {
        if (!File.Exists(lnk)) return null;
        string target = "";
        WithShortcut(lnk, (t, sc) => { target = t.InvokeMember("TargetPath", BindingFlags.GetProperty, null, sc, null) as string; });
        return target ?? "";
    }

    static void WithShortcut(string lnk, Action<Type, object> action)
    {
        Type t = Type.GetTypeFromProgID("WScript.Shell");
        object shell = Activator.CreateInstance(t);
        try
        {
            object sc = t.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnk });
            try { action(sc.GetType(), sc); }
            finally { Marshal.FinalReleaseComObject(sc); }
        }
        finally { Marshal.FinalReleaseComObject(shell); }
    }

#if !UNINSTALLER
    public class Options { public string Dir; public bool StartMenu, Desktop, Start; }

    // ------------------------------------------------------------------ Installation
    public static void Install(Options o, Action<string> log)
    {
        string dir = Path.GetFullPath(o.Dir).TrimEnd(new[] { '\\' });
        RequireClosed(dir);
        // „docs“ und „licenses“ entfernt die Deinstallation im Ganzen: In einem Ordner mit fremden Dateien ginge womöglich deren Inhalt mit
        if (Directory.Exists(dir) && Directory.GetFileSystemEntries(dir).Length > 0 && !File.Exists(Path.Combine(dir, MainExe)) && !File.Exists(Path.Combine(dir, "Uninstall.exe")))
            throw new Exception("Der Ordner enthält schon andere Dateien. Bitte einen leeren oder neuen Ordner wählen:\n" + dir);
        Directory.CreateDirectory(dir);
        RemoveLeftovers(dir);
        string uninstall = Path.Combine(dir, "Uninstall.exe");
        log("Entpacke Programmdateien …");
        using (Stream s = Assembly.GetExecutingAssembly().GetManifestResourceStream("payload.zip"))
        using (var zip = new ZipArchive(s, ZipArchiveMode.Read))
        {
            // Das Hauptprogramm zuletzt: Bricht es vorher ab, startet weiter die alte Version (docs\UPDATE.md §3)
            var entries = new List<ZipArchiveEntry>(zip.Entries);
            ZipArchiveEntry main = zip.GetEntry(MainExe);
            entries.Remove(main);
            entries.Add(main);
            foreach (ZipArchiveEntry e in entries)
            {
                if (e == main)
                    using (Stream u = Assembly.GetExecutingAssembly().GetManifestResourceStream("Uninstall.exe")) Put(u, uninstall);
                string target = Path.GetFullPath(Path.Combine(dir, e.FullName));
                if (!target.StartsWith(dir + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)) continue;
                if (e.Name.Length == 0) { Directory.CreateDirectory(target); continue; }
                Directory.CreateDirectory(Path.GetDirectoryName(target));
                using (Stream from = e.Open()) Put(from, target);
            }
        }

        string exe = Path.Combine(dir, MainExe);
        log("Erstelle Verknüpfungen …");
        if (o.StartMenu) CreateLink(LinkFolders[0], exe, dir);
        if (o.Desktop) CreateLink(LinkFolders[1], exe, dir);

        using (var k = Registry.CurrentUser.CreateSubKey(UninstallKey))
        {
            k.SetValue("DisplayName", AppName + Edition);
            k.SetValue("DisplayVersion", Version);
            k.SetValue("Publisher", AppName);
            k.SetValue("DisplayIcon", exe + ",0");
            k.SetValue("InstallLocation", dir);
            k.SetValue("UninstallString", "\"" + uninstall + "\"");
            k.SetValue("QuietUninstallString", "\"" + uninstall + "\" /S");
            k.SetValue("NoModify", 1, RegistryValueKind.DWord);
            k.SetValue("NoRepair", 1, RegistryValueKind.DWord);
            long size = 0;
            foreach (string f in Files) { var i = new FileInfo(Path.Combine(dir, f)); if (i.Exists) size += i.Length; }
            k.SetValue("EstimatedSize", (int)(size / 1024), RegistryValueKind.DWord);
        }
        log("Installation abgeschlossen.");
        if (o.Start) Process.Start(new ProcessStartInfo(exe) { UseShellExecute = true, WorkingDirectory = dir });
    }

    const int ReplaceExisting = 1, WriteThrough = 8;
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool MoveFileEx(string from, string to, int flags);

    /// Datei ersetzen: daneben schreiben, auf den Datenträger bringen, dann in einem Schritt umbenennen. Unter dem Namen liegt so immer eine
    /// vollständige Datei, auch wenn mittendrin der Strom ausfällt.
    static void Put(Stream from, string target)
    {
        string part = target + ".neu";
        using (var f = File.Create(part)) { from.CopyTo(f); f.Flush(true); }
        // Virenscanner halten ein eben beendetes Programm manchmal noch kurz fest
        for (int i = 0; i < 10; i++)
        {
            if (MoveFileEx(part, target, ReplaceExisting | WriteThrough)) return;
            Thread.Sleep(100);
        }
        RemoveFile(target);
        File.Move(part, target);
    }

    static void CreateLink(Environment.SpecialFolder folder, string exe, string dir)
    {
        foreach (string name in LinkNames)
        {
            string lnk = Path.Combine(Environment.GetFolderPath(folder), name);
            string old = LinkTarget(lnk);
            if (old != null && !string.Equals(old, exe, StringComparison.OrdinalIgnoreCase) && File.Exists(old)) continue;
            WithShortcut(lnk, (t, sc) =>
            {
                t.InvokeMember("TargetPath", BindingFlags.SetProperty, null, sc, new object[] { exe });
                t.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, sc, new object[] { dir });
                t.InvokeMember("Description", BindingFlags.SetProperty, null, sc, new object[] { Kinds });
                t.InvokeMember("IconLocation", BindingFlags.SetProperty, null, sc, new object[] { exe + ",0" });
                t.InvokeMember("Save", BindingFlags.InvokeMethod, null, sc, null);
            });
            return;
        }
    }
#endif

#if UNINSTALLER
    // ------------------------------------------------------------------ Deinstallation
    static int RunUninstall(string[] args, bool silent)
    {
        string self = Assembly.GetExecutingAssembly().Location;
        string dir = null;
        foreach (string a in args) if (a.StartsWith("/DIR=", StringComparison.OrdinalIgnoreCase)) dir = a.Substring(5).Trim(new[] { '"' });

        if (dir == null)
        {
            // Aufruf aus dem Programmordner: Rückfrage, dann Kopie in %TEMP% starten (die eigene Datei ist sonst gesperrt)
            dir = Path.GetDirectoryName(self);
            if (!silent && MessageBox.Show("Remote Manager Integriert wirklich deinstallieren?\n\nDein Tresor mit allen Verbindungen und Zugangsdaten bleibt erhalten:\n" + VaultDir,
                AppName, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return 1;
            while (IsRunning(dir))
            {
                if (silent) return 2;
                if (MessageBox.Show("Remote Manager Integriert läuft noch. Bitte zuerst beenden.", AppName, MessageBoxButtons.RetryCancel, MessageBoxIcon.Warning) != DialogResult.Retry) return 1;
            }
            string tmp = Path.Combine(Path.GetTempPath(), "RemoteManagerIntegriert-Uninstall-" + Guid.NewGuid().ToString("N").Substring(0, 8) + ".exe");
            File.Copy(self, tmp, true);
            Process.Start(new ProcessStartInfo(tmp, "/DIR=\"" + dir + "\"" + (silent ? " /S" : "")) { UseShellExecute = false });
            return 0; // beendet sich sofort, damit die Kopie diese Datei löschen kann
        }

        Thread.Sleep(500);
        var errors = new List<string>();
        string exe = Path.Combine(dir, MainExe);
        foreach (var folder in LinkFolders)
            foreach (string name in LinkNames)
                Try(errors, () =>
                {
                    string lnk = Path.Combine(Environment.GetFolderPath(folder), name);
                    if (string.Equals(LinkTarget(lnk), exe, StringComparison.OrdinalIgnoreCase)) File.Delete(lnk);
                });
        Try(errors, () => Registry.CurrentUser.DeleteSubKeyTree(UninstallKey, false));
        foreach (string f in Files)
            Try(errors, () =>
            {
                string p = Path.Combine(dir, f);
                for (int i = 0; File.Exists(p); i++)
                {
                    try { File.Delete(p); }
                    catch (Exception) { if (i >= 20) throw; Thread.Sleep(250); }
                }
            });
        foreach (string sub in Folders)
            Try(errors, () =>
            {
                var d = new DirectoryInfo(Path.Combine(dir, sub));
                // eine Verknüpfung nur selbst entfernen, nicht das, was dahinter liegt
                if (d.Exists) d.Delete((d.Attributes & FileAttributes.ReparsePoint) == 0);
            });
        RemoveLeftovers(dir);
        Try(errors, () => { if (Directory.Exists(dir) && Directory.GetFileSystemEntries(dir).Length == 0) Directory.Delete(dir); });

        // temporäre Kopie nach dem Ende löschen
        Process.Start(new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "cmd.exe"), "/c \"\"" + Path.Combine(Environment.SystemDirectory, "ping.exe") + "\" 127.0.0.1 -n 3 >nul & del \"" + self + "\"\"") { CreateNoWindow = true, UseShellExecute = false });
        if (!silent)
        {
            if (errors.Count == 0) MessageBox.Show("Remote Manager Integriert wurde deinstalliert.\n\nErhalten bleiben der Tresor und die auf diesem PC gemerkten Einstellungen (dazu gehört das automatische Entsperren):\n" + VaultDir + "\n" + LocalDir + "\n\nWird der PC weitergegeben, bitte auch diese Ordner und die Einträge des Programms in der Anmeldeinformationsverwaltung löschen.", AppName, MessageBoxButtons.OK, MessageBoxIcon.Information);
            else MessageBox.Show("Nicht alles konnte entfernt werden:\n\n" + string.Join("\n", errors.ToArray()), AppName, MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
        return errors.Count == 0 ? 0 : 2;
    }

    static void Try(List<string> errors, Action a)
    {
        try { a(); } catch (Exception e) { errors.Add(e.Message); }
    }
#endif
}

#if !UNINSTALLER
// ------------------------------------------------------------------ Installationsfenster
class SetupForm : Form
{
    readonly Setup.Options opts;
    readonly TextBox dirBox = new TextBox();
    readonly CheckBox desktop = new CheckBox(), start = new CheckBox();
    readonly Button installBtn = new Button(), cancelBtn = new Button(), browseBtn = new Button();
    readonly Label status = new Label();
    bool busy;

    public SetupForm(Setup.Options o)
    {
        opts = o;
        SuspendLayout();
        Text = "Remote Manager Integriert " + Setup.Version + Setup.Edition + " installieren";
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        AutoScaleDimensions = new SizeF(96f, 96f);
        AutoScaleMode = AutoScaleMode.Dpi;
        Font = new Font("Segoe UI", 9.75f);
        ClientSize = new Size(560, 310);
        BackColor = Color.White;
        try { Icon = Icon.ExtractAssociatedIcon(Assembly.GetExecutingAssembly().Location); } catch { }

        var title = new Label { Text = "Remote Manager Integriert", Font = new Font("Segoe UI Semibold", 18f), AutoSize = true, Location = new Point(16, 12) };
        var sub = new Label { Text = Setup.Kinds + " – Version " + Setup.Version, ForeColor = Color.DimGray, AutoSize = true, Location = new Point(20, 52) };
        var lbl = new Label { Text = "Installationsordner (keine Administratorrechte nötig):", AutoSize = true, Location = new Point(20, 92) };
        dirBox.SetBounds(20, 116, 420, 26); dirBox.Text = o.Dir;
        browseBtn.Text = "Ändern …"; browseBtn.SetBounds(450, 115, 90, 28);
        browseBtn.Click += (s, e) =>
        {
            using (var d = new FolderBrowserDialog { Description = "Ordner für Remote Manager Integriert wählen", SelectedPath = dirBox.Text })
                if (d.ShowDialog(this) == DialogResult.OK) dirBox.Text = Path.Combine(d.SelectedPath, "RemoteManagerIntegriert");
        };
        desktop.Text = "Verknüpfung auf dem Desktop"; desktop.Checked = o.Desktop; desktop.SetBounds(20, 158, 500, 24);
        start.Text = "Nach der Installation starten"; start.Checked = o.Start; start.SetBounds(20, 184, 500, 24);
        status.SetBounds(20, 222, 520, 22); status.ForeColor = Color.DimGray;
        status.Text = "Ein vorhandener Tresor bleibt unverändert, auch beim Wechsel mit oder ohne RustDesk.";
        installBtn.Text = "Installieren"; installBtn.SetBounds(330, 260, 110, 32);
        cancelBtn.Text = "Abbrechen"; cancelBtn.SetBounds(450, 260, 90, 32);
        cancelBtn.Click += (s, e) => Close();
        installBtn.Click += (s, e) => DoInstall();
        FormClosing += (s, e) => { if (busy) e.Cancel = true; };
        AcceptButton = installBtn; CancelButton = cancelBtn;
        Controls.AddRange(new Control[] { title, sub, lbl, dirBox, browseBtn, desktop, start, status, installBtn, cancelBtn });
        ResumeLayout(false);
        PerformLayout();
    }

    void SetBusy(bool on)
    {
        busy = on;
        foreach (Control c in Controls) if (!(c is Label)) c.Enabled = !on;
    }

    void DoInstall()
    {
        opts.Dir = dirBox.Text.Trim(new[] { ' ', '"' });
        opts.Desktop = desktop.Checked; opts.Start = start.Checked;
        if (opts.Dir.Length < 4 || !Path.IsPathRooted(opts.Dir)) { MessageBox.Show(this, "Bitte einen vollständigen Ordnerpfad angeben.", Text); return; }
        string profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) + "\\", full;
        try { full = Path.GetFullPath(opts.Dir); }
        catch (Exception ex) { MessageBox.Show(this, ex.Message, Text); return; }
        if (!full.StartsWith(profile, StringComparison.OrdinalIgnoreCase)
            && MessageBox.Show(this, "Der Ordner liegt außerhalb deines Benutzerprofils. Dort können je nach Einstellung auch andere Benutzer dieses PCs Dateien ändern und so das Programm austauschen, dem du Kennwörter anvertraust.\n\nTrotzdem hier installieren?", Text, MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
        SetBusy(true);
        var t = new Thread(() =>
        {
            string error = null;
            try { Setup.Install(opts, msg => BeginInvoke(new Action(() => status.Text = msg))); }
            catch (Exception ex) { error = ex.Message; }
            BeginInvoke(new Action(() =>
            {
                SetBusy(false);
                if (error == null)
                {
                    MessageBox.Show(this, "Remote Manager Integriert wurde installiert.\n\nDu findest ihn im Startmenü" + (opts.Desktop ? " und auf dem Desktop" : "") + ".\nDeinstallieren: Windows-Einstellungen → Apps.", Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
                    Close();
                    return;
                }
                status.Text = "Nicht installiert.";
                MessageBox.Show(this, "Installation fehlgeschlagen:\n\n" + error, Text, MessageBoxButtons.OK, MessageBoxIcon.Error);
            }));
        });
        t.SetApartmentState(ApartmentState.STA); // WScript.Shell für die Verknüpfungen
        t.IsBackground = true;
        t.Start();
    }
}
#endif
