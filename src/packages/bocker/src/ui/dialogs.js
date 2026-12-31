// The dialogs every section can open: a question, Run, Pull, and the folder
// picker in Run.

import { button, node } from './dom.js';

let last = 0;

// Opens a dialog with a form. `close` resolves the promise it returns with.
export function open(title, build) {
  return new Promise((resolve) => {
    last += 1;
    const id = `dialog-${last}`;
    const form = node('form', {}, node('h2', { id }, title));
    const dialog = node('dialog', { 'aria-labelledby': id }, form);
    let result;
    const close = (value) => {
      result = value;
      dialog.close();
    };
    dialog.addEventListener('close', () => {
      dialog.remove();
      resolve(result);
    });
    build(form, close, dialog);
    document.body.append(dialog);
    dialog.showModal();
  });
}

export function field(label, properties, tag = 'input') {
  const input = node(tag, { autocomplete: 'off', spellcheck: false, ...properties });
  return [node('label', {}, label, input), input];
}

export function problem() {
  return node('p', { className: 'error', role: 'alert' });
}

// Asks before something that can't be undone. `action` does it, and an error
// stays in the dialog.
export function ask(title, text, verb, action) {
  return open(title, (form, close) => {
    const error = problem();
    const yes = node('button', { className: 'button button-danger' }, verb);
    const no = button('Cancel', 'secondary', () => close(false));
    form.append(node('p', { className: 'muted' }, text), error, node('div', { className: 'dialog-actions' }, no, yes));
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      yes.disabled = true;
      error.textContent = '';
      try {
        await action();
        close(true);
      } catch (failure) {
        error.textContent = failure.message;
        yes.disabled = false;
      }
    });
  });
}

// Pulls an image and shows a line for each layer.
async function pullInto(api, image, output, signal) {
  const layers = new Map();
  let failure;
  await api.stream('/api/images/pull', { body: { image }, signal }, (line) => {
    if (!line) return;
    const step = JSON.parse(line);
    if (step.error) failure = step.error;
    const key = step.progressDetail ? step.id : layers.size;
    const id = step.progressDetail ? `${step.id}: ` : '';
    layers.set(key, `${id}${step.status ?? step.error} ${step.progress ?? ''}`);
    output.textContent = [...layers.values()].join('\n');
    output.scrollTop = output.scrollHeight;
  });
  if (failure) throw new Error(failure);
}

export function pull(api, image = '') {
  return open('Pull an image', (form, close, dialog) => {
    const stop = new AbortController();
    const [label, input] = field('Image', { required: true, value: image, placeholder: 'nginx:alpine' });
    const output = node('pre', { className: 'progress', tabIndex: 0, 'aria-label': 'Progress' });
    const error = problem();
    const go = node('button', { className: 'button button-primary' }, 'Pull');
    const leave = button('Cancel', 'secondary', () => close());
    form.append(label, output, error, node('div', { className: 'dialog-actions' }, leave, go));
    dialog.addEventListener('close', () => stop.abort());
    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      go.disabled = true;
      error.textContent = '';
      go.textContent = 'Pulling…';
      try {
        await pullInto(api, input.value.trim(), output, stop.signal);
        api.refresh();
        go.hidden = true;
        leave.textContent = 'Close';
        leave.focus();
      } catch (failure) {
        error.textContent = failure.message;
        go.textContent = 'Pull';
        go.disabled = false;
      }
    });
  });
}

// Splits a command as a shell does, without expanding anything.
export function words(text) {
  const found = [];
  let word = null;
  let quote = '';
  for (let index = 0; index < text.length; index += 1) {
    const letter = text[index];
    if (letter === '\\' && quote !== "'" && index + 1 < text.length) {
      index += 1;
      word = (word ?? '') + text[index];
    } else if (quote) {
      if (letter === quote) quote = '';
      else word += letter;
    } else if (letter === '"' || letter === "'") {
      quote = letter;
      word ??= '';
    } else if (/\s/.test(letter)) {
      if (word !== null) found.push(word);
      word = null;
    } else {
      word = (word ?? '') + letter;
    }
  }
  if (quote) throw new Error(`The command has a ${quote} without its pair`);
  if (word !== null) found.push(word);
  return found;
}

function pickFolder(api, start) {
  return open('Choose a folder', (form, close) => {
    const here = node('code', {});
    const list = node('ul', { className: 'picker' });
    const error = problem();
    const choose = node('button', { className: 'button button-primary' }, 'Choose this folder');
    let current = '';
    const entry = (text, path) => {
      const item = node('button', { type: 'button' }, text);
      item.addEventListener('click', () => show(path));
      return node('li', {}, item);
    };
    async function show(path) {
      error.textContent = '';
      try {
        const answer = await api.get(`/api/folders?${new URLSearchParams({ path })}`);
        current = answer.path;
        here.textContent = current;
        const separator = current.includes('\\') ? '\\' : '/';
        const base = current.endsWith(separator) ? current : current + separator;
        list.replaceChildren(
          ...(answer.parent ? [entry('↑ Up one folder', answer.parent)] : []),
          ...answer.folders.map((name) => entry(name, base + name)),
        );
        list.scrollTop = 0;
        list.querySelector('button')?.focus();
      } catch (failure) {
        error.textContent = failure.message;
        // A path typed by hand can be wrong: start from the home folder.
        if (!current && path) show('');
      }
    }
    form.append(
      node('p', {}, here),
      list,
      error,
      node(
        'div',
        { className: 'dialog-actions' },
        button('Cancel', 'secondary', () => close()),
        choose,
      ),
    );
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (current) close(current);
    });
    show(start);
  });
}

