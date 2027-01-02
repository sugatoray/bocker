// The page's frame: it signs in, shows the sections, and gives each one
// `api`. A section is a module with `mount(element, api, rest)`, which draws
// in `element` and returns a function that cleans up. `rest` is what follows
// the section's name in the address.
//
//   api.get(path)                 the JSON answer, or an Error with its message
//   api.post(path, body)          the same, for a change
//   api.stream(path, options, f)  calls f with each line of a long answer
//   api.open(path, body, signal)  the Response of a change that streams bytes
//   api.vm                        the engine's `state`, `failure` (why the last
//                                 start or stop didn't work), start() and stop()
//   api.registry(path, options)   the Response of the local registry
//   api.changed(f)                calls f when containers may have changed;
//                                 returns a function that ends that
//   api.refresh()                 something changed: load again now
//   api.run(image), api.pull(image), api.ask(title, text, verb, action)
//                                 the shared dialogs

import * as containers from './containers.js';
import * as dashboard from './dashboard.js';
import * as diagnostics from './diagnostics.js';
import { ask, pull, run } from './dialogs.js';
import { node } from './dom.js';
import * as engine from './engine.js';
import * as explore from './explore.js';
import * as images from './images.js';
import './keys.js';
import * as list from './nav.js';
import * as registry from './registry.js';
import { settings } from './settings.js';
import * as shell from './shell.js';
import { networks, volumes } from './storage.js';

// Sections with `local` need the engine; the others work without it. Those with `vm`
// are for macOS and Windows, where the engine is in a VM. `command` does the
// same in a terminal, which Panes shows.
const SECTIONS = [
  { group: 'Overview', id: 'dashboard', title: 'Dashboard', mount: dashboard.mount, command: 'bocker ps' },
  {
    group: 'This computer',
    id: 'containers',
    title: 'Containers',
    mount: containers.mount,
    local: true,
    command: 'bocker ps --all',
  },
  { group: 'This computer', id: 'images', title: 'Images', mount: images.mount, local: true, command: 'bocker images' },
  { group: 'This computer', id: 'volumes', title: 'Volumes', mount: volumes, local: true, command: 'bocker volume ls' },
  {
    group: 'This computer',
    id: 'networks',
    title: 'Networks',
    mount: networks,
    local: true,
    command: 'bocker network ls',
  },
  { group: 'Registry', id: 'explore', title: 'Explore', mount: explore.mount, command: 'bocker search nginx' },
  { group: 'Registry', id: 'registry', title: 'My registry', mount: registry.mount },
  { group: 'System', id: 'engine', title: 'Engine', mount: engine.mount, local: true, command: 'bocker info' },
  { group: 'System', id: 'shell', title: 'VM shell', mount: shell.mount, local: true, vm: true },
  { group: 'System', id: 'diagnostics', title: 'Diagnostics', mount: diagnostics.mount, command: 'bocker info' },
];
const KEY = 'bocker-key';
// How often to look again even without an event: times such as "Up 2 minutes".
const POLL = 10_000;

const main = document.querySelector('#main');
const nav = document.querySelector('#nav');
const aside = document.querySelector('#command');
const engineLine = document.querySelector('#engine');
const version = document.querySelector('#version');

let key = null;
let machine = null;
let busy = '';
let leave = () => {};
let shown = '';
const listeners = new Set();

