// The colors of the terminal when it matches the app: those of the theme on show.

const TOKENS = ['console', 'text', 'muted', 'line', 'link', 'on', 'wait', 'danger', 'selected', 'accent'];
// What the page has no color for.
const LIGHT = { yellow: '#855600', blue: '#1a5fa8', magenta: '#7c3a9e', cyan: '#08695f' };
const DARK = { blue: '#7ab8f5', magenta: '#c9a6f2', cyan: '#74d5cb' };
const { dataset } = document.documentElement;

const parts = (color) => [1, 3, 5].map((at) => Number.parseInt(color.slice(at, at + 2), 16));
const hex = (rgb) => `#${rgb.map((part) => Math.round(part).toString(16).padStart(2, '0')).join('')}`;
const mix = (one, other, share) => {
  const rest = parts(other);
  return hex(parts(one).map((part, at) => part * share + rest[at] * (1 - share)));
};
const light = (color) =>
  parts(color)
    .map((part) => part / 255)
    .map((part) => (part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4))
    .reduce((sum, part, at) => sum + part * [0.2126, 0.7152, 0.0722][at], 0);
const contrast = (one, other) => {
  const [dark, bright] = [light(one), light(other)].sort((a, b) => a - b);
  return (bright + 0.05) / (dark + 0.05);
};

// The color, or the nearest one toward black or white with enough contrast.
function clear(color, ground, least) {
  const end = light(ground) > 0.18 ? '#000000' : '#ffffff';
  let found = color;
  for (let share = 0.95; contrast(found, ground) < least && share > 0; share -= 0.05) found = mix(color, end, share);
  return contrast(found, ground) < least ? end : found;
}

/** The contrast that text needs: that of the rest of the page. */
export const least = () => (dataset.contrast === 'high' ? 7 : 4.5);

function tokens() {
  const probe = document.body.appendChild(document.createElement('i'));
  const found = {};
  for (const name of TOKENS) {
    probe.style.color = `var(--${name})`;
    const { color } = getComputedStyle(probe);
    // A mix of two colors comes as `color(srgb .1 .2 .3)`.
    const size = color.startsWith('color(') ? 255 : 1;
    const rgb = color.match(/[\d.]+/g).slice(0, 3);
    found[name] = hex(rgb.map((part) => Math.min(255, part * size)));
  }
  probe.remove();
  return found;
}

// The dark colors of the theme, also while the page is light. Only the browser
// can work them out, so the page is dark until this returns, which is before
// anything is drawn.
function darkTokens() {
  const root = document.documentElement;
  const theme = dataset.theme;
  const dim = root.hasAttribute('data-dim');
  dataset.theme = 'dark';
  root.removeAttribute('data-dim');
  try {
    return tokens();
  } finally {
    dataset.theme = theme;
    root.toggleAttribute('data-dim', dim);
  }
}

/** The 21 colors of the theme on show, for a terminal. */
export function appColors(alwaysDark) {
  const dark = alwaysDark || dataset.theme === 'dark';
  const { look } = dataset;
  const t = alwaysDark ? darkTokens() : tokens();
  const own = {
    red: t.danger,
    green: look === 'lightsout-green' || look === 'evergreen' ? t.link : t.on,
    yellow: t.wait,
    ...(dark ? DARK : LIGHT),
  };
  if (look === 'lightsout') own.blue = t.link;
  if (look === 'lightsout-mint') own.cyan = t.link;
  const colors = {
    background: t.console,
    foreground: t.text,
    cursor: dark && look !== 'lightsout' ? t.accent : t.link,
    cursorAccent: t.console,
    selectionBackground: t.selected,
    black: dark ? t.line : t.text,
    white: dark ? t.text : t.muted,
    brightBlack: clear(t.muted, t.console, least()),
    brightWhite: t.text,
  };
  for (const [name, color] of Object.entries(own)) {
    colors[name] = clear(color, t.console, least());
    colors[`bright${name[0].toUpperCase()}${name.slice(1)}`] = mix(colors[name], t.text, 0.72);
  }
  return colors;
}

/** The page's tokens for the card around a terminal with colors of its own. */
export function cardColors({ background, foreground, cursor, green }) {
  const high = dataset.contrast === 'high';
  const line = mix(foreground, background, 0.22);
  const edge = high ? clear(line, background, 3) : line;
  return {
    '--console': background,
    '--text': clear(foreground, background, least()),
    '--muted': clear(mix(foreground, background, 0.8), background, least()),
    '--line': edge,
    '--edge': edge,
    '--edge-strong': edge,
    '--link': clear(cursor, background, 3),
    '--focus': clear(cursor, background, 3),
    '--on': clear(green, background, 3),
  };
}
