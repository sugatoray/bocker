// The My registry section: the images in the registry that `bocker registry
// serve` runs on this computer. The registry keeps its own accounts. The
// sign-in stays in this page's memory, and goes only to the registry.

import { ago, button, facts, heading, node, size, table } from './dom.js';

// How many tags to read at once, so other requests still get a connection.
const AT_ONCE = 3;

// The account, kept while the page is open so other sections can be visited.
let account = null;

const WORDS = {
  401: 'The registry did not accept this username and password.',
  403: 'Your account may not do this in this repository.',
  404: 'The registry no longer has this. Refresh to see what it has now.',
  412: 'This tag has changed since you opened it. Refresh, and look at it again before you delete it.',
};

async function send(api, path, options = {}, authorization = account?.authorization) {
  const headers = { ...options.headers, Authorization: authorization };
  const response = await api.registry(path, { ...options, headers });
  if (response.ok) return response;
  const body = await response.json().catch(() => ({}));
  const message = WORDS[response.status] ?? body.message ?? `The registry answered ${response.status}.`;
  throw Object.assign(new Error(message), { status: response.status });
}

function basic(username, password) {
  const bytes = new TextEncoder().encode(`${username}:${password}`);
  return `Basic ${btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(''))}`;
}

function command(text) {
  const copy = button('Copy', 'primary', async () => {
    try {
      await navigator.clipboard.writeText(text);
      copy.textContent = 'Copied';
    } catch {
      copy.textContent = 'Select the text to copy it';
    }
  });
  return node('div', { className: 'pull' }, node('code', {}, text), copy);
}

