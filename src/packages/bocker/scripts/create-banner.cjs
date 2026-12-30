'use strict';

// Build the README banners, editable 1280x640 pages, from docs/banner/:
// config.yaml (the launcher's text), platform-packages.yaml (the companion
// packages' text), themes.json (colours) and banner-template.html (design).
// The design follows the banner of sugatoray/aiskills. It is a maintainer
// tool: nothing here ships in the npm packages. Run it from the repository root:
//   npm run banner        write the HTML pages
//   npm run banner:check  exit 1 if a page or a PNG is out of date
//   npm run banner:png    also render the PNGs that are out of date (needs Playwright)

const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const zlib = require('node:zlib');
const yaml = require('yaml');
const { folders } = require('./platform-packages.cjs');

const root = path.resolve(__dirname, '..');
const dir = path.join(root, 'docs', 'banner');
const companions = path.resolve(root, '..', '..', 'platform-packages');
const INSTALL_LIMITS = { box: 3, chips: 2 };
const SHA_KEY = 'bocker:page-sha256';

const read = (name) => fs.readFileSync(path.join(dir, name), 'utf8');
const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const escapes = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => escapes[c]);

/** The names of the packed files a package is for, without its notices. */
const contents = (pkg) =>
  pkg.files.filter(
    (file) => !/^(licenses|README\.md|CHANGELOG\.md|SECURITY\.md|THIRD_PARTY\.md)$|-LICENSE$/.test(file),
  );

