// The cards of My registry before its images: one signs in, or sets a new
// password, and one says that the registry doesn't run.

import { button, node } from './dom.js';

// Where the sign-in card has its help. The first is the default.
export const PLACES = [
  ['under', 'Under the button'],
  ['corner', 'In the corner of the card'],
  ['beside', 'At the top of the page'],
];
const KEY = 'bocker-help';
const ADD = 'bocker registry user add NAME --password-stdin';
const HELP = 'How to add an account';

let chosen = PLACES[0][0];
try {
  const saved = localStorage.getItem(KEY);
  if (PLACES.some(([place]) => place === saved)) chosen = saved;
} catch {
  // The browser blocks storage.
}

/** Where the help is now. */
export const helpPlace = () => chosen;

/** Moves the help, also on a card that is open. */
export function moveHelp(place) {
  chosen = place;
  try {
    localStorage.setItem(KEY, place);
  } catch {
    // The choice then lasts until the page closes.
  }
  document.dispatchEvent(new CustomEvent('bocker-help'));
}

/** A command with a button that copies it. */
export function command(text, kind = 'primary') {
  const copy = button('Copy', kind, async () => {
    try {
      await navigator.clipboard.writeText(text);
      copy.textContent = 'Copied';
    } catch {
      copy.textContent = 'Select the text to copy it';
    }
  });
  // An option stays in one piece when the line wraps.
  const parts = text.split(/(?= --)/).map((part) => node('span', {}, part));
  return node('div', { className: 'pull' }, node('code', {}, ...parts), copy);
}

const SHAPES = {
  registry: 'M4 4h16v6H4zM4 14h16v6H4zM8 7h.01M8 17h.01',
  help: 'M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18M9.6 9.4a2.5 2.5 0 1 1 3.6 2.3c-.8.4-1.2.9-1.2 1.8M12 16.6h.01',
  open: 'M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6',
  closed:
    'M2.5 9.5C4.6 12.8 8 14.8 12 14.8s7.4-2 9.5-5.3M12 14.8v3.4M7.3 13.8l-1.5 3M16.7 13.8l1.5 3M3.9 11.4l-1.9 2M20.1 11.4l1.9 2',
};

