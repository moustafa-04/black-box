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
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "FindWindowW")]
    public static extern IntPtr FindKind(string kind, IntPtr title);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")]
    public static extern void mouse_event(uint what, int x, int y, int data, IntPtr extra);
'@;`;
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

/** What this machine is, and what it starts at logon instead of the usual desktop. */
export const describe = () =>
  powershell(`
    $windows = Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion'
    "$($windows.ProductName) $($windows.DisplayVersion), build $($windows.CurrentBuild).$($windows.UBR)"
    foreach ($root in 'HKLM:', 'HKCU:') {
      $key = "$root\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon"
      "$root shell: $((Get-ItemProperty $key -ErrorAction SilentlyContinue).Shell)"
    }
    $policy = 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System'
    "asks before giving more rights: $((Get-ItemProperty $policy).EnableLUA)"
    $session = (Get-Process -Id $PID).SessionId
    $all = Get-Process | Where-Object SessionId -eq $session
    "session $($session): $(($all.Name | Sort-Object -Unique) -join ', ')"`);

const RIGHTS = `
  Add-Type -Namespace Native -Name Rights -MemberDefinition @'
    [DllImport("kernel32.dll")]
    public static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("advapi32.dll")]
    public static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll")]
    public static extern bool GetTokenInformation(
      IntPtr token, int what, IntPtr result, int size, out int needed);
'@
  function Rights($id) {
    $process = [Native.Rights]::OpenProcess(0x1000, $false, $id)
    $token = [IntPtr]::Zero; $needed = 0
    [Native.Rights]::OpenProcessToken($process, 8, [ref] $token) | Out-Null
    $label = [Runtime.InteropServices.Marshal]::AllocHGlobal(256)
    if (-not [Native.Rights]::GetTokenInformation($token, 25, $label, 256, [ref] $needed)) {
      return 'secret'
    }
    $sid = [Runtime.InteropServices.Marshal]::ReadIntPtr($label)
    $level = (New-Object Security.Principal.SecurityIdentifier $sid).Value
    switch ($level) {
      'S-1-16-8192' { 'ordinary' }
      'S-1-16-12288' { 'administrator' }
      default { $level }
    }
  }`;

/** Who runs the desktop with which rights, and whether there is a taskbar. */
export const desktop = () =>
  powershell(`${NATIVE} ${RIGHTS}
    $taskbar = [Native.Api]::FindKind('Shell_TrayWnd', [IntPtr]::Zero)
    $all = @(Get-Process explorer -IncludeUserName -ErrorAction SilentlyContinue | ForEach-Object {
      "$($_.Id) of $($_.UserName) since $($_.StartTime.ToString('T')), rights: $(Rights $_.Id)" })
    "$(Get-Date -Format T) taskbar: $([Native.Api]::IsWindowVisible($taskbar)), " +
      "explorer: $(if ($all) { $all -join '; ' } else { 'none' })"`);

const DESKTOP = 'C:\\Windows\\explorer.exe';
/** Starts a program with the rights that an administrator's programs have before they ask for more. */
const LOWERED = `
  Add-Type -TypeDefinition @'
    using System; using System.ComponentModel; using System.Runtime.InteropServices;
    using System.Text;
    public static class Lowered {
      [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
      public struct Startup {
        public int size; public string reserved, desktop, title;
        public int x, y, width, height, columns, rows, fill, flags; public short show, none;
        public IntPtr nothing, input, output, error;
      }
      [StructLayout(LayoutKind.Sequential)]
      public struct Started { public IntPtr process, thread; public int processId, threadId; }
      [StructLayout(LayoutKind.Sequential)]
      public struct Label { public IntPtr sid; public int flags; }
      [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
      [DllImport("advapi32.dll", SetLastError = true)]
      static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
      [DllImport("advapi32.dll", SetLastError = true)]
      static extern bool DuplicateTokenEx(
        IntPtr token, uint access, IntPtr security, int level, int kind, out IntPtr copy);
      [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
      static extern bool ConvertStringSidToSid(string text, out IntPtr sid);
      [DllImport("advapi32.dll")] static extern int GetLengthSid(IntPtr sid);
      [DllImport("advapi32.dll", SetLastError = true)]
      static extern bool SetTokenInformation(IntPtr token, int what, ref Label label, int size);
      [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
      static extern bool CreateProcessWithTokenW(
        IntPtr token, int logon, string program, StringBuilder command, int flags,
        IntPtr variables, string folder, ref Startup startup, out Started started);
      static void Must(bool done) { if (!done) throw new Win32Exception(); }
      public static void Start(string program) {
        IntPtr mine, copy, sid; Started started;
        Must(OpenProcessToken(GetCurrentProcess(), 0xF01FF, out mine));
        Must(DuplicateTokenEx(mine, 0xF01FF, IntPtr.Zero, 2, 1, out copy));
        Must(ConvertStringSidToSid("S-1-16-8192", out sid));
        var label = new Label { sid = sid, flags = 0x20 };
        Must(SetTokenInformation(copy, 25, ref label, Marshal.SizeOf(label) + GetLengthSid(sid)));
        var startup = new Startup();
        startup.size = Marshal.SizeOf(startup);
        Must(CreateProcessWithTokenW(copy, 0, program, null, 0, IntPtr.Zero, "C:\\\\Windows",
          ref startup, out started));
      }
    }
'@
`;
/**
 * The desktop of these machines runs as administrator, and Windows lets no ordinary program talk to
 * such a one, not even to show an icon.
 */
