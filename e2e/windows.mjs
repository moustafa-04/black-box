// The few things about Windows that Node cannot do by itself.
import { execFileSync } from 'node:child_process';
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// Inherited from PowerShell 7, this would keep the older one from finding its own modules.
const { PSModulePath: _, ...env } = process.env;

export function powershell(script, output = 'pipe') {
  const quiet = '$ProgressPreference = "SilentlyContinue"; $ErrorActionPreference = "Stop";';
  const utf8 = '[Console]::OutputEncoding = [Text.Encoding]::UTF8;';
  // The app belongs to another user, whose programs even an administrator cannot open like this.
  const debug = '[Diagnostics.Process]::EnterDebugMode();';
  const args = ['-NoProfile', '-NonInteractive', '-Command', quiet + utf8 + debug + script];
  const options = { encoding: 'utf8', env, timeout: 90_000, stdio: ['ignore', output, output] };
  return execFileSync('powershell.exe', args, options)?.trim();
}

const NATIVE = `
  Add-Type -Namespace Native -Name Api -MemberDefinition @'
    [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);
    [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr process);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(IntPtr kind, string title);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr window, uint message, IntPtr a, IntPtr b);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")]
    public static extern void mouse_event(uint what, int x, int y, int data, IntPtr extra);
    [DllImport("user32.dll")]
    public static extern void keybd_event(byte key, byte scan, uint what, IntPtr extra);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string kind, string title);
    // There can be hidden ones of the same kind.
    public static IntPtr FindVisible(string kind) {
      var window = IntPtr.Zero;
      do window = FindWindowEx(IntPtr.Zero, window, kind, null);
      while (window != IntPtr.Zero && !IsWindowVisible(window));
      return window;
    }

    public struct Area {
      public int X, Y, Right, Bottom;
      public int Width { get { return Right - X; } }
      public int Height { get { return Bottom - Y; } }
    }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Area area);
    public static Area PlaceOf(IntPtr window) {
      Area area;
      GetWindowRect(window, out area);
      return area;
    }
    [DllImport("user32.dll")]
    static extern IntPtr SendMessage(IntPtr window, uint message, IntPtr a, IntPtr b);
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetMenuString(
      IntPtr menu, uint entry, System.Text.StringBuilder text, int size, uint how);
    [DllImport("user32.dll")]
    static extern bool GetMenuItemRect(IntPtr window, IntPtr menu, uint entry, out Area area);
    static IntPtr MenuIn(IntPtr window) {
      return SendMessage(window, 0x1E1, IntPtr.Zero, IntPtr.Zero);
    }
    public static string[] Entries(IntPtr window) {
      var menu = MenuIn(window);
      var entries = new string[GetMenuItemCount(menu)];
      for (uint i = 0; i < entries.Length; i++) {
        var text = new System.Text.StringBuilder(200);
        GetMenuString(menu, i, text, text.Capacity, 0x400);
        entries[i] = text.ToString();
      }
      return entries;
    }
    public static Area PlaceOf(IntPtr window, uint entry) {
      Area area;
      GetMenuItemRect(window, MenuIn(window), entry, out area);
      return area;
    }

    // The times that Windows tells count whole ticks of its clock, and most work here is far shorter.
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint access, bool inherit, uint id);
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentThread();
    [DllImport("kernel32.dll")]
    static extern bool QueryProcessCycleTime(IntPtr process, out ulong cycles);
    [DllImport("kernel32.dll")]
    static extern bool QueryThreadCycleTime(IntPtr thread, out ulong cycles);
    [DllImport("kernel32.dll")]
    static extern int GetThreadDescription(IntPtr thread, out IntPtr text);
    public static ulong CyclesOfProcess(uint id) {
      ulong cycles;
      var process = OpenProcess(0x1000, false, id);
      QueryProcessCycleTime(process, out cycles);
      CloseHandle(process);
      return cycles;
    }
    public static ulong CyclesOfThread(uint id) {
      ulong cycles;
      var thread = OpenThread(0x800, false, id);
      QueryThreadCycleTime(thread, out cycles);
      CloseHandle(thread);
      return cycles;
    }
    public static string NameOfThread(uint id) {
      IntPtr text;
      var thread = OpenThread(0x800, false, id);
      GetThreadDescription(thread, out text);
      CloseHandle(thread);
      return Marshal.PtrToStringUni(text);
    }
    public static double CyclesPerSecond() {
      ulong before, after;
      var clock = System.Diagnostics.Stopwatch.StartNew();
      QueryThreadCycleTime(GetCurrentThread(), out before);
      while (clock.ElapsedMilliseconds < 200) { }
      QueryThreadCycleTime(GetCurrentThread(), out after);
      return (after - before) / clock.Elapsed.TotalSeconds;
    }
'@;`;
const PHOTO = (file) => `
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save('${file}')`;
/** The app has invisible helper windows too, so only the title tells which one is meant. */
const find = (title) => `[Native.Api]::FindWindow([IntPtr]::Zero, '${title}')`;

