// How the terminal looks: quick picks, a dialog for the user's own theme, and
// the file that holds both. The server checks the file and fills in colours.

import { field, open, problem } from './dialog.js';
import { button, node } from './dom.js';
import { appColors, cardColors, least } from './terminal-colors.js';

const MAIN = [
  ['background', 'Background'],
  ['foreground', 'Text'],
  ['cursor', 'Cursor'],
  ['cursorAccent', 'Text under the cursor'],
  ['selectionBackground', 'Selection'],
];
const NAMES = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'];
const title = (text) => text[0].toUpperCase() + text.slice(1);
const NORMAL = NAMES.map((name) => [name, title(name)]);
const BRIGHT = NAMES.map((name) => [`bright${title(name)}`, `Bright ${name}`]);

let settings = null;
// Every picker on the page: the shell has a menu, and the settings have buttons.
const pickers = new Set();

const chosen = () => settings.themes.find((theme) => theme.name === settings.theme);

// Two themes have no colors of their own: they match the page, or its dark colors.
const colorsOf = (theme) => (theme.match ? appColors(theme.match === 'dark') : theme.colors);

// The tokens for the card around the terminal. One that matches the page needs none.
export const card = () => (!settings || chosen().match === 'app' ? {} : cardColors(colorsOf(chosen())));

// The options of xterm.js for the settings.
export function options() {
  const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
  return {
    cursorBlink: settings?.cursorBlink ?? !calm,
    cursorStyle: settings?.cursorStyle ?? 'block',
    fontFamily: settings?.fontFamily ?? getComputedStyle(document.documentElement).getPropertyValue('--mono'),
    fontSize: settings?.fontSize ?? 14,
    // Programs pick colors without knowing the page, so make faint ones stronger.
    // A theme that the user chose by name keeps its colors.
    minimumContrastRatio: settings && chosen().match ? least() : 1,
    theme: settings ? colorsOf(chosen()) : {},
  };
}

export async function load(api) {
  settings = await api.get('/api/terminal');
}

// A few lines in the theme's colours.
function sample(colors) {
  const word = (text, name) => {
    const element = node('span', {}, text);
    element.style.color = colors[name];
    return element;
  };
  const picked = word('selected', 'foreground');
  picked.style.background = colors.selectionBackground;
  const cursor = word('l', 'cursorAccent');
  cursor.style.background = colors.cursor;
  const element = node(
    'pre',
    { className: 'theme-sample', 'aria-hidden': 'true' },
    word('bocker', 'green'),
    ':',
    word('~/projects', 'blue'),
    '$ ',
    cursor,
    's ',
    picked,
    '\n',
    ...NAMES.flatMap((name) => [word(name, name), ' ']),
    '\n',
    ...NAMES.flatMap((name) => [word(name, `bright${title(name)}`), ' ']),
  );
  element.style.color = colors.foreground;
  element.style.background = colors.background;
  return element;
}

