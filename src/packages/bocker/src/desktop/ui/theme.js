// The theme of every Bocker page: light, dark, or the one of the system.
// A page loads this in its head without `defer`, so that a dark page never
// shows in light first. It connects:
// - every button with `data-theme-toggle`, which switches light and dark
// - the radio buttons with the name `theme`: `light`, `dark` and `system`
// After a page adds such a button later, it calls `bockerTheme.connect()`.
// `document` gets a `bocker-theme` event when the theme on show changes, with
// `light` or `dark` in `detail`.
(() => {
  const KEY = 'bocker-theme';
  const system = window.matchMedia('(prefers-color-scheme: dark)');
  let choice = read();

  function read() {
    try {
      const saved = localStorage.getItem(KEY);
      return saved === 'light' || saved === 'dark' ? saved : 'system';
    } catch {
      return 'system'; // The browser blocks storage.
    }
  }

  function shown() {
    if (choice !== 'system') return choice;
    return system.matches ? 'dark' : 'light';
  }

  function show() {
    const theme = shown();
    const changed = document.documentElement.dataset.theme !== theme;
    document.documentElement.dataset.theme = theme;
    connect();
    if (changed) document.dispatchEvent(new CustomEvent('bocker-theme', { detail: theme }));
  }

  function connect() {
    const label = `Switch to the ${shown() === 'dark' ? 'light' : 'dark'} theme`;
    for (const button of document.querySelectorAll('[data-theme-toggle]')) {
      button.setAttribute('aria-label', label);
      button.title = label;
    }
    for (const option of document.querySelectorAll('input[name="theme"]')) {
      option.checked = option.value === choice;
    }
  }

  function choose(value) {
    choice = value;
    try {
      localStorage.setItem(KEY, value);
    } catch {
      // The choice then lasts until the page closes.
    }
    show();
  }

  window.bockerTheme = { connect, shown };
  show();
  system.addEventListener('change', show);
  // Another tab changed the theme.
  window.addEventListener('storage', (event) => {
    if (event.key !== KEY && event.key !== null) return;
    choice = read();
    show();
  });
  document.addEventListener('DOMContentLoaded', connect);
  document.addEventListener('click', (event) => {
    if (event.target.closest('[data-theme-toggle]')) choose(shown() === 'dark' ? 'light' : 'dark');
  });
  document.addEventListener('change', (event) => {
    if (event.target.matches('input[name="theme"]')) choose(event.target.value);
  });
})();
