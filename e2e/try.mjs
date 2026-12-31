// Installs the finished app on a real Windows and uses it the way a person would.
//   node e2e/try.mjs <installer.exe> <folder for pictures> [installer of an older version]
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { networkInterfaces } from 'node:os';
import { join, resolve } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { setTimeout as sleep } from 'node:timers/promises';
import { Worker } from 'node:worker_threads';
import { chromium } from 'playwright-core';
import * as windows from './windows.mjs';

const [installer, pictures, older] = process.argv.slice(2).map((p) => resolve(p));
const NAME = 'Lagsight';
const PORT = 9222;
const profile = windows.createUser();
const home = join(profile, 'AppData/Local', NAME);
const program = join(home, 'lagsight.exe');
const data = join(profile, 'AppData/Local/net.lagsight.desktop');
const startMenu = join(profile, 'AppData/Roaming/Microsoft/Windows/Start Menu/Programs');
mkdirSync(pictures, { recursive: true });
windows.openWebViews(PORT);

const readLog = () => {
  const file = join(data, 'lagsight.log');
  return existsSync(file) ? readFileSync(file, 'utf8') : 'it wrote no log';
};
const lastInLog = (what) =>
  readLog()
    .match(new RegExp(`.*${what}.*`, 'g'))
    ?.at(-1);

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
    // Whatever is still open would only make the next steps fail too.
    await page?.keyboard.press('Escape').catch(() => {});
  }
}
/**
 * Starts the desktop and waits until it has been there for a while. That of the test machines often
 * ends by itself about 60 seconds after its start, with an error in the taskbar of Windows.
 */
async function startDesktop(tries = 5) {
  for (let i = 1; ; i++) {
    console.log(windows.startDesktop());
    await sleep(65_000);
    const end = windows.endOfDesktop();
    if (!end) return;
    console.log(`the desktop ended by itself while ${windows.count('lagsight')} of ours ran. ${end}`);
    assert(i < tries, 'the desktop does not last');
  }
}

let desktopsLost = 0;
/**
 * The desktop of a test machine has ended by itself before, and nobody can see an icon without it.
 * Once is forgiven, but never in silence: the app could be the reason. Returns whether it is new.
 */
function keepDesktop() {
  const end = windows.endOfDesktop();
  if (!end) return false;
  desktopsLost += 1;
  console.log(`THE DESKTOP IS GONE. ${end}`);
  assert(desktopsLost < 2, 'the desktop has ended again');
  console.log(windows.startDesktop());
  return true;
}
/** Looks at the icon beside the clock. Nothing else has to wait for that. */
const checkIcon = (says, picture, seconds = 15) =>
  step(`the icon: ${says}`, async () => {
    // The taskbar shows itself long before it takes icons.
    if (keepDesktop()) seconds = 90;
    let seen;
    const began = Date.now();
    while (!(seen = windows.iconSays()).endsWith(says)) {
      assert(Date.now() < began + seconds * 1_000, `the icon says "${seen}"`);
    }
    console.log(`"${seen}" after ${((Date.now() - began) / 1_000).toFixed(1)} s`);
    windows.photograph(join(pictures, picture));
  });
setTimeout(() => {
  console.log('This takes far too long.');
  process.exit(1);
}, 28 * 60_000).unref();

async function until(what, seconds, isTrue) {
  const end = Date.now() + seconds * 1_000;
  while (!(await isTrue())) {
    assert(Date.now() < end, `waited ${seconds} s until ${what}`);
    await sleep(200);
  }
}

// ---- the page ----------------------------------------------------------------------------------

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
  page.setDefaultTimeout(10_000);
  await page.locator('h1').waitFor();
}

