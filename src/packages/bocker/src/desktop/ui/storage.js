// Volumes and networks: two lists of the same shape.

import { createNetwork, createVolume } from './create.js';
import { ago, button, heading, keyed, live, node, table } from './dom.js';

// Networks that Bocker makes itself.
const BUILT_IN = ['bridge', 'host', 'none'];

function mount(element, api, { title, empty, columns, load, cells, create, path, warning }) {
  const note = node('p', { className: 'muted' });
  const rows = node('div', {});
  const [label, form] = create;
  element.append(
    heading(
      title,
      note,
      keyed(
        'n',
        button(label, 'primary', () => form(api)),
      ),
    ),
    rows,
  );
  const section = live(rows, api, load, (items) => {
    note.textContent = items.length ? `${items.length} on this computer` : '';
    if (!items.length) return [node('p', { className: 'muted' }, empty)];
    return [
      table(
        ['Name', ...columns, 'Actions'],
        items.map((item) => {
          const remove = async () => {
            const done = await api.ask(`Delete ${item.Name}?`, warning, 'Delete', () =>
              api.post(path, { id: item.Name }),
            );
            if (done) api.refresh();
          };
          return [
            node('code', {}, item.Name),
            ...cells(item),
            item.fixed ? '' : keyed('d', button('Delete', 'danger', remove, `Delete ${item.Name}`)),
          ];
        }),
      ),
    ];
  });
  return section.leave;
}

export function volumes(element, api) {
  return mount(element, api, {
    title: 'Volumes',
    empty: 'No volumes yet. Create one here, or run a container that keeps its data in one.',
    columns: ['Driver', 'Created'],
    load: async () => (await api.get('/api/volumes')).Volumes ?? [],
    cells: (volume) => [volume.Driver ?? '', ago(volume.CreatedAt)],
    create: ['Create a volume', createVolume],
    path: '/api/volumes/remove',
    warning: "The data in it is deleted for good. This can't be undone.",
  });
}

export function networks(element, api) {
  return mount(element, api, {
    title: 'Networks',
    empty: 'No networks yet.',
    columns: ['Driver', 'Subnet'],
    load: async () =>
      (await api.get('/api/networks')).map((network) => ({ ...network, fixed: BUILT_IN.includes(network.Name) })),
    cells: (network) => [network.Driver ?? '', (network.IPAM?.Config ?? []).map((range) => range.Subnet).join(', ')],
    create: ['Create a network', createNetwork],
    path: '/api/networks/remove',
    warning: "This can't be undone. A network that a container uses can't be deleted.",
  });
}
