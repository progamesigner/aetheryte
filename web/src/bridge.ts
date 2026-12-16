import { RECAPTCHA_SITE_KEY } from './constants';

export type HostOutbound =
  | { type: 'ready'; origin: string; recaptchaLoaded: boolean }
  | {
      type: 'submit_login';
      email: string;
      password: string;
      otp: string;
      recaptchaToken: string;
    };

export type HostInbound =
  | { type: 'prefill'; email?: string; password?: string; otp?: string }
  | { type: 'login_result'; ok: boolean; message?: string }
  | { type: 'reset' };

interface GrecaptchaEnterprise {
  ready(cb: () => void): void;
  execute(siteKey: string, options: { action: string }): Promise<string>;
}

declare global {
  interface Window {
    grecaptcha?: { enterprise?: GrecaptchaEnterprise };
    chrome?: {
      webview?: {
        postMessage(message: string): void;
        addEventListener(
          type: 'message',
          listener: (ev: { data: unknown }) => void,
        ): void;
      };
    };
    webkit?: {
      messageHandlers?: {
        aetheryte?: { postMessage(message: string): void };
      };
    };
    __aetheryteReceive?: (payload: HostInbound) => void;
  }
}

export function toHex(input: string): string {
  const bytes = new TextEncoder().encode(input);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

export function postToHost(message: HostOutbound): void {
  const json = JSON.stringify(message);
  if (window.chrome?.webview) {
    window.chrome.webview.postMessage(json);
    return;
  }
  window.webkit?.messageHandlers?.aetheryte?.postMessage(json);
}

export function onHostMessage(
  handler: (message: HostInbound) => void,
): () => void {
  const parseAndDispatch = (raw: unknown) => {
    try {
      const msg = (
        typeof raw === 'string' ? JSON.parse(raw) : raw
      ) as HostInbound;
      handler(msg);
    } catch {
      // Ignore malformed host messages.
    }
  };

  window.__aetheryteReceive = handler;
  const webview = window.chrome?.webview;
  const listener = (ev: { data: unknown }) => parseAndDispatch(ev.data);
  webview?.addEventListener('message', listener);

  return () => {
    delete window.__aetheryteReceive;
  };
}

export function waitForRecaptcha(timeoutMs = 8000): Promise<boolean> {
  return new Promise((resolve) => {
    const start = Date.now();
    const timer = window.setInterval(() => {
      if (window.grecaptcha?.enterprise) {
        window.clearInterval(timer);
        resolve(true);
      } else if (Date.now() - start >= timeoutMs) {
        window.clearInterval(timer);
        resolve(false);
      }
    }, 100);
  });
}

export function executeRecaptchaLogin(): Promise<string> {
  return new Promise((resolve, reject) => {
    // Allow reCAPTCHA Enterprise to collect brief interaction signals before scoring.
    window.setTimeout(() => {
      const enterprise = window.grecaptcha?.enterprise;
      if (!enterprise) {
        reject(new Error('reCAPTCHA Enterprise 尚未載入'));
        return;
      }
      enterprise.ready(() => {
        enterprise
          .execute(RECAPTCHA_SITE_KEY, { action: 'LOGIN' })
          .then(resolve, reject);
      });
    }, 800);
  });
}
