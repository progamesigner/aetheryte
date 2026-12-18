import { afterEach, describe, expect, it } from 'vitest';
import { type HostInbound, onHostMessage, toHex } from '../src/bridge';
import { STRINGS } from '../src/strings';

afterEach(() => {
  delete window.chrome;
});

describe('toHex', () => {
  it('encodes UTF-8 bytes as lowercase hex', () => {
    expect(toHex('Ab')).toBe('4162');
    expect(toHex('é')).toBe('c3a9');
    expect(toHex('')).toBe('');
  });
});

describe('onHostMessage', () => {
  it('passes WebView2 messages on and ignores malformed ones', () => {
    let listener: ((ev: { data: unknown }) => void) | undefined;
    window.chrome = {
      webview: {
        postMessage: () => {},
        addEventListener: (_type, l) => {
          listener = l;
        },
      },
    };
    const got: HostInbound[] = [];
    const dispose = onHostMessage((m) => got.push(m));
    listener?.({ data: '{"type":"reset"}' });
    listener?.({ data: '{not json' });
    listener?.({ data: { type: 'lock', value: true } });
    dispose();
    expect(got).toEqual([{ type: 'reset' }, { type: 'lock', value: true }]);
    expect(window.__aetheryteReceive).toBeUndefined();
  });
});

describe('STRINGS', () => {
  it('fills every text in every language', () => {
    for (const [locale, strings] of Object.entries(STRINGS)) {
      for (const [key, value] of Object.entries(strings)) {
        const text = typeof value === 'function' ? value(30) : value;
        expect(text, `${locale}.${key}`).not.toHaveLength(0);
      }
      expect(strings.otpTip(30), locale).toContain('30');
    }
  });
});
