// The Explore section: search Docker Hub, read about an image, choose a tag
// and pull it. The page frame mounts it and gives it `api`:
//   api.get(path)    the JSON answer, or an Error with a message to show
//   api.pull(image)  the shared pull dialog

import { markdown } from './markdown.js';

const START = 'postgres';
const count = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });

function node(tag, properties = {}, ...children) {
  const element = Object.assign(document.createElement(tag), properties);
  element.append(...children);
  return element;
}

function size(bytes) {
  return bytes ? `${(bytes / 1e6).toFixed(1)} MB` : 'Unknown';
}

function date(value) {
  return value ? new Date(value).toLocaleDateString(undefined, { dateStyle: 'medium' }) : 'Unknown';
}

function publisher(image) {
  return image.official ? 'Docker Official Image' : `By ${image.name.split('/')[0]}`;
}

function numbers(image) {
  return node(
    'p',
    { className: 'explore-numbers' },
    node('span', {}, `${count.format(image.pulls)} pulls`),
    node('span', {}, `${count.format(image.stars)} stars`),
  );
}

export function mount(element, api) {
  const root = node('div', { className: 'explore' });
  const search = { term: START, official: false, page: 1, pages: 1, results: [] };
  // Answers can arrive after the user has moved on: only the newest counts.
  let turn = 0;
  let mounted = true;

  async function ask(path, parameters, show, status) {
    turn += 1;
    const mine = turn;
    status.textContent = 'Asking Docker Hub…';
    try {
      const answer = await api.get(`${path}?${new URLSearchParams(parameters)}`);
      if (!mounted || mine !== turn) return;
      status.textContent = '';
      show(answer);
    } catch (error) {
      if (mounted && mine === turn) status.textContent = error.message;
    }
  }

  function showSearch(ready = false) {
    const status = node('p', { className: 'explore-status', role: 'status' });
    const results = node('ul', { className: 'explore-results' });
    const more = node('button', { type: 'button', className: 'button button-secondary' }, 'Show more');
    const term = node('input', { id: 'explore-term', type: 'search', value: search.term, maxLength: 128 });
    term.placeholder = 'Search Docker Hub';
    term.setAttribute('aria-label', 'Search Docker Hub');
    const official = node('input', { id: 'explore-official', type: 'checkbox', checked: search.official });

    function draw() {
      const shown = search.results.filter((image) => image.official || !search.official);
      results.replaceChildren(
        ...shown.map((image) => {
          const open = node('button', { type: 'button', className: 'explore-open' }, image.name);
          open.addEventListener('click', () => showImage(image.name));
          return node(
            'li',
            { className: 'panel' },
            node('h2', {}, open),
            node('p', { className: 'explore-publisher' }, publisher(image)),
            node('p', { className: 'explore-description' }, image.description),
            numbers(image),
          );
        }),
      );
      more.hidden = search.page >= search.pages;
      if (!shown.length) {
        status.textContent = search.results.length ? 'No official images in these results.' : 'No images found.';
      } else {
        status.textContent = '';
      }
    }

    function load(page) {
      ask(
        '/api/hub/search',
        { q: search.term, page },
        (answer) => {
          search.page = page;
          search.pages = answer.pages;
          search.results = page === 1 ? answer.results : [...search.results, ...answer.results];
          draw();
        },
        status,
      );
    }

    const form = node(
      'form',
      { className: 'explore-search' },
      term,
      node('button', { className: 'button button-primary' }, 'Search'),
      node('label', {}, official, 'Official images only'),
    );
    form.addEventListener('submit', (event) => {
      event.preventDefault();
      if (!term.value.trim()) return;
      search.term = term.value.trim();
      load(1);
    });
    official.addEventListener('change', () => {
      search.official = official.checked;
      draw();
    });
    more.addEventListener('click', () => load(search.page + 1));
    more.hidden = true;
    root.replaceChildren(node('h1', {}, 'Explore images'), form, status, results, more);
    if (ready) draw();
    else load(1);
  }

  function showImage(name) {
    const status = node('p', { className: 'explore-status', role: 'status' });
    const back = node('button', { type: 'button', className: 'explore-back' }, '← Back to Explore');
    back.addEventListener('click', () => {
      turn += 1;
      showSearch(true);
    });
    root.replaceChildren(back, status);
    back.focus();
    ask('/api/hub/repository', { name }, (image) => drawImage(image, back), status);
  }

  function drawImage(image, back) {
    const status = node('p', { className: 'explore-status', role: 'status' });
    const command = node('code');
    const pull = node('button', { type: 'button', className: 'button button-primary' }, 'Pull');
    const rows = node('tbody');
    const more = node('button', { type: 'button', className: 'button button-secondary', hidden: true }, 'Show more');
    const filter = node('input', { id: 'explore-filter', type: 'search', maxLength: 128 });
    filter.placeholder = 'Find a tag';
    filter.setAttribute('aria-label', 'Find a tag');
    let selected = null;
    let page = 1;

    function choose(tag) {
      selected = tag;
      pull.disabled = !tag;
      command.textContent = tag ? `bocker pull ${image.name}:${tag}` : `bocker pull ${image.name}`;
      for (const row of rows.rows) row.toggleAttribute('data-selected', row.dataset.tag === tag);
    }

    function load(next) {
      ask(
        '/api/hub/tags',
        { name: image.name, page: next, filter: filter.value.trim() },
        (answer) => {
          page = next;
          if (page === 1) rows.replaceChildren();
          for (const tag of answer.tags) rows.append(row(tag));
          more.hidden = !answer.more;
          if (!rows.rows.length) status.textContent = 'No tags found.';
          // Docker Hub lists `latest` first when the repository has it.
          choose(selected ?? answer.tags.find((tag) => tag.name === 'latest')?.name ?? answer.tags[0]?.name ?? null);
        },
        status,
      );
    }

    function row(tag) {
      const select = node('button', { type: 'button', className: 'button button-secondary' }, 'Select');
      select.setAttribute('aria-label', `Select ${tag.name}`);
      select.addEventListener('click', () => choose(tag.name));
      const platforms = tag.platforms.map((entry) =>
        node('li', {}, `${entry.platform.replace('linux/', '')} (${size(entry.size)})`),
      );
      const entry = node(
        'tr',
        {},
        node('th', { scope: 'row' }, tag.name),
        node('td', {}, node('ul', {}, ...platforms)),
        node('td', {}, date(tag.updated)),
        node('td', {}, select),
      );
      entry.dataset.tag = tag.name;
      return entry;
    }

    pull.addEventListener('click', () => api.pull(`${image.name}:${selected}`));
    more.addEventListener('click', () => load(page + 1));
    const find = node(
      'form',
      { className: 'explore-search' },
      filter,
      node('button', { className: 'button button-secondary' }, 'Find'),
    );
    find.addEventListener('submit', (event) => {
      event.preventDefault();
      load(1);
    });

    const heading = (text) => node('th', { scope: 'col' }, text);
    const readme = node('section', { className: 'panel explore-readme' }, node('h2', {}, 'Overview'));
    readme.append(image.readme ? markdown(image.readme) : 'This image has no overview on Docker Hub.');
    root.replaceChildren(
      back,
      node(
        'section',
        { className: 'panel' },
        node('h1', {}, image.name),
        node('p', { className: 'explore-publisher' }, publisher(image)),
        node('p', {}, image.description),
        numbers(image),
        node('div', { className: 'pull' }, command, pull),
      ),
      node(
        'section',
        { className: 'panel explore-tags' },
        node('h2', {}, 'Tags'),
        find,
        status,
        node(
          'div',
          { className: 'explore-scroll' },
          node(
            'table',
            {},
            node('thead', {}, node('tr', {}, heading('Tag'), heading('Platforms'), heading('Updated'), heading(''))),
            rows,
          ),
        ),
        more,
      ),
      readme,
    );
    choose(selected);
    load(1);
  }

  element.append(root);
  showSearch();
  return () => {
    mounted = false;
    root.remove();
  };
}
