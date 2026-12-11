import {run} from './browser-test-support.mjs';

try {
  await import(new URL(self.location.href).searchParams.get('file'));
  postMessage({passed:await run()});
} catch (error) {
  postMessage({failure:[error.stack || String(error), error.cause?.stack].filter(Boolean).join('\n')});
}
