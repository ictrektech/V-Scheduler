const cases = [];

export function test(name, run) {
  cases.push({name, run});
}

export async function run() {
  for (const {name, run} of cases) {
    try {
      await run();
    } catch (error) {
      throw new Error(name, {cause: error});
    }
  }
  return cases.length;
}

export async function readFile(url, encoding) {
  const response = await fetch(url);
  if (!response.ok) throw new Error('Unable to load fixture ' + url);
  return encoding === 'utf8' ? response.text() : response.arrayBuffer();
}

export const nextTick = resolve => setTimeout(resolve, 0);

export function base64(input) {
  const bytes = typeof input === 'string' ? new TextEncoder().encode(input) : new Uint8Array(input);
  let result = '';
  for (const byte of bytes) result += String.fromCharCode(byte);
  return btoa(result);
}

export const base64url = input => base64(input).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');

function same(left, right) {
  if (Object.is(left, right)) return true;
  if (left === null || right === null || typeof left !== 'object' || typeof right !== 'object') return false;
  if (Object.getPrototypeOf(left) !== Object.getPrototypeOf(right)) return false;
  const keys = Object.keys(left);
  return keys.length === Object.keys(right).length && keys.every(key =>
    Object.hasOwn(right, key) && same(left[key], right[key]));
}

function thrown(error, expected) {
  if (expected instanceof RegExp) {
    assert.match(error.message, expected);
  } else if (expected) {
    for (const [key, value] of Object.entries(expected)) assert.equal(error[key], value);
  }
}

export function assert(value, message) {
  assert.ok(value, message);
}

Object.assign(assert, {
  fail(message) { throw new Error(message); },
  ok(value, message) { if (!value) this.fail(message ?? 'Expected a truthy value'); },
  equal(actual, expected, message) {
    this.ok(Object.is(actual, expected), message ?? 'Expected ' + String(expected) + ', got ' + String(actual));
  },
  deepEqual(actual, expected) {
    this.ok(same(actual, expected), 'Expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
  },
  match(value, pattern) { this.ok(pattern.test(value), 'Expected ' + value + ' to match ' + pattern); },
  throws(callback, expected) {
    try { callback(); } catch (error) { return thrown(error, expected); }
    this.fail('Expected an exception');
  },
  async rejects(promise, expected) {
    try { await promise; } catch (error) { return thrown(error, expected); }
    this.fail('Expected a rejected promise');
  },
});
