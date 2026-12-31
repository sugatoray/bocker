// The engine: the Bocker VM on macOS and Windows, this computer on Linux.

import { button, facts, heading, live, node, size } from './dom.js';

export function mount(element, api) {
  const error = node('p', { className: 'error', role: 'alert' });
  const body = node('div', {});
  element.append(body, error);

  const stop = async (control) => {
    const text = 'Every running container stops too. Containers, images and volumes stay on the disk of the VM.';
    control.disabled = true;
    try {
      await api.ask('Stop the Bocker VM?', text, 'Stop the VM', () => api.post('/api/machine/stop', {}));
    } finally {
      control.disabled = false;
      api.refresh();
    }
  };

  const section = live(
    body,
    api,
    async () => Promise.all([api.get('/api/machine'), api.get('/api/info')]),
    ([machine, info]) => {
      const vm = machine.state !== 'none';
      const note = node(
        'p',
        { className: 'muted' },
        vm ? 'The Linux VM that runs your containers.' : 'Bocker runs your containers directly on this computer.',
      );
      return [
        heading('Engine', note, ...(vm ? [button('Stop the VM', 'danger', stop)] : [])),
        facts([
          ['Version', `Bocker ${info.ServerVersion}`],
          ['Processors', `${machine.cpus ?? info.NCPU}`],
          ['Memory', machine.memory ? `${machine.memory} MiB` : size(info.MemTotal)],
          ['Disk', machine.disk ? `${machine.disk} GiB` : ''],
          ['System', `${info.OperatingSystem} (${info.Architecture})`],
          ['Forwarded ports', (machine.ports ?? []).map((port) => node('code', {}, port))],
          ['Warnings', info.Warnings ?? []],
        ]),
      ];
    },
  );
  return section.leave;
}