export function mount(element, api, rest) {
  // A newer screen, or leaving the section, makes older answers stale.
  let turn = 0;
  const begin = () => {
    turn += 1;
    const mine = turn;
    return () => mine === turn;
  };

  const signOut = () => {
    account = null;
    signIn();
  };
  const actions = () => [button('Refresh', 'secondary', show), button('Sign out', 'secondary', signOut)];
  const note = () => node('p', { className: 'muted' }, `${account.address}, signed in as ${account.username}`);

  function failed(error) {
    if (error.status === 401) {
      account = null;
      signIn(error.message);
    } else if (error.status === 503) {
      stopped();
    } else {
      element.replaceChildren(
        heading('My registry', '', button('Try again', 'secondary', show)),
        node('p', { className: 'error', role: 'alert' }, error.message),
      );
    }
  }

  function stopped() {
    begin();
    element.replaceChildren(
      node(
        'section',
        { className: 'panel notice' },
        node('h1', {}, 'Your registry isn’t running'),
        node(
          'p',
          { className: 'muted' },
          'It keeps images that you push on this computer. Add an account once, then start the registry in a terminal and leave it open.',
        ),
        node('code', {}, 'bocker registry user add NAME --password-stdin'),
        node('code', {}, 'bocker registry serve'),
        button('Try again', 'primary', show),
      ),
    );
  }

  function signIn(message = '') {
    const current = begin();
    const error = node('p', { className: 'error', role: 'alert' }, message);
    const username = node('input', { id: 'registry-username', autocomplete: 'username', required: true });
    const password = node('input', {
      id: 'registry-password',
      type: 'password',
      autocomplete: 'current-password',
      required: true,
    });
    const go = node('button', { className: 'button button-primary' }, 'Sign in');
    const form = node(
      'form',
      { className: 'panel notice' },
      node('h1', {}, 'Sign in to your registry'),
      node('p', { className: 'muted' }, 'Use an account that you added with this command.'),
      node('code', {}, 'bocker registry user add NAME --password-stdin'),
      node('label', {}, 'Username', username),
      node('label', {}, 'Password', password),
      error,
      go,
    );
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      go.disabled = true;
      error.textContent = '';
      const authorization = basic(username.value, password.value);
      try {
        const response = await send(api, 'api/repositories', {}, authorization);
        if (!current()) return;
        account = {
          username: username.value,
          authorization,
          address: response.headers.get('X-Bocker-Registry'),
        };
        show();
      } catch (failure) {
        if (!current()) return;
        if (failure.status === 503) return stopped();
        error.textContent = failure.message;
        go.disabled = false;
      }
    });
    element.replaceChildren(form);
    username.focus();
  }

  async function show() {
    const current = begin();
    if (!account) {
      // Without an account the registry still says whether it runs.
      try {
        const response = await api.registry('v2/');
        if (!current()) return;
        if (response.status === 503) stopped();
        else signIn();
      } catch (error) {
        if (current()) failed(error);
      }
      return;
    }
    try {
      const { repositories } = await (await send(api, 'api/repositories')).json();
      if (!current()) return;
      if (rest) {
        const repository = repositories.find((item) => item.name === rest);
        if (repository) drawRepository(repository, current);
        else gone();
      } else {
        drawList(repositories);
      }
    } catch (error) {
      if (current()) failed(error);
    }
  }

  function drawList(repositories) {
    const push = node(
      'section',
      {},
      node('h2', {}, 'Push an image here'),
      command(`bocker login --insecure-registry -u ${account.username} --password-stdin ${account.address}`),
      command(`bocker tag my-app:latest ${account.address}/my-app:latest`),
      command(`bocker push --insecure-registry ${account.address}/my-app:latest`),
    );
    if (!repositories.length) {
      const empty = node(
        'section',
        { className: 'panel notice' },
        node('h2', {}, 'No images yet'),
        node('p', { className: 'muted' }, 'Images that you push to this registry appear here.'),
      );
      element.replaceChildren(heading('My registry', note(), ...actions()), empty, push);
      return;
    }
    const list = node('div', {});
    const filter = node('input', { type: 'search', placeholder: 'Filter', 'aria-label': 'Filter repositories' });
    const draw = () => {
      const text = filter.value.trim().toLowerCase();
      const rows = repositories
        .filter((item) => item.name.toLowerCase().includes(text))
        .map((item) => {
          const newest = Math.max(...item.tags.map((tag) => new Date(tag.updated)));
          const link = node('a', { className: 'link', href: `#registry/${item.name}` }, item.name);
          return [link, String(item.tags.length), ago(newest)];
        });
      list.replaceChildren(
        rows.length
          ? table(['Repository', 'Tags', 'Last push'], rows)
          : node('p', { className: 'muted' }, 'No repository matches this filter.'),
      );
    };
    filter.addEventListener('input', draw);
    draw();
    element.replaceChildren(heading('My registry', note(), filter, ...actions()), list, push);
  }

  const back = () => node('p', {}, node('a', { href: '#registry' }, '← My registry'));

  function gone() {
    element.replaceChildren(
      back(),
      heading(rest, '', ...actions()),
      node('p', { className: 'muted' }, 'This repository has no tags, or your account may not read it.'),
    );
  }

  async function drawRepository(repository, current) {
    const tags = [...repository.tags].sort((a, b) => new Date(b.updated) - new Date(a.updated));
    const found = new Map();
    const list = node('div', {});
    const chosen = node('div', {});
    const problem = node('p', { className: 'error', role: 'alert' });
    let selected = tags[0].name;

    const remove = async (tag, digest) => {
      const name = `${repository.name}:${tag}`;
      const query = new URLSearchParams({ repository: repository.name, tag });
      const text = 'Pulls that use this tag will stop working. Other tags of the image stay.';
      const done = await api.ask(`Delete ${name}?`, text, 'Delete', () =>
        send(api, `api/image?${query}`, { method: 'DELETE', headers: { 'If-Match': `"${digest}"` } }),
      );
      if (done && current()) show();
    };

    const draw = () => {
      const rows = tags.map((tag) => {
        const image = found.get(tag.name);
        const buttons = [
          button(
            'Details',
            'secondary',
            () => {
              selected = tag.name;
              detail();
              chosen.querySelector('h2').focus();
            },
            `Details of ${tag.name}`,
          ),
        ];
        if (image?.canDelete) {
          buttons.push(button('Delete', 'danger', () => remove(tag.name, image.digest), `Delete ${tag.name}`));
        }
        const platforms = image?.variants.map((variant) => variant.platform.replace(/^linux\//, ''));
        return [
          node('code', {}, tag.name),
          platforms ? platforms.join(', ') || 'Unknown' : '…',
          image ? image.variants.map((variant) => size(variant.size)).join(', ') : '…',
          ago(tag.updated),
          node('div', { className: 'actions' }, ...buttons),
        ];
      });
      const focused = list.contains(document.activeElement) && document.activeElement.getAttribute('aria-label');
      list.replaceChildren(table(['Tag', 'Platforms', 'Layer size', 'Pushed', 'Actions'], rows));
      if (focused) [...list.querySelectorAll('button')].find((item) => item.ariaLabel === focused)?.focus();
    };

    const detail = () => {
      const image = found.get(selected);
      const reference = `${account.address}/${repository.name}:${selected}`;
      const variants = image?.variants ?? [];
      chosen.replaceChildren(
        node('h2', { tabIndex: -1 }, `${repository.name}:${selected}`),
        command(`bocker pull --insecure-registry ${reference}`),
        ...(image ? [facts([['Manifest digest', node('code', {}, image.digest)]])] : []),
        ...variants.map((variant) =>
          facts([
            ['Platform', variant.platform],
            ['Image ID', node('code', {}, variant.imageId)],
            ['Layers', `${variant.layers}, ${size(variant.size)}`],
            ['Labels', Object.entries(variant.labels).map(([name, value]) => `${name}=${value}`)],
          ]),
        ),
      );
    };

    element.replaceChildren(back(), heading(repository.name, note(), ...actions()), problem, list, chosen);
    draw();
    detail();

    const waiting = [...tags];
    const read = async () => {
      while (waiting.length && current()) {
        const tag = waiting.shift();
        const query = new URLSearchParams({ repository: repository.name, tag: tag.name });
        const image = await (await send(api, `api/image?${query}`)).json();
        if (!current()) return;
        found.set(tag.name, image);
        draw();
        if (tag.name === selected) detail();
      }
    };
    try {
      await Promise.all(Array.from({ length: AT_ONCE }, read));
    } catch (error) {
      if (!current()) return;
      if (error.status === 401 || error.status === 503) failed(error);
      else problem.textContent = error.message;
    }
  }

  show();
  return begin;
}
