// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

using System.Diagnostics;

namespace OimDemo;

internal static class Program
{
    [STAThread]
    private static void Main()
    {
        ApplicationConfiguration.Initialize();
        Application.Run(new MainForm());
    }
}

internal sealed class MainForm : Form
{
    private readonly FlowLayoutPanel _topBar = new() { Dock = DockStyle.Top, Height = 46, Padding = new Padding(10, 8, 10, 4), BackColor = Color.FromArgb(28, 31, 37) };
    private readonly FlowLayoutPanel _langBar = new() { Dock = DockStyle.Top, Height = 44, Padding = new Padding(10, 6, 10, 6), BackColor = Color.FromArgb(24, 26, 31) };
    private readonly PictureBox _picture = new() { Dock = DockStyle.Fill, SizeMode = PictureBoxSizeMode.Zoom, BackColor = Color.FromArgb(16, 18, 22) };
    private readonly Label _status = new() { Dock = DockStyle.Bottom, Height = 28, TextAlign = ContentAlignment.MiddleLeft, Padding = new Padding(10, 0, 10, 0), BackColor = Color.FromArgb(28, 31, 37), ForeColor = Color.FromArgb(180, 186, 198) };

    private OimDocument? _doc;
    private string _currentPath = "";

    public MainForm()
    {
        Text = "OIM Native C# Demo (oim.dll — Zero WebView)";
        Width = 760;
        Height = 820;
        StartPosition = FormStartPosition.CenterScreen;
        BackColor = Color.FromArgb(20, 22, 26);

        Controls.Add(_picture);
        Controls.Add(_langBar);
        Controls.Add(_topBar);
        Controls.Add(_status);

        var fixturesDir = FindFixturesDir();
        AddTopButton("mark_card.oim.png", accent: true, () => LoadFile(Path.Combine(fixturesDir, "mark_card.oim.png")));
        AddTopButton("la-luz.oim.png (10 langs)", accent: false, () => LoadFile(Path.Combine(fixturesDir, "la-luz.oim.png")));
        AddTopButton("Open .oim.png...", accent: false, OpenDialog);

        Shown += (_, _) =>
        {
            var defaultFile = Path.Combine(fixturesDir, "mark_card.oim.png");
            if (File.Exists(defaultFile)) LoadFile(defaultFile);
            else _status.Text = "Click 'Open .oim.png...' to load a signed OIM file.";
        };
    }

    private void AddTopButton(string label, bool accent, Action onClick)
    {
        var btn = MakeButton(label, accent);
        btn.Click += (_, _) => onClick();
        _topBar.Controls.Add(btn);
    }

    private static Button MakeButton(string label, bool accent)
    {
        var btn = new Button
        {
            Text = label,
            AutoSize = true,
            Height = 28,
            FlatStyle = FlatStyle.Flat,
            Padding = new Padding(8, 0, 8, 0),
            Margin = new Padding(0, 0, 6, 0),
            Font = new Font("Segoe UI", 9, FontStyle.Bold),
            ForeColor = Color.White,
            BackColor = accent ? Color.FromArgb(217, 119, 6) : Color.FromArgb(42, 46, 56),
        };
        btn.FlatAppearance.BorderColor = accent ? Color.FromArgb(245, 158, 11) : Color.FromArgb(66, 72, 86);
        return btn;
    }

    private void OpenDialog()
    {
        using var dlg = new OpenFileDialog { Filter = "OIM Images (*.oim.png;*.oim)|*.oim.png;*.oim|All files (*.*)|*.*" };
        if (dlg.ShowDialog(this) == DialogResult.OK) LoadFile(dlg.FileName);
    }

    private void LoadFile(string path)
    {
        if (!File.Exists(path))
        {
            _status.Text = $"File not found: {path}";
            return;
        }
        try
        {
            _doc?.Dispose();
            _doc = OimDocument.Open(File.ReadAllBytes(path));
            _currentPath = path;

            _langBar.Controls.Clear();
            foreach (var lang in _doc.Languages)
            {
                var code = lang;
                var btn = MakeButton(code.ToUpperInvariant(), accent: false);
                btn.Click += (_, _) => RenderLanguage(code);
                _langBar.Controls.Add(btn);
            }
            RenderLanguage(_doc.Languages.FirstOrDefault() ?? "en");
        }
        catch (Exception ex)
        {
            _status.Text = ex.Message;
        }
    }

    private void RenderLanguage(string lang)
    {
        if (_doc is null) return;
        var sw = Stopwatch.StartNew();
        var pngBytes = _doc.RenderPng(lang);
        sw.Stop();

        using var ms = new MemoryStream(pngBytes);
        var next = Image.FromStream(ms);
        var prev = _picture.Image;
        _picture.Image = next;
        prev?.Dispose();

        _status.Text = $"oim.dll | {Path.GetFileName(_currentPath)} | {_doc.Width}x{_doc.Height} | lang={lang} | {sw.ElapsedMilliseconds} ms (0 WebView)";
    }

    private static string FindFixturesDir()
    {
        var dir = new DirectoryInfo(AppContext.BaseDirectory);
        for (int i = 0; i < 6 && dir is not null; i++, dir = dir.Parent)
        {
            var candidate = Path.Combine(dir.FullName, "tests", "fixtures");
            if (Directory.Exists(candidate)) return candidate;
        }
        return AppContext.BaseDirectory;
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) _doc?.Dispose();
        base.Dispose(disposing);
    }
}