const USER = 'tester';
const PASSWORD = 'Only-On-A-Throwaway-Machine-1';
let profile;

/**
 * The scripts of this machine run as administrator. The app must not need that, so it gets an
 * ordinary user of its own. Returns the user's folder.
 */
export function createUser() {
  profile = powershell(`
    $password = ConvertTo-SecureString '${PASSWORD}' -AsPlainText -Force
    New-LocalUser -Name ${USER} -Password $password | Out-Null
    Add-LocalGroupMember -SID S-1-5-32-545 -Member ${USER}
    Set-Service seclogon -StartupType Manual
    Start-Service seclogon
    ${asUser('cmd.exe', ['/c', 'exit'], true)}
    (Get-CimInstance Win32_UserProfile | Where-Object LocalPath -like '*\\${USER}*').LocalPath`);
  return profile;
}

const asUser = (program, args, wait) => `
    $credential = New-Object Management.Automation.PSCredential '${USER}',
      (ConvertTo-SecureString '${PASSWORD}' -AsPlainText -Force)
    $process = Start-Process -PassThru -Credential $credential -LoadUserProfile \`
      -WorkingDirectory $env:PUBLIC -FilePath '${program}' \`
      ${args.length ? `-ArgumentList ${args.map((a) => `'${a}'`).join(', ')}` : ''}
    ${wait ? '$process.WaitForExit(60000) | Out-Null' : ''}`;

export const run = (program, args = []) => powershell(asUser(program, args, true));

/**
 * Makes the ordinary user one who can act as an administrator when Windows asks for that, like most
 * people on their own PC. On this machine Windows does not wait for an answer then. Only programs
 * that are started from now on know about it. Returns how much such a program may do without asking.
 */
export function letBecomeAdministrator() {
  const answer = join(process.env.PUBLIC, 'rights.txt');
  powershell(`Add-LocalGroupMember -SID S-1-5-32-544 -Member ${USER}`);
  run('cmd.exe', ['/c', `whoami /groups /fo csv > ${answer}`]);
  return readFileSync(answer, 'utf8').match(/Mandatory Label\\(\w+)/)?.[1];
}

/** Closes the question of Windows whether a program may act as an administrator, like a no. */
export const refuse = () =>
  powershell(`
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not ($question = Get-Process consent -ErrorAction SilentlyContinue)) {
      if ($clock.Elapsed.TotalSeconds -gt 20) { throw 'Windows asks nothing' }
      Start-Sleep -Milliseconds 100
    }
    Start-Sleep 2
    $question | Stop-Process -Force`);

/** What still waits for somebody at the machine. */
export const questions = () =>
  powershell(`${EYES}
    @((Look '#32770').Current.Name) + @(Get-Process consent -ErrorAction SilentlyContinue) -join '; '`);

