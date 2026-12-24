// The few things about Windows that Node cannot do by itself.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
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
'@;`;
/** The app has invisible helper windows too, so only the title tells which one is meant. */
const find = (title) => `[Native.Api]::FindWindow([IntPtr]::Zero, '${title}')`;

const USER = 'tester';
const PASSWORD = 'Only-On-A-Throwaway-Machine-1';

/**
 * The scripts of this machine run as administrator. The app must not need that, so it gets an
 * ordinary user of its own. Returns the user's folder.
 */
export function createUser() {
  return powershell(`
    $password = ConvertTo-SecureString '${PASSWORD}' -AsPlainText -Force
    New-LocalUser -Name ${USER} -Password $password | Out-Null
    Add-LocalGroupMember -SID S-1-5-32-545 -Member ${USER}
    Set-Service seclogon -StartupType Manual
    Start-Service seclogon
    ${asUser('cmd.exe', ['/c', 'exit'], true)}
    (Get-CimInstance Win32_UserProfile | Where-Object LocalPath -like '*\\${USER}*').LocalPath`);
}

const asUser = (program, args, wait) => `
    $credential = New-Object Management.Automation.PSCredential '${USER}',
      (ConvertTo-SecureString '${PASSWORD}' -AsPlainText -Force)
    $process = Start-Process -PassThru -Credential $credential -LoadUserProfile \`
      -WorkingDirectory $env:PUBLIC -FilePath '${program}' \`
      ${args.length ? `-ArgumentList ${args.map((a) => `'${a}'`).join(', ')}` : ''}
    ${wait ? '$process.WaitForExit(60000) | Out-Null' : ''}`;

export const run = (program, args = []) => powershell(asUser(program, args, true));

/** Returns after how many milliseconds the window was there, if the program did not end first. */
export function start(program, title) {
  const answer = join(tmpdir(), 'opened.txt');
  const script = `${NATIVE}
    ${asUser(program, [], false)}
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not $process.HasExited -and -not [Native.Api]::IsWindowVisible(${find(title)})) {
      Start-Sleep -Milliseconds 10
    }
    Set-Content -Path '${answer}' -Value $clock.ElapsedMilliseconds`;
  // The program inherits the output, and reading a pipe would last until the program ends.
  powershell(script, 'ignore');
  return Number(readFileSync(answer, 'utf8'));
}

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

const show = (title, command) =>
  powershell(`${NATIVE} [Native.Api]::ShowWindow(${find(title)}, ${command}) | Out-Null`);
export const minimize = (title) => show(title, 6);
export const restore = (title) => show(title, 9);
export const isMinimized = (title) =>
  powershell(`${NATIVE} [Native.Api]::IsIconic(${find(title)})`) === 'True';

/** Asks the window to close, like the button in its corner. */
export const close = (title) =>
  powershell(`${NATIVE}
    [Native.Api]::PostMessage(${find(title)}, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`);

export const count = (name) =>
  Number(powershell(`@(Get-Process ${name} -ErrorAction SilentlyContinue).Count`));

export const kill = (name) => powershell(`Stop-Process -Force -Name ${name}`);

/** What Task Manager shows: private memory in MB, and the share of the whole processor. */
export function usage(names, seconds) {
  const lines = powershell(`
    $names = ${names.map((n) => `'${n}'`).join(', ')}
    $spent = { param($name)
      (Get-Process $name | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } |
        Measure-Object -Sum).Sum }
    $before = $names | ForEach-Object { & $spent $_ }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep ${seconds}
    $after = $names | ForEach-Object { & $spent $_ }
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
