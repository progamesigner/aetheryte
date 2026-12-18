import * as fc from 'fast-check';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { HostInbound } from '../src/bridge';
import { answers, type Host, startHost, VALID } from './host';

let host: Host | undefined;

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  host?.close();
  vi.useRealTimers();
});

type Step = HostInbound | { type: 'wait'; ms: number };

const step: fc.Arbitrary<Step> = fc.oneof(
  fc.constant<Step>({ type: 'request_submit', attempt: 0 }),
  fc.constant<Step>(VALID),
  fc.constant<Step>({ type: 'prefill', password: '' }),
  fc.constant<Step>({ type: 'reset' }),
  fc.boolean().map<Step>((value) => ({ type: 'lock', value })),
  fc.boolean().map<Step>((ok) => ({ type: 'login_result', ok })),
  fc.integer({ min: 0, max: 1000 }).map<Step>((ms) => ({ type: 'wait', ms })),
);

// The host drops a request it abandons with reset or login_result, so the page owes it no answer;
// every other request gets exactly one, and none gets two.
it('answers every request_submit exactly once unless the host abandoned it', async () => {
  await fc.assert(
    fc.asyncProperty(fc.array(step, { maxLength: 25 }), async (steps) => {
      host?.close();
      host = startHost();
      await vi.advanceTimersByTimeAsync(100);
      const asked: number[] = [];
      const abandoned = new Set<number>();
      const pending = () =>
        host?.sent
          .filter((m) => m.type === 'verifying')
          .map((m) => m.attempt)
          .filter(
            (id) => !answers(host as Host).some((a) => a.attempt === id),
          ) ?? [];

      for (const s of steps) {
        if (s.type === 'wait') {
          await vi.advanceTimersByTimeAsync(s.ms);
        } else if (s.type === 'request_submit') {
          const attempt = asked.length + 1;
          asked.push(attempt);
          host.send({ type: 'request_submit', attempt });
        } else {
          if (s.type === 'reset' || s.type === 'login_result') {
            for (const id of pending()) abandoned.add(id);
          }
          host.send(s);
        }
      }
      await vi.advanceTimersByTimeAsync(1000);

      const given = answers(host).map((a) => a.attempt);
      for (const id of asked) {
        const count = given.filter((g) => g === id).length;
        expect(count).toBe(abandoned.has(id) ? 0 : 1);
      }
      expect(given.every((id) => asked.includes(id))).toBe(true);
    }),
    { numRuns: 200 },
  );
});