function customize(api) {
  const from = chosen();
  return open('Your own theme', (form, close) => {
    const colors = { ...colorsOf(from) };
    const preview = node('div', { className: 'theme-preview' }, sample(colors));
    const group = (name, entries) =>
      node(
        'fieldset',
        {},
        node('legend', {}, name),
        node(
          'div',
          { className: 'theme-colors' },
          ...entries.map(([key, label]) => {
            const [element, input] = field(label, { type: 'color', value: colors[key] });
            input.addEventListener('input', () => {
              colors[key] = input.value;
              preview.replaceChildren(sample(colors));
            });
            return element;
          }),
        ),
      );
    const [nameLabel, name] = field('Name', {
      required: true,
      maxLength: 40,
      value: from.match ? 'My theme' : from.builtIn ? `My ${from.name}` : from.name,
    });
    const [sizeLabel, fontSize] = field('Font size', {
      type: 'number',
      required: true,
      min: 8,
      max: 40,
      value: options().fontSize,
    });
    const cursorStyle = node(
      'select',
      {},
      ...['block', 'bar', 'underline'].map((style) => node('option', { value: style }, title(style))),
    );
    cursorStyle.value = options().cursorStyle;
    const error = problem();
    const save = async (change) => {
      error.textContent = '';
      try {
        settings = await api.post('/api/terminal', change);
        close(true);
      } catch (failure) {
        error.textContent = failure.message;
      }
    };
    const actions = node('div', { className: 'dialog-actions' });
    if (!from.builtIn)
      actions.append(button('Delete this theme', 'danger', () => save({ theme: null, themes: { [from.name]: null } })));
    actions.append(
      button('Cancel', 'secondary', () => close(false)),
      node('button', { className: 'button button-primary' }, 'Save and use'),
    );
    form.append(
      nameLabel,
      preview,
      group('Main colors', MAIN),
      group('Colors that programs use', NORMAL),
      group('Bright colors', BRIGHT),
      node('div', { className: 'pair' }, sizeLabel, node('label', {}, 'Cursor shape', cursorStyle)),
      node(
        'p',
        { className: 'muted' },
        'You can also edit the file, which has more settings, such as the font: ',
        node('code', {}, settings.path),
      ),
      error,
      actions,
    );
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      const own = name.value.trim();
      save({
        theme: own,
        fontSize: fontSize.valueAsNumber,
        cursorStyle: cursorStyle.value,
        themes: { [own]: colors },
      });
    });
  });
}

// Shows the settings with `draw`, and changes them. `draw` runs again when they
// or the colors of the page may have changed.
function follow(api, draw) {
  const error = problem();

  function redraw() {
    if (!settings) return;
    draw();
    error.textContent = settings.error ? `${settings.error}. The terminal uses the default look until then.` : '';
  }

  const update = () => {
    for (const one of pickers) one();
  };

  async function change(action) {
    try {
      settings = await action();
      update();
    } catch (failure) {
      redraw();
      error.textContent = failure.message;
    }
  }

  // The user may have edited the file, so look again on coming back.
  const again = () => change(() => api.get('/api/terminal'));
  pickers.add(redraw);
  window.addEventListener('focus', again);
  document.addEventListener('bocker-colors', redraw);
  return {
    error,
    start() {
      redraw();
      again();
    },
    choose: (theme) => change(() => api.post('/api/terminal', { theme })),
    async customize() {
      if (await customize(api)) update();
    },
    leave() {
      pickers.delete(redraw);
      window.removeEventListener('focus', again);
      document.removeEventListener('bocker-colors', redraw);
    },
  };
}

// The small menu in the bar of the shell. `apply` gives the terminal its look.
export function menu(api, apply) {
  const select = node('select', { ariaLabel: 'Terminal theme' });
  const { error, start, choose, leave, ...more } = follow(api, () => {
    const names = settings.themes.map(({ name }) => name);
    if (names.join('\n') !== [...select.options].map(({ value }) => value).join('\n'))
      select.replaceChildren(...names.map((name) => node('option', { value: name }, name)));
    select.value = settings.theme;
    apply();
  });
  select.addEventListener('change', () => choose(select.value));
  return { select, customize: button('Customize…', 'secondary', more.customize), error, start, leave };
}

// The themes as buttons, for the settings.
export function picker(api) {
  const picks = node('div', { className: 'themes', role: 'group', 'aria-label': 'Terminal theme' });
  const { error, start, choose, leave, ...more } = follow(api, () => {
    const focused = picks.contains(document.activeElement);
    picks.replaceChildren(
      ...settings.themes.map((theme) => {
        const colors = colorsOf(theme);
        const dots = ['foreground', 'red', 'green', 'blue'].map((colour) => {
          const dot = node('i', {});
          dot.style.background = colors[colour];
          return dot;
        });
        const swatch = node('span', { className: 'swatch', 'aria-hidden': 'true' }, ...dots);
        swatch.style.background = colors.background;
        const pick = button('', 'secondary', () => choose(theme.name));
        pick.append(swatch, theme.name);
        pick.setAttribute('aria-pressed', String(theme.name === settings.theme));
        return pick;
      }),
      button('Customize…', 'secondary', more.customize),
    );
    if (focused) picks.querySelector('[aria-pressed="true"]').focus();
  });
  start();
  return { element: node('div', {}, picks, error), leave };
}
