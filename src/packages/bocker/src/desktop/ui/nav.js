// The list of sections, with how many of each thing this computer has. In
// Panes it also lists the containers, as a terminal dashboard does. It folds to
// a strip with an icon for each section, or with its number in Panes.

import { nameOf, node } from './dom.js';

const nav = document.querySelector('#nav');
let items = [];

const KEY = 'bocker-menu';
const root = document.documentElement;
// Lines in a square of 24, one drawing for each section.
const ICONS = {
  dashboard: 'M4 4h7v7H4zM15 4h5v4h-5zM15 12h5v8h-5zM4 15h7v5H4z',
  containers: 'M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9',
  images: 'M12 4l9 5-9 5-9-5zM3 14l9 5 9-5',
  volumes:
    'M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3zM4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3',
  networks: 'M9 3h6v5H9zM3 16h6v5H3zM15 16h6v5h-6zM12 8v4M6 16v-4h12v4',
  explore: 'M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l5 5',
  registry: 'M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01',
  engine: 'M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4',
  shell: 'M3 5h18v14H3zM7 9l3 3-3 3M13 15h4',
  diagnostics: 'M3 12h4l3-8 4 16 3-8h4',
  reference: 'M4 5c3-1.5 6-1.5 8 0v14c-2-1.5-5-1.5-8 0zM20 5c-3-1.5-6-1.5-8 0v14c2-1.5 5-1.5 8 0z',
  outside: 'M8 7h9v9M17 7L7 17',
  menu: 'M3 5h18v14H3zM9 5v14',
};

function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS(svg.namespaceURI, 'path');
  path.setAttribute('d', ICONS[name]);
  svg.append(path);
  return svg;
}

const toggle = node('button', { type: 'button', className: 'nav-toggle' }, icon('menu'));

// The CLI reference is a page of its own, which opens in a new tab. So it is no
// section: Panes gives it no number, and the numbers of the keyboard skip it.
function reference() {
  const title = 'CLI reference';
  const arrow = icon('outside');
  arrow.classList.add('nav-arrow');
  arrow.removeAttribute('aria-hidden');
  arrow.setAttribute('role', 'img');
  arrow.setAttribute('aria-label', 'opens in a new tab');
  return node(
    'div',
    { className: 'nav-group' },
    node('h2', {}, 'Help'),
    node(
      'a',
      { className: 'nav-section nav-outside', href: '/cli-tour', target: '_blank', 'data-title': title },
      node('span', {}, title),
      icon('reference'),
      arrow,
    ),
  );
}

function fold(folded) {
  root.toggleAttribute('data-folded', folded);
  const label = folded ? 'Unfold the menu' : 'Fold the menu';
  toggle.setAttribute('aria-expanded', String(!folded));
  toggle.setAttribute('aria-label', label);
  toggle.title = label;
}

function saved() {
  try {
    return localStorage.getItem(KEY) === 'folded';
  } catch {
    return false; // The browser blocks storage.
  }
}

toggle.addEventListener('click', () => {
  const folded = !root.hasAttribute('data-folded');
  fold(folded);
  try {
    localStorage.setItem(KEY, folded ? 'folded' : 'open');
  } catch {
    // The choice then lasts until the page closes.
  }
});
fold(saved());

const link = (hash) => [...nav.querySelectorAll('a')].find((item) => item.getAttribute('href') === hash);

export function draw(sections) {
  const groups = new Map();
  for (const section of sections) groups.set(section.group, [...(groups.get(section.group) ?? []), section]);
  nav.replaceChildren(
    toggle,
    ...[...groups].map(([group, members]) =>
      node(
        'div',
        { className: 'nav-group' },
        node('h2', {}, group),
        ...members.map(({ id, title }) =>
          node(
            'a',
            { className: 'nav-section', href: `#${id}`, 'data-title': title },
            node('span', {}, title),
            icon(id),
          ),
        ),
      ),
    ),
    reference(),
  );
  nav.hidden = false;
}

export function mark() {
  const [id] = location.hash.slice(1).split('/');
  for (const item of nav.querySelectorAll('a:not(.nav-outside)')) {
    if (item.hash === `#${id}` || item.hash === location.hash) item.setAttribute('aria-current', 'page');
    else item.removeAttribute('aria-current');
  }
}

function drawContainers() {
  nav.querySelector('.nav-containers')?.remove();
  if (document.documentElement.dataset.look !== 'panes' || !items.length) return;
  const focused = nav.contains(document.activeElement) && document.activeElement.hash;
  link('#containers')?.after(
    node(
      'div',
      { className: 'nav-containers' },
      ...items.map((container) => {
        const name = nameOf(container);
        return node(
          'a',
          { href: `#containers/${encodeURIComponent(name)}`, title: `${name}: ${container.Status}` },
          node('span', {}, name),
          node('small', { 'data-state': container.State }, container.State),
        );
      }),
    ),
  );
  if (focused) link(focused)?.focus();
  mark();
}
document.addEventListener('bocker-look', drawContainers);

// Loads the numbers again. A list that can't be loaded has none: its section
// says why.
export async function count(api) {
  const load = async (id, list = (answer) => answer) => {
    const found = await api.get(`/api/${id}`).then(list, () => null);
    const section = link(`#${id}`);
    section?.querySelector('.count')?.remove();
    if (found) section?.append(node('span', { className: 'count' }, `${found.length}`));
    return found ?? [];
  };
  const [containers] = await Promise.all([
    load('containers'),
    load('images'),
    load('volumes', (answer) => answer.Volumes ?? []),
    load('networks'),
  ]);
  items = containers;
  drawContainers();
}
