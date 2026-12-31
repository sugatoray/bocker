// The list of sections, with how many of each thing this computer has. In
// Panes it also lists the containers, as a terminal dashboard does.

import { nameOf, node } from './dom.js';

const nav = document.querySelector('#nav');
let items = [];

const link = (hash) => [...nav.querySelectorAll('a')].find((item) => item.getAttribute('href') === hash);

export function draw(sections) {
  const groups = new Map();
  for (const section of sections) groups.set(section.group, [...(groups.get(section.group) ?? []), section]);
  nav.replaceChildren(
    ...[...groups].map(([group, members]) =>
      node(
        'div',
        { className: 'nav-group' },
        node('h2', {}, group),
        ...members.map(({ id, title }) =>
          node('a', { className: 'nav-section', href: `#${id}` }, node('span', {}, title)),
        ),
      ),
    ),
  );
  nav.hidden = false;
}

export function mark() {
  const [id] = location.hash.slice(1).split('/');
  for (const item of nav.querySelectorAll('a')) {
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
