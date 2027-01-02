// The containers of this computer: the list, and one container's log and
// details.

import { ago, button, facts, heading, keyed, live, nameOf, node, size, table } from './dom.js';
import { panel } from './shell.js';
import { percent, sentence, watch } from './usage.js';

const on = (state) => state === 'running' || state === 'paused';

function address(ip) {
  return ip && ip !== '0.0.0.0' && ip !== '::' ? ip : '127.0.0.1';
}

// Published TCP ports are links, since they are often web pages.
function ports(list) {
  const published = new Map();
  for (const port of list ?? []) {
    if (port.PublicPort) published.set(`${port.PublicPort}/${port.Type}`, port);
  }
  return [...published.values()].map((port) => {
    if (port.Type !== 'tcp') return node('code', {}, `${port.PublicPort}/${port.Type}`);
    const link = node(
      'a',
      { href: `http://${address(port.IP)}:${port.PublicPort}/`, target: '_blank' },
      `${port.PublicPort}`,
    );
    link.rel = 'noopener noreferrer';
    return link;
  });
}

// Start or stop, and Delete, for one container.
function actions(api, id, name, state, failed, gone = () => {}) {
  const running = on(state);
  const act = async (element) => {
    element.disabled = true;
    element.textContent = running ? 'Stopping…' : 'Starting…';
    try {
      await api.post(`/api/containers/${running ? 'stop' : 'start'}`, { id });
      failed('');
    } catch (error) {
      failed(error.message);
    }
    api.refresh();
  };
  const remove = async () => {
    const text = running
      ? "It is running, and will be stopped first. This can't be undone. Its volumes stay."
      : "This can't be undone. Its volumes stay.";
    const done = await api.ask(`Delete ${name}?`, text, 'Delete', () => api.post('/api/containers/remove', { id }));
    if (!done) return;
    api.refresh();
    gone();
  };
  const verb = running ? 'Stop' : 'Start';
  return [
    keyed('s', button(verb, 'secondary', act, `${verb} ${name}`)),
    keyed('d', button('Delete', 'danger', remove, `Delete ${name}`)),
  ];
}

function list(element, api) {
  const error = node('p', { className: 'error', role: 'alert' });
  const note = node('p', { className: 'muted' });
  const filter = node('input', {
    type: 'search',
    placeholder: 'Filter by name or image',
    'aria-label': 'Filter containers',
  });
  const rows = node('div', {});
  let found = [];
  element.append(
    heading(
      'Containers',
      note,
      filter,
      keyed(
        'n',
        button('Run a container', 'primary', () => api.run()),
      ),
    ),
    error,
    rows,
  );
  const failed = (message) => {
    error.textContent = message;
  };

  // The numbers change in place, so the keyboard stays where it is.
  function fill(cell) {
    const now = usage.of(cell.dataset.id);
    cell.replaceChildren(...(now ? [percent(now.cpu), node('small', {}, size(now.memory))] : []));
    return cell;
  }
  const usage = watch(api, () => rows.querySelectorAll('.usage').forEach(fill));

  function draw() {
    const running = found.filter((container) => on(container.State)).length;
    note.textContent = `${running} running, ${found.length - running} stopped`;
    if (!found.length) {
      return [
        node(
          'section',
          { className: 'panel notice' },
          node('h2', {}, 'No containers yet'),
          node('p', { className: 'muted' }, 'Run one from an image on this computer or from Docker Hub.'),
        ),
      ];
    }
    const wanted = filter.value.trim().toLowerCase();
    const shown = found.filter((container) => `${nameOf(container)} ${container.Image}`.toLowerCase().includes(wanted));
    if (!shown.length) return [node('p', { className: 'muted' }, 'No container matches this filter.')];
    return [
      table(
        ['Name', 'Project', 'Status', 'CPU and memory', 'Port', 'Actions'],
        shown.map((container) => {
          const name = nameOf(container);
          return [
            node(
              'div',
              {},
              keyed(
                'l',
                node('a', { className: 'link', href: `#containers/${encodeURIComponent(name)}` }, name),
                'log',
              ),
              node('small', {}, node('code', {}, container.Image)),
            ),
            container.Labels?.['com.docker.compose.project'] ?? '',
            node('span', { className: 'state', 'data-state': container.State }, container.Status),
            fill(node('div', { className: 'usage', 'data-id': container.Id })),
            node('div', { className: 'actions' }, ...ports(container.Ports)),
            node('div', { className: 'actions' }, ...actions(api, container.Id, name, container.State, failed)),
          ];
        }),
      ),
    ];
  }
  filter.addEventListener('input', () => rows.replaceChildren(...draw()));
  const section = live(
    rows,
    api,
    () => api.get('/api/containers'),
    (answer) => {
      found = answer;
      return draw();
    },
  );
  return () => {
    section.leave();
    usage.leave();
  };
}

// Colours and cursor moves, which programs print for a terminal.
const ESCAPE = String.fromCharCode(27);
const ESCAPES = new RegExp(
  `${ESCAPE}(\\[[0-9;?]*[ -/]*[@-~]|\\][^${ESCAPE}]*?(\\u0007|${ESCAPE}\\\\)|[@-Z\\\\^_])`,
  'g',
);
const MOST_LINES = 5000;

