// The parts of a dialog.

import { node } from './dom.js';

let last = 0;

// Opens a dialog with a form. `close` resolves the promise it returns with.
export function open(title, build) {
  return new Promise((resolve) => {
    last += 1;
    const id = `dialog-${last}`;
    const form = node('form', {}, node('h2', { id }, title));
    const dialog = node('dialog', { 'aria-labelledby': id }, form);
    let result;
    const close = (value) => {
      result = value;
      dialog.close();
    };
    dialog.addEventListener('close', () => {
      dialog.remove();
      resolve(result);
    });
    build(form, close, dialog);
    document.body.append(dialog);
    dialog.showModal();
  });
}

export function field(label, properties, tag = 'input') {
  const input = node(tag, { autocomplete: 'off', spellcheck: false, ...properties });
  return [node('label', {}, label, input), input];
}

export function problem() {
  return node('p', { className: 'error', role: 'alert' });
}
