// Writes THIRD-PARTY-NOTICES.txt: the licenses of everything that is part of the finished app.
// Run it after a dependency has changed: node tools/notices.mjs
import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const cargo = (...args) =>
  execFileSync('cargo', args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28 });

const target = ['--target', 'x86_64-pc-windows-msvc'];
const shipped = new Set(
  cargo('tree', ...target, '-e', 'normal', '--prefix', 'none', '-p', 'lagsight', '-p', 'lagsight-traffic')
    .split('\n')
    .map((line) => line.split(' ').slice(0, 2).join(' '))
    .filter(Boolean),
);
const metadata = JSON.parse(
  cargo('metadata', '--format-version', '1', '--filter-platform', target[1]),
);

const texts = (folder) =>
  readdirSync(folder)
    .filter((name) => /^(licen[cs]e|copying|notice|unlicense|ofl)/i.test(name))
    .map((name) => join(folder, name))
    .filter((path) => statSync(path).isFile())
    .sort()
    .map((path) => readFileSync(path, 'utf8').replace(/\r/g, '').trim());

const parts = metadata.packages
  .filter((part) => part.source && shipped.has(`${part.name} v${part.version}`))
  .map((part) => ({
    name: `${part.name} ${part.version}`,
    license: part.license ?? 'see below',
    from: part.repository ?? `https://crates.io/crates/${part.name}`,
    texts: texts(dirname(part.manifest_path)),
  }));
for (const name of ['svelte', '@tauri-apps/api', '@fontsource/ibm-plex-sans-arabic']) {
  const folder = join(root, 'ui/node_modules', name);
  const about = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
  parts.push({
    name: `${name} ${about.version}`,
    license: about.license,
    from: `https://www.npmjs.com/package/${name}`,
    texts: texts(folder),
  });
}
parts.sort((a, b) => (a.name < b.name ? -1 : 1));

// Many of them come with the very same text.
const users = new Map();
for (const part of parts)
  for (const text of part.texts) users.set(text, [...(users.get(text) ?? []), part.name]);

const line = '='.repeat(80);
const out = [
  'Lagsight contains the following software and fonts of others, unchanged. Each line names the',
  'license and the place where the source is. The texts of the licenses follow.',
  '',
  ...parts.map((part) => `${part.name} | ${part.license} | ${part.from}`),
];
for (const [text, names] of users) out.push('', line, names.join(', '), line, '', text);
writeFileSync(join(root, 'THIRD-PARTY-NOTICES.txt'), `${out.join('\n')}\n`);

const without = parts.filter((part) => part.texts.length === 0);
console.log(`${parts.length} parts, ${users.size} texts, without a text of their own:`);
for (const part of without) console.log(`  ${part.name} | ${part.license}`);
