// The images on this computer.

import { ago, button, heading, keyed, live, node, size, table } from './dom.js';

const NONE = '<none>:<none>';

export function mount(element, api) {
  const note = node('p', { className: 'muted' });
  const rows = node('div', {});
  element.append(
    heading(
      'Images',
      note,
      keyed(
        'p',
        button('Pull an image', 'primary', () => api.pull()),
      ),
    ),
    rows,
  );

  function row(image, tag) {
    const id = image.Id.replace(/^sha256:/, '').slice(0, 12);
    const name = tag ?? id;
    // An untagged image goes by its ID.
    const reference = tag ?? image.Id;
    const remove = async () => {
      const text = "You can pull it again later. An image that a container uses can't be deleted.";
      const done = await api.ask(`Delete ${name}?`, text, 'Delete', () =>
        api.post('/api/images/remove', { id: reference }),
      );
      if (done) api.refresh();
    };
    return [
      node('div', {}, node('code', {}, tag ?? 'Untagged'), node('small', {}, node('code', {}, id))),
      size(image.Size),
      ago(image.Created * 1000),
      node(
        'div',
        { className: 'actions' },
        keyed(
          'r',
          button('Run', 'secondary', () => api.run(reference), `Run ${name}`),
        ),
        keyed('d', button('Delete', 'danger', remove, `Delete ${name}`)),
      ),
    ];
  }

  const section = live(
    rows,
    api,
    () => api.get('/api/images'),
    (images) => {
      note.textContent = images.length === 1 ? '1 image' : `${images.length} images`;
      if (!images.length) {
        return [
          node(
            'section',
            { className: 'panel notice' },
            node('h2', {}, 'No images yet'),
            node('p', { className: 'muted' }, 'Pull one by its name, or find one in Explore.'),
          ),
        ];
      }
      const tagged = images.flatMap((image) => {
        const tags = (image.RepoTags ?? []).filter((tag) => tag !== NONE);
        return tags.length ? tags.map((tag) => row(image, tag)) : [row(image)];
      });
      return [table(['Name', 'Size', 'Created', 'Actions'], tagged)];
    },
  );
  return section.leave;
}
