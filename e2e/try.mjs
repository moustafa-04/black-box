// Installs the finished app on a real Windows and uses it the way a person would.
//   node e2e/try.mjs <installer.exe> <folder for pictures>
import assert from 'node:assert/strict';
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

const born = Date.now();
const step = (text) =>
  console.log(`\n== ${text} (after ${Math.round((Date.now() - born) / 1_000)} s)`);
const readLog = () => {
  const file = join(data, 'blackbox.log');
  return existsSync(file) ? readFileSync(file, 'utf8') : 'it wrote no log';
};
process.on('uncaughtException', (error) => {
  console.error(error);
  console.log(windows.processes());
  console.log(readLog());
  windows.photograph(join(pictures, 'failed.png'));
  process.exit(1);
});
setTimeout(() => {
  throw new Error('this takes far too long');
}, 9 * 60_000).unref();

let browser;
/** Starts the app and connects to the page inside its window. */
async function start() {
  console.log(`the window is there after ${windows.start(program)} ms`);
  for (let i = 0; ; i++) {
    try {
      browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`);
      break;
    } catch (error) {
      if (i > 150) throw error;
      await sleep(200);
    }
  }
  const context = browser.contexts()[0];
  const page = context.pages()[0] ?? (await context.waitForEvent('page'));
  await page.locator('h1').waitFor();
  console.log(readLog().match(/.* ready after .*/g)?.at(-1) ?? 'the page is not ready yet');
  return page;
}

async function stop(how) {
  await browser.close();
  how('blackbox');
  for (let i = 0; windows.count('blackbox') > 0; i++) {
    assert(i < 25, 'the app is still running');
    await sleep(200);
  }
  await sleep(1_500);
}

const headline = (page) => page.locator('h1').innerText();
const events = (page) => page.locator('main li:has(.time)').allInnerTexts();

async function waitForHeadline(page, wanted, seconds) {
  const end = Date.now() + seconds * 1_000;
  let seen;
  while ((seen = await headline(page)) !== wanted) {
    assert(Date.now() < end, `waited for "${wanted}", but it says "${seen}"`);
    await sleep(250);
  }
}

async function waitForEvent(page, wanted, seconds) {
  const end = Date.now() + seconds * 1_000;
  let seen;
  while (!(seen = await events(page)).some((e) => e.includes(wanted))) {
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

step('install');
const setup = join(process.env.PUBLIC, 'setup.exe');
copyFileSync(installer, setup);
const began = Date.now();
windows.run(setup, ['/S']);
console.log(`took ${((Date.now() - began) / 1_000).toFixed(1)} s`);
console.log(readdirSync(home));
assert(existsSync(program), 'the program is not where it should be');
assert(existsSync(join(startMenu, `${NAME}.lnk`)), 'there is no entry in the start menu');

step('first start');
let page = await start();
assert.equal(windows.owner('blackbox'), 'tester');
await sleep(2_000);
windows.photograph(join(pictures, '1-first-start.png'));
console.log(await headline(page));
// Nothing outside answers pings here, although web pages open.
await waitForHeadline(page, 'النت يعمل، لكن القياس محجوب', 60);
await page.screenshot({ path: join(pictures, '2-pings-blocked.png'), fullPage: true });
assert.deepEqual(await events(page), []);

step('starting it twice shows the same window');
windows.minimize('blackbox');
windows.start(program);
await sleep(3_000);
assert.equal(windows.count('blackbox'), 1);
assert.equal(windows.isMinimized('blackbox'), false, 'the window did not come back');

step('killed, and started on a route that answers');
await stop(windows.kill);
useLocalRoute();
page = await start();
await waitForHeadline(page, 'ممتاز', 20);
await waitForEvent(page, 'البرنامج أو الجهاز كان مغلقًا', 10);
await sleep(5_000);
await page.screenshot({ path: join(pictures, '3-healthy.png'), fullPage: true });
windows.photograph(join(pictures, '4-window.png'));

step('use of the machine');
const measure = (what) =>
  console.log(
    `${what}: the app ${windows.usage('blackbox', 15)}; its page ${windows.usage('msedgewebview2', 15)}`,
  );
measure('window open');
windows.minimize('blackbox');
await sleep(2_000);
measure('minimized');
windows.restore('blackbox');
await page.getByRole('switch').click();
await sleep(2_000);
assert.equal(await page.getByRole('switch').isChecked(), true);
measure('match mode');

step('the copied report');
await page.getByRole('button', { name: 'نسخ معلومات الفحص' }).click();
await page.getByRole('button', { name: 'نُسخت' }).waitFor({ timeout: 3_000 });
const report = windows.powershell('Get-Clipboard -Raw');
assert.match(report, /targets, last minute/);
console.log(report);

step('frozen for 8 seconds, like a computer that sleeps without notice');
windows.freeze('blackbox', 8);
await waitForEvent(page, 'الجهاز كان متوقفًا', 10);
await waitForHeadline(page, 'ممتاز', 10);

step('the network cable is pulled for 12 seconds');
windows.powershell(`
  $adapter = (Get-NetAdapter -Physical | Where-Object Status -eq 'Up' | Select-Object -First 1).Name
  Start-Process -WindowStyle Hidden powershell.exe -ArgumentList '-NoProfile', '-Command',
    "Disable-NetAdapter -Confirm:\`$false -Name '$adapter'; Start-Sleep 12; Enable-NetAdapter -Name '$adapter'"`);
await waitForHeadline(page, 'جهازك غير متصل بالشبكة', 15);
await page.screenshot({ path: join(pictures, '5-unplugged.png'), fullPage: true });
await waitForHeadline(page, 'ممتاز', 60);
await waitForEvent(page, 'انقطاع بين جهازك والراوتر', 20);
await page.screenshot({ path: join(pictures, '6-plugged-in-again.png'), fullPage: true });
console.log(await events(page));

step('closed with its button');
await stop(windows.close);

step('uninstall');
const uninstaller = join(home, 'uninstall.exe');
// The uninstaller moves itself away first, so it returns before it is done.
windows.run(uninstaller, ['/S']);
for (let i = 0; existsSync(program); i++) {
  assert(i < 50, 'the program is still there');
  await sleep(200);
}
assert(existsSync(join(data, 'blackbox.db')), 'the measurements must survive an uninstall');

step('its own log');
const log = readLog();
console.log(log);
assert.doesNotMatch(log, /panicked/);
console.log('\nEverything worked.');
process.exit(0);
