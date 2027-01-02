// The sample data of the mockup: it answers every request of the interface, so
// that nothing leaves the page. A reload brings the first data back.
// scripts/create-mockup.cjs puts this before the interface, after TERMINAL_THEMES.
/* global TERMINAL_THEMES */
{
  for (const name of ['sessionStorage', 'localStorage']) {
    try {
      window[name].setItem('bocker-probe', '1');
      window[name].removeItem('bocker-probe');
    } catch {
      const kept = new Map();
      Object.defineProperty(window, name, {
        value: {
          getItem: (k) => kept.get(k) ?? null,
          setItem: (k, v) => kept.set(k, String(v)),
          removeItem: (k) => kept.delete(k),
        },
      });
    }
  }
  sessionStorage.setItem('bocker-key', 'mockup');
  if (!location.hash) location.hash = 'dashboard';
  const hex = (n = 64) => Array.from({ length: n }, () => '0123456789abcdef'[(Math.random() * 16) | 0]).join('');
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));
  const now = Date.now();
  const before = (minutes) => new Date(now - minutes * 60000).toISOString();
  const machine = {
    state: 'running',
    version: '0.36.0',
    cpus: 4,
    memory: 4096,
    disk: 64,
    ports: ['127.0.0.1:8080', '127.0.0.1:3000'],
  };
  const make = (
    name,
    image,
    command,
    { port, inside = port, project = '', env = [], mounts = [], running = true, started = 130, health = '' } = {},
  ) => ({
    id: hex(),
    name,
    image,
    command,
    port,
    inside,
    project,
    env,
    mounts,
    running,
    started: before(started),
    health,
    created: before(started + 1),
    ended: 'Exited (1) 12 minutes ago',
  });
  let containers = [
    make('shop-web-1', 'nginx:1.27-alpine', "nginx -g 'daemon off;'", {
      port: 8080,
      inside: 80,
      project: 'shop',
      health: ' (healthy)',
      mounts: [['~/projects/shop/site', '/usr/share/nginx/html', false]],
      env: ['NGINX_PORT=80'],
    }),
    make('shop-api-1', 'shop/api:dev', 'node server.js', {
      port: 3000,
      project: 'shop',
      health: ' (healthy)',
      mounts: [['~/projects/shop/api', '/app', true]],
      env: ['NODE_ENV=development', 'DATABASE_HOST=db'],
    }),
    make('shop-db-1', 'postgres:17-alpine', 'postgres', {
      project: 'shop',
      mounts: [['shop_db-data', '/var/lib/postgresql/data', true]],
      env: ['POSTGRES_DB=shop'],
    }),
    make('shop-worker-1', 'shop/api:dev', 'node worker.js', { project: 'shop', running: false }),
    make('notes', 'redis:8-alpine', 'redis-server', { port: 6379, started: 2900 }),
  ];
  let images = [
    ['shop/api:dev', 212e6, 190],
    ['postgres:17-alpine', 279e6, 21000],
    ['nginx:1.27-alpine', 48.2e6, 30000],
    ['redis:8-alpine', 41.4e6, 9000],
  ].map(([tag, size, age]) => ({
    Id: `sha256:${hex()}`,
    Size: size,
    Created: (now - age * 60000) / 1000,
    RepoTags: [tag],
  }));
  let volumes = [
    ['shop_db-data', 130],
    ['notes_data', 2900],
  ].map(([Name, age]) => ({ Name, Driver: 'local', CreatedAt: before(age) }));
  let networks = [
    ['bridge', 'bridge', '172.30.0.0/16'],
    ['host', 'host'],
    ['none', 'null'],
    ['shop_default', 'bridge', '172.31.0.0/16'],
  ].map(([Name, Driver, Subnet]) => ({ Name, Driver, IPAM: { Config: Subnet ? [{ Subnet }] : [] } }));
  const PORTS = { nginx: 80, redis: 6379, postgres: 5432, httpd: 80, 'shop/api': 3000, node: 3000 };

  const json = (body, status = 200, headers = {}) =>
    new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json', ...headers } });
  const refuse = (message, status = 404) => json({ message }, status);
  const since = (date) => {
    const m = Math.max(0, Math.round((Date.now() - new Date(date)) / 60000));
    return m < 1
      ? 'a few seconds'
      : m < 60
        ? `${m} minute${m > 1 ? 's' : ''}`
        : m < 2880
          ? `${Math.round(m / 60)} hour${m >= 90 ? 's' : ''}`
          : `${Math.round(m / 1440)} days`;
  };
  const listed = (c) => ({
    Id: c.id,
    Names: [`/${c.name}`],
    Image: c.image,
    State: c.running ? 'running' : 'exited',
    Status: c.running ? `Up ${since(c.started)}${c.health}` : c.ended,
    Labels: c.project ? { 'com.docker.compose.project': c.project } : {},
    Ports: c.port && c.running ? [{ PrivatePort: c.inside, PublicPort: c.port, Type: 'tcp' }] : [],
  });
  const find = (id) => containers.find((c) => c.id === id || c.name === id);
  const tell = () => {
    for (const line of watchers) line('{}\n');
  };
  const watchers = new Set();
  // A long answer: `run` gets a function that sends text.
  const stream = (signal, run, headers) => {
    const encoder = new TextEncoder();
    return new Response(
      new ReadableStream({
        async start(control) {
          let open = true;
          const end = () => {
            if (open) {
              open = false;
              try {
                control.close();
              } catch {}
            }
          };
          signal?.addEventListener('abort', () => {
            if (open) {
              open = false;
              control.error(new DOMException('', 'AbortError'));
            }
          });
          await run((text) => {
            if (open) control.enqueue(encoder.encode(text));
            return open;
          });
          end();
        },
      }),
      { headers },
    );
  };
  const clock = (d = new Date()) => d.toTimeString().slice(0, 8);
  const LINES = {
    nginx: () =>
      `172.30.0.1 - - "GET ${['/', '/cart', '/assets/app.css', '/products/42'][(Math.random() * 4) | 0]} HTTP/1.1" 200 ${(Math.random() * 9000) | 0}`,
    'shop/api': () =>
      `${['GET /health', 'GET /products', 'POST /cart', 'GET /orders/118'][(Math.random() * 4) | 0]} 200 ${1 + ((Math.random() * 40) | 0)} ms`,
    postgres: () => 'LOG:  checkpoint complete: wrote 12 buffers',
    redis: () => '* 1 changes in 3600 seconds. Saving...',
  };
  const logs = (c, signal) =>
    stream(signal, async (send) => {
      const line = LINES[c.image.split(':')[0]] ?? (() => 'ready');
      for (let i = 14; i; i -= 1) send(`${clock(new Date(Date.now() - i * 4000))} ${line()}\n`);
      if (c.name === 'shop-worker-1' && !c.running) send(`${clock()} Error: connect ECONNREFUSED db:5432\n`);
      while (c.running && !signal?.aborted) {
        await wait(1800);
        if (c.running) send(`${clock()} ${line()}\n`);
      }
    });
  const pull = (image, signal) =>
    stream(signal, async (send) => {
      const tag = image.includes(':') ? image : `${image}:latest`;
      const say = (o) => send(`${JSON.stringify(o)}\n`);
      say({ status: `Pulling from ${tag.split(':')[0]}` });
      const layers = Array.from({ length: 4 }, () => hex(12));
      for (let step = 0; step <= 10; step += 1) {
        for (const [i, id] of layers.entries()) {
          const part = Math.min(10, Math.max(0, step * 1.4 - i));
          say(
            part >= 10
              ? { id, status: 'Pull complete', progressDetail: {} }
              : {
                  id,
                  status: 'Downloading',
                  progressDetail: {},
                  progress: `[${'='.repeat(part * 2)}>${' '.repeat(20 - ((part * 2) | 0))}]`,
                },
          );
        }
        await wait(160);
      }
      if (signal?.aborted) return;
      say({ status: `Downloaded ${tag}` });
      if (!images.some((i) => i.RepoTags[0] === tag))
        images = [
          { Id: `sha256:${hex()}`, Size: 3e7 + Math.random() * 2e8, Created: now / 1000 - 9e5, RepoTags: [tag] },
          ...images,
        ];
    });

  const HUB = [
    [
      'postgres',
      'The PostgreSQL object-relational database system provides reliability and data integrity.',
      1e10,
      14400,
    ],
    ['nginx', 'Official build of Nginx.', 1.2e10, 20900],
    ['redis', 'Redis is a fast data platform for caching, search and queues.', 1e10, 13300],
    ['node', 'Node.js is a JavaScript-based platform for server-side and networking applications.', 5e9, 13900],
    ['python', 'Python is an interpreted, interactive, object-oriented language.', 8e9, 10100],
    ['alpine', 'A minimal Docker image based on Alpine Linux.', 1.1e10, 11400],
    ['bitnami/postgresql', 'A PostgreSQL image by another publisher.', 1e9, 290],
    ['grafana/grafana', 'The open observability platform.', 4e9, 3400],
  ].map(([name, description, pulls, stars]) => ({ name, description, pulls, stars, official: !name.includes('/') }));
  const tagsOf = () =>
    [
      ['latest', 3],
      ['17-alpine', 3],
      ['17', 4],
      ['16-alpine', 12],
      ['alpine', 3],
      ['bookworm', 9],
    ].map(([name, days], i) => ({
      name,
      updated: before(days * 1440),
      platforms: [
        { platform: 'linux/amd64', size: 4.1e7 + i * 2.3e7 },
        { platform: 'linux/arm64', size: 3.9e7 + i * 2.2e7 },
      ],
    }));

  let repositories = [
    {
      name: 'shop/api',
      tags: [
        { name: 'dev', updated: before(190) },
        { name: '1.4.0', updated: before(9000) },
      ],
    },
    { name: 'shop/web', tags: [{ name: 'latest', updated: before(400) }] },
  ];
  const registry = (path, query, method) => {
    const headers = { 'X-Bocker-Registry': '127.0.0.1:5000' };
    if (path === 'v2/') return json({}, 401, headers);
    if (path === 'api/repositories') return json({ repositories }, 200, headers);
    if (method === 'DELETE') {
      repositories = repositories
        .map((r) =>
          r.name === query.get('repository') ? { ...r, tags: r.tags.filter((t) => t.name !== query.get('tag')) } : r,
        )
        .filter((r) => r.tags.length);
      return json({});
    }
    const seed = `${query.get('repository')}${query.get('tag')}`.length;
    return json({
      digest: `sha256:${'9f2c41d07be8a365'.repeat(4)}`,
      canDelete: true,
      variants: ['linux/amd64', 'linux/arm64'].map((platform, i) => ({
        platform,
        imageId: `sha256:${'4b7ad1'.repeat(2)}${i}`,
        layers: '6 layers',
        size: seed * 7e6 + i * 3e6,
        labels: { 'org.opencontainers.image.title': query.get('repository') },
      })),
    });
  };

  const terminal = {
    theme: 'Match the app',
    path: '~/.bocker/terminal.json',
    error: null,
    themes: [
      { name: 'Match the app', builtIn: true, match: 'app' },
      { name: 'Always dark', builtIn: true, match: 'dark' },
      ...Object.entries(TERMINAL_THEMES).map(([name, colors]) => ({ name, builtIn: true, colors })),
    ],
  };
  const ARROWS = new RegExp(`${String.fromCharCode(27)}\\[[A-Z]`, 'g');
  const shells = new Map();
  const PROMPT = '\x1b[1;32mbocker@vm\x1b[0m:\x1b[1;34m~\x1b[0m$ ';
  const INSIDE = '/ # ';
  const reply = (line, inside) => {
    const [word, ...rest] = line.trim().split(/\s+/);
    if (!word) return '';
    if (word === 'help') return 'This is a mockup. Try: bocker ps, ls, uname, whoami, echo, clear, exit\r\n';
    if (inside && word === 'whoami') return 'root\r\n';
    if (inside && word === 'ls')
      return `${['bin', 'dev', 'etc', 'home', 'proc', 'tmp', 'usr', 'var'].map((name) => `\x1b[1;34m${name}\x1b[0m`).join('  ')}\r\n`;
    if (word === 'whoami') return 'bocker\r\n';
    if (word === 'uname') return 'Linux vm 6.18.4-lts aarch64 Linux\r\n';
    if (word === 'ls') return '\x1b[1;34mprojects\x1b[0m  notes.txt\r\n';
    if (word === 'echo') return `${rest.join(' ')}\r\n`;
    if (word === 'clear') return '\x1b[2J\x1b[H';
    if (!inside && word === 'bocker' && rest[0] === 'ps')
      return `\x1b[1mNAME            IMAGE                STATUS\x1b[0m\r\n${containers
        .filter((c) => c.running)
        .map((c) => `${c.name.padEnd(16)}${c.image.padEnd(21)}\x1b[32m${listed(c).Status}\x1b[0m\r\n`)
        .join('')}`;
    return `sh: ${word}: not found (this is a mockup, try help)\r\n`;
  };
  const typed = (shell, data) => {
    if (!shell) return;
    for (const key of data.replace(ARROWS, '')) {
      if (key === '\r') {
        const line = shell.line;
        shell.line = '';
        if (line.trim() === 'exit') {
          shell.send('\r\n');
          shell.end();
          return;
        }
        shell.send(`\r\n${reply(line, shell.inside)}${shell.prompt}`);
      } else if (key === '\x7f') {
        if (shell.line) {
          shell.line = shell.line.slice(0, -1);
          shell.send('\b \b');
        }
      } else if (key === '\x03') {
        shell.line = '';
        shell.send(`^C\r\n${shell.prompt}`);
      } else if (key >= ' ') {
        shell.line += key;
        shell.send(key);
      }
    }
  };

  // What `bocker info` prints.
  const INFO = (running, stopped, kept) => `Client: Bocker 0.36.0
 Version:    0.36.0
 Debug Mode: false

Server:
 Containers: ${running + stopped}
  Running: ${running}
  Paused: 0
  Stopped: ${stopped}
 Images: ${kept}
 Server Version: 0.36.0
 Storage Driver: bocker
 Logging Driver: json-file
 Cgroup Driver: cgroupfs
 Cgroup Version: 2
 Plugins:
  Volume: local
  Network: bridge host none
  Log: json-file
 Swarm: inactive
 Runtimes: youki
 Default Runtime: youki
 Init Binary: docker-init
 Security Options:
  seccomp
   Profile: builtin
  rootless
  cgroupns
 Kernel Version: 6.18.4-lts
 Operating System: Alpine Linux
 OSType: linux
 Architecture: aarch64
 CPUs: 4
 Total Memory: 4GiB
 Name: bocker
 ID: ${hex()}
 Docker Root Dir: /home/bocker/.local/share/bocker
 Debug Mode: false
 Experimental: false
 Live Restore Enabled: true
`;

  const answer = async (path, query, method, body, signal) => {
    const id = body?.id ?? query.get('id');
    if (path === 'machine') return json(machine);
    if (path === 'machine/stop' || path === 'machine/start') {
      await wait(1600);
      machine.state = path.endsWith('stop') ? 'stopped' : 'running';
      return json(machine);
    }
    if (path === 'events')
      return stream(
        signal,
        (send) =>
          new Promise((done) => {
            watchers.add(send);
            signal?.addEventListener('abort', () => {
              watchers.delete(send);
              done();
            });
          }),
      );
    if (path === 'containers') return json(containers.map(listed));
    if (path === 'usage') {
      const system = performance.now() + 1000;
      const sample = (place) => {
        // A share that goes up and down, and no more than one processor.
        const cpu = system * 0.01 * (1 + place) + 20 * Math.sin(system / 4000 + place);
        return { cpu, system, cpus: 1, memory: (18 + 31 * place) * 1e6, limit: 4e9 };
      };
      return json(
        Object.fromEntries(containers.filter((c) => c.running).map((c) => [c.id, sample(c.name.length % 7)])),
      );
    }
    if (path === 'images') return json(images);
    if (path === 'volumes') return json({ Volumes: volumes });
    if (path === 'networks') return json(networks);
    if (path === 'info')
      return json({
        ServerVersion: '0.36.0',
        NCPU: 4,
        MemTotal: 4294967296,
        OperatingSystem: 'Alpine Linux',
        Architecture: 'aarch64',
        Warnings: [],
      });
    if (path === 'diagnostics') {
      const running = machine.state === 'running';
      const up = containers.filter((c) => c.running).length;
      return json({
        facts: [
          ['Bocker', '0.36.0 (darwin/arm64)'],
          ['System', 'macOS 26.2'],
          ['Engine', `Bocker VM (vfkit), ${machine.state}, 4 CPUs, 4096 MiB memory, 64 GiB disk`],
        ],
        info: running ? INFO(up, containers.length - up, images.length) : null,
        problem: running ? null : 'The Bocker VM is stopped',
        outdated: null,
        homes: ['/Users/sam'],
      });
    }
    if (path === 'container') {
      const c = find(id);
      if (!c) return refuse(`No such container: ${id}`);
      return json({
        Id: c.id,
        Name: `/${c.name}`,
        Created: c.created,
        Path: c.command.split(' ')[0],
        Args: c.command.split(' ').slice(1),
        State: { Status: c.running ? 'running' : 'exited', StartedAt: c.started },
        Config: { Image: c.image, Env: c.env },
        HostConfig: { RestartPolicy: { Name: 'unless-stopped' } },
        NetworkSettings: { Networks: { [c.project ? `${c.project}_default` : 'bridge']: {} }, Ports: {} },
        Mounts: c.mounts.map(([Source, Destination, RW]) => ({ Source, Destination, RW })),
      });
    }
    if (path === 'logs') return find(id) ? logs(find(id), signal) : refuse('No such container');
    if (path === 'containers/stop' || path === 'containers/start') {
      await wait(500);
      const c = find(id);
      c.running = path.endsWith('start');
      c.ended = 'Exited (0) a few seconds ago';
      if (c.running) c.started = new Date().toISOString();
      return json({});
    }
    if (path === 'containers/remove') {
      containers = containers.filter((c) => c !== find(id));
      return json({});
    }
    if (path === 'image') {
      const port = PORTS[id.split(':')[0]];
      return images.some((i) => i.RepoTags[0] === (id.includes(':') ? id : `${id}:latest`))
        ? json({ Config: { ExposedPorts: port ? { [`${port}/tcp`]: {} } : {} } })
        : refuse('No such image');
    }
    if (path === 'images/pull') return pull(body.image, signal);
    if (path === 'images/remove') {
      if (containers.some((c) => c.image === id))
        return refuse('A container uses this image. Delete the container first.', 409);
      images = images.filter((i) => i.RepoTags[0] !== id && i.Id !== id);
      return json({});
    }
    if (path === 'containers/run') {
      const tag = body.image.includes(':') ? body.image : `${body.image}:latest`;
      if (!images.some((i) => i.RepoTags[0] === tag)) return refuse('No such image');
      if (body.name && find(body.name)) return refuse(`The name ${body.name} is in use.`, 409);
      await wait(500);
      const c = make(
        body.name ||
          `${['calm', 'bright', 'quick'][(Math.random() * 3) | 0]}_${['otter', 'finch', 'maple'][(Math.random() * 3) | 0]}`,
        tag,
        body.command?.join?.(' ') || 'default command',
        { port: body.hostPort, inside: body.containerPort, env: body.env, started: 0 },
      );
      containers = [c, ...containers];
      return json({ Id: c.id });
    }
    if (path === 'volumes/create') {
      if (volumes.some((v) => v.Name === body.name))
        return refuse(`There is already a volume with the name ${body.name}`, 409);
      volumes = [...volumes, { Name: body.name, Driver: 'local', CreatedAt: new Date().toISOString() }];
      return json({});
    }
    if (path === 'networks/create') {
      if (networks.some((n) => n.Name === body.name))
        return refuse(`network with name ${body.name} already exists`, 409);
      const Config = [{ Subnet: body.subnet || `172.${28 + networks.length}.0.0/16` }];
      networks = [...networks, { Name: body.name, Driver: 'bridge', IPAM: { Config } }];
      return json({});
    }
    if (path === 'volumes/remove') {
      if (id === 'shop_db-data' && find('shop-db-1')) return refuse('A container uses this volume.', 409);
      volumes = volumes.filter((v) => v.Name !== id);
      return json({});
    }
    if (path === 'networks/remove') {
      if (id === 'shop_default' && containers.some((c) => c.project))
        return refuse('A container uses this network.', 409);
      networks = networks.filter((n) => n.Name !== id);
      return json({});
    }
    if (path === 'folders') {
      const at = query.get('path') || '/home/you';
      const tree = {
        '/home/you': ['Documents', 'projects'],
        '/home/you/projects': ['blog', 'shop'],
        '/home/you/projects/shop': ['api', 'site'],
      };
      return json({
        path: at,
        parent: at === '/home/you' ? null : at.slice(0, at.lastIndexOf('/')),
        folders: tree[at] ?? [],
      });
    }
    if (path === 'hub/search') {
      const q = query.get('q').toLowerCase();
      const hit = HUB.filter((i) => `${i.name} ${i.description}`.toLowerCase().includes(q));
      return json({ pages: 1, results: q === 'postgres' ? [...hit, ...HUB.filter((i) => !hit.includes(i))] : hit });
    }
    if (path === 'hub/repository') {
      const i = HUB.find((x) => x.name === query.get('name'));
      return json({
        ...i,
        readme: `# ${i.name}\n\n${i.description}\n\n## How to use this image\n\n\`\`\`\nbocker run --name my-${i.name.split('/').pop()} -d ${i.name}\n\`\`\`\n\nThis overview is sample text for the mockup.`,
      });
    }
    if (path === 'hub/tags')
      return json({ more: false, tags: tagsOf().filter((t) => t.name.includes(query.get('filter') ?? '')) });
    if (path === 'terminal') {
      if (method === 'POST') {
        for (const [name, colors] of Object.entries(body.themes ?? {})) {
          terminal.themes = terminal.themes.filter((t) => t.name !== name);
          if (colors) terminal.themes.push({ name, builtIn: false, colors: { ...TERMINAL_THEMES.Bocker, ...colors } });
        }
        const { themes, ...rest } = body;
        Object.assign(terminal, rest);
        terminal.theme ??= 'Match the app';
      }
      return json(terminal);
    }
    if (path === 'shell' || path === 'shell/container') {
      const inside = path !== 'shell';
      if (inside && !containers.find((c) => c.id === body.container)?.running)
        return refuse('The container is not running', 409);
      const id = `s${shells.size + 1}`;
      const prompt = inside ? INSIDE : PROMPT;
      return stream(
        signal,
        (send) =>
          new Promise((done) => {
            shells.set(id, { line: '', send, end: done, prompt, inside });
            signal?.addEventListener('abort', done);
            send(
              `${inside ? '' : 'Welcome to the Bocker VM. '}This is a mockup: type \x1b[1mhelp\x1b[0m.\r\n\r\n${prompt}`,
            );
          }),
        { 'X-Bocker-Shell': id },
      );
    }
    if (path === 'shell/input') {
      typed(shells.get(body.id), body.data);
      return json({});
    }
    if (path === 'shell/size') return json({});
    if (path === 'registry-password') return json({});
    return refuse(`The mockup has no answer for ${path}`);
  };
  window.fetch = async (input, { method = 'GET', body, signal } = {}) => {
    const url = new URL(String(input), 'http://mockup.invalid');
    const path = url.pathname.replace(/^\/api\//, '');
    const response = path.startsWith('registry/')
      ? registry(path.slice(9), url.searchParams, method)
      : await answer(path, url.searchParams, method, body ? JSON.parse(body) : undefined, signal);
    if (method !== 'GET' && !/^(shell|terminal)/.test(path)) tell();
    return response;
  };
}