/** How the service with this name is doing, or nothing if there is none. */
export const service = (name) =>
  powershell(`(Get-Service ${name} -ErrorAction SilentlyContinue).Status`);

/**
 * The desktop of these machines runs as administrator, and Windows lets no ordinary program talk to
 * such a one, not even to show an icon. So the ordinary user gets a desktop too, a new one each time.
 */
export function startDesktop() {
  // The desktop inherits the output, and reading a pipe would last until it ends.
  powershell(
    `$logon = 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon'
    Set-ItemProperty $logon AutoRestartShell 0
    Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 2
    ${asUser('C:\\Windows\\explorer.exe', [], false)}`,
    'ignore',
  );
  return powershell(`${EYES}
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Named 'Shell_TrayWnd' '^Clock')) {
      if ($clock.Elapsed.TotalSeconds -gt 80) { throw 'there is no taskbar' }
      Start-Sleep -Milliseconds 500
    }
    'the taskbar is there after {0:n0} s' -f $clock.Elapsed.TotalSeconds`);
}

/** What Windows noted about the end of the desktop, or nothing while its taskbar is there. */
export const endOfDesktop = () =>
  powershell(`${NATIVE}
    if ([Native.Api]::FindVisible('Shell_TrayWnd') -eq [IntPtr]::Zero) {
      "explorer is running: $([bool](Get-Process explorer -ErrorAction SilentlyContinue))"
      $since = @{ LogName = 'Application'; Id = 1000, 1001, 1002; StartTime = (Get-Date).AddMinutes(-20) }
      Get-WinEvent -FilterHashtable $since -ErrorAction SilentlyContinue |
        Where-Object Message -match 'explorer\\.exe' | Select-Object -First 3 |
        ForEach-Object { "$($_.TimeCreated.ToString('HH:mm:ss')) $($_.Message -replace '\\s+', ' ')" }
    }`);

/** The command with which Windows starts this program for the ordinary user, if it does. */
export function startsWithWindows(name) {
  const answer = join(profile, 'answer.txt');
  rmSync(answer, { force: true });
  const script = `
    $all = Get-ItemProperty HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run -ErrorAction SilentlyContinue
    Set-Content -Encoding UTF8 -Path '${answer}' -Value $all.'${name}'`;
  const code = Buffer.from(script, 'utf16le').toString('base64');
  run('powershell.exe', ['-NoProfile', '-EncodedCommand', code]);
  return readFileSync(answer, 'utf8').replace('\uFEFF', '').trim();
}

/** Goes on as soon as the window is there, and leaves the milliseconds until then in `$clock`. */
const untilVisible = (title) => `
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not [Native.Api]::IsWindowVisible(${find(title)})) {
      if ($clock.Elapsed.TotalSeconds -gt 20) { throw 'there is no window' }
      Start-Sleep -Milliseconds 10
    }`;

/** Returns after how many milliseconds the window was there. */
export function start(program, title) {
  const answer = join(tmpdir(), 'opened.txt');
  const script = `${NATIVE} ${asUser(program, [], false)} ${untilVisible(title)}
    Set-Content -Path '${answer}' -Value $clock.ElapsedMilliseconds`;
  // The program inherits the output, and reading a pipe would last until the program ends.
  powershell(script, 'ignore');
  return Number(readFileSync(answer, 'utf8'));
}

/** Starts it the way Windows does at logon, without waiting for a window. */
export const startInBackground = (program, args) =>
  powershell(asUser(program, args, false), 'ignore');

export const versionOf = (program) =>
  powershell(`(Get-Item '${program}').VersionInfo.ProductVersion`);

export const owner = (name) =>
  powershell(`(Get-Process ${name} -IncludeUserName)[0].UserName`).split('\\').pop();

/** Lets a script look at the page: every web view of the ordinary user listens on this port. */
export const openWebViews = (port) =>
  powershell(`[Environment]::SetEnvironmentVariable(
    'WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS', '--remote-debugging-port=${port}', 'Machine')`);

