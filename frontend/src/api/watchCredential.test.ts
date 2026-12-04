import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readWatchCredential, storeWatchCredential } from './watchCredential';

test('watch credentials survive reload within their original tab and backend only', () => {
  const backend = 'ws://127.0.0.1:4480/api/watch/video';
  const credential = {
    id: 'efd77175-567b-4f62-934f-fdc0a847dfee',
    token: 'ab'.repeat(32),
  };
  const owner = new Map<string, string>();
  function openDocument(storage = new Map<string, string>()) {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: { sessionStorage: {
        getItem: (key: string) => storage.get(key) ?? null,
        setItem: (key: string, value: string) => storage.set(key, value),
        removeItem: (key: string) => storage.delete(key),
      } },
    });
  }

  try {
    openDocument(owner);
    storeWatchCredential(backend, credential);
    openDocument();
    assert.equal(readWatchCredential(backend), null);
    openDocument(owner);
    assert.deepEqual(readWatchCredential(backend), credential);
    assert.equal(readWatchCredential('ws://127.0.0.1:4481/api/watch/video'), null);
    storeWatchCredential(backend, null);
    assert.equal(readWatchCredential(backend), null);
    storeWatchCredential(backend, { ...credential, token: 'invalid' });
    assert.equal(readWatchCredential(backend), null);
  } finally {
    Reflect.deleteProperty(globalThis, 'window');
  }
});
