// Stands in for the page with the published versions, so that there can be a newer one than the one
// that is tried. The first list of sums that it gives out is wrong, as if the file had been changed.
//   node e2e/github.mjs <certificate.pfx> <its password> <installer.exe>
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:https';

const [certificate, passphrase, file] = process.argv.slice(2);
const installer = readFileSync(file);
const name = 'Lagsight_99.0.0_x64-setup.exe';
const releases = '/moustafa-04/lagsight/releases';
const right = createHash('sha256').update(installer).digest('hex');
let lists = 0;

createServer({ pfx: readFileSync(certificate), passphrase }, (request, response) => {
  const { url, headers } = request;
  console.log(`github: ${url}, asked by "${headers['user-agent']}"`);
  switch (url) {
    case `${releases}/latest`:
      return response.writeHead(302, { location: `https://github.com${releases}/tag/v99.0.0` }).end();
    case `${releases}/download/v99.0.0/SHA256SUMS.txt`:
      return response.end(`${lists++ ? right : '0'.repeat(64)}  ${name}\n`);
    // The real one sends everybody on to another place too.
    case `${releases}/download/v99.0.0/${name}`:
      return response.writeHead(302, { location: 'https://github.com/elsewhere' }).end();
    case '/elsewhere':
      return response.writeHead(200, { 'content-length': installer.length }).end(installer);
    default:
      return response.writeHead(404).end();
  }
}).listen(443, '127.0.0.1', () => console.log('github: ready'));
