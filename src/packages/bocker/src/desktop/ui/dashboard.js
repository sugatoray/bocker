// The opening view: whether the VM runs, a button to start or stop it, and
// what is on this computer. Its words and its button also serve the other
// sections, which need a running VM.

import { button, keyed, live, nameOf, node } from './dom.js';

// By the engine's state. `none` is this computer itself, without a VM.
const STATES = {
  none: [
    'The engine is running',
    'Bocker runs containers directly on this computer, so there is no VM to start or stop.',
  ],
  running: [
    'The Bocker VM is running',
    'It keeps running, with your containers, when you close this page or end `bocker ui`. It stops only when you stop it, here or with `bocker machine stop`.',
  ],
  starting: ['The Bocker VM is starting', 'This can take a minute. The first start also downloads the VM.'],
  stopping: ['The Bocker VM is stopping', 'Your containers, images and volumes stay on its disk.'],
  stopped: [
    'The Bocker VM is stopped',
    'Your containers, images and volumes are safe on its disk. Start the VM to see and use them.',
  ],
  'not created': [
    'Set up the Bocker VM',
    'Bocker runs containers in a small Linux VM. The first start downloads it, which can take a few minutes.',
  ],
};
const about = (state) => STATES[state] ?? STATES.stopped;
export const title = (state) => about(state)[0];
// Commands stand between backticks.
export const words = (sentence) =>
  node(
    'p',
    { className: 'muted' },
    ...sentence.split('`').map((part, index) => (index % 2 ? node('code', {}, part) : part)),
  );
export const text = (state) => words(about(state)[1]);

export async function stopVm(api) {
  const warning = 'Every running container stops too. Containers, images and volumes stay on the disk of the VM.';
  if (await api.ask('Stop the Bocker VM?', warning, 'Stop the VM', async () => {})) api.vm.stop();
}

// The button that fits the VM's state, and why the last one didn't work.
export function powerButton(api) {
  const { state, failure } = api.vm;
  if (state === 'none') return [];
  const [label, kind, action] = {
    running: ['Stop the VM', 'danger', () => stopVm(api)],
    starting: ['Starting…', 'primary'],
    stopping: ['Stopping…', 'danger'],
  }[state] ?? ['Start the VM', 'primary', () => api.vm.start()];
  const control = keyed('x', button(label, `${kind} button-large`, action));
  control.disabled = !action;
  return [node('p', { className: 'error', role: 'alert' }, failure), control];
}

function tile(section, count, label) {
  return node(
    'a',
    { className: 'panel tile', href: `#${section}` },
    node('strong', {}, `${count}`),
    node('span', {}, label),
  );
}

function overview([containers, images, volumes, networks]) {
  const running = containers.filter((container) => container.State === 'running');
  const names = running.map(nameOf);
  return [
    node(
      'div',
      { className: 'tiles' },
      tile(
        'containers',
        running.length,
        `of ${containers.length} container${containers.length === 1 ? '' : 's'} running`,
      ),
      tile('images', images.length, images.length === 1 ? 'image' : 'images'),
      tile('volumes', volumes.length, volumes.length === 1 ? 'volume' : 'volumes'),
      tile('networks', networks.length, networks.length === 1 ? 'network' : 'networks'),
    ),
    node('h2', {}, 'Running now'),
    names.length
      ? node(
          'ul',
          { className: 'panel running' },
          ...running.map((container, index) =>
            node(
              'li',
              {},
              node('a', { className: 'link', href: `#containers/${encodeURIComponent(names[index])}` }, names[index]),
              node('code', {}, container.Image),
              node('span', { className: 'muted' }, container.Status),
            ),
          ),
        )
      : node('p', { className: 'muted' }, 'No container is running.'),
  ];
}

export function mount(element, api) {
  const { state } = api.vm;
  const [failure = '', control = ''] = powerButton(api);
  const card = node(
    'section',
    { className: 'panel vm', 'aria-labelledby': 'vm-title' },
    ...(state === 'none' ? [] : [node('p', { className: 'vm-strip', 'aria-hidden': 'true' }, 'bocker machine')]),
    node('div', {}, node('h2', { id: 'vm-title' }, title(state)), text(state), failure),
    control,
  );
  card.dataset.state = state === 'none' ? 'running' : state;
  element.append(node('h1', {}, 'Dashboard'), card);
  if (state !== 'running' && state !== 'none') return () => {};
  const rest = node('div', {});
  element.append(rest);
  return live(
    rest,
    api,
    async () => {
      const [containers, images, volumes, networks] = await Promise.all(
        ['containers', 'images', 'volumes', 'networks'].map((name) => api.get(`/api/${name}`)),
      );
      return [containers, images, volumes.Volumes ?? [], networks];
    },
    overview,
  ).leave;
}
