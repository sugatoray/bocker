// How the terminal looks: quick picks, a dialog for the user's own theme, and
// the file that holds both. The server checks the file and fills in colours.

import { field, open, problem } from './dialog.js';
import { button, node } from './dom.js';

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
// Every picker on the page: the shell has one, and the settings another.
const pickers = new Set();

const chosen = () => settings.themes.find((theme) => theme.name === settings.theme);

// The options of xterm.js for the settings.
export function options() {
  const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
  return {
    cursorBlink: settings?.cursorBlink ?? !calm,
    cursorStyle: settings?.cursorStyle ?? 'block',
    fontFamily: settings?.fontFamily ?? getComputedStyle(document.documentElement).getPropertyValue('--mono'),
    fontSize: settings?.fontSize ?? 14,
    theme: settings ? chosen().colors : {},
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
    const colors = { ...from.colors };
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
      value: from.builtIn ? `My ${from.name}` : from.name,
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

// The quick picks. `apply` runs when the look may have changed.
export function picker(api, apply = () => {}) {
  const error = problem();
  const picks = node('div', { className: 'themes', role: 'group', 'aria-label': 'Terminal theme' });

  function draw() {
    const focused = picks.contains(document.activeElement);
    picks.replaceChildren(
      ...settings.themes.map(({ name, colors }) => {
        const dots = ['foreground', 'red', 'green', 'blue'].map((colour) => {
          const dot = node('i', {});
          dot.style.background = colors[colour];
          return dot;
        });
        const swatch = node('span', { className: 'swatch', 'aria-hidden': 'true' }, ...dots);
        swatch.style.background = colors.background;
        const pick = button('', 'secondary', () => change(() => api.post('/api/terminal', { theme: name })));
        pick.append(swatch, name);
        pick.setAttribute('aria-pressed', String(name === settings.theme));
        return pick;
      }),
      button('Customize…', 'secondary', async () => {
        if (await customize(api)) update();
      }),
    );
    if (focused) picks.querySelector('[aria-pressed="true"]').focus();
    error.textContent = settings.error ? `${settings.error}. The terminal uses the default look until then.` : '';
  }

  const redraw = () => {
    draw();
    apply();
  };
  const update = () => {
    for (const one of pickers) one();
  };

  async function change(action) {
    try {
      settings = await action();
      update();
    } catch (failure) {
      error.textContent = failure.message;
    }
  }

  // The user may have edited the file, so look again on coming back.
  const again = () => change(() => api.get('/api/terminal'));
  pickers.add(redraw);
  window.addEventListener('focus', again);
  if (settings) draw();
  again();
  return {
    element: node('div', {}, picks, error),
    leave() {
      pickers.delete(redraw);
      window.removeEventListener('focus', again);
    },
  };
}
