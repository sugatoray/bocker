// A shell inside the Bocker VM or a container. It stays open while the user
// looks at other sections, and ends when the page closes.

import { button, heading, node } from './dom.js';
import * as themes from './terminal-themes.js';
import { FitAddon } from './xterm/addon-fit.mjs';
import { Terminal } from './xterm/xterm.mjs';

// xterm.js writes its colours and sizes into <style> elements and style
// attributes, which the page's security policy refuses. These go through the
// browser's style objects instead, so the policy can stay strict.
const create = document.createElement.bind(document);
document.createElement = (tag, options) => {
  // Even an empty <style> is refused, so something inert takes its place.
  const element = create(tag === 'style' ? 'template' : tag, options);
  if (tag === 'style') {
    const sheet = new CSSStyleSheet();
    document.adoptedStyleSheets.push(sheet);
    Object.defineProperty(element, 'textContent', { set: (text) => sheet.replaceSync(text) });
    element.remove = () => {
      document.adoptedStyleSheets = document.adoptedStyleSheets.filter((other) => other !== sheet);
      Element.prototype.remove.call(element);
    };
  } else if (tag === 'span') {
    element.setAttribute = (name, value) => {
      if (name === 'style') element.style.cssText = value;
      else Element.prototype.setAttribute.call(element, name, value);
    };
  }
  return element;
};

let agreed = false;
// The last shell of each place: the VM, or a container by its ID.
const shells = new Map();

// Reloading or closing the page ends the shell, and Ctrl+W is a common key
// in one.
window.addEventListener('beforeunload', (event) => {
  if ([...shells.values()].some((shell) => shell.running)) event.preventDefault();
});

async function connect(api, place) {
  await themes.load(api);
  const terminal = new Terminal(themes.options());
  const fit = new FitAddon();
  terminal.loadAddon(fit);
  // Shift+Tab leaves the terminal, so the keyboard isn't trapped in it.
  terminal.attachCustomKeyEventHandler((event) => !(event.key === 'Tab' && event.shiftKey));
  const stop = new AbortController();
  const shell = { terminal, fit, running: true, element: node('div', { className: 'vm-shell' }), stop };

  const response = await place.open({ rows: terminal.rows, cols: terminal.cols }, stop.signal);
  if (!response) return null;
  const id = response.headers.get('X-Bocker-Shell');

  // One request at a time keeps the keys in order.
  let typed = '';
  let sending = false;
  const send = async () => {
    if (sending) return;
    sending = true;
    try {
      while (typed) {
        const data = typed.slice(0, 16384);
        typed = typed.slice(16384);
        await api.post('/api/shell/input', { id, data });
      }
    } catch {
      typed = '';
    }
    sending = false;
  };
  terminal.onData((data) => {
    if (!shell.running) return;
    typed += data;
    send();
  });
  terminal.onResize(({ rows, cols }) => {
    if (shell.running) api.post('/api/shell/size', { id, rows, cols }).catch(() => {});
  });

  shell.done = (async () => {
    const reader = response.body.getReader();
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        // Wait for the terminal, so fast output can't fill the memory.
        await new Promise((resolve) => terminal.write(value, resolve));
      }
    } catch {
      // The VM, the container or `bocker ui` stopped, or the user ended the shell.
    }
    shell.running = false;
    terminal.options.disableStdin = true;
    terminal.options.cursorBlink = false;
  })();
  return shell;
}

// The shell of one place, with what the page says about it. `around` puts the
// note and the button on the page.
export function panel(element, api, place) {
  let left = false;
  let current = shells.get(place.key);
  const error = node('p', { className: 'error', role: 'alert' });
  const note = node('p', { className: 'muted' });
  const start = button('Open a shell', 'primary', () => begin());
  const end = button('End the shell', 'secondary', () => current?.stop.abort());

  // Gives the terminal and the card around it the look that the user chose.
  let worn = [];
  function dress() {
    for (const name of worn) card.style.removeProperty(name);
    const colors = themes.card();
    worn = Object.keys(colors);
    for (const name of worn) card.style.setProperty(name, colors[name]);
    if (!current) return;
    const { terminal, fit, running } = current;
    Object.assign(terminal.options, themes.options());
    if (!running) terminal.options.cursorBlink = false;
    if (terminal.element && current.element.isConnected) fit.fit();
  }
  const menu = themes.menu(api, dress);
  const bar = node(
    'div',
    { className: 'shell-bar' },
    node('span', { className: 'who' }, place.who),
    menu.select,
    menu.customize,
    end,
  );
  const card = node('div', { className: 'console' }, bar);
  element.append(place.around(note, start), error, menu.error);

  // In the next frame: a fit changes the page, and a change during the
  // observer's own turn is an error in the browser.
  let fitting = 0;
  const resize = new ResizeObserver(() => {
    cancelAnimationFrame(fitting);
    fitting = requestAnimationFrame(() => {
      if (current?.element.isConnected && current.terminal.element) current.fit.fit();
    });
  });

  function draw() {
    if (left) return;
    const running = Boolean(current?.running);
    start.hidden = running;
    end.hidden = !running;
    bar.dataset.state = running ? 'running' : 'ended';
    note.textContent = running
      ? `${place.user} Closing this page ends the shell. Shift+Tab leaves the terminal.`
      : current
        ? 'The shell has ended.'
        : place.purpose;
    if (current && !current.element.isConnected) {
      card.replaceChildren(bar, current.element);
      if (!card.isConnected) element.append(card);
      resize.observe(current.element);
      if (!current.terminal.element) current.terminal.open(current.element);
      if (running) {
        current.fit.fit();
        current.terminal.focus();
      }
    }
  }

  async function begin() {
    start.disabled = true;
    error.textContent = '';
    try {
      const shell = await connect(api, place);
      if (shell) {
        current?.terminal.dispose();
        current = shell;
        shells.set(place.key, shell);
        card.replaceChildren(bar);
        dress();
        shell.done.then(draw);
      }
    } catch (failure) {
      error.textContent = failure.message;
    }
    start.disabled = false;
    draw();
  }

  draw();
  menu.start();
  if (current?.running) current.done.then(draw);
  return () => {
    left = true;
    menu.leave();
    resize.disconnect();
    cancelAnimationFrame(fitting);
  };
}

export function mount(element, api) {
  const open = async (size, signal) => {
    try {
      return await api.open('/api/shell', { ...size, shareHome: agreed }, signal);
    } catch (failure) {
      if (failure.body?.confirm !== 'home' || agreed) throw failure;
      agreed = Boolean(await api.ask('Open a shell in the VM?', failure.message, 'Open the shell', async () => {}));
      return agreed ? open(size, signal) : null;
    }
  };
  return panel(element, api, {
    key: 'vm',
    who: 'bocker@vm',
    user: 'You are the user bocker, not root.',
    purpose: 'Run commands inside the Linux VM that runs your containers.',
    around: (note, start) => heading('VM shell', note, start),
    open,
  });
}