/** Everything that may explain why the app did not start. */
export const processes = () =>
  powershell(`
    Get-CimInstance Win32_Process |
      Where-Object { $_.Name -match 'lagsight|webview' -and $_.CommandLine -notmatch '--type=' } |
      ForEach-Object { "$($_.ProcessId) $($_.Name): $($_.CommandLine -replace ' --', "\`n  --")" }
    Get-NetTCPConnection -State Listen | Where-Object LocalPort -gt 1024 |
      ForEach-Object { "port $($_.LocalPort) by $((Get-Process -Id $_.OwningProcess).Name)" }
    Get-WinEvent -ErrorAction SilentlyContinue -MaxEvents 5 -FilterHashtable @{
      LogName = 'Application'; Level = 1, 2; StartTime = (Get-Date).AddMinutes(-5)
    } | ForEach-Object Message`);

export const freeze = (name, seconds) =>
  powershell(`${NATIVE}
    $handle = (Get-Process ${name})[0].Handle
    [Native.Api]::NtSuspendProcess($handle) | Out-Null
    Start-Sleep ${seconds}
    [Native.Api]::NtResumeProcess($handle) | Out-Null`);

/** Starts a script and does not wait for its end. */
function meanwhile(script) {
  const code = Buffer.from(script, 'utf16le').toString('base64');
  powershell(
    `Start-Process -WindowStyle Hidden powershell.exe -ArgumentList '-NoProfile',
      '-EncodedCommand', '${code}'`,
    'ignore',
  );
}

/** The same without waiting for the end, like a program that is far too busy. */
export const keepBusy = (name, seconds) =>
  meanwhile(`${NATIVE}
    $handle = (Get-Process ${name})[0].Handle
    [Native.Api]::NtSuspendProcess($handle)
    Start-Sleep ${seconds}
    [Native.Api]::NtResumeProcess($handle)`);

const show = (title, command) =>
  powershell(`${NATIVE} [Native.Api]::ShowWindow(${find(title)}, ${command}) | Out-Null`);
export const minimize = (title) => show(title, 6);
export const restore = (title) => show(title, 9);
export const isMinimized = (title) =>
  powershell(`${NATIVE} [Native.Api]::IsIconic(${find(title)})`) === 'True';
export const isVisible = (title) =>
  powershell(`${NATIVE} [Native.Api]::IsWindowVisible(${find(title)})`) === 'True';

/** Builds the program that stands in for the game. */
export const buildGame = (program) =>
  powershell(`Add-Type -Path '${join(import.meta.dirname, 'game.cs')}' -OutputAssembly '${program}' \`
    -OutputType WindowsApplication -ReferencedAssemblies System, System.Windows.Forms, System.Drawing`);

/** Starts it and clicks into it, which brings it to the front. */
export function startGame(program, args = []) {
  const script = `${NATIVE} ${asUser(program, args, false)} ${untilVisible('Stand-in for the game')}
    Start-Sleep -Milliseconds 500
    [Native.Api]::SetCursorPos(700, 900) | Out-Null
    2, 4 | ForEach-Object { [Native.Api]::mouse_event($_, 0, 0, 0, [IntPtr]::Zero) }`;
  powershell(script, 'ignore');
}

/** Where the small window over the game is, or nothing while it is hidden. */
export function overlay() {
  const place = powershell(`${NATIVE}
    $window = [Native.Api]::FindVisible('LagsightOverlay')
    if ($window -ne [IntPtr]::Zero) {
      $area = [Native.Api]::PlaceOf($window)
      "$($area.X) $($area.Y) $($area.Width) $($area.Height)"
    }`);
  if (!place) return null;
  const [x, y, width, height] = place.split(' ').map(Number);
  return { x, y, width, height };
}

