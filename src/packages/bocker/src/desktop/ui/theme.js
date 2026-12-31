// The theme of every Bocker page, which has two parts:
// - the look: Lights Out (the default), Lights Out Green, Evergreen or Panes
// - its colors: light, dark, or those of the system
// A page loads this in its head without `defer`, so that it never shows in
// another theme first. It connects:
// - every button with `data-theme-toggle`, which switches light and dark
// - the radio buttons with the name `look`, and those with the name `theme`:
//   `light`, `dark` and `system`
// After a page adds such a button later, it calls `bockerTheme.connect()`.
// `document` gets a `bocker-theme` event when the colors on show change, with
// `light` or `dark` in `detail`, and a `bocker-look` event with the new look.
(() => {
  const KEY = 'bocker-theme';
  const LOOK_KEY = 'bocker-look';
  // The first is the default. theme.css has the colors of each.
  const LOOKS = ['lightsout', 'lightsout-green', 'evergreen', 'panes'];
  const CHOICES = ['system', 'light', 'dark'];
  const system = window.matchMedia('(prefers-color-scheme: dark)');
  let choice = read(KEY, CHOICES);
  let look = read(LOOK_KEY, LOOKS);

  // What the browser saved, or else the first of the values.
  function read(key, values) {
    try {
      const saved = localStorage.getItem(key);
      return values.includes(saved) ? saved : values[0];
    } catch {
      return values[0]; // The browser blocks storage.
    }
  }

  function save(key, value) {
    try {
      localStorage.setItem(key, value);
    } catch {
      // The choice then lasts until the page closes.
    }
  }

  function shown() {
    if (choice !== 'system') return choice;
    return system.matches ? 'dark' : 'light';
  }

  function set(name, value) {
    const { dataset } = document.documentElement;
    if (dataset[name] === value) return;
    dataset[name] = value;
    document.dispatchEvent(new CustomEvent(`bocker-${name}`, { detail: value }));
  }

  function show() {
    set('look', look);
    set('theme', shown());
    connect();
  }

  function connect() {
    const label = `Switch to ${shown() === 'dark' ? 'light' : 'dark'} colors`;
    for (const button of document.querySelectorAll('[data-theme-toggle]')) {
      button.setAttribute('aria-label', label);
      button.title = label;
    }
    for (const option of document.querySelectorAll('input[name="theme"]')) {
      option.checked = option.value === choice;
    }
    for (const option of document.querySelectorAll('input[name="look"]')) {
      option.checked = option.value === look;
    }
  }

  function choose(value) {
    choice = value;
    save(KEY, value);
    show();
  }

  window.bockerTheme = { connect, shown };
  show();
  system.addEventListener('change', show);
  // Another tab changed the theme.
  window.addEventListener('storage', (event) => {
    if (![KEY, LOOK_KEY, null].includes(event.key)) return;
    choice = read(KEY, CHOICES);
    look = read(LOOK_KEY, LOOKS);
    show();
  });
  document.addEventListener('DOMContentLoaded', connect);
  document.addEventListener('click', (event) => {
    if (event.target.closest('[data-theme-toggle]')) choose(shown() === 'dark' ? 'light' : 'dark');
  });
  document.addEventListener('change', (event) => {
    if (event.target.matches('input[name="theme"]')) choose(event.target.value);
    if (event.target.matches('input[name="look"]')) {
      look = event.target.value;
      save(LOOK_KEY, look);
      show();
    }
  });
})();
