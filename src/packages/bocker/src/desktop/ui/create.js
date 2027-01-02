// The forms for a new volume and a new network.

import { field, open, problem } from './dialog.js';
import { button, node } from './dom.js';

// A dialog with these fields that sends what `value` returns to `path`.
function form(api, title, path, fields, value) {
  return open(title, (element, close) => {
    const error = problem();
    const go = node('button', { className: 'button button-primary' }, 'Create');
    const leave = button('Cancel', 'secondary', () => close());
    element.append(...fields, error, node('div', { className: 'dialog-actions' }, leave, go));
    element.addEventListener('submit', async (event) => {
      event.preventDefault();
      go.disabled = true;
      error.textContent = '';
      try {
        await api.post(path, value());
        api.refresh();
        close();
      } catch (failure) {
        error.textContent = failure.message;
        go.disabled = false;
      }
    });
  });
}

export function createVolume(api) {
  const [label, name] = field('Name', { required: true, placeholder: 'data' });
  const about = node('p', { className: 'muted' }, 'It keeps the data of containers, also when you delete them.');
  return form(api, 'Create a volume', '/api/volumes/create', [about, label], () => ({ name: name.value.trim() }));
}

export function createNetwork(api) {
  const [nameLabel, name] = field('Name', { required: true, placeholder: 'shop' });
  const [subnetLabel, subnet] = field('Subnet (optional)', { placeholder: '10.20.0.0/24' });
  const [gatewayLabel, gateway] = field('Gateway (optional)', { placeholder: '10.20.0.1' });
  const internal = node('input', { type: 'checkbox' });
  const fields = [
    node('p', { className: 'muted' }, 'Containers on the same network reach each other by name.'),
    nameLabel,
    node('div', { className: 'pair' }, subnetLabel, gatewayLabel),
    node('label', { className: 'check' }, internal, 'No access to the internet'),
  ];
  return form(api, 'Create a network', '/api/networks/create', fields, () => ({
    name: name.value.trim(),
    subnet: subnet.value.trim(),
    gateway: gateway.value.trim(),
    internal: internal.checked,
  }));
}