/** Holds a key down as long as a person does. */
export const press = (key) =>
  powershell(`${NATIVE}
    0, 2 | ForEach-Object {
      [Native.Api]::keybd_event(${key}, 0, $_, [IntPtr]::Zero)
      Start-Sleep -Milliseconds 70
    }`);

/** Drags whatever lies at the first place to the second one, and takes a picture before letting go. */
export const drag = (from, to, picture) =>
  powershell(`${NATIVE}
    [Native.Api]::SetCursorPos(${from.x}, ${from.y}) | Out-Null
    Start-Sleep -Milliseconds 200
    [Native.Api]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
    1..20 | ForEach-Object {
      Start-Sleep -Milliseconds 20
      $x = ${from.x} + (${to.x} - ${from.x}) * $_ / 20
      $y = ${from.y} + (${to.y} - ${from.y}) * $_ / 20
      [Native.Api]::SetCursorPos($x, $y) | Out-Null
    }
    Start-Sleep -Milliseconds 200
    ${PHOTO(picture)}
    [Native.Api]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)`);

/** Asks the window to close, like the button in its corner. */
export const close = (title) =>
  powershell(`${NATIVE}
    [Native.Api]::PostMessage(${find(title)}, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`);

/** How many programs with this name belong to the ordinary user. */
export const count = (name) =>
  Number(
    powershell(`@(Get-Process ${name} -IncludeUserName -ErrorAction SilentlyContinue |
      Where-Object UserName -like '*\\${USER}').Count`),
  );

/** Finds things on the screen by their names, like a screen reader, and clicks them. */
const EYES = `${NATIVE}
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  function Look($kinds) {
    foreach ($kind in $kinds) {
      $window = [Native.Api]::FindVisible($kind)
      if ($window -eq [IntPtr]::Zero) { continue }
      [Windows.Automation.AutomationElement]::FromHandle($window).FindAll('Descendants',
        [Windows.Automation.Condition]::TrueCondition) | Where-Object { -not $_.Current.IsOffscreen }
    }
  }
  function Named($kinds, $pattern) {
    Look $kinds | Where-Object { $_.Current.Name -match $pattern } | Select-Object -First 1
  }
  function Click($area, $down, $up) {
    [Native.Api]::SetCursorPos($area.X + $area.Width / 2, $area.Y + $area.Height / 2) | Out-Null
    Start-Sleep -Milliseconds 150
    $down, $up | ForEach-Object { [Native.Api]::mouse_event($_, 0, 0, 0, [IntPtr]::Zero) }
  }
  function LeftClick($thing) { Click $thing.Current.BoundingRectangle 2 4 }
  function RightClick($thing) { Click $thing.Current.BoundingRectangle 8 16 }`;

/** Waits for a button in a question or an installer of Windows, and clicks it. */
export const answer = (button, picture) =>
  powershell(`${EYES}
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not ($found = Named '#32770' '${button}')) {
      if ($clock.Elapsed.TotalSeconds -gt 20) {
        throw "there is no such button among: $((Look '#32770').Current.Name -join '; ')"
      }
      Start-Sleep -Milliseconds 300
    }
    Start-Sleep -Milliseconds 500
    (Look '#32770').Current.Name -join '; '
    ${picture ? PHOTO(picture) : ''}
    LeftClick $found`);

/** The icon beside the clock, or behind the arrow there, where Windows puts new ones. */
const SEEK_ICON = `${EYES}
  $places = 'Shell_TrayWnd', 'TopLevelWindowForOverflowXamlIsland', 'NotifyIconOverflowWindow'
  $mine = '(Lagsight|محاكاة|Simulation): '
  $icon = Named $places $mine
  if (-not $icon) {
    $arrow = Named 'Shell_TrayWnd' 'hidden icons|chevron'
    if ($arrow) { LeftClick $arrow; Start-Sleep 1; $icon = Named $places $mine }
  }
  $none = if (-not $icon) { "no icon among: $((Look $places).Current.Name -join '; ')" }`;
const ICON = `${SEEK_ICON}
  if ($none) { throw $none }`;

