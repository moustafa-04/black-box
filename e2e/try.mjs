// Installs the finished app on a real Windows and uses it the way a person would.
//   node e2e/try.mjs <installer.exe> <folder for pictures>
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as sleep } from 'node:timers/promises';
import { chromium } from 'playwright-core';
import * as windows from './windows.mjs';

const [installer, pictures] = process.argv.slice(2).map((p) => resolve(p));
const NAME = 'الصندوق الأسود';
const PORT = 9222;
const profile = windows.createUser();
const home = join(profile, 'AppData/Local', NAME);
const program = join(home, 'blackbox.exe');
const data = join(profile, 'AppData/Local/net.blackbox.desktop');
const startMenu = join(profile, 'AppData/Roaming/Microsoft/Windows/Start Menu/Programs');
mkdirSync(pictures, { recursive: true });
windows.openWebViews(PORT);

const readLog = () => {
  const file = join(data, 'blackbox.log');
  return existsSync(file) ? readFileSync(file, 'utf8') : 'it wrote no log';
};

const born = Date.now();
const failed = [];
let count = 0;
/** Goes on after a failure, so that one trial tells as much as possible. */
async function step(name, work) {
  count += 1;
  console.log(`\n== ${count}. ${name} (after ${Math.round((Date.now() - born) / 1_000)} s)`);
  try {
    await work();
  } catch (error) {
    failed.push(name);
    console.log('FAILED', error);
    windows.photograph(join(pictures, `${count}-failed.png`));
  }
}
setTimeout(() => {
  console.log('This takes far too long.');
  process.exit(1);
}, 10 * 60_000).unref();