function folderFields(api, count) {
  const [hostLabel, host] = field(`Folder ${count} on this computer`, { required: true });
  const [targetLabel, target] = field(`Folder ${count} in the container`, { required: true, placeholder: '/data' });
  const readOnly = node('input', { type: 'checkbox', checked: true });
  const choose = button('Choose…', 'secondary', async () => {
    const picked = await pickFolder(api, host.value);
    if (picked) host.value = picked;
  });
  const remove = button('Remove', 'secondary', () => row.remove(), `Remove folder ${count}`);
  const row = node(
    'div',
    { className: 'folder' },
    hostLabel,
    targetLabel,
    node('label', { className: 'check' }, readOnly, 'The container can only read it'),
    node('div', { className: 'actions' }, choose, remove),
  );
  row.value = () => ({ host: host.value.trim(), container: target.value.trim(), readOnly: readOnly.checked });
  return row;
}

export function run(api, image = '') {
  return open('Run a container', (form, close, dialog) => {
    const stop = new AbortController();
    dialog.addEventListener('close', () => stop.abort());
    const [imageLabel, imageInput] = field('Image', { required: true, value: image, placeholder: 'nginx:alpine' });
    const [nameLabel, name] = field('Name (optional)', {});
    const [outsideLabel, outside] = field('Port on this computer (optional)', {
      inputMode: 'numeric',
      placeholder: '8080',
    });
    const [insideLabel, inside] = field('Port in the container', { inputMode: 'numeric', placeholder: '80' });
    const [envLabel, env] = field('Variables (optional), one NAME=VALUE on each line', { rows: 2 }, 'textarea');
    const [commandLabel, command] = field('Command (optional)', { placeholder: "The image's own" });
    const folders = node('div', {});
    const none = node('p', { className: 'muted' }, 'The container gets none of your folders unless you add them here.');
    let count = 0;
    const add = button('Add a folder', 'secondary', () => {
      count += 1;
      const row = folderFields(api, count);
      add.before(row);
      row.querySelector('input').focus();
    });
    folders.append(none, add);
    const output = node('pre', { className: 'progress', tabIndex: 0, 'aria-label': 'Progress' });
    const error = problem();
    const go = node('button', { className: 'button button-primary' }, 'Run');
    form.append(
      imageLabel,
      nameLabel,
      node('div', { className: 'pair' }, outsideLabel, insideLabel),
      node('fieldset', {}, node('legend', {}, 'Folders'), folders),
      envLabel,
      commandLabel,
      output,
      error,
      node(
        'div',
        { className: 'dialog-actions' },
        button('Cancel', 'secondary', () => close()),
        go,
      ),
    );

    // Suggest the port the image says it listens on.
    async function suggest() {
      const id = imageInput.value.trim();
      if (!id || inside.value) return;
      try {
        const answer = await api.get(`/api/image?${new URLSearchParams({ id })}`);
        const [port] = Object.keys(answer.Config?.ExposedPorts ?? {});
        if (port?.endsWith('/tcp') && !inside.value) inside.value = port.slice(0, -4);
      } catch {
        // Not pulled yet: Run pulls it.
      }
    }
    imageInput.addEventListener('change', suggest);
    suggest();

    function container() {
      const port = (input) => (input.value.trim() ? Number(input.value) : null);
      return {
        image: imageInput.value.trim(),
        name: name.value.trim(),
        hostPort: port(outside),
        containerPort: outside.value.trim() ? port(inside) : null,
        env: env.value.split('\n').filter((line) => line.trim()),
        command: words(command.value),
        folders: [...folders.querySelectorAll('.folder')].map((row) => row.value()),
      };
    }

    async function start(request) {
      try {
        return await api.post('/api/containers/run', request);
      } catch (failure) {
        if (failure.body?.confirm === 'home' && !request.shareHome) {
          const agreed = await ask('Share your whole home folder?', failure.message, 'Share it', async () => {});
          if (!agreed) return null;
          return start({ ...request, shareHome: true });
        }
        if (failure.status === 404 && !request.pulled) {
          go.textContent = 'Pulling the image…';
          await pullInto(api, request.image, output, stop.signal);
          return start({ ...request, pulled: true });
        }
        throw failure;
      }
    }

    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      error.textContent = '';
      go.disabled = true;
      go.textContent = 'Starting…';
      try {
        const started = await start(container());
        if (started) {
          api.refresh();
          close(started.Id);
          return;
        }
      } catch (failure) {
        error.textContent = failure.message;
      }
      go.disabled = false;
      go.textContent = 'Run';
    });
  });
}
