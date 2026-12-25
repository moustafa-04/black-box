// Finds out how the optional service gets along with a real Windows: lab.mjs <blackbox-traffic.exe>
import { execFileSync, spawn } from 'node:child_process';
import dgram from 'node:dgram';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { networkInterfaces } from 'node:os';
import { createUser, powershell, run } from '../windows.mjs';

const service = process.argv[2];
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const sh = (program, ...args) => {
  try {
    return execFileSync(program, args, { encoding: 'utf8', stdio: 'pipe' }).trim();
  } catch (error) {
    return `exit code ${error.status}: ${error.stdout}${error.stderr}`.trim();
  }
};
const title = (text) => console.log(`\n=== ${text}`);

title('this machine');
console.log(sh('whoami.exe', '/groups', '/fo', 'csv').match(/.*S-1-5-(4|6|2|3|14)".*/g)?.join('\n'));
console.log('performance counter', powershell('[Diagnostics.Stopwatch]::Frequency'));
console.log(powershell('(Get-CimInstance Win32_OperatingSystem).Caption + " " + (Get-CimInstance Win32_OperatingSystem).Version'));
const own = Object.values(networkInterfaces()).flat().find((a) => a.family === 'IPv4' && !a.internal);
console.log('own address', own?.address);
createUser();

const LAB = 'C:\\lab';
mkdirSync(LAB, { recursive: true });
copyFileSync(process.execPath, `${LAB}\\Overwatch.exe`);
copyFileSync(process.execPath, `${LAB}\\reader.exe`);
for (const name of ['game', 'reader']) copyFileSync(new URL(`${name}.mjs`, import.meta.url), `${LAB}\\${name}.mjs`);

let silentFrom = 0;
let silentUntil = 0;
const server = dgram.createSocket('udp4');
server.on('message', (data, from) => {
  const now = Date.now();
  if (now >= silentFrom && now < silentUntil) return;
  server.send(data, from.port, from.address);
});
await new Promise((done) => server.bind(0, own.address, done));
const port = server.address().port;

title('install');
console.log(sh(service, 'install') || 'exit code 0');
console.log(sh('sc.exe', 'qc', 'BlackBoxTraffic'));
console.log(sh('sc.exe', 'sdshow', 'BlackBoxTraffic'));
console.log(sh('sc.exe', 'qprivs', 'BlackBoxTraffic'));
console.log(sh('reg.exe', 'query', 'HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\BlackBoxTraffic'));
console.log(powershell(`(Get-Item 'C:\\Program Files\\BlackBox\\blackbox-traffic.exe').VersionInfo | Format-List | Out-String`));
console.log(powershell(`(Get-Acl 'C:\\Program Files\\BlackBox\\blackbox-traffic.exe').AccessToString`));

const times = (name) =>
  powershell(`(Get-Process ${name} -ErrorAction SilentlyContinue).TotalProcessorTime.TotalMilliseconds`);
const quantiles = (all) => {
  const sorted = all.toSorted((a, b) => a - b);
  const at = (q) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))]?.toFixed(1);
  return `min ${at(0)}, half ${at(0.5)}, 99% ${at(0.99)}, max ${at(1)}`;
};

