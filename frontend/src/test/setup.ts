import '@testing-library/jest-dom/vitest';

// Deterministic jsdom polyfill for native HTMLDialogElement modal methods
if (typeof HTMLDialogElement !== 'undefined') {
  if (!HTMLDialogElement.prototype.showModal) {
    HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
      this.setAttribute('open', '');
      this.open = true;
    };
  }
  if (!HTMLDialogElement.prototype.close) {
    HTMLDialogElement.prototype.close = function close(
      this: HTMLDialogElement,
      returnValue?: string,
    ) {
      if (returnValue !== undefined) {
        this.returnValue = returnValue;
      }
      this.removeAttribute('open');
      this.open = false;
      this.dispatchEvent(new Event('close'));
    };
  }
}

// MatchMedia stub for theme preference checks (plain fn survives vi.restoreAllMocks)
if (typeof window !== 'undefined' && !window.matchMedia) {
  window.matchMedia = (query: string) =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }) as MediaQueryList;
}

// Minimal EventSource stub so SSE subscription is safe in jsdom unit tests
if (typeof globalThis.EventSource === 'undefined') {
  class MockEventSource {
    url: string;
    readyState = 1;
    onopen: ((ev: Event) => void) | null = null;
    onerror: ((ev: Event) => void) | null = null;
    onmessage: ((ev: MessageEvent) => void) | null = null;
    constructor(url: string) {
      this.url = url;
    }
    addEventListener() {}
    removeEventListener() {}
    close() {
      this.readyState = 2;
    }
  }
  (globalThis as unknown as { EventSource: typeof MockEventSource }).EventSource = MockEventSource;
}
