// Listens to the service like the app will: reader.exe reader.mjs <seconds> <answer>
import { closeSync, openSync, read, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';

const [seconds, answer] = process.argv.slice(2);
const ticks = () => Number(process.hrtime.bigint() / 100n);
const heard = { log: [], packets: [], until: [], usage: [] };
const say = (text) => heard.log.push(`${text}`);
const finish = () => {
  writeFileSync(answer, JSON.stringify(heard));
  process.exit();
};

let begun = ticks();
try {
  say(execFileSync('sc.exe', ['start', 'BlackBoxTraffic'], { encoding: 'utf8' }).trim());
} catch (error) {
  say(`start: ${error.message} ${error.stdout}`);
}
let pipe;
for (let i = 0; pipe === undefined && i < 100; i++) {
  try {
    pipe = openSync('\\\\.\\pipe\\BlackBoxTraffic', 'r');
  } catch (error) {
    if (i % 25 === 0) say(error.message);
    await new Promise((done) => setTimeout(done, 100));
  }
}
if (pipe === undefined) finish();
say(`open after ${(ticks() - begun) / 1e4} ms`);
try {
  openSync('\\\\.\\pipe\\BlackBoxTraffic', 'r');
  say('a second one can listen too');
} catch (error) {
  say(`a second one: ${error.code}`);
}

let rest = Buffer.alloc(0);
const address = (b, at) => `${b[at]}.${b[at + 1]}.${b[at + 2]}.${b[at + 3]}:${b.readUInt16LE(at + 4)}`;
function take(now) {
  const b = rest;
  const kind = String.fromCharCode(b[0]);
  const length = { H: 2, R: 5, I: 17, O: 17, B: 21, T: 13 }[kind];
  if (!length) throw new Error(`nonsense ${b.subarray(0, 40).toString('hex')}`);
  if (b.length < length) return false;
  rest = b.subarray(length);
  if (kind === 'H') say(`hello, version ${b[1]}, after ${(now - begun) / 1e4} ms`);
  if (kind === 'R') say(`refused: ${b.readUInt32LE(1)}`);
  if (kind === 'I' || kind === 'O') {
    const at = Number(b.readBigUInt64LE(1));
    heard.packets.push([now, at, kind, b.readUInt16LE(9), address(b, 11)]);
  }
  if (kind === 'B') {
    const [received, sent] = [5, 13].map((at) => Number(b.readBigUInt64LE(at)));
    heard.usage.push([now, b.readUInt32LE(1), received, sent]);
  }
  if (kind === 'T') heard.until.push([now, Number(b.readBigUInt64LE(1)), b.readUInt32LE(9)]);
  return rest.length > 0;
}

const buffer = Buffer.alloc(65536);
const more = () =>
  read(pipe, buffer, 0, buffer.length, null, (error, count) => {
    if (error || !count) {
      say(`the end: ${error?.message}`);
      return finish();
    }
    const now = ticks();
    rest = Buffer.concat([rest, buffer.subarray(0, count)]);
    while (rest.length && take(now));
    more();
  });
more();
setTimeout(() => {
  try {
    closeSync(pipe);
  } catch {}
  finish();
}, 1000 * seconds);
