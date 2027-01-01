// The theme of every Bocker page, which has two parts:
// - the look: Lights Out (the default), Lights Out Green, Lights Out Mint, Evergreen or Panes
// - its colors: light, dark, or those of the system
// - its contrast: normal, high, or that of the system until the user chooses
// A page loads this in its head without `defer`, so that it never shows in
// another theme first. It connects:
// - every button with `data-theme-toggle`, which switches light and dark
// - the radio buttons with the name `look`, and those with the name `theme`:
//   `light`, `dark` and `system`
// - every checkbox with the name `contrast`, which turns high contrast on
// - every slider with the name `contrast-level`, from 0 to 100, which sets the
//   amount of contrast, with high contrast off or on. It never turns that on.
// - every slider with the name `brightness`, from 0 to 100, which dims the light
//   colors. The dark ones stay as they are.
// After a page adds such a button later, it calls `bockerTheme.connect()`.
// `document` gets a `bocker-theme` event when the colors on show change, with
// `light` or `dark` in `detail`, and a `bocker-look` event with the new look. A
// `bocker-colors` event follows any change, also of a slider.
(() => {
  const KEY = 'bocker-theme';
  const LOOK_KEY = 'bocker-look';
  // The first is the default. theme.css has the colors of each.
  const LOOKS = ['lightsout', 'lightsout-green', 'lightsout-mint', 'evergreen', 'panes'];
  const CONTRAST_KEY = 'bocker-contrast';
  const CONTRASTS = ['system', 'normal', 'high'];
  // The amount of contrast. The middle is the default: the theme's own colors.
  const LEVELS = ['50', '0', '10', '20', '30', '40', '60', '70', '80', '90', '100'];
  const BRIGHTNESS_KEY = 'bocker-brightness';
  const BRIGHTNESSES = ['100', '0', '10', '20', '30', '40', '50', '60', '70', '80', '90'];
  const LEVEL_KEY = 'bocker-contrast-level';
  const CHOICES = ['system', 'light', 'dark'];
  const system = window.matchMedia('(prefers-color-scheme: dark)');
  let choice = read(KEY, CHOICES);
  const more = window.matchMedia('(prefers-contrast: more)');
  let look = read(LOOK_KEY, LOOKS);
  let contrast = read(CONTRAST_KEY, CONTRASTS);
  let level = read(LEVEL_KEY, LEVELS);
  let brightness = read(BRIGHTNESS_KEY, BRIGHTNESSES);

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

  function shownContrast() {
    if (contrast !== 'system') return contrast;
    return more.matches ? 'high' : 'normal';
  }

  function set(name, value) {
    const { dataset } = document.documentElement;
    if (dataset[name] === value) return;
    dataset[name] = value;
    document.dispatchEvent(new CustomEvent(`bocker-${name}`, { detail: value }));
  }

  function show() {
    set('look', look);
    set('contrast', shownContrast());
    const root = document.documentElement;
    root.style.setProperty('--contrast', level / 100);
    root.toggleAttribute('data-tone', shownContrast() === 'normal' && level !== '50');
    // The dark colors are never dimmed.
    const dim = shown() === 'light' ? 1 - brightness / 100 : 0;
    root.style.setProperty('--dim', dim);
    root.toggleAttribute('data-dim', dim > 0);
    set('theme', shown());
    connect();
    document.dispatchEvent(new CustomEvent('bocker-colors'));
  }

  // Shows the user's choice with a short fade (theme.css has its length). A change
  // from elsewhere has none: this tab may be in the background then.
  function fade() {
    const calm = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (calm || !document.startViewTransition) return show();
    // A second change ends the fade of the first, which is no error.
    document.startViewTransition(show).ready.catch(() => {});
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
    for (const option of document.querySelectorAll('input[name="contrast"]')) {
      option.checked = shownContrast() === 'high';
    }
    for (const slider of document.querySelectorAll('input[name="contrast-level"]')) slider.value = level;
    for (const slider of document.querySelectorAll('input[name="brightness"]')) slider.value = brightness;
  }

  function choose(value) {
    choice = value;
    save(KEY, value);
    fade();
  }

  window.bockerTheme = { connect, shown };
  show();
  system.addEventListener('change', show);
  more.addEventListener('change', show);
  // Another tab changed the theme.
  window.addEventListener('storage', (event) => {
    if (![KEY, LOOK_KEY, CONTRAST_KEY, LEVEL_KEY, BRIGHTNESS_KEY, null].includes(event.key)) return;
    choice = read(KEY, CHOICES);
    look = read(LOOK_KEY, LOOKS);
    contrast = read(CONTRAST_KEY, CONTRASTS);
    level = read(LEVEL_KEY, LEVELS);
    brightness = read(BRIGHTNESS_KEY, BRIGHTNESSES);
    show();
  });
  document.addEventListener('DOMContentLoaded', connect);
  document.addEventListener('click', (event) => {
    if (event.target.closest('[data-theme-toggle]')) choose(shown() === 'dark' ? 'light' : 'dark');
  });
  // The page follows a slider while it moves, so this has no fade.
  document.addEventListener('input', (event) => {
    if (event.target.matches('input[name="brightness"]')) {
      brightness = event.target.value;
      save(BRIGHTNESS_KEY, brightness);
      show();
    }
    if (!event.target.matches('input[name="contrast-level"]')) return;
    level = event.target.value;
    save(LEVEL_KEY, level);
    show();
  });
  document.addEventListener('change', (event) => {
    if (event.target.matches('input[name="theme"]')) choose(event.target.value);
    if (event.target.matches('input[name="contrast"]')) {
      contrast = event.target.checked ? 'high' : 'normal';
      save(CONTRAST_KEY, contrast);
      fade();
    }
    if (event.target.matches('input[name="look"]')) {
      look = event.target.value;
      save(LOOK_KEY, look);
      fade();
    }
  });
})();