let browser;
let page;
/** Connects to the page inside the window. */
async function connect() {
  for (let i = 0; ; i++) {
    try {
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`);
      break;
    } catch (error) {
      if (i > 150) {
        console.log(windows.processes());
        throw error;
      }
      await sleep(200);
    }
  }
  const context = browser.contexts()[0];
  page = context.pages()[0] ?? (await context.waitForEvent('page'));
  await page.locator('h1').waitFor();
}

async function start() {
  console.log(`the window is there after ${windows.start(program, NAME)} ms`);
  await connect();
  await sleep(500);
  console.log(readLog().match(/.* ready after .*/g)?.at(-1) ?? 'the page is not ready yet');
}

/** Asks the page itself. While Playwright is connected, every page believes that it is seen. */
async function pageIsHidden() {
  const pages = await (await fetch(`http://127.0.0.1:${PORT}/json`)).json();
  const socket = new WebSocket(pages.find((p) => p.type === 'page').webSocketDebuggerUrl);
  await once(socket, 'open');
  const params = { expression: 'document.hidden' };
  socket.send(JSON.stringify({ id: 1, method: 'Runtime.evaluate', params }));
  const [message] = await once(socket, 'message');
  socket.close();
  return JSON.parse(message.data).result.result.value;
}

async function stop(how, what) {
  await browser.close();
  how(what);
  for (let i = 0; windows.count('blackbox') > 0; i++) {
    assert(i < 25, 'the app is still running');
    await sleep(200);
  }
  await sleep(1_500);
}

const save = (name) => page.screenshot({ path: join(pictures, name), fullPage: true });
const headline = () => page.locator('h1').innerText();
const events = () => page.locator('main li:has(.time)').allInnerTexts();

async function waitForHeadline(wanted, seconds) {
  const end = Date.now() + seconds * 1_000;
  let seen;
  while ((seen = await headline()) !== wanted) {
    assert(Date.now() < end, `waited for "${wanted}", but it says "${seen}"`);
    await sleep(250);
  }
}

async function waitForEvent(wanted, seconds, matches = () => true) {
  const end = Date.now() + seconds * 1_000;
  let seen;
  while (!(seen = await events()).some((e) => e.includes(wanted) && matches(e))) {
    assert(Date.now() < end, `waited for "${wanted}", but the events are ${JSON.stringify(seen)}`);
    await sleep(500);
  }
}

/** Devices that always answer, because nothing outside this machine answers pings here. */
function useLocalRoute() {
  const db = new DatabaseSync(join(data, 'blackbox.db'));
  db.exec('UPDATE targets SET active = 0 WHERE id > 1');
  const insert = db.prepare(
    'INSERT INTO targets (role, name, address, answers_ping, position, active) VALUES (?, ?, ?, 1, ?, 1)',
  );
  insert.run('router', 'الراوتر', '127.0.0.1', 1);
  insert.run('provider', 'MikroTik', '127.0.0.2', 2);
  insert.run('internet', 'Cloudflare', '127.0.0.3', 3);
  insert.run('internet', 'Google', '127.0.0.4', 4);
  db.exec("INSERT OR REPLACE INTO settings VALUES ('route_confirmed', '1')");
  db.close();
}

await step('install', () => {
  const setup = join(process.env.PUBLIC, 'setup.exe');
  copyFileSync(installer, setup);
  const began = Date.now();
  windows.run(setup, ['/S']);
  console.log(`took ${((Date.now() - began) / 1_000).toFixed(1)} s`);
  console.log(readdirSync(home));
  assert(existsSync(program), 'the program is not where it should be');
  assert(existsSync(join(startMenu, `${NAME}.lnk`)), 'there is no entry in the start menu');
});

await step('first start', async () => {
  await start();
  assert.equal(windows.owner('blackbox'), 'tester');
  windows.photograph(join(pictures, 'first-start.png'));
  console.log(await headline());
});

await step('pings are blocked here, although web pages open', async () => {
  const said = new Set();
  const end = Date.now() + 60_000;
  while (!said.has('النت يعمل، لكن القياس محجوب')) {
    assert(Date.now() < end, `it only said ${[...said]}`);
    said.add(await headline());
    assert.deepEqual(await events(), []);
    await sleep(250);
  }
  console.log([...said]);
  assert.equal(await page.getByText('لا يرد على البنق').count(), 1);
  await save('pings-blocked.png');
});

await step('starting it twice shows the same window', async () => {
  windows.minimize(NAME);
  assert.equal(windows.isMinimized(NAME), true);
  windows.start(program, NAME);
  await sleep(1_500);
  assert.equal(windows.count('blackbox'), 1);
  assert.equal(windows.isMinimized(NAME), false, 'the window did not come back');
});

await step('killed, and started on a route that answers', async () => {
  await stop(windows.kill, 'blackbox');
  useLocalRoute();
  await start();
  await waitForHeadline('ممتاز', 20);
  await waitForEvent('البرنامج أو الجهاز كان مغلقًا', 10);
  await sleep(5_000);
  await save('healthy.png');
  windows.photograph(join(pictures, 'window.png'));
});

await step('use of the machine', async () => {
  const measure = (what) =>
    console.log(`${what}: ${windows.usage(['blackbox', 'msedgewebview2'], 20)}`);
  await page.getByRole('switch').click();
  await sleep(1_000);
  assert.equal(await page.getByRole('switch').isChecked(), true);
  await browser.close();
  try {
    assert.equal(await pageIsHidden(), false);
    measure('match mode');
    windows.minimize(NAME);
    await sleep(2_000);
    assert.equal(await pageIsHidden(), true, 'the page does not rest');
    measure('match mode, minimized');
  } finally {
    windows.restore(NAME);
    await connect();
  }
  await sleep(1_000);
  await browser.close();
  assert.equal(await pageIsHidden(), false, 'the page still rests');
  await connect();
  await page.getByRole('switch').click();
});

await step('the copied report', async () => {
  await page.getByRole('button', { name: 'نسخ معلومات الفحص' }).click();
  await page.getByRole('button', { name: 'نُسخت' }).waitFor({ timeout: 3_000 });
  const report = windows.powershell('Get-Clipboard -Raw');
  console.log(report);
  assert.match(report, /targets, last minute/);
});

await step('frozen for 8 seconds, like a computer that sleeps without notice', async () => {
  windows.freeze('blackbox', 8);
  await waitForEvent('الجهاز كان متوقفًا', 10);
  await waitForHeadline('ممتاز', 10);
});

await step('the network cable is pulled for 15 seconds', async () => {
  console.log(windows.adapters());
  windows.unplug(15);
  const outage = 'انقطاع بين جهازك والراوتر';
  const running = (event) => event.includes('مستمر');
  await waitForHeadline('جهازك غير متصل بالشبكة', 15);
  await waitForEvent(outage, 2, running);
  await sleep(3_000);
  await save('unplugged.png');
  const said = await page.locator('.verdict').innerText();
  assert.match(said, /الكبل مفصول/);
  await waitForHeadline('ممتاز', 60);
  await waitForEvent(outage, 2, (event) => !running(event));
  await save('plugged-in-again.png');
  console.log(await events());
});

await step('closed with its button', () => stop(windows.close, NAME));

await step('started once more', start);

await step('uninstalled while it runs', async () => {
  await browser.close();
  // The uninstaller moves itself away first, so it returns before it is done.
  windows.run(join(home, 'uninstall.exe'), ['/S']);
  for (let i = 0; existsSync(program); i++) {
    assert(i < 50, 'the program is still there');
    await sleep(200);
  }
  assert.equal(windows.count('blackbox'), 0);
  assert(existsSync(join(data, 'blackbox.db')), 'the measurements must survive an uninstall');
});

await step('its own log', () => {
  const log = readLog();
  console.log(log);
  assert.doesNotMatch(log, /panicked/);
});

// The pictures have to leave this machine.
windows.waitForWeb();
console.log(failed.length ? `\nFAILED: ${failed.join('; ')}` : '\nEverything worked.');
process.exit(failed.length ? 1 : 0);
