// The steps that a page does in the browser's way, and that a desktop app
// would do in its own: opening a link outside the page, and choosing a
// folder. No other file does them, so an app has one file to replace.

import { open, problem } from './dialog.js';
import { button, node } from './dom.js';

// `url` is http: or https:, from a link in the page.
function openOutside(url) {
  window.open(url, '_blank', 'noopener,noreferrer');
}

// Every link that leaves the page has target="_blank".
document.addEventListener('click', (event) => {
  const link = event.target.closest?.('a[target="_blank"]');
  if (!link || event.defaultPrevented || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  openOutside(link.href);
});

// A page can't open the computer's own folder dialog, so it lists the
// folders itself. Resolves to a path, or to nothing.
export function chooseFolder(api, start) {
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