async function listen(name) {
  title(name);
  const answers = ['game', 'heard'].map((file) => `${LAB}\\${file}.json`);
  for (const file of answers) rmSync(file, { force: true });
  const game = spawn(`${LAB}\\Overwatch.exe`, [`${LAB}\\game.mjs`, own.address, port, 24, answers[0]], {
    stdio: 'inherit',
  });
  const over = new Promise((done) => game.on('exit', done));
  silentFrom = Date.now() + 14_000;
  silentUntil = silentFrom + 400;
  await wait(1_000);
  const reader = new Promise((done) =>
    setTimeout(() => {
      run(`${LAB}\\reader.exe`, [`${LAB}\\reader.mjs`, '16', answers[1]]);
      done();
    }, 0),
  );
  await reader;
  console.log(`processor time of the service so far: ${times('blackbox-traffic')} ms`);
  await over;
  if (!existsSync(answers[1])) return console.log('nothing was heard');
  const heard = JSON.parse(readFileSync(answers[1], 'utf8'));
  const played = JSON.parse(readFileSync(answers[0], 'utf8'));
  console.log(heard.log.join('\n'));
  if (!heard.until.length) return;

  const [first, last] = [heard.until[5][1], heard.until.at(-1)[1]];
  const seconds = (last - first) / 1e7;
  const within = (at) => at >= first && at < last;
  console.log(`${seconds.toFixed(1)} s, dropped ${heard.until.at(-1)[2]}, reports ${heard.until.length}`);
  const flows = new Map();
  for (const [, at, kind, size, remote] of heard.packets) {
    if (!within(at)) continue;
    const key = `${remote} ${kind}`;
    const flow = flows.get(key) ?? { count: 0, bytes: 0, times: [] };
    flow.count++;
    flow.bytes += size;
    flow.times.push(at);
    flows.set(key, flow);
  }
  for (const [key, flow] of flows) {
    const [remote, kind] = key.split(' ');
    const real = (kind === 'I' ? played.received : played.sent).filter(([at, to]) => to === remote && within(at));
    const gaps = flow.times.map((at, i, all) => (i ? (at - all[i - 1]) / 1e4 : 0));
    // How far Windows' date is from the program's own.
    const off = real.slice(5, -5).map(([at]) => Math.min(...flow.times.map((t) => Math.abs(t - at)))/1e4);
    console.log(
      `${kind} ${remote}: ${flow.count} noted, ${real.length} really, ${(flow.bytes / flow.count).toFixed(0)} B; ` +
        `longest gap ${Math.max(...gaps).toFixed(0)} ms; dates off by ${quantiles(off)} ms`,
    );
  }
  console.log(`arrive after ${quantiles(heard.packets.map(([now, at]) => (now - at) / 1e4))} ms`);
  console.log(`reports arrive after ${quantiles(heard.until.map(([now, at]) => (now - at) / 1e4))} ms`);
  let late = 0;
  let worst = 0;
  let i = 0;
  let until = 0;
  for (const [now, at] of heard.packets) {
    while (i < heard.until.length && heard.until[i][0] < now) until = heard.until[i++][1];
    if (at < until) {
      late++;
      worst = Math.max(worst, (until - at) / 1e4);
    }
  }
  console.log(`${late} came after a report that should have included them, by up to ${worst.toFixed(1)} ms`);
  const order = heard.packets.filter(([, at], n, all) => n && at < all[n - 1][1]).length;
  console.log(`${order} of ${heard.packets.length} packets out of order`);
  const mine = heard.usage.filter(([, pid]) => pid === played.pid);
  const sum = (n) => mine.reduce((all, usage) => all + usage[n], 0);
  console.log(`the game received ${sum(2)} B and sent ${sum(3)} B, downloaded ${played.downloaded} B in ${(played.to - played.from) / 1e7} s`);
  console.log(`programs with traffic: ${new Set(heard.usage.map(([, pid]) => pid)).size}, 0 or 4 among them: ${heard.usage.some(([, pid]) => pid === 0)} ${heard.usage.some(([, pid]) => pid === 4)}`);
}

await listen('as installed: LocalService with one privilege');
title('it ends by itself');
await wait(17_000);
console.log(sh('sc.exe', 'query', 'BlackBoxTraffic'));
console.log(sh('logman.exe', 'query', '-ets').match(/.*BlackBox.*/g) ?? 'no session is left');

console.log(sh('sc.exe', 'sidtype', 'BlackBoxTraffic', 'restricted'));
await listen('with a restricted service SID');
sh('sc.exe', 'stop', 'BlackBoxTraffic');
await wait(2_000);
console.log(sh('sc.exe', 'sidtype', 'BlackBoxTraffic', 'none'));
console.log(sh('sc.exe', 'config', 'BlackBoxTraffic', 'obj=', 'LocalSystem'));
await listen('as LocalSystem');

title('installing it again while it runs');
console.log(sh(service, 'install') || 'exit code 0');
console.log(sh('sc.exe', 'qc', 'BlackBoxTraffic'));
title('uninstalling it with its own copy, like the settings of Windows do');
console.log(sh('C:\\Program Files\\BlackBox\\blackbox-traffic.exe', 'ask') || 'exit code 0');
console.log(sh('sc.exe', 'query', 'BlackBoxTraffic'));
console.log(sh('cmd.exe', '/c', 'dir', 'C:\\Program Files\\BlackBox'));
console.log(sh('reg.exe', 'query', 'HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\BlackBoxTraffic'));
title('installing and uninstalling once more');
console.log(sh(service, 'install') || 'exit code 0');
console.log(sh(service, 'uninstall') || 'exit code 0');
console.log(sh('sc.exe', 'query', 'BlackBoxTraffic'));
console.log(sh('cmd.exe', '/c', 'dir', 'C:\\Program Files\\BlackBox'));
console.log(sh('reg.exe', 'query', 'HKLM\\SYSTEM\\CurrentControlSet\\Control\\Session Manager', '/v', 'PendingFileRenameOperations'));
process.exit();
