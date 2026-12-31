// The dialog behind the gear: the theme of the page, and on macOS and Windows
// that of the terminal. theme.js does what the page's theme needs.

import { open } from './dialog.js';
import { node } from './dom.js';
import { picker } from './terminal-themes.js';

const THEMES = [
  ['light', 'Light'],
  ['dark', 'Dark'],
  ['system', 'Same as the system'],
];

export function settings(api, terminal) {
  const closed = open('Settings', (form, _close, dialog) => {
    form.method = 'dialog';
    form.append(
      node(
        'fieldset',
        { className: 'theme-choice' },
        node('legend', {}, 'Theme'),
        ...THEMES.map(([value, text]) =>
          node('label', {}, node('input', { type: 'radio', name: 'theme', value }), text),
        ),
      ),
    );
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