/** `config` with its `{name}` references filled in from a package.json and `extra`. */
function expandValues(config, pkg, extra = {}) {
  const refs = {
    package_name: pkg.name,
    package_version: pkg.version,
    node_requires: pkg.engines?.node.replace(/^>=\s*/, '≥ '),
    license: pkg.license,
    repo_url: pkg.repository.url.replace(/^git\+https:\/\//, '').replace(/\.git$/, ''),
    ...extra,
  };
  const expand = (text) =>
    String(text).replace(/\{(\w+)\}/g, (_, key) => {
      if (refs[key] === undefined) throw new Error(`banner of ${pkg.name}: unknown reference {${key}}`);
      return refs[key];
    });
  const list = (items) => items.flatMap((item) => (item === '{contents}' ? contents(pkg) : expand(item)));
  return Object.fromEntries(
    Object.entries(config).map(([key, value]) => [key, Array.isArray(value) ? list(value) : expand(value)]),
  );
}

const manifest = (folder) => JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8'));

/** The launcher's banner text. */
const loadValues = () => ({
  ...expandValues(yaml.parse(read('config.yaml')), manifest(root)),
  file_name: 'bocker-banner',
});

/** Every banner: its text and the files it is written to. The launcher's comes first. */
function banners() {
  const base = yaml.parse(read('config.yaml'));
  const { hosts, groups, defaults } = yaml.parse(read('platform-packages.yaml'));
  const values = new Map();
  for (const { packages, ...group } of groups) {
    for (const [folder, entry] of Object.entries(packages)) {
      const own = typeof entry === 'string' ? {} : entry;
      if (typeof entry === 'string' && !hosts[entry]) throw new Error(`${folder}: unknown host ${entry}`);
      if (values.has(folder)) throw new Error(`${folder} has two banners`);
      const config = { ...base, ...defaults, ...group, ...own };
      const pkg = manifest(path.join(companions, folder));
      values.set(folder, { ...expandValues(config, pkg, { folder, ...hosts[entry] }), file_name: folder });
    }
  }
  const missing = folders().filter((folder) => !values.has(folder));
  if (missing.length) throw new Error(`platform-packages.yaml has no banner for: ${missing.join(', ')}`);
  return [
    { values: loadValues(), page: path.join(dir, 'bocker-banner.html'), png: path.join(dir, 'banner_2x.png') },
    ...[...values].map(([folder, text]) => ({
      values: text,
      page: path.join(dir, 'platform-packages', `${folder}.html`),
      png: path.join(dir, 'platform-packages', `${folder}_2x.png`),
    })),
  ];
}

/** Splits a trailing "# comment", with the spaces before it, from a command. */
function splitComment(command) {
  const match = /^(.*?\S)(\s+#.*)$/.exec(command);
  return match ? [match[1], match[2]] : [command, ''];
}

function installHtml({ install_style: style, install_commands: commands, prompt }) {
  const limit = INSTALL_LIMITS[style];
  if (!limit) throw new Error(`install_style must be box or chips, not ${style}`);
  if (!commands.length || commands.length > limit) {
    throw new Error(`install_style ${style} has room for 1 to ${limit} commands, not ${commands.length}`);
  }
  const box = style === 'box';
  const rows = commands.map((line) => {
    const [command, comment] = splitComment(line);
    const dimmed = comment && `<span class="cmt">${esc(comment)}</span>`;
    const row = box ? 'line' : 'install';
    return `            <div class="${row}"><span class="dollar">${esc(prompt)}</span><span data-edit>${esc(command)}${dimmed}</span></div>`;
  });
  return `          <div class="${box ? 'install install-box' : 'install-chips'}">\n${rows.join('\n')}\n          </div>`;
}

/** The badges; in the first one, the part before " · " is highlighted. */
function badgesHtml(badges) {
  return badges
    .map((badge, index) => (index ? esc(badge) : esc(badge).replace(/^.*?(?= · |$)/, '<b>$&</b>')))
    .map((html) => `            <span class="badge" data-edit>${html}</span>`)
    .join('\n');
}

function terminalHtml({ terminal_lines: lines, prompt }) {
  const start = `<span class="p">${esc(prompt)}</span> `;
  const html = lines.map((line) => {
    if (!line.startsWith('$ ')) return line && `<span class="o">${esc(line)}</span>`;
    const [command, comment] = splitComment(line.slice(2));
    const flags = esc(command).replace(/(?<= )--?[a-z][a-z-]*/g, '<span class="f">$&</span>');
    return `${start}${flags}${comment && `<span class="c">${esc(comment)}</span>`}`;
  });
  return [...html, `${start}<span class="cursor"></span>`].join('\n');
}

/** Each theme's banner colours; dark ink is for white backgrounds. */
function themesCss(themes) {
  return themes
    .flatMap(({ id, banner: b }) => {
      const scope = `  :root[data-skin="${id}"] #banner`;
      return [
        `${scope} { --bg: ${b.bg}; --term-bg: ${b.term}; --term-line: ${b.line}; }`,
        `${scope}:not(.ink-dark) { --teal: ${b.a}; --violet: ${b.b}; }`,
        `${scope}.ink-dark { --teal: ${b.darkInkA}; --violet: ${b.darkInkB}; }`,
        `${scope} .bg-glow { background: radial-gradient(620px 420px at 8% 0%, rgba(${b.glowA}, .22), transparent 70%), radial-gradient(560px 460px at 100% 100%, rgba(${b.glowB}, .20), transparent 70%); }`,
        `${scope} .term-body .p, ${scope.trim()} .install .dollar { color: ${b.a}; }`,
        `${scope} .term-body .cursor { background: ${b.a}; }`,
        `${scope} .mark { box-shadow: 0 10px 30px rgba(${b.glowA}, .25); }`,
      ];
    })
    .join('\n');
}

function themeMenuHtml(themes, current) {
  return themes
    .map(({ id, name, blurb, swatch }) => {
      const colours = swatch.map((colour) => `<i style="background:${colour}"></i>`).join('');
      return (
        `      <button class="skin-item" type="button" role="menuitemradio" data-skin="${id}" aria-checked="${id === current}">` +
        `<span class="sw" aria-hidden="true">${colours}</span><span class="nm">${esc(name)}</span>` +
        `<span class="ck" aria-hidden="true">✓</span><span class="ds">${esc(blurb)}</span></button>`
      );
    })
    .join('\n');
}

function render(values = loadValues()) {
  const themes = JSON.parse(read('themes.json'));
  if (!themes.some(({ id }) => id === values.theme)) throw new Error(`unknown theme: ${values.theme}`);
  const text = Object.entries(values).filter(([, value]) => !Array.isArray(value));
  const fill = {
    ...Object.fromEntries(text.map(([key, value]) => [key, esc(value)])),
    badges_html: badgesHtml(values.badges),
    package_html:
      values.package_label && `\n              <p class="package" data-edit>${esc(values.package_label)}</p>`,
    install_html: installHtml(values),
    terminal_html: terminalHtml(values),
    pills_html: values.features.map((name) => `            <span class="pill">${esc(name)}</span>`).join('\n'),
    skins_css: themesCss(themes),
    skin_menu_html: themeMenuHtml(themes, values.theme),
    theme_ids_json: JSON.stringify(themes.map(({ id }) => id)),
    theme_count: themes.length,
    store_key: '',
  };
  const template = read('banner-template.html');
  const put = () =>
    template.replace(/\{\{ (\w+) \}\}/g, (_, key) => {
      if (!(key in fill)) throw new Error(`banner-template.html: {{ ${key} }} has no value`);
      return fill[key];
    });
  // Browser edits are saved under the page's content, so a new design starts clean.
  fill.store_key = `${values.file_name}:${sha256(put()).slice(0, 12)}`;
  return put();
}

function crc32(data) {
  let crc = ~0;
  for (const byte of data) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return ~crc >>> 0;
}

function pngChunk(type, data) {
  const body = Buffer.concat([Buffer.from(type, 'latin1'), data]);
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, crc]);
}

