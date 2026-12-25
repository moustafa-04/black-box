// Stands in for the server of the game: sends every packet back, except while it stands still. Runs
// beside the trial, which does nothing else while it waits for Windows.
import dgram from 'node:dgram';
import { parentPort, workerData } from 'node:worker_threads';

let stalls = false;
parentPort.on('message', (on) => (stalls = on));

const server = dgram.createSocket('udp4');
server.on('message', (packet, from) => {
  if (stalls && Date.now() % 4_000 < 500) return;
  server.send(packet, from.port, from.address);
});
server.bind(0, workerData, () => parentPort.postMessage(server.address().port));
