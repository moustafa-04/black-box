// The few things about Windows that Node cannot do by itself.
import { execFileSync } from 'node:child_process';

export function powershell(script) {
  const quiet = '$ProgressPreference = "SilentlyContinue"; $ErrorActionPreference = "Stop";';
  const utf8 = '[Console]::OutputEncoding = [Text.Encoding]::UTF8;';
  const args = ['-NoProfile', '-NonInteractive', '-Command', `${quiet}${utf8}${script}`];
  return execFileSync('powershell.exe', args, { encoding: 'utf8' }).trim();
}

/**
 * Starts a program the way an ordinary user does: without the runner's administrator rights.
 * Its web view listens on a port, so that a script can look at the page.
 */
export function startWithoutAdmin(program, port) {
  return powershell(`
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=${port}'
    $launcher = Join-Path $env:TEMP 'start-app.cmd'
    Set-Content -Path $launcher -Encoding oem -Value '@start "" "%APP_TO_START%"'
    $env:APP_TO_START = '${program}'
    runas /trustlevel:0x20000 "$launcher"
    "runas ended with $LASTEXITCODE"
  `);
}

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

const NATIVE = `
  Add-Type -Namespace Native -Name Api -MemberDefinition @'
    [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr process);
    [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr process);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll", SetLastError = true)]
    public static extern bool GetTokenInformation(
      IntPtr token, int kind, out int value, int size, out int needed);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
'@;`;

export const isElevated = (name) =>
  powershell(`${NATIVE}
    $token = [IntPtr]::Zero; $value = 0; $needed = 0
    [Native.Api]::OpenProcessToken((Get-Process ${name})[0].Handle, 8, [ref]$token) | Out-Null
    [Native.Api]::GetTokenInformation($token, 20, [ref]$value, 4, [ref]$needed) | Out-Null
    $value`) !== '0';

export const freeze = (name, seconds) =>
  powershell(`${NATIVE}
    $handle = (Get-Process ${name})[0].Handle
    [Native.Api]::NtSuspendProcess($handle) | Out-Null
    Start-Sleep ${seconds}
    [Native.Api]::NtResumeProcess($handle) | Out-Null`);

const show = (name, command) =>
  powershell(`${NATIVE}
    [Native.Api]::ShowWindow((Get-Process ${name})[0].MainWindowHandle, ${command}) | Out-Null`);
export const minimize = (name) => show(name, 6);
export const restore = (name) => show(name, 9);

export const count = (name) =>
  Number(powershell(`@(Get-Process ${name} -ErrorAction SilentlyContinue).Count`));

/** Asks the window to close, like the button in its corner. */
export const close = (name) => powershell(`(Get-Process ${name})[0].CloseMainWindow() | Out-Null`);

export const kill = (name) => powershell(`Stop-Process -Force -Name ${name}`);

/** What Task Manager shows: private memory in MB, and the share of the whole processor. */
export function usage(name, seconds) {
  const [memory, cpu] = powershell(`
    $before = (Get-Process ${name} | Measure-Object -Sum { $_.TotalProcessorTime.TotalSeconds }).Sum
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep ${seconds}
    $after = (Get-Process ${name} | Measure-Object -Sum { $_.TotalProcessorTime.TotalSeconds }).Sum
    $elapsed = $clock.Elapsed.TotalSeconds
    $memory = (Get-CimInstance Win32_PerfRawData_PerfProc_Process |
      Where-Object { $_.Name -like '${name}*' } |
      Measure-Object -Sum WorkingSetPrivate).Sum
    $memory / 1MB
    100 * ($after - $before) / $elapsed / $env:NUMBER_OF_PROCESSORS
  `)
    .split(/\s+/)
    .map(Number);
  return `${memory.toFixed(1)} MB, ${cpu.toFixed(2)}% CPU`;
}

/** The whole desktop, to see the real window with its title bar. */
export const photograph = (file) =>
  powershell(`
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save('${file}')`);