function icon(name) {
  const make = (tag) => document.createElementNS('http://www.w3.org/2000/svg', tag);
  const svg = make('svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  const path = make('path');
  path.setAttribute('d', SHAPES[name]);
  svg.append(path);
  return svg;
}

const tile = () => node('div', { className: 'gate-tile' }, icon('registry'));
const small = (...text) => node('p', { className: 'muted' }, ...text);
const step = (title, ...rest) => node('li', {}, node('strong', {}, title), ...rest);

// The command reads the password until the end of its input.
function typed() {
  const key = (name) => node('kbd', {}, name);
  const windows = /win/i.test(navigator.userAgentData?.platform ?? navigator.platform);
  const end = windows
    ? [key('Enter'), ', ', key('Ctrl'), '+', key('Z'), ' and ', key('Enter'), '.']
    : [key('Enter'), ' and ', key('Ctrl'), '+', key('D'), '.'];
  return small('Type a password, then press ', ...end);
}

const addAccount = (when) =>
  step(
    'Add an account',
    small(when, ', with your own name for ', node('code', {}, 'NAME'), '.'),
    command(ADD, 'secondary'),
    typed(),
  );

/** The card for a registry that doesn't run. */
export const stoppedCard = (again) =>
  node(
    'div',
    { className: 'gate' },
    node(
      'section',
      { className: 'gate-card gate-wide' },
      node(
        'div',
        { className: 'gate-main' },
        tile(),
        node('h1', {}, 'Your registry isn’t running'),
        node('p', { className: 'muted gate-note' }, 'It keeps images that you push on this computer.'),
        node(
          'ol',
          { className: 'gate-steps' },
          addAccount('Only once, in a terminal'),
          step(
            'Start the registry',
            small('In a terminal that you leave open.'),
            command('bocker registry serve', 'secondary'),
          ),
        ),
        button('Try again', 'primary', again),
      ),
    ),
  );

// A form with one main button. `act` gets the values, and what it throws is shown.
function form(fields, label, act, ...rest) {
  const error = node('p', { className: 'error', role: 'alert' });
  const go = node('button', { className: 'button button-primary' }, label);
  const element = node('form', {}, ...fields, error, go, ...rest);
  element.addEventListener('submit', async (event) => {
    event.preventDefault();
    go.disabled = true;
    error.textContent = '';
    try {
      await act();
    } catch (failure) {
      error.textContent = failure.message;
    }
    go.disabled = false;
  });
  return { element, error };
}

const link = (text, action, properties = {}) => {
  const element = node(
    'button',
    { type: 'button', ...properties, className: `gate-link ${properties.className ?? ''}` },
    text,
  );
  element.addEventListener('click', action);
  return element;
};

const eyes = new WeakMap();

// Shows or hides the password in a field. The eye is open while it shows.
function reveal(input, shown) {
  const eye = eyes.get(input);
  input.type = shown ? 'text' : 'password';
  eye.replaceChildren(icon(shown ? 'open' : 'closed'));
  eye.title = shown ? 'Hide password' : 'Show password';
  eye.ariaLabel = eye.title;
}

// The label of a password field, and the eye inside the field.
function secret(text, input) {
  const eye = node('button', { type: 'button', className: 'gate-eye' });
  eyes.set(input, eye);
  reveal(input, false);
  eye.addEventListener('click', () => reveal(input, input.type === 'password'));
  return [node('label', {}, text, input), eye];
}

/**
 * The card that signs in to the registry at `address`. `enter` and `reset` get
 * a username and a password. `message` says what was wrong before.
 */
export function signInCard({ address, message, enter, reset }) {
  const input = (id, properties) => node('input', { id, required: true, spellcheck: false, ...properties });
  const username = input('registry-username', { autocomplete: 'username', autocapitalize: 'none' });
  const password = input('registry-password', { type: 'password', autocomplete: 'current-password' });
  const fresh = input('registry-new-password', { type: 'password', autocomplete: 'new-password' });
  const name = node('label', {}, 'Username', username);

  // Every password is hidden again when it is sent, and when the card changes.
  const hide = () => {
    for (const field of [password, fresh]) reveal(field, false);
  };

  const title = node('h1', {});
  const note = node('p', { className: 'muted gate-note' });
  const forgot = link('Forgot it?', () => swap(true), { ariaLabel: 'Forgot it? Set a new password' });
  const signing = form(
    [name, node('div', { className: 'gate-field' }, ...secret('Password', password), forgot)],
    'Sign in',
    () => {
      hide();
      return enter(username.value, password.value);
    },
  );
  const setting = form(
    [node('div', { className: 'gate-field' }, ...secret('New password', fresh))],
    'Save and sign in',
    () => {
      hide();
      return reset(username.value, fresh.value);
    },
    link('Back to sign in', () => swap(false)),
  );
  signing.error.textContent = message;

  const steps = node(
    'section',
    { className: 'gate-help', id: 'registry-help', 'aria-label': HELP },
    node(
      'div',
      {},
      node('h2', {}, 'First time here?'),
      node(
        'ol',
        { className: 'gate-steps' },
        addAccount('Run this in a terminal'),
        step('Sign in', small('Use the name and password that you chose.')),
        step('Push an image', small('This page then shows you the commands.')),
      ),
    ),
  );
  const words = node('span', {});
  const help = node('button', { type: 'button', 'aria-controls': steps.id }, icon('help'), words);
  const top = node('div', { className: 'gate-top' }, tile());
  const inner = node('div', { className: 'gate-main' }, top, title, note, signing.element, setting.element);
  const card = node('div', { className: 'gate-card' }, inner, steps);
  const element = node('div', { className: 'gate' }, card);

  let open = false;
  function toggle(now) {
    open = now;
    element.classList.toggle('gate-open', open);
    help.setAttribute('aria-expanded', open);
    words.textContent = { under: open ? 'Hide the steps' : HELP, beside: 'Help' }[chosen] ?? '';
    help.ariaLabel = chosen === 'corner' ? HELP : null;
    help.title = chosen === 'corner' ? HELP : '';
  }
  function place() {
    help.className = `gate-ask gate-ask-${chosen}`;
    element.dataset.help = chosen;
    if (chosen === 'under') inner.append(help);
    else if (chosen === 'corner') top.append(help);
    else element.prepend(help);
    toggle(open);
  }
  // Signing in and a new password share the username.
  function swap(setNew) {
    toggle(false);
    hide();
    help.hidden = setNew;
    signing.element.hidden = setNew;
    setting.element.hidden = !setNew;
    (setNew ? setting : signing).element.prepend(name);
    title.textContent = setNew ? 'Set a new password' : 'Sign in to your registry';
    note.textContent = setNew ? 'Your images and your access stay as they are.' : `${address}, on this computer`;
    if (!element.isConnected) return;
    if (!username.value) username.focus();
    else (setNew ? fresh : password).focus();
  }

  help.addEventListener('click', () => toggle(!open));
  element.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    if (open) {
      toggle(false);
      help.focus();
    } else if (signing.element.hidden) {
      swap(false);
    }
  });
  document.addEventListener('bocker-help', function moved() {
    if (element.isConnected) place();
    else document.removeEventListener('bocker-help', moved);
  });
  swap(false);
  place();
  return { element, focus: () => username.focus() };
}