/**
 * What a screen reader says about the icon, or what is there instead of it. It ends with what appears
 * when the mouse rests there.
 */
export const iconSays = () =>
  powershell(`${SEEK_ICON} if ($none) { $none } else { $icon.Current.Name }`);

/** Clicks the icon, and returns after how many milliseconds the window was there. */
export const openWithIcon = (title) =>
  Number(powershell(`${ICON} LeftClick $icon ${untilVisible(title)} $clock.ElapsedMilliseconds`));

/** The menu that is open. */
const MENU = `
  $menu = [Native.Api]::FindVisible('#32768')
  if ($menu -eq [IntPtr]::Zero) { throw 'there is no menu' }
  $entries = [Native.Api]::Entries($menu)`;

/** Opens the menu of the icon, and returns what it offers. */
export const openMenu = () =>
  powershell(`${ICON} RightClick $icon; Start-Sleep 1; ${MENU}
    $entries | Where-Object { $_ }`).split(/\r?\n/);

export const choose = (entry) =>
  powershell(`${EYES} ${MENU}
    $place = [Array]::IndexOf($entries, '${entry}')
    if ($place -lt 0) { throw "the menu offers only $($entries -join '; ')" }
    Click ([Native.Api]::PlaceOf($menu, $place)) 2 4`);

export const kill = (name) => powershell(`Stop-Process -Force -Name ${name}`);

/**
 * Private memory in MB and the share of the whole processor, as in Task Manager, and which threads of
 * the first program were the busiest.
 */
export const usage = (names, seconds) =>
  powershell(`${NATIVE}
    $names = @(${names.map((n) => `'${n}'`).join(', ')})
    function Spent {
      $cycles = @{}
      foreach ($process in Get-Process $names) {
        $cycles["$($process.Name) $($process.Id)"] = [Native.Api]::CyclesOfProcess($process.Id)
      }
      foreach ($thread in (Get-Process $names[0]).Threads) {
        $cycles["thread $($thread.Id)"] = [Native.Api]::CyclesOfThread($thread.Id)
      }
      $cycles
    }
    $everything = [Native.Api]::CyclesPerSecond() * $env:NUMBER_OF_PROCESSORS / 100
    $before = Spent
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep ${seconds}
    $after = Spent
    $everything *= $clock.Elapsed.TotalSeconds
    $shares = $after.Keys | ForEach-Object {
      $kind, $id = $_ -split ' '
      [pscustomobject]@{ Kind = $kind; Id = $id; Share = ($after[$_] - $before[$_]) / $everything }
    }
    $all = Get-CimInstance Win32_PerfRawData_PerfProc_Process
    $parts = foreach ($name in $names) {
      $memory = $all | Where-Object Name -match "^$name(#\\d+)?$" | Measure-Object -Sum WorkingSetPrivate
      $share = $shares | Where-Object Kind -eq $name | Measure-Object -Sum Share
      '{0}: {1:n1} MB, {2:n2}% CPU' -f $name, ($memory.Sum / 1MB), $share.Sum
    }
    $threads = $shares | Where-Object Kind -eq 'thread' | Sort-Object -Descending Share |
      Select-Object -First 5 | ForEach-Object {
        $name = [Native.Api]::NameOfThread($_.Id)
        '{0} {1:n3}%' -f $(if ($name) { $name } else { 'nameless' }), $_.Share
      }
    ($parts -join '; ') + ' (' + ($threads -join ', ') + ')'`);

/** Leaves the mouse on the icon, as after a click. */
export const pointAtIcon = () =>
  powershell(`${ICON}
    $area = $icon.Current.BoundingRectangle
    1..3 | ForEach-Object {
      [Native.Api]::SetCursorPos($area.X + $area.Width / 2 + $_, $area.Y + $area.Height / 2) | Out-Null
      Start-Sleep -Milliseconds 100
    }`);