const WAYS = {
  'with fewer rights': `${LOWERED}
    [Lowered]::Start('${DESKTOP}')`,
  'as the ordinary user': asUser(DESKTOP, [], false),
};
let ways = Object.keys(WAYS);

/** Starts the desktop anew, so that it takes the icons of the ordinary user. */
export function startDesktop(report) {
  for (const way of ways) {
    let seen;
    try {
      seen = takesIcons(way);
    } catch (error) {
      seen = error;
    }
    report(way, `${desktop()}\n${seen}`);
    if (seen === 'a small icon') {
      ways = [way];
      return;
    }
  }
  throw new Error('there is no taskbar for the icons of the ordinary user');
}

/** Returns what is beside the clock after an ordinary program has shown its icon. */
function takesIcons(way) {
  const log = join(tmpdir(), 'desktop.txt');
  // What it starts inherits the output, and reading a pipe would last until that ends.
  powershell(
    `$logon = 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon'
    Set-ItemProperty $logon AutoRestartShell 0
    Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep 2
    try { ${WAYS[way]}
      'started' | Set-Content '${log}' } catch { "$_" | Set-Content '${log}' }`,
    'ignore',
  );
  console.log(way, readFileSync(log, 'utf8').trim());
  powershell(`${NATIVE}
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
      Start-Sleep -Milliseconds 200
      $taskbar = [Native.Api]::FindKind('Shell_TrayWnd', [IntPtr]::Zero)
    } until ([Native.Api]::IsWindowVisible($taskbar) -or $clock.Elapsed.TotalSeconds -gt 20)
    Start-Sleep 3`);
  const icon = join(process.env.PUBLIC, 'icon.ps1');
  writeFileSync(icon, SMALL_ICON);
  const args = [
    '-NoProfile',
    '-ExecutionPolicy',
    'Bypass',
    '-WindowStyle',
    'Hidden',
    '-File',
    icon,
  ];
  powershell(asUser('powershell.exe', args, false), 'ignore');
  let seen;
  for (let i = 0; i < 8; i++) {
    seen = powershell(`Start-Sleep 3; ${seek('^a small icon$')}
      if ($none) { $none } else { $icon.Current.Name }`);
    if (seen === 'a small icon') break;
  }
  return seen;
}

/** A program that shows an icon for a while, to tell a bad taskbar from a bad app. */
const SMALL_ICON = `
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $icon = New-Object Windows.Forms.NotifyIcon
  $icon.Icon = [Drawing.SystemIcons]::Information
  $icon.Text = 'a small icon'
  $icon.Visible = $true
  $end = New-Object Windows.Forms.Timer
  $end.Interval = 50000
  $end.add_Tick({ $icon.Dispose(); [Windows.Forms.Application]::Exit() })
  $end.Start()
  [Windows.Forms.Application]::Run()`;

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
      Where-Object { $_.Name -match 'blackbox|webview' -and $_.CommandLine -notmatch '--type=' } |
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

/** The same without waiting for the end, like a program that is far too busy. */
export function keepBusy(name, seconds) {
  const script = `${NATIVE}
    $handle = (Get-Process ${name})[0].Handle
    [Native.Api]::NtSuspendProcess($handle)
    Start-Sleep ${seconds}
    [Native.Api]::NtResumeProcess($handle)`;
  const code = Buffer.from(script, 'utf16le').toString('base64');
  powershell(
    `Start-Process -WindowStyle Hidden powershell.exe -ArgumentList '-NoProfile',
      '-EncodedCommand', '${code}'`,
    'ignore',
  );
}

const show = (title, command) =>
  powershell(`${NATIVE} [Native.Api]::ShowWindow(${find(title)}, ${command}) | Out-Null`);
export const minimize = (title) => show(title, 6);
export const restore = (title) => show(title, 9);
export const isMinimized = (title) =>
  powershell(`${NATIVE} [Native.Api]::IsIconic(${find(title)})`) === 'True';
