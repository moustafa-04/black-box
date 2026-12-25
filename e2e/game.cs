// Stands in for the game on the test machine: a window without a border over the whole screen, the
// keyboard read the way games read it, and about 60 small packets a second in each direction.
//   Overwatch.exe [greedy] [server=address:port]
// Windows builds it with the compiler that every PC has, which knows C# 5 and nothing newer.
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Forms;

class Game : Form {
  [StructLayout(LayoutKind.Sequential)]
  struct Device {
    public ushort Page, Usage;
    public uint Flags;
    public IntPtr Window;
  }

  [DllImport("user32.dll", SetLastError = true)]
  static extern bool RegisterRawInputDevices(Device[] devices, uint count, uint size);
  [DllImport("winmm.dll")]
  static extern uint timeBeginPeriod(uint milliseconds);

  readonly bool greedy;

  Game(bool greedy) {
    this.greedy = greedy;
    Text = "Stand-in for the game";
    FormBorderStyle = FormBorderStyle.None;
    WindowState = FormWindowState.Maximized;
    DoubleBuffered = true;
  }

  protected override void OnHandleCreated(EventArgs e) {
    base.OnHandleCreated(e);
    // With this flag Windows reports nobody's hotkeys as long as this window is in front.
    var keyboard = new Device { Page = 1, Usage = 6, Flags = greedy ? 0x200u : 0u, Window = Handle };
    if (!RegisterRawInputDevices(new[] { keyboard }, 1, (uint)Marshal.SizeOf(typeof(Device)))) {
      throw new System.ComponentModel.Win32Exception();
    }
  }

  /// Something bright and something dark, to see whether the small window can be read over both.
  protected override void OnPaint(PaintEventArgs e) {
    int width = ClientSize.Width, height = ClientSize.Height, ground = height * 2 / 5;
    var sky = new Rectangle(0, 0, width, ground);
    using (var light = new LinearGradientBrush(sky, Color.SteelBlue, Color.MistyRose, 90f))
      e.Graphics.FillRectangle(light, sky);
    e.Graphics.FillRectangle(Brushes.DarkOliveGreen, 0, ground, width, height - ground);
    for (var i = 0; i < 9; i++) {
      var x = width * i / 8 - 60;
      e.Graphics.FillRectangle(i % 2 == 0 ? Brushes.WhiteSmoke : Brushes.Black, x, ground - 90, 120, 300);
    }
  }

  static void Play(IPEndPoint server) {
    timeBeginPeriod(1);
    var socket = new UdpClient(0);
    var hears = new Thread(() => {
      var from = new IPEndPoint(IPAddress.Any, 0);
      while (true) {
        try { socket.Receive(ref from); } catch (SocketException) { }
      }
    });
    hears.IsBackground = true;
    hears.Start();
    var packet = new byte[90];
    while (true) {
      socket.Send(packet, packet.Length, server);
      Thread.Sleep(16);
    }
  }

  [STAThread]
  static void Main(string[] args) {
    foreach (var arg in args) {
      if (!arg.StartsWith("server=")) continue;
      var parts = arg.Substring(7).Split(':');
      var server = new IPEndPoint(IPAddress.Parse(parts[0]), int.Parse(parts[1]));
      var plays = new Thread(() => Play(server));
      plays.IsBackground = true;
      plays.Start();
    }
    Application.Run(new Game(Array.IndexOf(args, "greedy") >= 0));
  }
}
