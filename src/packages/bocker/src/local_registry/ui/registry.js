// biome-ignore lint/suspicious/noRedundantUseStrict: index.html loads this as a classic script, not a module.
'use strict';

const element = (id) => document.getElementById(id);
const machine = window.location.host;
const registryOption = window.location.protocol === 'http:' ? ' --insecure-registry' : '';
let authorization = '';
let repositories = [];
let repository = null;
let tag = null;
let variants = [];
let detailsVersion = 0;
let catalogVersion = 0;
let selectedDigest = null;
let deletion = null;
let deleting = false;

element('endpoint').textContent = machine;
element('push-example').textContent = `bocker push${registryOption} ${machine}/my-image:latest`;

element('open-settings').addEventListener('click', () => element('settings').showModal());

function message(id, text) {
  const target = element(id);
  target.textContent = text;
  target.hidden = !text;
}

async function get(path, token = authorization) {
  const response = await send(path, token);
  return response.json();
}

async function send(path, token, { method = 'GET', headers = {} } = {}) {
  const response = await fetch(path, {
    method,
    headers: { ...headers, Authorization: token },
    credentials: 'omit',
    cache: 'no-store',
  });
  if (response.status === 401) {
    throw new Error('The registry did not accept those credentials.');
  }
  if (response.status === 403) {
    throw new Error('Your account does not have permission for this repository action.');
  }
  if (response.status === 412) {
    throw new Error('This tag changed. Refresh the registry and review the image before deleting.');
  }
  if (!response.ok) {
    throw new Error(`The registry returned HTTP ${response.status}.`);
  }
  return response;
}

element('credentials').addEventListener('submit', async (event) => {
  event.preventDefault();
  const button = event.currentTarget.querySelector('button[type=submit]');
  button.disabled = true;
  message('sign-in-error', '');
  const credentials = `${element('username').value}:${element('password').value}`;
  const bytes = new TextEncoder().encode(credentials);
  const token = `Basic ${btoa(Array.from(bytes, (byte) => String.fromCharCode(byte)).join(''))}`;
  try {
    const response = await get('/api/repositories', token);
    authorization = token;
    element('credentials').reset();
    element('sign-in').hidden = true;
    element('workspace').hidden = false;
    element('sign-out').hidden = false;
    updateCatalog(response.repositories);
    element('search').focus();
  } catch (error) {
    message('sign-in-error', error.message);
  } finally {
    button.disabled = false;
  }
});

element('sign-out').addEventListener('click', () => {
  authorization = '';
  repositories = [];
  repository = null;
  tag = null;
  variants = [];
  detailsVersion += 1;
  catalogVersion += 1;
  selectedDigest = null;
  element('search').value = '';
  element('repositories').replaceChildren();
  element('image-info').hidden = true;
  element('workspace').hidden = true;
  element('sign-out').hidden = true;
  element('sign-in').hidden = false;
  message('sign-in-error', '');
  message('mutation-message', '');
  element('username').focus();
});

element('refresh').addEventListener('click', async () => {
  const token = authorization;
  try {
    await refreshCatalog(token);
  } catch (error) {
    if (token === authorization) message('catalog-message', error.message);
  }
});

async function refreshCatalog(token) {
  const current = ++catalogVersion;
  const { repositories } = await get('/api/repositories', token);
  if (current === catalogVersion && token === authorization) updateCatalog(repositories);
}

element('search').addEventListener('input', renderRepositories);

function updateCatalog(items) {
  repositories = items;
  const next = repositories.find((item) => item.name === repository?.name) ?? repositories[0];
  selectRepository(next ?? null, tag);
}

function renderRepositories() {
  const query = element('search').value.trim().toLowerCase();
  const list = element('repositories');
  list.replaceChildren();
  const matches = repositories.filter((item) => item.name.toLowerCase().includes(query));
  for (const item of matches) {
    const entry = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'repo-button';
    button.setAttribute('aria-pressed', item === repository);
    const icon = document.createElement('span');
    icon.className = 'repo-icon';
    icon.setAttribute('aria-hidden', 'true');
    const name = document.createElement('span');
    name.textContent = item.name;
    const count = document.createElement('span');
    count.className = 'tag-count';
    count.setAttribute('aria-label', `${item.tags.length} tags`);
    count.textContent = item.tags.length;
    button.append(icon, name, count);
    button.addEventListener('click', () => selectRepository(item));
    entry.append(button);
    list.append(entry);
  }
  const emptyText = query ? 'No matching repositories' : 'No repositories';
  message('catalog-message', matches.length ? '' : emptyText);
}

