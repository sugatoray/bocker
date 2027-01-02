// What to send along when something doesn't work: the text of `bocker info`,
// and what this computer and the browser know without the engine. So it works
// without a running VM too. The page shows exactly what it copies.

import { words } from './dashboard.js';
import { button, heading, keyed, node } from './dom.js';

const DISCUSSIONS = 'https://github.com/sugatoray/bocker/discussions';
const quoted = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

// Takes out the home folder, the user's name in other paths, and the name and
// the ID of the computer.
function hidden(report, homes) {
  const end = '(?![^\\s/\\\\:,;"\')])';
  let safe = report;
  for (const home of homes) {
    if (home.length > 1) safe = safe.replace(new RegExp(quoted(home) + end, 'gi'), '~');
  }
  for (const user of homes.map((home) => home.split(/[/\\]/).pop()).filter(Boolean)) {
    safe = safe.replace(new RegExp(`([/\\\\])${quoted(user)}${end}`, 'gi'), '$1<user>');
  }
  return safe.replace(/^( Name| ID): .*$/gm, '$1: (hidden)');
}

function page() {
  const { look, theme, contrast } = document.documentElement.dataset;
  const high = contrast === 'high' ? ', high contrast' : '';
  return `${look}, ${theme}${high}, ${innerWidth} × ${innerHeight}`;
}

function write({ facts, info, problem }, failure) {
  const lines = [...facts, ['Browser', navigator.userAgent], ['Page', page()]];
  if (failure) lines.push(['VM error', failure]);
  if (problem) lines.push(['Problem', problem]);
  const width = Math.max(...lines.map(([name]) => name.length)) + 2;
  const first = lines.map(([name, value]) => `${`${name}:`.padEnd(width)}${value}`).join('\n');
  return [first, info?.trim()].filter(Boolean).join('\n\n');
}

export function mount(element, api) {
  let answer = null;
  let turn = 0;
  let timer = 0;
  const report = node('pre', { className: 'report', role: 'region', 'aria-label': 'Report', tabIndex: 0 });
  const hide = node('input', { type: 'checkbox', checked: true });
  const said = node('p', { className: 'muted', role: 'status' });
  const copy = keyed('c', button('Copy report', 'primary', copyReport), 'copy report');
  copy.classList.add('report-copy'); // It keeps its width when its text changes.
  copy.disabled = true; // Until there is a report to copy.
  const notice = node('div', { className: 'report-notice' });

  const selected = () => {
    const selection = getSelection();
    return !selection.isCollapsed && selection.containsNode(report, true);
  };

  function draw() {
    if (!answer) return;
    const whole = write(answer, api.vm.failure);
    const next = hide.checked ? hidden(whole, answer.homes) : whole;
    if (next === report.textContent) return;
    report.textContent = next;
    said.textContent = '';
  }

  async function load() {
    turn += 1;
    const mine = turn;
    let found;
    try {
      found = await api.get('/api/diagnostics');
    } catch (error) {
      found = { facts: [], homes: [], problem: error.message };
    }
    // A change would take away the text that the user selects.
    if (mine !== turn || (answer && selected())) return;
    answer = found;
    notice.replaceChildren(...(answer.outdated ? [words(answer.outdated)] : []));
    draw();
    copy.disabled = false;
  }

  async function copyReport() {
    try {
      await navigator.clipboard.writeText(`\`\`\`text\n${report.textContent}\n\`\`\`\n`);
    } catch {
      getSelection().selectAllChildren(report);
      said.textContent = 'The browser didn’t allow it. The report is selected: press Ctrl+C, or ⌘C on a Mac.';
      return;
    }
    said.textContent = 'Copied. On GitHub, it pastes as a block of code.';
    copy.textContent = 'Copied';
    clearTimeout(timer);
    timer = setTimeout(() => {
      copy.textContent = 'Copy report';
    }, 2000);
  }

  hide.addEventListener('change', draw);
  element.append(
    heading(
      'Diagnostics',
      node(
        'p',
        { className: 'muted' },
        'If something doesn’t work, copy this report and paste it where you ask for help, such as in ',
        node('a', { href: DISCUSSIONS, target: '_blank', rel: 'noopener noreferrer' }, 'Bocker’s discussions'),
        '.',
      ),
      copy,
    ),
    ...stopped(api),
    notice,
    node(
      'div',
      { className: 'report-options' },
      node('label', { className: 'check' }, hide, 'Hide personal details'),
      node('span', { className: 'muted' }, 'The computer’s name and ID, and your user name in paths'),
      said,
    ),
    report,
  );
  const stop = api.changed(load);
  load();
  return () => {
    turn += 1;
    clearTimeout(timer);
    stop();
  };
}

// The VM is off: the report is shorter, and a button starts the VM.
function stopped(api) {
  const { state, failure } = api.vm;
  if (state === 'running' || state === 'none') return [];
  const busy = { starting: 'Starting…', stopping: 'Stopping…' }[state];
  const start = keyed(
    'x',
    button(busy ?? 'Start the VM', 'secondary', () => api.vm.start()),
  );
  start.disabled = Boolean(busy);
  return [
    node(
      'section',
      { className: 'panel report-vm' },
      node(
        'div',
        {},
        node('p', {}, 'The Bocker VM isn’t running, so the report has only what this computer knows.'),
        node('p', { className: 'muted' }, 'If the VM doesn’t start, copy the report as it is.'),
        node('p', { className: 'error', role: 'alert' }, failure),
      ),
      start,
    ),
  ];
}