/**
 * Records the page's hash in a PNG text chunk, so `--check` can spot a stale
 * image, and recompresses the pixels: Chromium favours speed, which makes the
 * file about 40% larger.
 */
function finishPng(png, sha) {
  const pixels = [];
  for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
    if (png.toString('latin1', at + 4, at + 8) === 'IDAT')
      pixels.push(png.subarray(at + 8, at + 8 + png.readUInt32BE(at)));
  }
  const headerEnd = 8 + 12 + png.readUInt32BE(8);
  return Buffer.concat([
    png.subarray(0, headerEnd),
    pngChunk('tEXt', Buffer.from(`${SHA_KEY}\0${sha}`, 'latin1')),
    pngChunk('IDAT', zlib.deflateSync(zlib.inflateSync(Buffer.concat(pixels)), { level: 9 })),
    pngChunk('IEND', Buffer.alloc(0)),
  ]);
}

async function renderPng(browser, { page: file, png, html }) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 2 });
  await page.goto(`${pathToFileURL(file).href}?export`, { waitUntil: 'networkidle' });
  const problems = await page.evaluate(async () => {
    await document.fonts.ready;
    const loaded = [...document.fonts].filter((f) => f.status === 'loaded').map((f) => f.family.replaceAll('"', ''));
    // Offline, the page would silently fall back to other fonts.
    const fonts = ['JetBrains Mono', 'Bricolage Grotesque', 'Public Sans'].filter((name) => !loaded.includes(name));
    // Text wider than its box is cut off or runs under the terminal.
    const wide = ['.left', '.term-body'].filter((selector) => {
      const box = document.querySelector(`#banner ${selector}`);
      const right = box.getBoundingClientRect().right;
      return (
        box.scrollWidth > box.clientWidth ||
        [...box.querySelectorAll('*')].some((el) => el.getBoundingClientRect().right > right + 1)
      );
    });
    return [...fonts.map((name) => `font ${name} did not load`), ...wide.map((name) => `text is too wide in ${name}`)];
  });
  if (problems.length) throw new Error(`${path.basename(file)}: ${problems.join(', ')}`);
  fs.writeFileSync(png, finishPng(await page.locator('#banner').screenshot(), sha256(html)));
  await page.close();
}

async function renderPngs(jobs) {
  let chromium;
  try {
    ({ chromium } = require('playwright'));
  } catch {
    throw new Error('--png needs Playwright: npm install -g playwright && npx playwright install chromium');
  }
  const browser = await chromium.launch();
  try {
    await Promise.all(jobs.map((job) => renderPng(browser, job)));
  } finally {
    await browser.close();
  }
}

const pageIsCurrent = ({ page, html }) => fs.existsSync(page) && fs.readFileSync(page, 'utf8') === html;
const pngIsCurrent = ({ png, html }) =>
  fs.existsSync(png) && fs.readFileSync(png).includes(`${SHA_KEY}\0${sha256(html)}`, 0, 'latin1');

/** The files that are out of date; empty when every page and PNG is current. */
function stale(all = banners()) {
  return all
    .map((banner) => ({ ...banner, html: render(banner.values) }))
    .flatMap((job) => [...(pageIsCurrent(job) ? [] : [job.page]), ...(pngIsCurrent(job) ? [] : [job.png])])
    .map((file) => path.basename(file));
}

async function main(args) {
  if (args.length > 1 || (args.length && !['--check', '--png'].includes(args[0]))) {
    throw new Error('Usage: node scripts/create-banner.cjs [--check | --png]');
  }
  if (args[0] === '--check') {
    const files = stale();
    if (files.length) {
      throw new Error(`Out of date: ${files.join(', ')}\nRun npm run banner:png at the repository root.`);
    }
    return;
  }
  const report = (file) => console.log(`Wrote ${path.relative(process.cwd(), file)}`);
  const jobs = banners().map((banner) => ({ ...banner, html: render(banner.values) }));
  fs.mkdirSync(path.join(dir, 'platform-packages'), { recursive: true });
  for (const job of jobs.filter((job) => !pageIsCurrent(job))) {
    fs.writeFileSync(job.page, job.html);
    report(job.page);
  }
  if (args[0] === '--png') {
    const pending = jobs.filter((job) => !pngIsCurrent(job));
    if (pending.length) await renderPngs(pending);
    for (const { png } of pending) report(png);
  }
}

if (require.main === module) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}

module.exports = { banners, loadValues, render, stale };