/** The address of the router that this machine goes through. */
export const gateway = () =>
  powershell(`(Get-NetRoute -DestinationPrefix '0.0.0.0/0' |
    Sort-Object { $_.RouteMetric + $_.InterfaceMetric } | Select-Object -First 1).NextHop`);

export const adapters = () =>
  powershell(`Get-NetAdapter -IncludeHidden | Where-Object Status -ne 'Not Present' |
    Format-Table -AutoSize Name, InterfaceDescription, HardwareInterface, Status | Out-String -Width 200`);

/**
 * Takes the network away for a while, and returns at once. A virtual machine can have more than one
 * real adapter. If they stayed away, nobody would ever hear of this trial again, so one attempt to
 * bring them back is not enough.
 */
export const unplug = (seconds) =>
  meanwhile(`
    $names = @(Get-NetAdapter -Physical | Where-Object Status -eq 'Up').Name
    Disable-NetAdapter -Confirm:$false -Name $names
    Start-Sleep ${seconds}
    foreach ($attempt in 1..60) {
      Enable-NetAdapter -Name $names -ErrorAction SilentlyContinue
      Start-Sleep 2
      $now = @(Get-NetAdapter -Name $names -ErrorAction SilentlyContinue).Status
      if ($now -contains 'Up' -and $now -notcontains 'Disabled') { break }
      if ($attempt % 20 -eq 0) { Restart-NetAdapter -Name $names -ErrorAction SilentlyContinue }
    }`);

/** Waits until web pages open again. Without that, nobody hears how the trial ended. */
export const waitForWeb = () =>
  powershell(`
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $restarted = $false
    while (-not (Test-NetConnection github.com -Port 443 -InformationLevel Quiet)) {
      if ($clock.Elapsed.TotalSeconds -gt 60) { throw 'the network did not come back' }
      if ($clock.Elapsed.TotalSeconds -gt 25 -and -not $restarted) {
        $restarted = $true
        Get-NetAdapter -Physical | Restart-NetAdapter -ErrorAction SilentlyContinue
      }
      Start-Sleep 1
    }`);

const HOSTS = join(process.env.SystemRoot, 'System32/drivers/etc/hosts');
let usualHosts;

/** Somebody else may be reading it at the moment. */
function writeHosts(text) {
  for (let tries = 1; ; tries++) {
    try {
      writeFileSync(HOSTS, text);
      break;
    } catch (error) {
      if (tries === 20) throw error;
      powershell('Start-Sleep -Milliseconds 500');
    }
  }
  powershell('Clear-DnsClientCache');
}

/**
 * From now on this machine takes itself for github.com, and trusts itself with that. Returns where
 * the certificate is.
 */
export function pretendToBeGithub(password) {
  const file = join(process.env.PUBLIC, 'github.pfx');
  powershell(`
    $mine = New-SelfSignedCertificate -DnsName github.com -CertStoreLocation Cert:\\LocalMachine\\My
    $secret = ConvertTo-SecureString '${password}' -AsPlainText -Force
    Export-PfxCertificate -Cert $mine -FilePath '${file}' -Password $secret \`
      -CryptoAlgorithmOption AES256_SHA256 | Out-Null
    Import-PfxCertificate -FilePath '${file}' -Password $secret \`
      -CertStoreLocation Cert:\\LocalMachine\\Root | Out-Null`);
  usualHosts = readFileSync(HOSTS, 'utf8');
  writeHosts(`${usualHosts}
127.0.0.1 github.com
`);
  console.log(powershell("[Net.Dns]::GetHostAddresses('github.com') -join ' '"));
  return file;
}

export const leaveGithubAlone = () => writeHosts(usualHosts);

/** The numbers of the programs with this name. */
export const idOf = (name) =>
  powershell(`(Get-Process ${name} -ErrorAction SilentlyContinue).Id -join ' '`);

/** The whole desktop, to see the real window with its title bar. */
export const photograph = (file) => powershell(PHOTO(file));
