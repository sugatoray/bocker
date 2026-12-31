import { serve } from '@hono/node-server';
import { Hono } from 'hono';

const app = new Hono();
app.get('/', (c) => c.text('Hello from Node.js in Bocker!\n'));

serve({ fetch: app.fetch, port: 3000 });

// Node.js ignores these signals as the first process unless the app handles them.
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => process.exit(0));
