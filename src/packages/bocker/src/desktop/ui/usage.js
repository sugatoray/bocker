// What the running containers use of the processor and the memory. One sample
// has the processor time since the start, so a percentage needs two.

import { size } from './dom.js';

// Between two looks. The first two are close together, to show numbers soon.
const WAIT = 3000;
const SOON = 1000;

// Asks while the section is on show, and calls `draw` after each answer.
// `of(id)` is the last of one container: { cpu, memory }, or undefined.
export function watch(api, draw) {
  let samples = {};
  let shares = {};
  let timer = 0;
  let mounted = true;

  function share(id, now) {
    const before = samples[id];
    const time = now.system - before?.system;
    // It started again, or no time has passed.
    if (!(time > 0) || now.cpu < before.cpu) return { cpu: null, memory: now.memory };
    return { cpu: ((now.cpu - before.cpu) / time) * now.cpus * 100, memory: now.memory };
  }

  async function look() {
    let wait = WAIT;
    if (!document.hidden) {
      try {
        const answer = await api.get('/api/usage');
        if (!mounted) return;
        if (Object.keys(answer).some((id) => !samples[id])) wait = SOON;
        shares = Object.fromEntries(Object.entries(answer).map(([id, now]) => [id, share(id, now)]));
        samples = answer;
        draw();
      } catch {
        // The section itself says when the engine is away.
      }
    }
    if (mounted) timer = setTimeout(look, wait);
  }
  look();
  return {
    of: (id) => shares[id],
    leave() {
      mounted = false;
      clearTimeout(timer);
    },
  };
}

export const percent = (cpu) => (cpu === null ? '…' : `${cpu.toFixed(1)}%`);

// `limit` is the container's own, or 0.
export function sentence({ cpu, memory }, limit) {
  return `${percent(cpu)} CPU, ${size(memory)}${limit ? ` of ${size(limit)}` : ''} memory`;
}
