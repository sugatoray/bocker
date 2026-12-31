// The engine: the Bocker VM on macOS and Windows, this computer on Linux.

import { stopVm } from './dashboard.js';
import { button, facts, heading, keyed, live, node, size } from './dom.js';

export function mount(element, api) {
  const error = node('p', { className: 'error', role: 'alert' });
  const body = node('div', {});
  element.append(body, error);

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
        heading(
          'Engine',
          note,
          ...(vm
            ? [
                keyed(
                  'x',
                  button('Stop the VM', 'danger', () => stopVm(api)),
                ),
              ]
            : []),
        ),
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
