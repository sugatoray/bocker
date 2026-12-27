'use strict';

// Build the Bocker banner, an editable 1280x640 page, from docs/banner/:
// config.yaml (text), themes.json (colours) and banner-template.html (design).
// The design follows the banner of sugatoray/aiskills. It is a maintainer
// tool: nothing here ships in the npm package. Run it from the repository root:
//   npm run banner        write bocker-banner.html
//   npm run banner:check  exit 1 if the page or the PNG is out of date
//   npm run banner:png    also render banner_2x.png (needs Playwright)

const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const yaml = require('yaml');

const root = path.resolve(__dirname, '..');
const dir = path.join(root, 'docs', 'banner');
const PAGE = path.join(dir, 'bocker-banner.html');
const PNG = path.join(dir, 'banner_2x.png');
const INSTALL_LIMITS = { box: 3, chips: 2 };
const SHA_KEY = 'bocker:page-sha256';

const read = (name) => fs.readFileSync(path.join(dir, name), 'utf8');
const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const escapes = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => escapes[c]);

/** The config with `{name}` references filled in from package.json. */
function loadValues() {
  const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  const refs = {
    package_name: pkg.name,
    package_version: pkg.version,
    node_requires: pkg.engines.node.replace(/^>=\s*/, '≥ '),
    license: pkg.license,
    repo_url: pkg.repository.url.replace(/^git\+https:\/\//, '').replace(/\.git$/, ''),
  };
  const expand = (text) =>
    String(text).replace(/\{(\w+)\}/g, (_, key) => {
      if (!(key in refs)) throw new Error(`config.yaml: unknown reference {${key}}`);
      return refs[key];
    });
  return Object.fromEntries(
    Object.entries(yaml.parse(read('config.yaml'))).map(([key, value]) => [
      key,
      Array.isArray(value) ? value.map(expand) : expand(value),
    ]),
  );
}

/** Splits a trailing "# comment", with the spaces before it, from a command. */
function splitComment(command) {
  const match = /^(.*?\S)(\s+#.*)$/.exec(command);
  return match ? [match[1], match[2]] : [command, ''];
}

function installHtml({ install_style: style, install_commands: commands }) {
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
    return `            <div class="${row}"><span class="dollar">$</span><span data-edit>${esc(command)}${dimmed}</span></div>`;
  });
  return `          <div class="${box ? 'install install-box' : 'install-chips'}">\n${rows.join('\n')}\n          </div>`;
}

function terminalHtml(lines) {
  const html = lines.map((line) => {
    if (!line.startsWith('$ ')) return line && `<span class="o">${esc(line)}</span>`;
    const [command, comment] = splitComment(line.slice(2));
    const flags = esc(command).replace(/(?<= )--?[a-z][a-z-]*/g, '<span class="f">$&</span>');
    return `<span class="p">$</span> ${flags}${comment && `<span class="c">${esc(comment)}</span>`}`;
  });
  return [...html, '<span class="p">$</span> <span class="cursor"></span>'].join('\n');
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
    install_html: installHtml(values),
    terminal_html: terminalHtml(values.terminal_lines),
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
  fill.store_key = `bocker-banner:${sha256(put()).slice(0, 12)}`;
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

/** Records the page's hash in a PNG text chunk after IHDR, so `--check` can spot a stale image. */
function stampPng(png, sha) {
  const body = Buffer.from(`tEXt${SHA_KEY}\0${sha}`, 'latin1');
  const length = Buffer.alloc(4);
  length.writeUInt32BE(body.length - 4);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  const headerEnd = 8 + 12 + png.readUInt32BE(8);
  return Buffer.concat([png.subarray(0, headerEnd), length, body, crc, png.subarray(headerEnd)]);
}

async function renderPng(html) {
  let chromium;
  try {
    ({ chromium } = require('playwright'));
  } catch {
    throw new Error('--png needs Playwright: npm install -g playwright && npx playwright install chromium');
  }
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 2 });
    await page.goto(`${pathToFileURL(PAGE).href}?export`, { waitUntil: 'networkidle' });
    // Offline, the page would silently fall back to other fonts.
    const missing = await page.evaluate(async () => {
      await document.fonts.ready;
      const loaded = new Set([...document.fonts].filter((f) => f.status === 'loaded').map((f) => f.family));
      const names = [...loaded].map((name) => name.replaceAll('"', ''));
      return ['JetBrains Mono', 'Bricolage Grotesque', 'Public Sans'].filter((name) => !names.includes(name));
    });
    if (missing.length) throw new Error(`Fonts did not load from Google Fonts: ${missing.join(', ')}`);
    fs.writeFileSync(PNG, stampPng(await page.locator('#banner').screenshot(), sha256(html)));
  } finally {
    await browser.close();
  }
}

/** What is out of date, as messages; empty when the page and the PNG are current. */
function stale(html = render()) {
  const problems = [];
  if (!fs.existsSync(PAGE) || fs.readFileSync(PAGE, 'utf8') !== html)
    problems.push('bocker-banner.html is out of date');
  if (!fs.existsSync(PNG) || !fs.readFileSync(PNG).includes(`${SHA_KEY}\0${sha256(html)}`, 0, 'latin1')) {
    problems.push('banner_2x.png is out of date');
  }
  return problems;
}

async function main(args) {
  if (args.length > 1 || (args.length && !['--check', '--png'].includes(args[0]))) {
    throw new Error('Usage: node scripts/create-banner.cjs [--check | --png]');
  }
  const html = render();
  if (args[0] === '--check') {
    const problems = stale(html);
    if (problems.length) throw new Error(`${problems.join('\n')}\nRun npm run banner:png at the repository root.`);
    return;
  }
  fs.writeFileSync(PAGE, html);
  console.log(`Wrote ${path.relative(process.cwd(), PAGE)}`);
  if (args[0] === '--png') {
    await renderPng(html);
    console.log(`Wrote ${path.relative(process.cwd(), PNG)}`);
  }
}

if (require.main === module) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}

module.exports = { loadValues, render, stale };