async function request(path, { method = 'GET', body, headers = {}, signal, ...options } = {}) {
  let response;
  try {
    response = await fetch(path, {
      cache: 'no-store',
      credentials: 'omit',
      ...options,
      method,
      body,
      signal,
      headers: { ...headers, 'X-Bocker-Key': key },
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new Error('Bocker’s interface has stopped. Run `bocker ui` again.');
  }
  return response;
}

async function refusal(response) {
  const body = await response.json().catch(() => ({}));
  if (response.status === 401) closed(body.message);
  return Object.assign(new Error(body.message || `Bocker answered ${response.status}`), {
    status: response.status,
    body,
  });
}

async function json(path, options) {
  const response = await request(path, options);
  if (!response.ok) throw await refusal(response);
  return response.json();
}

const change = (body) => ({
  method: 'POST',
  body: JSON.stringify(body),
  headers: { 'Content-Type': 'application/json' },
});

const api = {
  get: (path) => json(path),
  post: (path, body) => json(path, change(body)),
  async stream(path, { body, signal } = {}, line) {
    const response = await request(path, { ...(body ? change(body) : {}), signal });
    if (!response.ok) throw await refusal(response);
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let rest = '';
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const lines = (rest + value).split('\n');
      rest = lines.pop();
      for (const text of lines) line(text);
    }
    if (rest) line(rest);
  },
  async open(path, body, signal) {
    const response = await request(path, { ...change(body), signal });
    if (!response.ok) throw await refusal(response);
    return response;
  },
  registry: (path, options) => request(`/api/registry/${path.replace(/^\//, '')}`, options),
  changed(listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  refresh: () => refresh(),
  ask,
  vm: {
    // `none` where the engine runs on this computer itself.
    get state() {
      return busy || machine.state;
    },
    failure: '',
    start: () => power('start', 'starting'),
    stop: () => power('stop', 'stopping'),
  },
  run: (image) => run(api, image),
  pull: (image) => pull(api, image),
};

function closed(message) {
  key = null;
  sessionStorage.removeItem(KEY);
  leave();
  leave = () => {};
  nav.hidden = true;
  aside.hidden = true;
  engineLine.textContent = '';
  version.hidden = true;
  main.replaceChildren(
    node(
      'section',
      { className: 'panel notice' },
      node('h1', {}, 'Open Bocker from your terminal'),
      node('p', { className: 'muted' }, message || 'Each page needs its own key, which this command gives it.'),
      node('code', {}, 'bocker ui'),
    ),
  );
}

const ready = () => api.vm.state === 'running' || api.vm.state === 'none';

// Starts or stops the VM. The page shows it at once, and why it failed.
async function power(action, state) {
  if (busy) return;
  busy = state;
  api.vm.failure = '';
  describe();
  draw();
  try {
    machine = await api.post(`/api/machine/${action}`, {});
  } catch (problem) {
    api.vm.failure = problem.message;
  }
  busy = '';
  await refresh();
}

function stopped() {
  return node(
    'section',
    { className: 'panel notice' },
    node('h1', {}, dashboard.title(api.vm.state)),
    dashboard.text(api.vm.state),
    ...dashboard.powerButton(api),
  );
}

// Shows the section the address names, unless it is there already.
function draw() {
  if (!key || !machine) return;
  const [id, ...rest] = location.hash.slice(1).split('/');
  const section = offered().find((item) => item.id === id) ?? SECTIONS[0];
  const blocked = section.local && !ready();
  // These sections and the notice about a stopped VM follow the VM.
  const follows = [dashboard.mount, diagnostics.mount].includes(section.mount);
  const vm = blocked || follows ? `${api.vm.state} ${api.vm.failure}` : '';
  const now = `${section.id}/${rest.join('/')} ${vm}`;
  list.mark();
  if (now === shown) return;
  shown = now;
  leave();
  leave = () => {};
  main.replaceChildren();
  drawCommand(section, blocked, decodeURIComponent(rest.join('/')));
  document.title = `${section.title} · Bocker`;
  if (blocked) main.append(stopped());
  else leave = section.mount(main, api, decodeURIComponent(rest.join('/')));
}

const offered = () => SECTIONS.filter((section) => !section.vm || (machine && machine.state !== 'none'));

// The command that does what the page does.
function drawCommand(section, blocked, name) {
  let command = section.command;
  if (section.mount === containers.mount && /^[\w.-]+$/.test(name)) command = `bocker logs --follow ${name}`;
  if (!ready()) command = blocked || section.mount === dashboard.mount ? 'bocker machine start' : command;
  aside.hidden = !command;
  aside.querySelector('pre').textContent = command ?? '';
}

function describe() {
  engineLine.textContent = dashboard.title(api.vm.state);
  engineLine.dataset.state = ready() ? 'on' : 'off';
  version.hidden = !machine.version;
  version.textContent = `v${machine.version}`;
}

let refreshing = null;
async function refresh() {
  if (!key) return;
  if (refreshing) return refreshing;
  refreshing = (async () => {
    try {
      const answer = await api.get('/api/machine');
      const first = !machine;
      machine = answer;
      if (first) list.draw(offered());
      describe();
      draw();
      if (ready()) {
        for (const listener of [...listeners]) listener();
        list.count(api);
        follow();
      }
    } catch (error) {
      if (key) {
        engineLine.textContent = error.message;
        engineLine.dataset.state = 'off';
      }
    } finally {
      refreshing = null;
    }
  })();
  return refreshing;
}

// One stream of events tells the page when to look again. It closes while
// the page is hidden, because a browser opens only six connections to one
// address for all its tabs.
let events = null;
let soon = 0;
function follow() {
  if (events || document.hidden) return;
  const mine = new AbortController();
  events = mine;
  api
    .stream('/api/events', { signal: mine.signal }, () => {
      clearTimeout(soon);
      soon = setTimeout(refresh, 200);
    })
    .catch(() => {})
    .finally(() => {
      if (events === mine) events = null;
      // The engine may have stopped: see, and follow again if not.
      if (!mine.signal.aborted) setTimeout(refresh, 1000);
    });
}

document.addEventListener('visibilitychange', () => {
  if (document.hidden) {
    events?.abort();
    events = null;
  } else {
    refresh();
  }
});

document.querySelector('#settings').addEventListener('click', () => {
  settings(api, Boolean(key && machine && machine.state !== 'none'));
});

async function start() {
  const code = location.hash.slice(1);
  if (/^[0-9a-f]{64}$/.test(code)) {
    // Out of the address bar and the history before anything else.
    history.replaceState(null, '', '/#dashboard');
    const response = await request('/api/session', change({ code }));
    if (!response.ok) {
      // A code used twice: this tab may hold the key already.
      if (!sessionStorage.getItem(KEY)) return closed((await response.json()).message);
    } else {
      sessionStorage.setItem(KEY, (await response.json()).key);
    }
  }
  key = sessionStorage.getItem(KEY);
  if (!key) return closed();
  list.draw(offered());
  await refresh();
  setInterval(() => {
    if (!document.hidden) refresh();
  }, POLL);
}

window.addEventListener('hashchange', () => {
  // `bocker ui` opened this address again in the same tab.
  if (/^#[0-9a-f]{64}$/.test(location.hash)) location.reload();
  else draw();
});
start().catch((error) => closed(error.message));