function selectRepository(item, preferredTag = null) {
  repository = item;
  const options = element('tag');
  options.replaceChildren();
  for (const entry of item?.tags ?? []) {
    options.add(new Option(entry.name, entry.name));
  }
  const names = item?.tags.map((entry) => entry.name) ?? [];
  tag = names.includes(preferredTag) ? preferredTag : names.includes('latest') ? 'latest' : names[0];
  if (tag) options.value = tag;
  renderRepositories();
  element('empty').hidden = !!item;
  element('details').hidden = !item;
  if (item) {
    element('repository-title').textContent = item.name;
    loadDetails();
  } else {
    detailsVersion += 1;
    selectedDigest = null;
  }
}

element('tag').addEventListener('change', (event) => {
  tag = event.target.value;
  loadDetails();
});

async function loadDetails() {
  const current = ++detailsVersion;
  selectedDigest = null;
  element('delete-tag').hidden = true;
  const reference = `${machine}/${repository.name}:${tag}`;
  const selected = repository.tags.find((entry) => entry.name === tag);
  element('pull-command').textContent = `bocker pull${registryOption} ${reference}`;
  element('image-info').hidden = true;
  element('image-labels').hidden = true;
  message('detail-message', 'Loading image details…');
  try {
    const query = new URLSearchParams({ repository: repository.name, tag });
    const image = await get(`/api/image?${query}`);
    if (current !== detailsVersion) return;
    selectedDigest = image.canDelete ? image.digest : null;
    element('delete-tag').hidden = !image.canDelete;
    element('delete-tag').disabled = deleting;
    element('digest').textContent = image.digest;
    element('updated').textContent = new Date(selected.updated).toLocaleString();
    variants = image.variants;
    const options = element('variant');
    options.replaceChildren();
    for (const [index, variant] of variants.entries()) {
      options.add(new Option(variant.platform, index));
    }
    element('variant-picker').hidden = variants.length < 2;
    renderVariant(variants[0]);
    element('image-info').hidden = false;
    message('detail-message', '');
  } catch (error) {
    if (current === detailsVersion) message('detail-message', error.message);
  }
}

element('variant').addEventListener('change', (event) => {
  renderVariant(variants[Number(event.target.value)]);
});

const confirmation = element('confirm-delete');
element('delete-tag').addEventListener('click', () => {
  if (!selectedDigest || deleting) return;
  deletion = { repository: repository.name, tag, digest: selectedDigest, token: authorization };
  element('delete-reference').textContent = `${deletion.repository}:${deletion.tag}`;
  confirmation.returnValue = '';
  confirmation.showModal();
});

confirmation.addEventListener('close', async () => {
  const target = deletion;
  deletion = null;
  if (confirmation.returnValue !== 'delete' || !target || target.token !== authorization) return;
  const reference = `${target.repository}:${target.tag}`;
  deleting = true;
  element('delete-tag').disabled = true;
  message('mutation-message', '');
  try {
    const query = new URLSearchParams({ repository: target.repository, tag: target.tag });
    await send(`/api/image?${query}`, target.token, {
      method: 'DELETE',
      headers: { 'If-Match': `"${target.digest}"` },
    });
    if (target.token !== authorization) return;
    await refreshCatalog(target.token);
    if (target.token === authorization) {
      message('mutation-message', `Deleted tag ${reference}.`);
      if (document.activeElement === document.body) element('search').focus();
    }
  } catch (error) {
    if (target.token === authorization) message('mutation-message', error.message);
  } finally {
    deleting = false;
    element('delete-tag').disabled = !selectedDigest;
  }
});

function renderVariant(variant) {
  element('platform').textContent = variant?.platform ?? '—';
  element('size').textContent = variant ? formatSize(variant.size) : '—';
  element('layers').textContent = variant?.layers ?? '—';
  element('image-id').textContent = variant?.imageId ?? '—';
  const labels = element('labels');
  labels.replaceChildren();
  for (const [key, value] of Object.entries(variant?.labels ?? {})) {
    const line = document.createElement('div');
    const term = document.createElement('dt');
    term.textContent = key;
    const description = document.createElement('dd');
    description.textContent = value;
    line.append(term, description);
    labels.append(line);
  }
  element('image-labels').hidden = !labels.childElementCount;
}

function formatSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  let size = bytes;
  for (const unit of ['KiB', 'MiB', 'GiB', 'TiB', 'PiB']) {
    size /= 1024;
    if (size < 1024 || unit === 'PiB') {
      return `${new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }).format(size)} ${unit}`;
    }
  }
}

element('copy').addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(element('pull-command').textContent);
    message('detail-message', 'Pull command copied.');
  } catch {
    message('detail-message', 'Clipboard unavailable. Select the command to copy it.');
  }
});
