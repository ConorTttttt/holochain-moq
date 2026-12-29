export interface WatchCredential {
  id: string;
  token: string;
}

// The key includes the backend URL in case this UI connects to multiple app-web instances.
function storageKey(videoUrl: string): string {
  return `holochain-moq.watch:${videoUrl}`;
}

export function readWatchCredential(videoUrl: string): WatchCredential | null {
  try {
    const value = JSON.parse(window.sessionStorage.getItem(storageKey(videoUrl)) ?? 'null');
    if (typeof value?.id === 'string' && /^[a-f0-9-]{36}$/.test(value.id) &&
        typeof value?.token === 'string' && /^[a-f0-9]{64}$/.test(value.token)) {
      return { id: value.id, token: value.token };
    }
  } catch {
    // Storage can be blocked by browser policy.
  }
  return null;
}

export function storeWatchCredential(videoUrl: string, credential: WatchCredential | null): void {
  try {
    if (credential) window.sessionStorage.setItem(storageKey(videoUrl), JSON.stringify(credential));
    else window.sessionStorage.removeItem(storageKey(videoUrl));
  } catch {
    // The in-memory credential still works for this page.
  }
}
