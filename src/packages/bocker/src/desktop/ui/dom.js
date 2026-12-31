// Helpers the sections share. Text always goes in as text, never as HTML:
// container names, labels and log lines come from anywhere.

export function node(tag, properties = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(properties)) {
    if (name.includes('-') || name === 'role') element.setAttribute(name, value);
    else element[name] = value;
  }
  element.append(...children);
  return element;
}

export function button(text, kind, action, label) {
  const element = node('button', { type: 'button', className: `button button-${kind}` }, text);
  if (label) element.setAttribute('aria-label', label);
  element.addEventListener('click', () => action(element));
  return element;
}

// The key that presses `element` in Panes (keys.js), and what it does there.
export function keyed(key, element, does = '') {
  element.dataset.key = key;
  if (does) element.dataset.does = does;
  return element;
}

export const nameOf = (container) => (container.Names?.[0] ?? container.Id.slice(0, 12)).replace(/^\//, '');

// Rows are lists of cells: text or elements. The first is the row's header.
export function table(headings, rows) {
  const cell = (content, index) => (index ? node('td', {}, content) : node('th', { scope: 'row' }, content));
  return node(
    'div',
    { className: 'scroll' },
    node(
      'table',
      { className: 'table' },
      node('thead', {}, node('tr', {}, ...headings.map((text) => node('th', { scope: 'col' }, text)))),
      node('tbody', {}, ...rows.map((cells) => node('tr', {}, ...cells.map(cell)))),
    ),
  );
}

export function heading(title, note, ...actions) {
  return node(
    'div',
    { className: 'head' },
    node('div', {}, node('h1', {}, title), note),
    node('div', { className: 'actions' }, ...actions),
  );
}

export function facts(entries) {
  const known = entries.filter(([, value]) => (Array.isArray(value) ? value.length : value));
  return node(
    'dl',
    { className: 'panel facts' },
    ...known.flatMap(([name, value]) => [
      node('dt', {}, name),
      node('dd', {}, ...[value].flat().map((item) => node('div', {}, item))),
    ]),
  );
}

export function size(bytes) {
  const units = ['B', 'kB', 'MB', 'GB', 'TB'];
  const step = bytes > 0 ? Math.min(Math.floor(Math.log10(bytes) / 3), units.length - 1) : 0;
  return `${Number((bytes / 1000 ** step).toPrecision(3))} ${units[step]}`;
}

const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' });
const STEPS = [
  ['second', 60],
  ['minute', 60],
  ['hour', 24],
  ['day', 30],
  ['month', 12],
  ['year', Number.POSITIVE_INFINITY],
];

export function ago(date) {
  let value = (new Date(date) - Date.now()) / 1000;
  if (Number.isNaN(value)) return '';
  for (const [unit, length] of STEPS) {
    if (Math.abs(value) < length) return relative.format(Math.round(value), unit);
    value /= length;
  }
  return '';
}

// A section that shows one list: loads it, draws it, and loads it again when
// something changes. `draw` returns the elements to show.
export function live(element, api, load, draw) {
  let turn = 0;
  let mounted = true;
  async function refresh() {
    turn += 1;
    const mine = turn;
    try {
      const answer = await load();
      if (!mounted || mine !== turn) return;
      // Keep the keyboard where it was: a refresh draws the same buttons.
      const before = document.activeElement;
      const label = element.contains(before) && (before.getAttribute('aria-label') || before.textContent);
      element.replaceChildren(...draw(answer));
      if (label && !element.contains(document.activeElement)) {
        const same = [...element.querySelectorAll('a, button')].find(
          (item) => (item.getAttribute('aria-label') || item.textContent) === label,
        );
        same?.focus();
      }
    } catch (error) {
      if (mounted && mine === turn)
        element.replaceChildren(node('p', { className: 'error', role: 'alert' }, error.message));
    }
  }
  const stop = api.changed(refresh);
  refresh();
  return {
    refresh,
    leave() {
      mounted = false;
      stop();
    },
  };
}
