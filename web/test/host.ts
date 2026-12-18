import { flushSync, mount, unmount } from 'svelte';
import App from '../src/App.svelte';
import type { HostInbound, HostOutbound } from '../src/bridge';

/** A fake native shell around a mounted login page, recording what the page sends it. */
export function startHost({ recaptcha = true } = {}) {
  const sent: HostOutbound[] = [];
  window.webkit = {
    messageHandlers: {
      aetheryte: { postMessage: (json) => sent.push(JSON.parse(json)) },
    },
  };
  if (recaptcha) {
    window.grecaptcha = {
      enterprise: {
        ready: (cb) => cb(),
        execute: () => Promise.resolve('recaptcha-token'),
      },
    };
  } else {
    delete window.grecaptcha;
  }
  const target = document.createElement('div');
  document.body.append(target);
  const app = mount(App, { target });
  flushSync();
  return {
    sent,
    send(message: HostInbound) {
      window.__aetheryteReceive?.(message);
      flushSync();
    },
    close() {
      unmount(app);
      target.remove();
      delete window.webkit;
      delete window.grecaptcha;
    },
  };
}

export type Host = ReturnType<typeof startHost>;

export const VALID = {
  type: 'prefill',
  email: ' Player@Example.com ',
  password: 'pässwörd',
  otp: '123456',
} as const satisfies HostInbound;

/** The page's answers to request_submit, which carry the attempt id. */
export function answers(host: Host) {
  return host.sent.filter(
    (m) => m.type === 'submit_login' || m.type === 'submit_error',
  ) as Extract<HostOutbound, { attempt: number }>[];
}
