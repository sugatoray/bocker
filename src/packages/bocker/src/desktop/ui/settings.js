// The dialog behind the gear: the theme of the page, and on macOS and Windows
// that of the terminal. theme.js does what the page's theme needs. Last, where
// the sign-in of My registry has its help.

import { open } from './dialog.js';
import { node } from './dom.js';
import { helpPlace, moveHelp, PLACES } from './sign-in.js';
import { picker } from './terminal-themes.js';

const LOOKS = [
  ['lightsout', 'Lights Out'],
  ['lightsout-green', 'Lights Out Green'],
  ['lightsout-mint', 'Lights Out Mint'],
  ['evergreen', 'Evergreen'],
  ['panes', 'Panes, with keyboard shortcuts'],
];
const COLORS = [
  ['light', 'Light'],
  ['dark', 'Dark'],
  ['system', 'Same as the system'],
];

// The legend stays outside the grid: WebKit can give it a cell of its own there.
const group = (legend, ...parts) =>
  node('fieldset', { className: 'theme-choice' }, node('legend', {}, legend), node('div', {}, ...parts));

const choice = (legend, name, options, ...more) =>
  group(
    legend,
    ...options.map(([value, text]) => node('label', {}, node('input', { type: 'radio', name, value }), text)),
    ...more,
  );

const slider = (text, name, least, most) =>
  node(
    'label',
    { className: 'amount' },
    node('span', {}, text),
    node('small', { 'aria-hidden': 'true' }, least),
    node('input', { type: 'range', name, min: 0, max: 100, step: 10 }),
    node('small', { 'aria-hidden': 'true' }, most),
  );

const contrast = () =>
  group(
    'Accessibility',
    node(
      'label',
      { className: 'switch' },
      node('span', {}, 'High contrast', node('small', {}, 'A thin line around every part, and stronger text.')),
      node('input', { type: 'checkbox', role: 'switch', name: 'contrast' }),
    ),
    slider('Amount of contrast', 'contrast-level', 'Softer', 'Stronger'),
  );

export function settings(api, terminal) {
  const closed = open('Settings', (form, _close, dialog) => {
    form.method = 'dialog';
    form.append(
      choice('Theme', 'look', LOOKS),
      choice('Colors', 'theme', COLORS, slider('Brightness of the light page', 'brightness', 'Dimmer', 'Brighter')),
      contrast(),
    );
    if (terminal) {
      const look = picker(api);
      form.append(node('h3', {}, 'Terminal'), look.element);
      dialog.addEventListener('close', look.leave);
    }
    const place = choice('Help on the sign-in page', 'help', PLACES);
    for (const option of place.querySelectorAll('input')) option.checked = option.value === helpPlace();
    place.addEventListener('change', (event) => moveHelp(event.target.value));
    form.append(
      place,
      node('div', { className: 'dialog-actions' }, node('button', { className: 'button button-primary' }, 'Done')),
    );
  });
  window.bockerTheme.connect();
  return closed;
}