function logs(element, api, id) {
  const output = node('pre', { className: 'logs', tabIndex: 0, role: 'log', 'aria-label': 'Log' });
  const note = node('p', { className: 'muted', role: 'status' });
  element.append(output, note);
  const stop = new AbortController();
  let lines = [];
  let waiting = 0;
  const draw = () => {
    waiting = 0;
    const atEnd = output.scrollHeight - output.scrollTop - output.clientHeight < 40;
    output.append(lines.splice(0).join(''));
    while (output.childNodes.length > MOST_LINES) output.firstChild.remove();
    if (atEnd) output.scrollTop = output.scrollHeight;
  };
  api
    .stream(`/api/logs?${new URLSearchParams({ id })}`, { signal: stop.signal }, (line) => {
      lines.push(`${line.replace(/\r+$/, '').replace(/^.*\r/, '').replace(ESCAPES, '')}\n`);
      if (lines.length > MOST_LINES) lines = lines.slice(-MOST_LINES);
      waiting ||= requestAnimationFrame(draw);
    })
    .then(() => {
      note.textContent = 'The container has stopped. This is the end of its log.';
    })
    .catch((error) => {
      if (!stop.signal.aborted) note.textContent = error.message;
    });
  return () => {
    stop.abort();
    cancelAnimationFrame(waiting);
  };
}

function details(element, container) {
  const { Config: config = {}, HostConfig: host = {}, NetworkSettings: network = {} } = container;
  element.append(
    facts([
      ['Image', node('code', {}, config.Image ?? '')],
      ['ID', node('code', {}, container.Id.slice(0, 12))],
      ['Created', ago(container.Created)],
      ['Command', node('code', {}, [container.Path, ...(container.Args ?? [])].filter(Boolean).join(' '))],
      ['Restart policy', host.RestartPolicy?.Name ?? ''],
      ['Networks', Object.keys(network.Networks ?? {})],
      [
        'Folders and volumes',
        (container.Mounts ?? []).map((mount) =>
          node('code', {}, `${mount.Name || mount.Source} → ${mount.Destination}${mount.RW ? '' : ' (read only)'}`),
        ),
      ],
      ['Variables', (config.Env ?? []).map((pair) => node('code', {}, pair))],
    ]),
  );
}

function terminal(element, api, container) {
  return panel(element, api, {
    key: container.Id,
    who: container.Name.replace(/^\//, ''),
    user: "You are the container's user.",
    purpose: 'Run commands inside this container, while it runs.',
    around: (note, start) => node('div', { className: 'shell-start' }, note, start),
    open: (size, signal) => api.open('/api/shell/container', { ...size, container: container.Id }, signal),
  });
}

function one(element, api, id) {
  const head = node('div', {});
  const error = node('p', { className: 'error', role: 'alert' });
  const body = node('div', { role: 'tabpanel' });
  let current = null;
  let leave = () => {};
  let started = '';
  let chosen = 'Log';
  const tabs = ['Log', 'Terminal', 'Details'].map((title) => {
    const tab = node('button', { type: 'button', role: 'tab' }, title);
    tab.addEventListener('click', () => show(title));
    return tab;
  });

  function show(title) {
    chosen = title;
    leave();
    leave = () => {};
    for (const tab of tabs) tab.setAttribute('aria-selected', tab.textContent === title);
    body.replaceChildren();
    body.setAttribute('aria-label', title);
    if (title === 'Log') leave = logs(body, api, current.Id);
    else if (title === 'Terminal') leave = terminal(body, api, current);
    else details(body, current);
  }

  element.append(
    node('p', {}, node('a', { href: '#containers' }, 'Back to containers')),
    head,
    error,
    node('div', { className: 'tabs', role: 'tablist', 'aria-label': 'Container views' }, ...tabs),
    body,
  );
  const failed = (message) => {
    error.textContent = message;
  };
  const used = node('span', { className: 'usage' });
  const fill = () => {
    const now = current && usage.of(current.Id);
    used.textContent = now ? sentence(now, current.HostConfig?.Memory) : '';
  };
  const usage = watch(api, fill);
  const section = live(
    head,
    api,
    () => api.get(`/api/container?${new URLSearchParams({ id })}`),
    (container) => {
      current = container;
      const name = container.Name.replace(/^\//, '');
      const state = container.State.Status;
      // A container that started again has a new log to follow.
      if (started !== container.State.StartedAt) {
        started = container.State.StartedAt;
        show(chosen);
      }
      const summary = node(
        'p',
        { className: 'muted' },
        node(
          'span',
          { className: 'state', 'data-state': state },
          state === 'exited' ? `Stopped (exit code ${container.State.ExitCode})` : state,
        ),
        used,
      );
      fill();
      return [
        heading(
          name,
          summary,
          ...actions(api, container.Id, name, state, failed, () => {
            location.hash = '#containers';
          }),
        ),
      ];
    },
  );
  return () => {
    section.leave();
    usage.leave();
    leave();
  };
}

export function mount(element, api, id) {
  return id ? one(element, api, id) : list(element, api);
}