async function start(title = NAME) {
  console.log(`the window is there after ${windows.start(program, title)} ms`);
  await connect();
  await sleep(500);
  console.log(lastInLog('ready after') ?? lastInLog('page ready') ?? 'the page is not ready yet');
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

/** The page as large as the window would like to be, sharp enough to look at closely. */
async function save(name) {
  const session = await page.context().newCDPSession(page);
  const show = async (width) => {
    const screen = { width, height: 800, deviceScaleFactor: 2, mobile: false };
    await session.send('Emulation.setDeviceMetricsOverride', screen);
    await sleep(300);
  };
  // In the smallest window there must be room for everything too.
  await show(720);
  const over = await page.evaluate(() => {
    const { scrollWidth, clientWidth } = document.documentElement;
    return scrollWidth - clientWidth;
  });
  await show(1040);
  // Playwright's own picture would forget about the screen.
  const { data: picture } = await session.send('Page.captureScreenshot');
  writeFileSync(join(pictures, name), picture, 'base64');
  await session.send('Emulation.clearDeviceMetricsOverride');
  await session.detach();
  assert.equal(over, 0, `${name}: ${over} px stick out of the smallest window`);
}

/** What the page itself is told. */
const ask = (what, how) =>
  page.evaluate(([what, how]) => window.__TAURI_INTERNALS__.invoke(what, how), [what, how]);
const status = () => ask('status');
const button = (name) => page.getByRole('button', { name });
const toggle = (name) => page.getByRole('switch', { name });
/** The part of the page with this heading. */
const part = (id) => page.locator(`section[aria-labelledby=${id}]`);
/** What is said about the moment that was picked in the timeline. */
const look = () => part('timeline').locator('.look');
/** Text without the invisible marks around names in another script. */
const plain = async (thing) => (await thing.innerText()).replace(/[\u2066-\u2069]/g, '');
/** Waits until the page has stopped to scroll. */
const calm = () => sleep(1_000);

/** The two halves of a long sentence stand on lines of their own. */
const headline = async () =>
  (await page.locator('h1').innerText()).trim().replace(/\s*\n\s*/, '، ');
const events = () => part('events').locator('li').allInnerTexts();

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

// ---- the measurements --------------------------------------------------------------------------

/** What is stored so far. The last seconds are still in memory. */
function stored(sql) {
  const db = new DatabaseSync(join(data, 'lagsight.db'), { readOnly: true });
  try {
    return db.prepare(sql).all();
  } finally {
    db.close();
  }
}

/** Devices that always answer, because nothing outside this machine answers pings here. */
function useLocalRoute(router = '127.0.0.1') {
  const db = new DatabaseSync(join(data, 'lagsight.db'));
  db.exec('UPDATE targets SET active = 0 WHERE id > 1');
  const insert = db.prepare(
    'INSERT INTO targets (role, name, address, answers_ping, position, active) VALUES (?, ?, ?, 1, ?, 1)',
  );
  insert.run('router', 'الراوتر', router, 1);
  insert.run('provider', 'MikroTik', '127.0.0.2', 2);
  insert.run('internet', 'Cloudflare', '127.0.0.3', 3);
  insert.run('internet', 'Google', '127.0.0.4', 4);
  db.exec("INSERT OR REPLACE INTO settings VALUES ('route_confirmed', '1')");
  db.close();
}

/** The longest time without a single measurement of the router since then, in seconds. */
function longestPause(since) {
  const times = stored(`SELECT ts FROM samples WHERE ts >= ${since} AND target IN
    (SELECT id FROM targets WHERE active = 1 AND role = 'router') ORDER BY ts`).map((r) => r.ts);
  assert(times.length > 5, `only ${times.length} measurements`);
  const pauses = times.map((at, i) => at - (times[i - 1] ?? at));
  const longest = Math.max(...pauses);
  if (longest > 1_500) {
    const ended = times[pauses.indexOf(longest)];
    const [{ late }] = stored(`SELECT max(late_ms) AS late FROM loads WHERE ts >= ${since}`);
    console.log(`a pause until ${new Date(ended).toISOString()}, ${late} ms without a processor`);
  }
  return longest / 1_000;
}

// ---- the visit ---------------------------------------------------------------------------------

const install = (file) => {
  const setup = join(process.env.PUBLIC, 'setup.exe');
  copyFileSync(file, setup);
  const began = Date.now();
  windows.run(setup, ['/S']);
  console.log(`took ${((Date.now() - began) / 1_000).toFixed(1)} s`);
};
const isGone = () => windows.count('lagsight') === 0;
const measure = (what, names = ['lagsight', 'msedgewebview2']) =>
  console.log(`${what}: ${windows.usage(names, 20)}`);
async function kill() {
  await browser?.close();
  windows.kill('lagsight');
  await until('it is gone', 5, isGone);
}

// Nothing of the app is on this machine yet.
await step('an ordinary desktop', async () => {
  await startDesktop();
  windows.photograph(join(pictures, 'desktop.png'));
});

let known = 0;
if (older) {
  await step('an older version measures for a while', async () => {
    install(older);
    console.log(windows.versionOf(program));
    windows.start(program, NAME);
    await sleep(3_000);
    await kill();
    // The new version recognises the network of before by its router.
    useLocalRoute(windows.gateway());
    windows.start(program, NAME);
    await until('it has stored something', 30, () => {
      [{ known }] = stored('SELECT count(*) known FROM samples');
      return known > 0;
    });
  });
}

await step(older ? 'install the new one while it runs' : 'install', async () => {
  install(installer);
  console.log(windows.versionOf(program), readdirSync(home));
  assert(existsSync(program), 'the program is not where it should be');
  assert(existsSync(join(startMenu, `${NAME}.lnk`)), 'there is no entry in the start menu');
  assert(isGone(), 'the older one still runs');
});

if (older) {
  await step('it goes on where the older one stopped, and asks nothing again', async () => {
    await start();
    // Nobody has chosen a language yet, so it is that of this Windows.
    await waitForHeadline('Excellent', 20);
    const [{ kept }] = stored('SELECT count(*) kept FROM samples');
    assert(known > 0 && kept >= known, `${kept} of ${known} measurements are left`);
    console.log(await events());
    // What the older one has measured is in the timeline.
    const [{ begun }] = stored('SELECT min(ts) begun FROM samples');
    const now = Date.now();
    const { points } = await ask('timeline', { from: now - 10 * 60_000, to: now, step: 1_000 });
    console.log(
      `${points.length} steps, the first ${Math.round((now - points[0].at) / 1_000)} s ago`,
    );
    assert(points[0].at < begun + 10_000, 'the timeline does not know what was before');
    await part('timeline').scrollIntoViewIfNeeded();
    await calm();
    await save('upgraded.png');
    await kill();
  });

  await step('another network has a route of its own', async () => {
    const change = (sql) => {
      const db = new DatabaseSync(join(data, 'lagsight.db'));
      db.exec(sql);
      db.close();
    };
    const [{ mark }] = stored('SELECT mark FROM networks WHERE id = 1');
    assert.match(mark, /^[0-9a-f]{16}$/, 'Windows did not say who the router is');
    assert.equal(stored('SELECT * FROM networks').length, 1);
    // As if all that had been measured somewhere else.
    change("UPDATE networks SET mark = 'elsewhere' WHERE id = 1");
    await start();
    const { route_confirmed, settled } = await status();
    assert.deepEqual({ route_confirmed, settled }, { route_confirmed: false, settled: true });
    await button('Confirm the route').waitFor({ timeout: 5_000 });
    assert.equal(await button('Not now').count(), 0, 'it asks everything again');
    await save('another-network.png');
    await kill();
    assert.equal(stored('SELECT * FROM networks').length, 2);
    // And back again.
    change(`UPDATE networks SET mark = 'there' WHERE id = 2;
      UPDATE networks SET mark = '${mark}' WHERE id = 1`);
    await start();
    await waitForHeadline('Excellent', 20);
    assert.equal((await status()).route_confirmed, true);
    await kill();
    // From here on it is new on this machine.
    for (const end of ['', '-wal', '-shm'])
      rmSync(join(data, `lagsight.db${end}`), { force: true });
  });
}

await step('first start, in the language of this Windows', async () => {
  await start();
  assert.equal(windows.owner('lagsight'), 'tester');
  windows.photograph(join(pictures, 'first-start.png'));
  console.log(await headline());
  const again = button(/^(Search|Check) again$/);
  await again.and(page.locator(':enabled')).waitFor({ timeout: 40_000 });
  console.log(await headline());
  await save('first-start-page.png');
  await button('Not now').click();
});

await step('everything in English', async () => {
  const noArabic = async () => {
    const left = await page.evaluate(() =>
      document.body.innerText.split('\n').filter((line) => /[\u0600-\u06ff]/.test(line)),
    );
    assert.deepEqual(left, []);
  };
  await button('Settings').click();
  await save('english-settings.png');
  const kind = page.getByRole('combobox', { name: 'Connection type' });
  assert.equal(await kind.inputValue(), 'unknown');
  await button('Simulate faults').click();
  await button('Line down').click();
  const where = 'the problem is on the line to the provider';
  await until('the cut cable is found', 25, async () =>
    (await page.locator('h1').innerText()).replace(/\s+/g, ' ').includes(`and ${where}`),
  );
  await sleep(1_200);
  await save('english-cut-line.png');
  const steps = page.locator('.advice').first().locator('.do');
  assert.equal(await steps.count(), 3);
  assert.match(await steps.first().innerText(), /^Unplug the modem and the router/);
  await noArabic();
  await checkIcon(`Simulation: Your internet is down, and ${where}`, 'icon-english.png');
  assert(windows.overlay(), 'the simulation does not show the small window');
  await button('Settings').click();
  await kind.selectOption('fiber');
  await until('the fault has the name of the line', 5, async () =>
    (await page.locator('h1').innerText()).replace(/\s+/g, ' ').includes('on the fiber line'),
  );
  await save('english-fiber.png');
  assert.match(await page.locator('.advice').first().innerText(), /Check the fiber/);
  // The settings name every language in its own words.
  await page.keyboard.press('Escape');
  await noArabic();
  await button('Settings').click();
  await kind.selectOption('unknown');
  await page.keyboard.press('Escape');
  await until('the line has no name again', 5, async () =>
    (await page.locator('h1').innerText()).replace(/\s+/g, ' ').includes(where),
  );
  await part('timeline').scrollIntoViewIfNeeded();
  await calm();
  await save('english-timeline.png');
  const match = part('match');
  await match.getByRole('button', { name: 'All matches' }).click();
  await match.locator('.older button').nth(1).click();
  await sleep(300);
  assert.equal(
    await plain(match.locator('.big')),
    '5 lag moments, 4 of them between the router and the provider gateway',
  );
  await match.scrollIntoViewIfNeeded();
  await calm();
  await save('english-match.png');
  await page.getByRole('button', { name: 'Download on your PC', exact: true }).click();
  await page.evaluate(() => scrollTo(0, 0));
  await until('there is a program to pause', 25, async () =>
    (await page.locator('.advice').first().innerText()).includes('steam.exe'),
  );
  await sleep(1_200);
  await save('english-advice.png');
  await page.locator('.advice').first().getByRole('button', { name: 'Task Manager' }).click();
  await until('Windows shows the Task Manager', 15, () => windows.count('Taskmgr') > 0);
  windows.kill('Taskmgr');
  await button('End the simulation').click();
  await button('End the simulation').waitFor({ state: 'detached', timeout: 3_000 });
});

await step('it speaks Arabic if one wants', async () => {
  await button('Settings').click();
  await page.getByText('العربية', { exact: true }).click();
  await button('الإعدادات').waitFor();
  await until('the window has its name', 5, () => windows.isVisible(NAME));
  await button('ليس الآن').click();
});

await step('pings are blocked here, although web pages open', async () => {
  const said = new Set();
  const end = Date.now() + 60_000;
  while (!said.has('القياس محجوب، والإنترنت يعمل')) {
    assert(Date.now() < end, `it only said ${[...said]}`);
    said.add(await headline());
    const faults = (await events()).filter((e) => !e.includes('كان مغلقًا'));
    assert.deepEqual(faults, []);
    await sleep(250);
  }
  console.log([...said]);
  await save('pings-blocked.png');
});

await step('starting it twice shows the same window', async () => {
  windows.minimize(NAME);
  assert.equal(windows.isMinimized(NAME), true);
  windows.start(program, NAME);
  await sleep(1_500);
  assert.equal(windows.count('lagsight'), 1);
  assert.equal(windows.isMinimized(NAME), false, 'the window did not come back');
});

await step('killed, and started on a route that answers', async () => {
  await kill();
  await sleep(1_500);
  useLocalRoute();
  await start();
  await waitForHeadline('ممتاز', 20);
  await waitForEvent('البرنامج أو الجهاز كان مغلقًا', 10);
  await sleep(5_000);
  await save('healthy.png');
  windows.photograph(join(pictures, 'window.png'));
});

await checkIcon(`${NAME}: ممتاز`, 'icon.png');

await step('the desktop starts anew', () => startDesktop());
// The taskbar shows itself long before it takes icons.
await checkIcon(`${NAME}: ممتاز`, 'icon-again.png', 90);

await step('use of the machine', async () => {
  await toggle('وضع المباراة').click();
  await sleep(1_000);
  assert.equal(await toggle('وضع المباراة').isChecked(), true);
  await browser.close();
  try {
    assert.equal(await pageIsHidden(), false);
    measure('match mode');
    windows.minimize(NAME);
    await sleep(2_000);
    assert.equal(await pageIsHidden(), true, 'the page does not rest');
    measure('match mode, minimized');
    windows.restore(NAME);
    await sleep(1_000);
    assert.equal(await pageIsHidden(), false, 'the page still rests');
  } finally {
    windows.restore(NAME);
    await connect();
    await toggle('وضع المباراة').click();
  }
});

const GAME = join(process.env.PUBLIC, 'Overwatch.exe');
const OTHER = join(process.env.PUBLIC, 'cs2.exe');
const F8 = 0x77;
const inTheMiddle = ({ x, y, width, height }) => ({ x: x + (width >> 1), y: y + (height >> 1) });
/** Where a window of any size stands between the left edge of the screen and the right one. */
const along = ({ x, width }) => x / (1920 - width);
let spot;
/** Presses the key, and returns whether that was taken for a moment of lag. */
async function pressed() {
  const before = (await status()).moment?.at ?? 0;
  const at = Date.now();
  windows.press(F8);
  await sleep(1_000);
  const after = (await status()).moment?.at ?? 0;
  if (after > before) console.log(`noted ${after - at} ms after the script had started`);
  return after > before;
}

await step('the small window can be moved, without a game too', async () => {
  assert.equal(windows.overlay(), null);
  await button('الإعدادات').click();
  await button('تغيير مكان النافذة الصغيرة').click();
  await until('the small window is there', 5, () => windows.overlay());
  const before = windows.overlay();
  assert.equal(before.x + before.width, 1920, 'it does not begin at the right edge');
  windows.drag(inTheMiddle(before), { x: 300, y: 200 }, join(pictures, 'overlay-dragged.png'));
  await sleep(1_000);
  const after = windows.overlay();
  console.log(before, after);
  const { x, y } = inTheMiddle(after);
  assert(Math.abs(x - 300) < 20 && Math.abs(y - 200) < 20);
  spot = after;
  await button('اسحبها الآن').click();
  await until('the small window is gone', 3, () => !windows.overlay());
  await page.keyboard.press('Escape');
});

await step('match mode comes with the game, and the small window with it', async () => {
  windows.buildGame(GAME);
  assert.equal(await toggle('وضع المباراة').isChecked(), false);
  windows.startGame(GAME);
  await until('match mode is on', 6, () => toggle('وضع المباراة').isChecked());
  await page.getByText('Overwatch تعمل الآن').waitFor({ timeout: 2_000 });
  await until('the small window is there', 3, () => windows.overlay());
  const now = windows.overlay();
  console.log(now);
  assert(Math.abs(along(now) - along(spot)) < 0.01 && now.y === spot.y, 'it forgot its place');
  await sleep(2_000);
  windows.photograph(join(pictures, 'overlay.png'));
});

await step('the key marks a moment while the game is in front', async () => {
  assert(await pressed(), 'the key did nothing');
  windows.photograph(join(pictures, 'overlay-noted.png'));
  await waitForEvent('لحظة تأخّر', 10);
  await sleep(3_500);
  windows.photograph(join(pictures, 'overlay-reason.png'));
  const moment = part('events').locator('li').filter({ hasText: 'لحظة تأخّر' }).first();
  await moment.getByRole('button', { name: 'التفاصيل' }).click();
  await sleep(400);
  await save('moment.png');
});

await step('another window gets neither the small window nor the key', async () => {
  windows.start(program, NAME);
  await until('the small window is gone', 5, () => !windows.overlay());
  windows.photograph(join(pictures, 'overlay-hidden.png'));
  assert.equal(await pressed(), false, 'the key belongs to the other window now');
});

await step('match mode goes with the game', async () => {
  windows.kill('Overwatch');
  await until('match mode is off', 6, async () => !(await toggle('وضع المباراة').isChecked()));
  assert.equal(windows.overlay(), null);
});

await step('a game that lets nobody have hotkeys', async () => {
  windows.startGame(GAME, ['greedy']);
  await until('the small window is there', 8, () => windows.overlay());
  await sleep(1_000);
  assert(await pressed(), 'the key did nothing');
  console.log(lastInLog('does not report') ?? 'Windows reports the key all the same');
  await sleep(4_000);
  assert(await pressed(), 'the key did nothing the second time');
  await browser.close();
  measure('during play');
  await connect();
});

await step('over another game there is nothing', async () => {
  windows.kill('Overwatch');
  await page.getByText('Overwatch تعمل الآن').waitFor({ state: 'hidden', timeout: 15_000 });
  copyFileSync(GAME, OTHER);
  windows.startGame(OTHER);
  await page.getByText('Counter-Strike 2 تعمل الآن').waitFor({ timeout: 15_000 });
  await page.getByText('يُقاس الإنترنت وحده').waitFor({ timeout: 5_000 });
  await sleep(4_000);
  assert(await toggle('وضع المباراة').isChecked(), 'match mode did not come');
  assert.equal(windows.overlay(), null);
  assert.equal(await pressed(), false, 'the key is not wanted here');
  await save('other-game.png');
  windows.kill('cs2');
  await page.getByText('Counter-Strike 2 تعمل الآن').waitFor({ state: 'hidden', timeout: 15_000 });
  windows.startGame(GAME, ['greedy']);
  await page.getByText('Overwatch تعمل الآن').waitFor({ timeout: 15_000 });
  await sleep(3_000);
});

await step('the small window waits for trouble if one wants', async () => {
  await button('الإعدادات').click();
  await page.getByText('عند المشكلة', { exact: true }).click();
  // This machine stands still for a moment now and then, and that counts as trouble for a while.
  await until('the small window is gone', 40, () => !windows.overlay());
  await page.getByText('دائمًا', { exact: true }).click();
  await until('the small window is back', 3, () => windows.overlay());
  await page.keyboard.press('Escape');
});

await step('match mode goes with this game too', async () => {
  windows.kill('Overwatch');
  await until('match mode is off', 6, async () => !(await toggle('وضع المباراة').isChecked()));
});

await step('what was played is looked at', async () => {
  // Nobody listened to the packets of the game, so this is about the whole time.
  await page.getByText('انتهى اللعب').waitFor({ timeout: 5_000 });
  await save('played.png');
  await button('التحليل').click();
  const match = part('match');
  await match.getByRole('heading', { name: 'آخر جلسة لعب' }).waitFor();
  await calm();
  console.log(await match.innerText());
  await save('match.png');
  // This machine stands still for a moment now and then, which counts as well.
  assert.match(await match.locator('.big').innerText(), /^(لحظتا تأخّر|\d+ لحظات تأخّر)/);
  assert.equal(await match.getByText('ضغطت المفتاح').count(), 2);

  await match.getByRole('button', { name: 'كل الجلسات (2)' }).click();
  await match.locator('.older button').last().click();
  await match.getByRole('heading', { name: 'جلسة لعب سابقة' }).waitFor();
  console.log(await match.locator('.big').innerText());
  await match.getByRole('button', { name: 'كل الجلسات (2)' }).click();
  await match
    .getByRole('button', { name: /ضغطت المفتاح/ })
    .last()
    .click();
  await look()
    .getByRole('heading', { name: /لحظة تأخّر/ })
    .waitFor();
  await calm();
  console.log(await look().innerText());
  await save('match-lag.png');
});

await step('any moment of the timeline can be clicked', async () => {
  await look().getByRole('button', { name: 'إغلاق' }).click();
  await look().waitFor({ state: 'detached' });
  const plot = page.locator('.plot');
  await part('timeline').getByRole('button', { name: '10 دقائق' }).click();
  await sleep(500);
  const { width } = await plot.boundingBox();
  await plot.click({ position: { x: width * 0.02, y: 60 } });
  await look().waitFor();
  console.log(await look().innerText());
  assert.equal(await look().locator('tbody tr').count(), 4);
  await plot.press('+');
  await plot.press('+');
  await calm();
  await save('timeline.png');
  await plot.press('Escape');
  await look().waitFor({ state: 'detached' });
  await part('timeline').getByRole('button', { name: '10 دقائق' }).click();
  await page.evaluate(() => scrollTo(0, 0));
});

await step('the simulation leaves the real log alone', async () => {
  const faults = () => stored('SELECT * FROM incidents');
  const before = faults();
  const since = Date.now();
  await button('الإعدادات').click();
  await save('settings.png');
  await button('محاكاة الأعطال').click();
  const line = 'في الخط إلى المزوّد';
  for (const [scenario, says, picture] of [
    ['خط ضعيف', `المشكلة ${line}`, 'weak-line'],
    ['خط مقطوع', `الإنترنت مقطوع، والمشكلة ${line}`, 'cut-line'],
    ['بطء عند المزوّد', 'المشكلة من المزوّد', 'slow-provider'],
    ['تعطّل الـDNS', 'المواقع لا تُفتح، والمشكلة من الـDNS', 'names-fail'],
    ['صفحة تسجيل دخول', 'الشبكة تطلب تسجيل الدخول', 'sign-in'],
    ['سكون الجهاز', 'لا توجد بيانات بعد', 'sleep'],
    ['الإنترنت سليم', 'ممتاز', 'fine-again'],
  ]) {
    await button(scenario).click();
    await waitForHeadline(says, 25);
    await sleep(1_200);
    await save(`simulated-${picture}.png`);
    if (picture === 'slow-provider') {
      await checkIcon(`محاكاة: ${says}`, 'icon-simulated.png');
      assert(windows.overlay(), 'the simulation does not show the small window');
    }
  }
  // It has a day behind it, with matches in it.
  await part('timeline').scrollIntoViewIfNeeded();
  await calm();
  await save('simulated-timeline.png');
  const match = part('match');
  await match.getByRole('button', { name: 'كل المباريات' }).click();
  await match.locator('.older button').nth(1).click();
  await sleep(300);
  const conclusion = '5 لحظات تأخّر، 4 منها بين الراوتر والـMikroTik';
  assert.equal(await plain(match.locator('.big')), conclusion);
  await match.scrollIntoViewIfNeeded();
  await calm();
  await save('simulated-match.png');
  await button('إنهاء المحاكاة').click();
  await button('إنهاء المحاكاة').waitFor({ state: 'detached', timeout: 3_000 });
  await waitForHeadline('ممتاز', 5);
  await sleep(10_000);
  assert.deepEqual(faults(), before);
  const pause = longestPause(since);
  console.log(`the real measurements never paused for more than ${pause} s`);
  assert(pause < 2.5);
});

await step('the copied report', async () => {
  await button('الإعدادات').click();
  await button('نسخ معلومات الفحص').click();
  await button('نُسخت المعلومات').waitFor({ timeout: 3_000 });
  const report = windows.powershell('Get-Clipboard -Raw');
  console.log(report);
  assert.match(report, /targets, last minute/);
});

await step('it starts with Windows if one wants', async () => {
  assert.equal(windows.startsWithWindows(NAME), '');
  await toggle('التشغيل مع ويندوز').click();
  await sleep(500);
  assert.equal(await toggle('التشغيل مع ويندوز').isChecked(), true);
  const command = windows.startsWithWindows(NAME);
  console.log(command);
  assert.equal(command.toLowerCase(), `"${program}" --background`.toLowerCase());
  await page.keyboard.press('Escape');
});

await step('frozen for 8 seconds, like a computer that sleeps without notice', async () => {
  windows.freeze('lagsight', 8);
  await waitForEvent('الجهاز كان متوقفًا', 10);
  await waitForHeadline('ممتاز', 10);
});

await step('the network cable is pulled for 25 seconds', async () => {
  console.log(windows.adapters());
  windows.unplug(25);
  const outage = 'انقطاع بين جهازك والراوتر';
  const running = (event) => event.includes('مستمر');
  await waitForHeadline('جهازك غير متصل بالشبكة', 15);
  await waitForEvent(outage, 2, running);
  await sleep(2_000);
  await save('unplugged.png');
  assert.match(await page.locator('main').innerText(), /الكبل مفصول/);
  await checkIcon(`${NAME}: جهازك غير متصل بالشبكة`, 'icon-unplugged.png');
  await waitForHeadline('ممتاز', 60);
  await waitForEvent(outage, 2, (event) => !running(event));
  // The log also says what to do about it.
  const told = part('events').locator('li').filter({ hasText: outage }).first();
  await told.getByRole('button', { name: 'التفاصيل' }).click();
  await waitForEvent('ابدأ بهذا: ', 2, (event) => event.includes(outage));
  await save('plugged-in-again.png');
  console.log(await events());
});

await step('an event leads to its moment in the timeline', async () => {
  const open = async (what) => {
    const event = part('events').locator('li').filter({ hasText: what }).first();
    await event.getByTitle('عرض في الخط الزمني').click();
    await look()
      .getByRole('heading', { name: new RegExp(what) })
      .waitFor();
    await calm();
    console.log(await look().innerText());
  };
  const all = part('events').getByRole('button', { name: 'عرض الكل' });
  if (await all.count()) await all.click();
  await open('انقطاع بين جهازك والراوتر');
  await save('timeline-outage.png');
  await open('الجهاز كان متوقفًا');
  assert.match(await look().innerText(), /هذه الفترة لا تُحسب عطلًا/);
  await save('timeline-gap.png');
  await look().getByRole('button', { name: 'إغلاق' }).click();
  await page.evaluate(() => scrollTo(0, 0));
});

const END = 'إنهاء البرنامج وإيقاف القياس';
let closed;
await step('closing the window explains itself once, and the measurements go on', async () => {
  windows.close(NAME);
  await button('فهمت، أغلق النافذة').waitFor({ timeout: 5_000 });
  await sleep(300);
  await save('closing.png');
  assert.equal(windows.isVisible(NAME), true);
  closed = Date.now();
  await button('فهمت، أغلق النافذة').click();
  await until('the window is gone', 5, () => !windows.isVisible(NAME));
  await browser.close();
  await until('the browser is gone', 10, () => windows.count('msedgewebview2') === 0);
  assert.equal(windows.count('lagsight'), 1);
  await sleep(3_000);
  measure('in the background', ['lagsight']);
});

await step('the menu of the icon', async () => {
  if (keepDesktop()) await sleep(60_000);
  const offers = windows.openMenu();
  windows.photograph(join(pictures, 'menu.png'));
  assert.deepEqual(offers, [
    `${NAME}: ممتاز`,
    `افتح ${NAME}`,
    'وضع المباراة',
    'النافذة الصغيرة فوق اللعبة',
    'التشغيل مع ويندوز',
    END,
  ]);
  windows.choose('وضع المباراة');
  await sleep(2_000);
  measure('match mode, in the background', ['lagsight']);
  windows.pointAtIcon();
  measure('with the mouse on the icon', ['lagsight']);
});

await step('the icon brings the window back', async () => {
  console.log(`the window is there after ${windows.openWithIcon(NAME)} ms`);
  await connect();
  await sleep(1_000);
  console.log(lastInLog('page ready'));
  assert.equal(await toggle('وضع المباراة').isChecked(), true, 'the menu did not work');
  await toggle('وضع المباراة').click();
  windows.photograph(join(pictures, 'window-again.png'));
  const pause = longestPause(closed);
  console.log(`it never paused for more than ${pause} s while the window was closed`);
  assert(pause < 2.5);
});

await step('closed without a question, and ended from the menu', async () => {
  windows.close(NAME);
  await until('the window is gone', 5, () => !windows.isVisible(NAME));
  await browser.close();
  assert.equal(windows.count('lagsight'), 1);
  windows.openMenu();
  windows.choose(END);
  await until('it is gone', 5, isGone);
});

await step('started by Windows while the taskbar is busy, it stays in the background', async () => {
  windows.keepBusy('explorer', 16);
  await sleep(4_000);
  const since = Date.now();
  windows.startInBackground(program, ['--background']);
  await sleep(14_000);
  assert.equal(windows.count('lagsight'), 1);
  assert.equal(windows.isVisible(NAME), false);
  assert.equal(windows.count('msedgewebview2'), 0);
  assert(longestPause(since) < 2.5);
  console.log(lastInLog('in the background'));
  // A second start by Windows is no reason to open the window either.
  windows.startInBackground(program, ['--background']);
  await sleep(6_000);
  assert.equal(windows.count('lagsight'), 1);
  assert.equal(windows.isVisible(NAME), false, 'nobody asked for the window');
});
await checkIcon(`${NAME}: ممتاز`, 'icon-late.png', 40);

// ---- the optional service ----------------------------------------------------------------------

const SERVICE = 'LagsightTraffic';
const serviceFolder = join(process.env.ProgramFiles, 'Lagsight');
const isInstalled = () =>
  windows.service(SERVICE) !== '' && existsSync(join(serviceFolder, 'lagsight-traffic.exe'));
const leftNothing = () => windows.service(SERVICE) === '' && !existsSync(serviceFolder);

// Windows notes these packets like all others, although they never leave this machine.
const addresses = Object.values(networkInterfaces()).flat();
const { address } = addresses.find((a) => a.family === 'IPv4' && !a.internal);
const server = new Worker(new URL('server.mjs', import.meta.url), { workerData: address });
server.unref();
const [port] = await once(server, 'message');
const serverAddress = `${address}:${port}`;

await step('the service is offered during play, and Windows is told no', async () => {
  windows.start(program, NAME);
  await connect();
  // One that hangs, as after a crash, and the one that is played.
  windows.startGame(GAME);
  windows.startGame(GAME, [`server=${serverAddress}`]);
  await button('ما هي؟').waitFor({ timeout: 10_000 });
  await sleep(1_000);
  await save('service-offered.png');
  await button('ما هي؟').click();
  await sleep(400);
  await save('service-asks.png');
  await button('تثبيت الخدمة').click();
  await page.getByText('ينتظر ويندوز موافقتك').waitFor({ timeout: 3_000 });
  windows.refuse();
  // Whoever says no gets the first answer. Here the question goes away without one.
  const answer = page.getByText(/لم يتغير شيء|لم ينجح ذلك/);
  await answer.waitFor({ timeout: 30_000 }).catch((error) => {
    console.log(`still open: ${windows.questions()}`);
    throw error;
  });
  await save('service-refused.png');
  console.log(lastInLog('the service was not'));
  assert(leftNothing());
});

await step('it is installed from the page, and finds the server of the game', async () => {
  await kill();
  console.log(`what the app may do without asking: ${windows.letBecomeAdministrator()}`);
  await start();
  await button('ما هي؟').click();
  await button('تثبيت الخدمة').click();
  const began = Date.now();
  await page.getByText('لا تحتاج أن تفعل شيئًا آخر').waitFor({ timeout: 40_000 });
  console.log(`installed after ${Date.now() - began} ms`);
  assert(isInstalled());
  await save('service-installed.png');
  await button(/^إغلاق$/).click();
  await until('the service is heard', 15, async () => (await status()).listening.state === 'works');
  await until('the server is known', 20, async () => (await status()).server !== null);
  console.log(`the server is known after ${Date.now() - began} ms`);
  await sleep(3_000);
  const now = await status();
  console.log(now.server, now.load);
  assert.equal(now.server.address, serverAddress);
  assert(now.server.received > 40 && now.server.sent > 40);
  assert.equal(now.load.exact, true);
  await waitForHeadline('ممتاز', 10);
  await page.getByText('الطريق سليم من جهازك إلى خادم اللعبة').waitFor({ timeout: 3_000 });
  await button('القياسات بالأرقام').click();
  await sleep(400);
  await page.locator('table').last().scrollIntoViewIfNeeded();
  await save('service-works.png');
});

await step('a server that stands still for half a second again and again', async () => {
  server.postMessage(true);
  const began = Date.now();
  await until('the way to the server is blamed', 60, async () => {
    const { finding } = await status();
    return finding?.kind === 'stall';
  });
  console.log(`"${await headline()}" after ${((Date.now() - began) / 1_000).toFixed(1)} s`);
  await sleep(10_000);
  const now = await status();
  console.log(await headline(), now.finding, now.server);
  assert.match(await headline(), /خادم اللعبة/);
  assert(Math.abs(now.finding.stall_ms - 500) < 120, `${now.finding.stall_ms} ms`);
  await save('service-stalls.png');
  // Only the game is behind it.
  windows.minimize(NAME);
  await until('the small window is there', 5, () => windows.overlay());
  await sleep(1_000);
  windows.photograph(join(pictures, 'overlay-stalls.png'));
  windows.restore(NAME);
  server.postMessage(false);
  await waitForHeadline('ممتاز', 90);
  await waitForEvent('خادم اللعبة', 5);
  console.log(await events());
});

await step('use of the machine with the service', async () => {
  await browser.close();
  measure('during play', ['lagsight', 'lagsight-traffic']);
  await connect();
});

await step('it goes with the game', async () => {
  windows.kill('Overwatch');
  await until('nobody listens', 8, async () => (await status()).listening.state === 'off');
  assert.equal(windows.service(SERVICE), 'Running', 'it is gone before anybody could play again');
  await until('it ends by itself', 40, () => windows.service(SERVICE) === 'Stopped');
  await sleep(10_000);
  const matches = stored('SELECT * FROM matches ORDER BY start');
  console.log(matches, stored('SELECT count(*) seconds FROM traffic'));
  assert.equal(matches.at(-1).server, serverAddress);
});

await step('the server that stood still is what was wrong in the match', async () => {
  const match = part('match');
  await match.getByRole('heading', { name: 'آخر مباراة' }).waitFor({ timeout: 35_000 });
  await match.scrollIntoViewIfNeeded();
  await calm();
  console.log(await match.innerText());
  await save('match-server.png');
  assert.match(await match.locator('.big').innerText(), /خادم اللعبة/);
  await match.locator('ol button').first().click();
  await look().waitFor();
  await calm();
  console.log(await look().innerText());
  await save('match-server-lag.png');
  await look().getByRole('button', { name: 'إغلاق' }).click();
});

await step('it is removed in the settings', async () => {
  await button('الإعدادات').click();
  await page.getByText('مثبّتة، وتعمل أثناء اللعب فقط').waitFor({ timeout: 3_000 });
  await button('خدمة توقيت الحزم').click();
  await button('إزالة الخدمة').click();
  await page.getByText('أُزيلت الخدمة').waitFor({ timeout: 40_000 });
  await save('service-removed.png');
  assert(leftNothing(), 'something was left behind');
  await button(/^إغلاق$/).click();
});

// ---- a newer version ---------------------------------------------------------------------------

await step('it is the newest version so far', async () => {
  await button('الإعدادات').click();
  await button('البحث عن إصدار جديد').click();
  await page.getByText('لديك أحدث إصدار').waitFor({ timeout: 20_000 });
  await save('newest.png');
  await page.keyboard.press('Escape');
});

await step('it updates itself, but only to what was published', async () => {
  const certificate = windows.pretendToBeGithub('Only-Here-1');
  const script = join(import.meta.dirname, 'github.mjs');
  const github = spawn(process.execPath, [script, certificate, 'Only-Here-1', installer], {
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  try {
    github.stdout.on('data', (text) => process.stdout.write(text));
    await once(github.stdout, 'data');
    // The one that runs still knows where the real one is.
    await kill();
    await start();
    await button('الإعدادات').click();
    await button('البحث عن إصدار جديد').click();
    await button(/^التحديث إلى/).waitFor({ timeout: 20_000 });
    await page.keyboard.press('Escape');
    const offer = page.locator('section[aria-labelledby=update]');
    await offer.waitFor({ timeout: 3_000 });
    await save('update.png');

    await button('تحديث الآن').click();
    await offer.getByText('لا يطابق الملف المنشور').waitFor({ timeout: 30_000 });
    await save('update-damaged.png');
    assert(!existsSync(join(data, 'updates')), 'the wrong file was kept');

    const before = windows.idOf('lagsight');
    const [{ known }] = stored('SELECT count(*) known FROM samples');
    const began = Date.now();
    await button('حاول من جديد').click();
    let now;
    await until('the new version runs', 90, () => {
      now = windows.idOf('lagsight');
      return now !== '' && now !== before;
    });
    console.log(`${before} became ${now} after ${((Date.now() - began) / 1_000).toFixed(1)} s`);
    windows.photograph(join(pictures, 'updated.png'));
    await browser.close().catch(() => {});
    await connect();
    await waitForHeadline('ممتاز', 20);
    assert.equal(windows.owner('lagsight'), 'tester');
    const [{ kept }] = stored('SELECT count(*) kept FROM samples');
    assert(kept >= known, `${kept} of ${known} measurements are left`);
    await save('updated-page.png');
  } finally {
    github.kill();
    windows.leaveGithubAlone();
  }
});

// ---- the end -----------------------------------------------------------------------------------

await step('uninstalled while it runs', async () => {
  await browser.close();
  windows.powershell(`Start-Process -Wait '${join(home, 'lagsight-traffic.exe')}' install`);
  assert(isInstalled());
  // The uninstaller moves itself away first, so it returns before it is done.
  windows.run(join(home, 'uninstall.exe'), ['/S']);
  await until('the program is gone', 10, () => !existsSync(program));
  assert(isGone());
  await until('its folder is gone', 5, () => !existsSync(home));
  assert.equal(windows.startsWithWindows(NAME), '', 'Windows would still try to start it');
  assert(existsSync(join(data, 'lagsight.db')), 'the measurements must survive an uninstall');
  assert(isInstalled(), 'without a window nobody was asked about the service');
});

await step('uninstalled by hand, and the service with it', async () => {
  install(installer);
  windows.startInBackground(join(home, 'uninstall.exe'), []);
  console.log(windows.answer('^(إزالة|Uninstall)$', join(pictures, 'uninstall.png')));
  console.log(windows.answer('^(Yes|نعم)$', join(pictures, 'uninstall-service.png')));
  await until('the service is gone', 30, () => windows.service(SERVICE) === '');
  console.log(windows.answer('^(إغلاق|Close)$', join(pictures, 'uninstalled.png')));
  assert(!existsSync(program));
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
