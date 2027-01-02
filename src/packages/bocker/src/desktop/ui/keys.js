// The keyboard shortcuts of Panes, and the bar at the bottom that lists them.
// The other themes have none. A key presses a button on the page: `keyed`
// gives an element its key, and the row that has the focus comes first.

import { open } from './dialog.js';
import { node } from './dom.js';

const main = document.querySelector('#main');
const nav = document.querySelector('#nav');
const bar = document.querySelector('#keys');

const usable = (item) => !item.disabled && item.checkVisibility();
const rows = () => [...main.querySelectorAll('.table tbody tr')];
const row = () => document.activeElement?.closest?.('.table tbody tr');
const sections = () => [...nav.querySelectorAll('.nav-section:not(.nav-outside)')];
// The tenth section has the key 0, as on a keyboard.
const numbers = () => (sections().length > 9 ? '1-9 0' : `1-${sections().length}`);
const search = () => main.querySelector('input[type="search"]');

// The elements with a key that works now, one for each key.
function actions() {
  const found = new Map();
  const outside = [...main.querySelectorAll('[data-key]')].filter((item) => !item.closest('tr'));
  for (const item of [...(row()?.querySelectorAll('[data-key]') ?? []), ...outside]) {
    if (usable(item) && !found.has(item.dataset.key)) found.set(item.dataset.key, item);
  }
  return found;
}

function shortcuts() {
  return [
    ...(rows().length ? [['j k', 'choose a row']] : []),
    ...[...actions()].map(([key, item]) => [key, item.dataset.does || item.textContent.toLowerCase()]),
    ...(search() ? [['/', 'search']] : []),
    [numbers(), 'sections'],
    ['t', 'light or dark'],
    ['?', 'all keys'],
  ];
}

const item = ([key, text]) => node('span', {}, node('kbd', {}, key), ` ${text}`);

let drawn = '';
function draw() {
  bar.hidden = nav.hidden || document.documentElement.dataset.look !== 'panes';
  if (bar.hidden) return;
  const list = shortcuts();
  if (`${list}` === drawn) return;
  drawn = `${list}`;
  bar.replaceChildren(...list.map(item));
}

function help() {
  open('Keyboard shortcuts', (form) => {
    form.method = 'dialog';
    form.append(
      node('p', { className: 'muted' }, 'These work in the Panes theme. Those for a row need a row that you chose.'),
      node(
        'dl',
        { className: 'all-keys' },
        ...[
          ['j k', 'choose the next or the previous row, as ↓ and ↑ do'],
          ['Enter', 'open or press what has the focus'],
          ['s', 'start or stop a container'],
          ['l', "open a container's log"],
          ['d', 'delete, after a question'],
          ['r', 'run an image'],
          ['n', 'run a new container, or create a volume or a network'],
          ['p', 'pull an image'],
          ['x', 'start or stop the VM'],
          ['c', 'copy the report of Diagnostics'],
          ['/', 'search'],
          [numbers(), 'go to a section'],
          ['m', 'fold or unfold the menu'],
          ['t', 'switch between light and dark'],
        ].flatMap(([key, text]) => [node('dt', {}, node('kbd', {}, key)), node('dd', {}, text)]),
      ),
      node('div', { className: 'dialog-actions' }, node('button', { className: 'button button-primary' }, 'Done')),
    );
  });
}

// Chooses the row above or below: its first link or button gets the focus.
function move(step) {
  const all = rows();
  if (!all.length) return false;
  const now = all.indexOf(row());
  const next = now < 0 ? (step > 0 ? 0 : all.length - 1) : Math.min(Math.max(now + step, 0), all.length - 1);
  const target = all[next].querySelector('a, button:not(:disabled)');
  target?.focus();
  target?.closest('tr').scrollIntoView({ block: 'nearest' });
  return true;
}

function press(key) {
  if (key === 'j' || key === 'ArrowDown') return move(1);
  if (key === 'k' || key === 'ArrowUp') return move(-1);
  if (key === '?') return help() || true;
  let target = actions().get(key);
  if (key === '/') {
    search()?.focus();
    return Boolean(search());
  }
  if (key === 't') target = document.querySelector('[data-theme-toggle]');
  if (key === 'm') target = nav.querySelector('.nav-toggle');
  if (/^[0-9]$/.test(key)) target = sections()[(Number(key) || 10) - 1];
  target?.click();
  return Boolean(target);
}

document.addEventListener('keydown', (event) => {
  // A narrow page has no bar, and so no shortcuts.
  if (!bar.checkVisibility() || event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
  // Typing stays typing, and a dialog or the VM's shell has its own keys.
  if (document.querySelector('dialog[open]') || event.target.closest('input, textarea, select, .vm-shell')) return;
  // The arrows scroll a log.
  if (event.key.startsWith('Arrow') && event.target.closest('[tabindex]')) return;
  // A key that is held down moves, and does nothing else twice.
  if (event.repeat && !['j', 'k', 'ArrowDown', 'ArrowUp'].includes(event.key)) return;
  if (press(event.key)) event.preventDefault();
});

document.addEventListener('bocker-look', draw);
document.addEventListener('focusin', draw);
document.addEventListener('focusout', () => setTimeout(draw));
new MutationObserver(draw).observe(document.querySelector('.frame'), {
  attributes: true,
  attributeFilter: ['hidden', 'disabled'],
  childList: true,
  subtree: true,
});
