// The dialog behind the gear: the theme of the page, and on macOS and Windows
// that of the terminal. theme.js does what the page's theme needs.

import { open } from './dialog.js';
import { node } from './dom.js';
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

const choice = (legend, name, options) =>
  node(
    'fieldset',
    { className: 'theme-choice' },
    node('legend', {}, legend),
    ...options.map(([value, text]) => node('label', {}, node('input', { type: 'radio', name, value }), text)),
  );

export function settings(api, terminal) {
  const closed = open('Settings', (form, _close, dialog) => {
    form.method = 'dialog';
    form.append(choice('Theme', 'look', LOOKS), choice('Colors', 'theme', COLORS));
    if (terminal) {
      const look = picker(api);
      form.append(node('h3', {}, 'Terminal'), look.element);
      dialog.addEventListener('close', look.leave);
    }
    form.append(
      node('div', { className: 'dialog-actions' }, node('button', { className: 'button button-primary' }, 'Done')),
    );
  });
  window.bockerTheme.connect();
  return closed;
}