export const isVisible = (title) =>
  powershell(`${NATIVE} [Native.Api]::IsWindowVisible(${find(title)})`) === 'True';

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
      $window = [Native.Api]::FindKind($kind, [IntPtr]::Zero)
      if (-not [Native.Api]::IsWindowVisible($window)) { continue }
      [Windows.Automation.AutomationElement]::FromHandle($window).FindAll('Descendants',
        [Windows.Automation.Condition]::TrueCondition) | Where-Object { -not $_.Current.IsOffscreen }
    }
  }
  function Named($kinds, $pattern) {
    Look $kinds | Where-Object { $_.Current.Name -match $pattern } | Select-Object -First 1
  }
  function Click($thing, $down, $up) {
    $at = $thing.Current.BoundingRectangle
    [Native.Api]::SetCursorPos($at.X + $at.Width / 2, $at.Y + $at.Height / 2) | Out-Null
    Start-Sleep -Milliseconds 150
    $down, $up | ForEach-Object { [Native.Api]::mouse_event($_, 0, 0, 0, [IntPtr]::Zero) }
  }
  function LeftClick($thing) { Click $thing 2 4 }
  function RightClick($thing) { Click $thing 8 16 }`;

/** The icon beside the clock, or behind the arrow there, where Windows puts new ones. */
const seek = (pattern) => `${EYES}
  $places = 'Shell_TrayWnd', 'TopLevelWindowForOverflowXamlIsland', 'NotifyIconOverflowWindow'
  $mine = '${pattern}'
  $icon = Named $places $mine
  if (-not $icon) {
    $arrow = Named 'Shell_TrayWnd' 'hidden icons|chevron'
    if ($arrow) { LeftClick $arrow; Start-Sleep 1; $icon = Named $places $mine }
  }
  $none = if (-not $icon) { "no icon among: $((Look $places).Current.Name -join '; ')" }`;
const SEEK_ICON = seek('^(الصندوق الأسود|محاكاة):');
const ICON = `${SEEK_ICON}
  if ($none) { throw $none }`;

/** What appears when the mouse rests on the icon, or what is there instead of it. */
export const iconSays = () =>
  powershell(`${SEEK_ICON} if ($none) { $none } else { $icon.Current.Name }`);

/** Clicks the icon, and returns after how many milliseconds the window was there. */
export const openWithIcon = (title) =>
  Number(powershell(`${ICON} LeftClick $icon ${untilVisible(title)} $clock.ElapsedMilliseconds`));

const MENU = "'#32768'";
/** Opens the menu of the icon, and returns what it offers. */
export const openMenu = () =>
  powershell(`${ICON} RightClick $icon; Start-Sleep 1; (Look ${MENU}).Current.Name`).split(/\r?\n/);

export const choose = (entry) =>
  powershell(`${EYES}
    $entry = Named ${MENU} '^${entry}'
    if (-not $entry) { throw 'the menu does not offer that' }
    LeftClick $entry`);

export const kill = (name) => powershell(`Stop-Process -Force -Name ${name}`);

/** What Task Manager shows: private memory in MB, and the share of the whole processor. */
export function usage(names, seconds) {
  const lines = powershell(`
    $names = @(${names.map((n) => `'${n}'`).join(', ')})
    $spent = { param($name)
      (Get-Process $name | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } |
        Measure-Object -Sum).Sum }
    $before = @($names | ForEach-Object { & $spent $_ })
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep ${seconds}
    $after = @($names | ForEach-Object { & $spent $_ })
    $elapsed = $clock.Elapsed.TotalSeconds * $env:NUMBER_OF_PROCESSORS
    $all = Get-CimInstance Win32_PerfRawData_PerfProc_Process
    for ($i = 0; $i -lt $names.Count; $i++) {
      $name = $names[$i]
      $memory = $all | Where-Object Name -like "$name*" | Measure-Object -Sum WorkingSetPrivate
      '{0}: {1:n1} MB, {2:n2}% CPU' -f $name, ($memory.Sum / 1MB),
        (100 * ($after[$i] - $before[$i]) / $elapsed)
    }
  `);
  return lines.split(/\r?\n/).join('; ');
}

export const adapters = () =>
  powershell(`Get-NetAdapter -IncludeHidden | Where-Object Status -ne 'Not Present' |
    Format-Table -AutoSize Name, InterfaceDescription, HardwareInterface, Status | Out-String -Width 200`);

/**
 * Takes the network away for a while, and returns at once. A virtual machine can have more than
 * one real adapter.
 */
export const unplug = (seconds) =>
  powershell(
    `$names = (Get-NetAdapter -Physical | Where-Object Status -eq 'Up' |
      ForEach-Object { "'$($_.Name)'" }) -join ','
    $work = "Disable-NetAdapter -Confirm:\`$false -Name $names; Start-Sleep ${seconds}; " +
      "Enable-NetAdapter -Name $names"
    Start-Process -WindowStyle Hidden powershell.exe -ArgumentList '-NoProfile', '-Command', $work`,
    'ignore',
  );

/** Waits until web pages open again. */
export const waitForWeb = () =>
  powershell(`
    $end = (Get-Date).AddSeconds(60)
    while (-not (Test-NetConnection github.com -Port 443 -InformationLevel Quiet)) {
      if ((Get-Date) -gt $end) { throw 'the network did not come back' }
      Start-Sleep 1
    }`);

/** The whole desktop, to see the real window with its title bar. */
export const photograph = (file) =>
  powershell(`
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save('${file}')`);
