// Run by a copy of Node that is called Overwatch.exe: node game.mjs <server> <port> <seconds> <answer>
import dgram from 'node:dgram';
import https from 'node:https';
import { writeFileSync } from 'node:fs';

const [host, port, seconds, answer] = process.argv.slice(2);
const ticks = () => Number(process.hrtime.bigint() / 100n);
const sent = [];
const received = [];
const socket = dgram.createSocket('udp4');
socket.on('message', (data, from) =>
  received.push([ticks(), `${from.address}:${from.port}`, data.length]),
);
socket.on('error', (error) => console.log('socket', error.message));
const send = (data, address, to) => {
  sent.push([ticks(), `${address}:${to}`, data.length]);
  socket.send(data, to, address);
};
const name = Buffer.concat([
  Buffer.from([0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7]),
  Buffer.from('example'),
  Buffer.from([3]),
  Buffer.from('com'),
  Buffer.from([0, 0, 1, 0, 1]),
]);
const game = setInterval(() => send(Buffer.alloc(90, 7), host, Number(port)), 15);
const dns = setInterval(() => {
  send(name, '8.8.8.8', 53);
  send(name, '1.1.1.1', 53);
}, 100);

// Stands still for half a second, like a game that hangs.
const froze = [];
setTimeout(() => {
  froze.push(ticks());
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 500);
  froze.push(ticks());
}, 14_000);

let downloaded = 0;
let from = 0;
let to = 0;
await new Promise((done) => setTimeout(done, 9_000));
from = ticks();
https
  .get('https://speed.cloudflare.com/__down?bytes=20000000', (reply) => {
    reply.on('data', (data) => (downloaded += data.length));
    reply.on('end', () => (to = ticks()));
  })
  .on('error', (error) => console.log('download', error.message));

setTimeout(() => {
  clearInterval(game);
  clearInterval(dns);
  writeFileSync(answer, JSON.stringify({ pid: process.pid, sent, received, downloaded, from, to, froze }));
  process.exit();
}, 1000 * (seconds - 9));
