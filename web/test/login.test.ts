import * as fc from 'fast-check';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { toHex } from '../src/bridge';
import { STRINGS } from '../src/strings';
import { answers, type Host, startHost, VALID } from './host';

let host: Host;

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  host.close();
  vi.useRealTimers();
});

async function ready(options?: { recaptcha?: boolean }) {
  host = startHost(options);
  await vi.advanceTimersByTimeAsync(options?.recaptcha === false ? 8000 : 100);
}

describe('the login page', () => {
  it('tells the host it is ready once reCAPTCHA loads', async () => {
    await ready();
    expect(host.sent).toContainEqual(
      expect.objectContaining({ type: 'ready', recaptchaLoaded: true }),
    );
  });

  it('reports a missing reCAPTCHA instead of submitting', async () => {
    await ready({ recaptcha: false });
    expect(host.sent).toContainEqual(
      expect.objectContaining({ type: 'ready', recaptchaLoaded: false }),
    );
    host.send(VALID);
    host.send({ type: 'request_submit', attempt: 1 });
    expect(answers(host)).toEqual([
      expect.objectContaining({ attempt: 1, reason: 'recaptcha' }),
    ]);
  });

  it('rejects empty fields and reports them invalid', async () => {
    await ready();
    host.send({ type: 'request_submit', attempt: 1 });
    expect(answers(host)).toEqual([
      { type: 'submit_error', attempt: 1, reason: 'invalid' },
    ]);
    expect(host.sent).toContainEqual(
      expect.objectContaining({ type: 'validity', valid: false }),
    );
  });

  it('sends the hex-encoded credentials with the reCAPTCHA token', async () => {
    await ready();
    host.send(VALID);
    await vi.advanceTimersByTimeAsync(0);
    expect(host.sent).toContainEqual({
      type: 'validity',
      valid: true,
      email: 'Player@Example.com',
    });
    host.send({ type: 'request_submit', attempt: 7 });
    expect(host.sent).toContainEqual({ type: 'verifying', attempt: 7 });
    await vi.advanceTimersByTimeAsync(800);
    expect(answers(host)).toEqual([
      {
        type: 'submit_login',
        attempt: 7,
        email: toHex('Player@Example.com'),
        password: toHex('pässwörd'),
        otp: '123456',
        recaptchaToken: 'recaptcha-token',
      },
    ]);
  });

  it('answers a second request as busy while the first is verifying', async () => {
    await ready();
    host.send(VALID);
    host.send({ type: 'request_submit', attempt: 1 });
    host.send({ type: 'request_submit', attempt: 2 });
    await vi.advanceTimersByTimeAsync(800);
    expect(answers(host).map((a) => [a.attempt, a.type])).toEqual([
      [2, 'submit_error'],
      [1, 'submit_login'],
    ]);
  });

  it('drops an attempt the host abandoned with reset', async () => {
    await ready();
    host.send(VALID);
    host.send({ type: 'request_submit', attempt: 1 });
    host.send({ type: 'reset' });
    await vi.advanceTimersByTimeAsync(800);
    expect(answers(host)).toEqual([]);
  });

  it('keeps the new login when the old verification fails after reset', async () => {
    await ready();
    const enterprise = window.grecaptcha?.enterprise;
    if (!enterprise) throw new Error('no reCAPTCHA');
    vi.spyOn(enterprise, 'execute').mockRejectedValueOnce(new Error('failed'));
    host.send(VALID);
    host.send({ type: 'request_submit', attempt: 1 });
    host.send({ type: 'reset' });
    host.send(VALID);
    host.send({ type: 'request_submit', attempt: 2 });
    await vi.advanceTimersByTimeAsync(800);
    expect(answers(host)).toEqual([
      expect.objectContaining({ type: 'submit_login', attempt: 2 }),
    ]);
  });

  it('refuses to submit while locked', async () => {
    await ready();
    host.send(VALID);
    host.send({ type: 'lock', value: true });
    host.send({ type: 'request_submit', attempt: 3 });
    expect(answers(host)).toEqual([
      { type: 'submit_error', attempt: 3, reason: 'locked' },
    ]);
  });

  it('validates pasted codes using the first six ASCII digits', async () => {
    await ready();
    host.send(VALID);
    const otp = document.querySelector<HTMLInputElement>('#otp');
    if (!otp) throw new Error('no OTP field');
    const part = fc.oneof(
      fc.integer({ min: 0, max: 9 }).map(String),
      fc.constantFrom(' ', '-', '５', 'a'),
    );
    fc.assert(
      fc.property(fc.array(part, { maxLength: 40 }), (parts) => {
        otp.value = parts.join('');
        otp.dispatchEvent(new Event('input', { bubbles: true }));
        const digits = parts.filter((c) => c >= '0' && c <= '9');
        expect(otp.value).toBe(digits.slice(0, 6).join(''));
        expect(host.sent.at(-1)).toMatchObject({
          type: 'validity',
          valid: digits.length >= 6,
        });
      }),
      { examples: [[Array.from('12 34-56 78')]] },
    );
  });

  it('forgets the password and code after a successful login', async () => {
    await ready();
    host.send(VALID);
    host.send({ type: 'login_result', ok: true });
    const value = (name: string) =>
      document.querySelector<HTMLInputElement>(`input[name="${name}"]`)?.value;
    expect([value('email'), value('password'), value('otp')]).toEqual([
      ' Player@Example.com ',
      '',
      '',
    ]);
  });

  it('locks the fields until the host unlocks the saved secrets', async () => {
    await ready();
    const placeholder = (name: string) =>
      document.querySelector<HTMLInputElement>(`input[name="${name}"]`)
        ?.placeholder;
    const fieldset = () => document.querySelector('fieldset');
    host.send({ type: 'prefill', pending: true });
    expect([placeholder('password'), placeholder('otp')]).toEqual([
      '按啟動遊戲後填入',
      '按啟動遊戲後填入',
    ]);
    expect(fieldset()?.disabled).toBe(true);

    // The host fills the unlocked secrets into the locked fields and submits them.
    host.send({ ...VALID, pending: true });
    host.send({ type: 'request_submit', attempt: 1 });
    await vi.advanceTimersByTimeAsync(1000);
    expect(answers(host)).toEqual([
      expect.objectContaining({ type: 'submit_login', attempt: 1 }),
    ]);

    host.send({ type: 'reset' });
    host.send({ type: 'prefill', pending: false });
    expect(fieldset()?.disabled).toBe(false);
    expect([placeholder('password'), placeholder('otp')]).toEqual([
      '密碼',
      '一次性密碼',
    ]);
  });

  it('shows a failed login as a warning icon and the message', async () => {
    await ready();
    host.send({ type: 'login_result', ok: false, message: '驗證碼錯誤。' });
    await vi.advanceTimersByTimeAsync(0);
    const alert = document.querySelector('[role="alert"]');
    expect(alert?.querySelector('svg[aria-hidden="true"]')).not.toBeNull();
    expect(alert?.textContent?.trim()).toBe('驗證碼錯誤。');
  });

  it('changes language without losing what was typed or shown', async () => {
    await ready();
    const alert = () =>
      document.querySelector('[role="alert"]')?.textContent?.trim();
    host.send(VALID);
    host.send({ type: 'login_result', ok: false, message: '驗證碼錯誤。' });
    host.send({ type: 'locale', value: 'en', error: 'Wrong code.' });
    await vi.advanceTimersByTimeAsync(0);
    expect(alert()).toBe('Wrong code.');
    const password = document.querySelector<HTMLInputElement>(
      'input[name="password"]',
    );
    expect(password?.value).toBe('pässwörd');
    expect(document.querySelector('main')?.lang).toBe('en');

    // The page's own error needs no words from the host, and a cleared one stays cleared.
    host.send({ type: 'login_result', ok: false });
    host.send({ type: 'locale', value: 'zh-TW', error: '驗證碼錯誤。' });
    await vi.advanceTimersByTimeAsync(0);
    expect(alert()).toBe('登入失敗');
    host.send({ type: 'reset' });
    host.send({ type: 'locale', value: 'en', error: 'Wrong code.' });
    await vi.advanceTimersByTimeAsync(0);
    expect(alert() ?? '').toBe('');
  });

  it('keeps the reveal button in sync across language changes without submitting', async () => {
    await ready();
    host.send(VALID);
    const button = document.querySelector('button');
    const password = document.querySelector<HTMLInputElement>('#password');
    if (!button || !password) throw new Error('missing password controls');
    let visible = false;
    for (const locale of ['en', 'ja', 'zh-TW'] as const) {
      button.click();
      host.send({ type: 'locale', value: locale });
      visible = !visible;
      expect(password.type).toBe(visible ? 'text' : 'password');
      const label = visible
        ? STRINGS[locale].hidePassword
        : STRINGS[locale].showPassword;
      expect(button.title).toBe(label);
      expect(button.getAttribute('aria-label')).toBe(label);
      expect(button.getAttribute('aria-pressed')).toBe(String(visible));
      expect(password.value).toBe(VALID.password);
    }
    expect(button.type).toBe('button');
    expect(answers(host)).toEqual([]);
  });

  it('updates the countdown on renewal and warns only in the last five seconds', async () => {
    await ready();
    const renew = (seconds: number) =>
      host.send({ ...VALID, otpExpiresAt: Date.now() + seconds * 1000 });
    const ring = () => document.querySelector('[role="img"]');
    renew(7);
    await vi.advanceTimersByTimeAsync(1000);
    expect(ring()?.classList.contains('warning')).toBe(false);
    await vi.advanceTimersByTimeAsync(1000);
    expect(ring()?.classList.contains('warning')).toBe(true);
    host.send({ type: 'locale', value: 'ja' });
    expect(ring()?.getAttribute('aria-label')).toBe(STRINGS.ja.otpTip(5));
    renew(30);
    expect(ring()?.classList.contains('warning')).toBe(false);
    await vi.advanceTimersByTimeAsync(31000);
    expect(ring()?.getAttribute('aria-label')).toBe(STRINGS.ja.otpTip(0));
    host.send({ type: 'reset' });
    expect(ring()).toBeNull();
  });

  it('links each invalid input to its translated error and clears it on edit', async () => {
    await ready();
    host.send({ type: 'request_submit', attempt: 1 });
    host.send({ type: 'locale', value: 'en' });
    for (const name of ['email', 'password', 'otp'] as const) {
      const input = document.querySelector<HTMLInputElement>(`#${name}`);
      if (!input) throw new Error(name);
      expect(document.activeElement).toBe(input);
      expect(input.getAttribute('aria-describedby')).toBe(`${name}-error`);
      expect(document.getElementById(`${name}-error`)?.textContent).toBe(
        STRINGS.en[`${name}Error`],
      );
      input.value = VALID[name].trim();
      input.dispatchEvent(new Event('input', { bubbles: true }));
      expect(input.getAttribute('aria-invalid')).toBe('false');
      expect(input.hasAttribute('aria-describedby')).toBe(false);
      input.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
      );
    }
    expect(host.sent.at(-1)).toEqual({ type: 'submit_intent' });
  });

  it('renders an immediate refill after reset without writing secrets to attributes', async () => {
    await ready();
    host.send(VALID);
    // The native bridge can send both messages before the next render.
    window.__aetheryteReceive?.({ type: 'reset' });
    window.__aetheryteReceive?.(VALID);
    await vi.advanceTimersByTimeAsync(0);
    for (const name of ['password', 'otp'] as const) {
      const input = document.querySelector<HTMLInputElement>(`#${name}`);
      expect(input?.value).toBe(VALID[name]);
      expect(input?.hasAttribute('value')).toBe(false);
    }
    host.send({ type: 'reset' });
    await vi.advanceTimersByTimeAsync(0);
    expect(document.querySelector<HTMLInputElement>('#password')?.value).toBe(
      '',
    );
    expect(document.querySelector<HTMLInputElement>('#otp')?.value).toBe('');
  });

  it('clears a removed account without releasing the busy lock', async () => {
    await ready();
    const fieldset = document.querySelector('fieldset');
    const value = (name: string) =>
      document.querySelector<HTMLInputElement>(`#${name}`)?.value;
    host.send({ ...VALID, pending: true, otpExpiresAt: Date.now() + 30000 });
    host.send({ type: 'lock', value: true });
    expect(document.querySelector('[role="img"]')).not.toBeNull();
    host.send({ type: 'prefill', password: '', otp: '', otpExpiresAt: null });
    host.send({ type: 'prefill', pending: false });
    expect(fieldset?.disabled).toBe(true);
    expect(value('email')).toBe(VALID.email.trim());
    expect(value('password')).toBe('');
    expect(value('otp')).toBe('');
    expect(document.querySelector('[role="img"]')).toBeNull();
    host.send({ type: 'lock', value: false });
    expect(fieldset?.disabled).toBe(false);
  });

  it('only schedules countdown updates while a code is live', async () => {
    await ready();
    await vi.advanceTimersByTimeAsync(2000);
    expect(vi.getTimerCount()).toBe(0);
    host.send({ ...VALID, otpExpiresAt: Date.now() + 1500 });
    expect(vi.getTimerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(1500);
    expect(vi.getTimerCount()).toBe(0);
    host.send({ ...VALID, otpExpiresAt: Date.now() + 30000 });
    host.send({ type: 'reset' });
    expect(vi.getTimerCount()).toBe(0);
  });

  it('masks the next account’s saved password while the form is locked', async () => {
    await ready();
    host.send(VALID);
    const button = document.querySelector('button');
    const password = document.querySelector<HTMLInputElement>('#password');
    if (!button || !password) throw new Error('missing password controls');
    button.click();
    host.send({ type: 'prefill', otp: '654321' });
    expect(password.type).toBe('text');
    host.send({
      type: 'prefill',
      email: 'other@example.com',
      password: '',
      otp: '',
    });
    host.send({ type: 'prefill', pending: true });
    host.send({ type: 'prefill', password: 'second', otp: '123456' });
    expect(document.querySelector('fieldset')?.disabled).toBe(true);
    expect(password.value).toBe('second');
    expect(password.type).toBe('password');
    expect(button.getAttribute('aria-pressed')).toBe('false');
    expect(button.title).toBe(STRINGS['zh-TW'].showPassword);
  });

  it.each([
    { type: 'reset' },
    { type: 'login_result', ok: true },
    { type: 'prefill', password: 'replacement' },
  ] as const)('ends password reveal on $type', async (message) => {
    await ready();
    host.send(VALID);
    const button = document.querySelector('button');
    if (!button) throw new Error('missing reveal button');
    button.click();
    host.send(message);
    expect(document.querySelector<HTMLInputElement>('#password')?.type).toBe(
      'password',
    );
    expect(button.getAttribute('aria-pressed')).toBe('false');
  });

  it.each([false, true])(
    'submits edited credentials once with input bubbles=%s',
    async (bubbles) => {
      await ready();
      host.send(VALID);
      await vi.advanceTimersByTimeAsync(0);
      const edits = { email: 'edited@example.com', password: 'changed' };
      const start = host.sent.length;
      for (const [name, value] of Object.entries(edits)) {
        const input = document.querySelector<HTMLInputElement>(`#${name}`);
        if (!input) throw new Error(name);
        input.value = value;
        input.dispatchEvent(new Event('input', { bubbles }));
      }
      host.send({ type: 'request_submit', attempt: 1 });
      await vi.advanceTimersByTimeAsync(800);
      expect(answers(host)).toEqual([
        expect.objectContaining({
          type: 'submit_login',
          email: toHex(edits.email),
          password: toHex(edits.password),
          otp: VALID.otp,
        }),
      ]);
      expect(
        host.sent.slice(start).filter((m) => m.type === 'validity'),
      ).toHaveLength(2);
    },
  );
});
