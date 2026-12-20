import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { toHex } from '../src/bridge';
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

  it('refuses to submit while locked', async () => {
    await ready();
    host.send(VALID);
    host.send({ type: 'lock', value: true });
    host.send({ type: 'request_submit', attempt: 3 });
    expect(answers(host)).toEqual([
      { type: 'submit_error', attempt: 3, reason: 'locked' },
    ]);
  });

  it('keeps only the six digits of a pasted one-time password', async () => {
    await ready();
    const otp = document.querySelector<HTMLInputElement>('input[name="otp"]');
    if (!otp) throw new Error('no OTP field');
    otp.value = '12 34-56 78';
    otp.dispatchEvent(new Event('input', { bubbles: true }));
    expect(otp.value).toBe('123456');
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

  it('shows a failed login as a warning icon and the message', async () => {
    await ready();
    host.send({ type: 'login_result', ok: false, message: '驗證碼錯誤。' });
    await vi.advanceTimersByTimeAsync(0);
    const alert = document.querySelector('[role="alert"]');
    expect(alert?.querySelector('svg[aria-hidden="true"]')).not.toBeNull();
    expect(alert?.textContent?.trim()).toBe('驗證碼錯誤。');
  });
});
