import { RECAPTCHA_SITE_KEY } from './constants';

export type Platform = 'macos' | 'windows' | 'linux';
export type Locale = 'zh-TW' | 'en' | 'ja';

export type HostOutbound =
  | { type: 'ready'; origin: string; recaptchaLoaded: boolean }
  | { type: 'validity'; valid: boolean; email: string }
  | { type: 'size'; height: number }
  | { type: 'submit_intent' }
  | { type: 'verifying'; attempt: number }
  | {
      type: 'submit_login';
      attempt: number;
      email: string;
      password: string;
      otp: string;
      recaptchaToken: string;
    }
  | {
      type: 'submit_error';
      attempt: number;
      reason: 'busy' | 'locked' | 'invalid' | 'recaptcha';
      message?: string;
    }
  | { type: 'open_url'; url: string };

export type HostInbound =
  | {
      type: 'theme';
      platform?: Platform;
      scheme?: 'light' | 'dark';
      vars?: Record<string, string>;
    }
  /** `error` is the host's last login error in this language, for a page that still shows one. */
  | { type: 'locale'; value: Locale; error?: string | null }
  | {
      type: 'prefill';
      email?: string;
      password?: string;
      otp?: string;
      otpExpiresAt?: number | null;
      /** Saved secrets fill in once the host unlocks them at launch; until then the fields stay locked. */
      pending?: boolean;
    }
  | { type: 'request_submit'; attempt: number }
  | { type: 'login_result'; ok: boolean; message?: string }
  | { type: 'lock'; value: boolean }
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

/** True inside a native shell; a plain browser (vite dev) has no host to talk to. */
export function hasHost(): boolean {
  return Boolean(
    window.chrome?.webview || window.webkit?.messageHandlers?.aetheryte,
  );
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

export class RecaptchaMissing extends Error {}

export function executeRecaptchaLogin(): Promise<string> {
  return new Promise((resolve, reject) => {
    // Allow reCAPTCHA Enterprise to collect brief interaction signals before scoring.
    window.setTimeout(() => {
      const enterprise = window.grecaptcha?.enterprise;
      if (!enterprise) {
        reject(new RecaptchaMissing());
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
