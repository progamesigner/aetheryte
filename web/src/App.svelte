<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    executeRecaptchaLogin,
    hasHost,
    type Locale,
    onHostMessage,
    type Platform,
    postToHost,
    RecaptchaMissing,
    toHex,
    waitForRecaptcha,
  } from './bridge';
  import { STRINGS } from './strings';

  // The page's own errors by name, so they follow the language; the host's in its words.
  type ShownError =
    'loginFailed' | 'recaptchaMissing' | 'recaptchaFailed' | { said: string };

  const OTP_PERIOD_MS = 30_000;
  // The HTML spec's own valid-email rule, so this agrees with type="email".
  const EMAIL_RE =
    /^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/;
  const THEME_FALLBACK_MS = 1500;
  const GOOGLE_PRIVACY = 'https://policies.google.com/privacy';
  const GOOGLE_TERMS = 'https://policies.google.com/terms';

  let email = $state('');
  let password = $state('');
  let otp = $state('');
  let otpExpiresAt = $state<number | null>(null);
  let pending = $state(false);
  let now = $state(Date.now());
  let showPassword = $state(false);
  let recaptchaReady = $state(false);
  let submitting = $state(false);
  let locked = $state(false);
  let attempted = $state(false);
  let themed = $state(false);
  let platform = $state<Platform>('macos');
  let focusStyle = $state<string | null>(null);
  let locale = $state<Locale>('zh-TW');
  let error = $state<ShownError | null>(null);
  let focusPasswordOnUnlock = false;
  // The attempt whose reCAPTCHA is running; reset and login_result abandon it.
  let attempt: number | null = null;
  let localAttempts = 0;
  let form: HTMLFormElement;
  let main: HTMLElement;
  let emailInput: HTMLInputElement;
  let passwordInput: HTMLInputElement;

  const s = $derived(STRINGS[locale]);
  const errorMessage = $derived(
    error === null ? '' : typeof error === 'string' ? s[error] : error.said,
  );
  // Pasted codes often carry spaces or dashes; the field keeps the six digits only.
  function keepDigits(el: HTMLInputElement) {
    const digits = el.value.replace(/\D/g, '').slice(0, 6);
    if (el.value !== digits) el.value = digits;
    otp = digits;
  }

  const otpLeft = $derived(
    otpExpiresAt === null
      ? null
      : Math.max(0, Math.ceil((otpExpiresAt - now) / 1000)),
  );

  function fields(): HTMLInputElement[] {
    return Array.from(form.querySelectorAll('input'));
  }

  // Judged from the values, not the DOM: a disabled input always passes constraint validation,
  // and checkValidity() fires invalid events back into syncFieldAria.
  function fieldValid(name: string): boolean {
    switch (name) {
      case 'email':
        return EMAIL_RE.test(email.trim());
      case 'password':
        return password.length > 0;
      case 'otp':
        return /^[0-9]{6}$/.test(otp.trim());
      default:
        return true;
    }
  }

  function isValid(): boolean {
    return fields().every((el) => fieldValid(el.name));
  }

  function reportValidity() {
    postToHost({ type: 'validity', valid: isValid(), email: email.trim() });
  }

  // form.reset() also clears :user-invalid, which emptying the bound values alone keeps.
  function clearSecrets() {
    emailInput.defaultValue = email;
    form.reset();
    password = '';
    otp = '';
    otpExpiresAt = null;
    attempted = false;
    for (const el of fields()) syncFieldAria(el);
    reportValidity();
  }

  function syncFieldAria(el: HTMLInputElement) {
    const invalid =
      el.matches(':user-invalid') || (attempted && !fieldValid(el.name));
    el.setAttribute('aria-invalid', invalid ? 'true' : 'false');
    const errorId = el.dataset['error'];
    if (!errorId) return;
    if (invalid) {
      el.setAttribute('aria-describedby', errorId);
    } else {
      el.removeAttribute('aria-describedby');
    }
  }

  function onEdit(el: HTMLInputElement) {
    error = null;
    syncFieldAria(el);
    reportValidity();
  }

  function applyTheme(vars: Record<string, string> | undefined) {
    const root = document.documentElement.style;
    for (const [name, value] of Object.entries(vars ?? {})) {
      if (name.startsWith('--ae-')) root.setProperty(name, value);
    }
  }

  // Every request_submit gets exactly one answer, submit_login or submit_error, carrying its
  // attempt id so the host can drop answers that belong to an attempt it has already abandoned.
  async function submit(id: number) {
    if (submitting || locked) {
      postToHost({
        type: 'submit_error',
        attempt: id,
        reason: submitting ? 'busy' : 'locked',
      });
      return;
    }
    attempted = true;
    for (const el of fields()) syncFieldAria(el);
    const firstInvalid = fields().find((el) => !fieldValid(el.name));
    if (firstInvalid) {
      firstInvalid.focus();
      reportValidity();
      postToHost({ type: 'submit_error', attempt: id, reason: 'invalid' });
      return;
    }
    if (!recaptchaReady) {
      error = 'recaptchaMissing';
      postToHost({
        type: 'submit_error',
        attempt: id,
        reason: 'recaptcha',
        message: s.recaptchaMissing,
      });
      return;
    }

    submitting = true;
    attempt = id;
    error = null;
    postToHost({ type: 'verifying', attempt: id });
    try {
      const recaptchaToken = await executeRecaptchaLogin();
      if (attempt !== id) return;
      postToHost({
        type: 'submit_login',
        attempt: id,
        email: toHex(email.trim()),
        password: toHex(password),
        otp: otp.trim(),
        recaptchaToken,
      });
    } catch (err) {
      if (attempt !== id) return;
      submitting = false;
      attempt = null;
      const failed =
        err instanceof RecaptchaMissing
          ? 'recaptchaMissing'
          : 'recaptchaFailed';
      error = failed;
      postToHost({
        type: 'submit_error',
        attempt: id,
        reason: 'recaptcha',
        message: s[failed],
      });
    }
  }

  // The fieldset stays disabled until Svelte applies the unlock, and focus() inside it is ignored.
  async function focusPasswordWhenEnabled() {
    await tick();
    if (!focusPasswordOnUnlock || passwordInput.matches(':disabled')) return;
    focusPasswordOnUnlock = false;
    passwordInput.focus();
  }

  // Links must leave the WebView: the host opens them in the default browser.
  function openExternal(event: MouseEvent, url: string) {
    if (!hasHost()) return;
    event.preventDefault();
    postToHost({ type: 'open_url', url });
  }

  // Enter moves to the next field; in the last one the host decides, a plain browser submits.
  function handleKeydown(event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (!(event.target instanceof HTMLInputElement)) return;
    event.preventDefault();
    const inputs = fields();
    const next = inputs[inputs.indexOf(event.target) + 1];
    if (next) {
      next.focus();
      return;
    }
    if (hasHost()) {
      postToHost({ type: 'submit_intent' });
    } else {
      void submit(++localAttempts);
    }
  }

  onMount(() => {
    const fallback = window.setTimeout(
      () => (themed = true),
      THEME_FALLBACK_MS,
    );
    const ticker = window.setInterval(() => (now = Date.now()), 1000);

    const dispose = onHostMessage((msg) => {
      switch (msg.type) {
        case 'theme':
          applyTheme(msg.vars);
          if (msg.platform) platform = msg.platform;
          focusStyle = msg.vars?.['--ae-focus-style'] ?? focusStyle;
          if (msg.scheme)
            document.documentElement.dataset['scheme'] = msg.scheme;
          themed = true;
          break;
        case 'locale':
          if (msg.value in STRINGS) locale = msg.value;
          if (msg.error && error !== null && typeof error !== 'string')
            error = { said: msg.error };
          break;
        case 'prefill':
          if (msg.email !== undefined) email = msg.email;
          if (msg.password !== undefined) password = msg.password;
          if (msg.otp !== undefined) otp = msg.otp;
          if (msg.otpExpiresAt !== undefined) otpExpiresAt = msg.otpExpiresAt;
          if (msg.pending !== undefined) pending = msg.pending;
          // Bound values update after this tick, so validate once the DOM has them.
          queueMicrotask(reportValidity);
          break;
        case 'request_submit':
          void submit(msg.attempt);
          break;
        case 'login_result':
          submitting = false;
          attempt = null;
          if (msg.ok) {
            error = null;
            clearSecrets();
          } else {
            error = msg.message ? { said: msg.message } : 'loginFailed';
            focusPasswordOnUnlock = true;
            void focusPasswordWhenEnabled();
          }
          break;
        case 'lock':
          locked = msg.value;
          if (!locked) void focusPasswordWhenEnabled();
          break;
        case 'reset':
          submitting = false;
          attempt = null;
          locked = false;
          error = null;
          focusPasswordOnUnlock = false;
          clearSecrets();
          break;
      }
    });

    const observer = new ResizeObserver(() => {
      postToHost({ type: 'size', height: Math.ceil(main.scrollHeight) });
    });
    observer.observe(main);

    void waitForRecaptcha().then((loaded) => {
      recaptchaReady = loaded;
      postToHost({
        type: 'ready',
        origin: window.location.origin,
        recaptchaLoaded: loaded,
      });
      reportValidity();
    });

    return () => {
      dispose();
      observer.disconnect();
      window.clearTimeout(fallback);
      window.clearInterval(ticker);
    };
  });
</script>

<main
  bind:this={main}
  lang={locale}
  data-platform={platform}
  data-focus={focusStyle ?? (platform === 'windows' ? 'underline' : 'ring')}
  class:themed
  class:attempted
>
  <form autocomplete="off"
    bind:this={form}
    onsubmit={(e) => e.preventDefault()}
    novalidate
  >
    <fieldset disabled={locked || submitting || pending}>
      <div class="field">
        <label class="box">
          <span class="icon" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
              <circle cx="8" cy="5" r="3" />
              <path d="M2 14c.7-3 3-4.6 6-4.6s5.3 1.6 6 4.6z" />
            </svg>
          </span>
          <input
            id="email"
            name="email"
            type="email"
            autocomplete="off"
            spellcheck="false"
            enterkeyhint="next"
            aria-label={s.email}
            placeholder={s.emailPlaceholder}
            aria-invalid="false"
            data-error="email-error"
            required
            bind:this={emailInput}
            bind:value={email}
            onblur={(e) => syncFieldAria(e.currentTarget)}
            oninput={(e) => onEdit(e.currentTarget)}
            onkeydown={handleKeydown}
            oninvalid={(e) => syncFieldAria(e.currentTarget)}
          />
        </label>
        <p id="email-error" class="field-error">{s.emailError}</p>
      </div>

      <div class="field">
        <label class="box">
          <span class="icon" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
              <circle cx="4.5" cy="8" r="3.2" />
              <path d="M7 7h8v2h-1.5v1.6H12V9h-1v1.2H9.5V9H7z" />
            </svg>
          </span>
          <input
            id="password"
            name="password"
            type={showPassword ? 'text' : 'password'}
            autocomplete="off"
            enterkeyhint="next"
            aria-label={s.password}
            placeholder={pending ? s.pending : s.password}
            aria-invalid="false"
            data-error="password-error"
            required
            bind:this={passwordInput}
            bind:value={password}
            onblur={(e) => syncFieldAria(e.currentTarget)}
            oninput={(e) => onEdit(e.currentTarget)}
            onkeydown={handleKeydown}
            oninvalid={(e) => syncFieldAria(e.currentTarget)}
          />
          <button
            type="button"
            class="trailing"
            aria-label={showPassword ? s.hidePassword : s.showPassword}
            title={showPassword ? s.hidePassword : s.showPassword}
            aria-pressed={showPassword}
            onclick={() => (showPassword = !showPassword)}
          >
            <svg
              width="16"
              height="16"
              viewBox="0 0 16 16"
              fill="none"
              stroke="currentColor"
              stroke-width="1.3"
              aria-hidden="true"
            >
              <path d="M1.5 8S4 3.5 8 3.5 14.5 8 14.5 8 12 12.5 8 12.5 1.5 8 1.5 8z" />
              <circle cx="8" cy="8" r="2" />
              {#if showPassword}
                <path d="M2.5 13.5l11-11" />
              {/if}
            </svg>
          </button>
        </label>
        <p id="password-error" class="field-error">{s.passwordError}</p>
      </div>

      <div class="field">
        <label class="box">
          <span class="icon" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
              <path d="M8 1 2.5 3v4.3c0 3.4 2.3 6.4 5.5 7.7 3.2-1.3 5.5-4.3 5.5-7.7V3z" />
            </svg>
          </span>
          <input
            id="otp"
            name="otp"
            type="text"
            class="otp"
            inputmode="numeric"
            pattern={'[0-9]{6}'}
            autocomplete="off"
            enterkeyhint="done"
            aria-label={s.otp}
            placeholder={pending ? s.pending : s.otp}
            aria-invalid="false"
            data-error="otp-error"
            required
            value={otp}
            oninput={(e) => {
              if (!(e instanceof InputEvent && e.isComposing)) keepDigits(e.currentTarget);
              onEdit(e.currentTarget);
            }}
            oncompositionend={(e) => keepDigits(e.currentTarget)}
            onblur={(e) => syncFieldAria(e.currentTarget)}
            onkeydown={handleKeydown}
            oninvalid={(e) => syncFieldAria(e.currentTarget)}
          />
          {#if otpLeft !== null}
            <span
              class="trailing ring"
              class:warning={otpLeft <= 5}
              role="img"
              aria-label={s.otpTip(otpLeft)}
              title={s.otpTip(otpLeft)}
            >
              <svg width="18" height="18" viewBox="0 0 18 18" aria-hidden="true">
                <circle class="track" cx="9" cy="9" r="7" />
                <circle
                  class="arc"
                  cx="9"
                  cy="9"
                  r="7"
                  pathLength="100"
                  stroke-dasharray="100"
                  stroke-dashoffset={100 -
                    Math.min(100, (otpLeft * 1000 * 100) / OTP_PERIOD_MS)}
                />
              </svg>
            </span>
          {/if}
        </label>
        <p id="otp-error" class="field-error">{s.otpError}</p>
      </div>

      {#if errorMessage}
        <p class="form-error" role="alert">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
            <path
              fill-rule="evenodd"
              d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1zM7.2 4.2h1.6v5H7.2zM8 10.6a.95.95 0 1 0 0 1.9.95.95 0 0 0 0-1.9z"
            />
          </svg>
          <span>{errorMessage}</span>
        </p>
      {/if}
    </fieldset>
    <!-- The badge is hidden in app.css, which Google allows only with this notice shown. -->
    <p class="notice">
      {s.recaptchaNotice[0]}<a
        href={GOOGLE_PRIVACY}
        target="_blank"
        rel="noreferrer"
        onclick={(e) => openExternal(e, GOOGLE_PRIVACY)}>{s.recaptchaNotice[1]}</a
      >{s.recaptchaNotice[2]}<a
        href={GOOGLE_TERMS}
        target="_blank"
        rel="noreferrer"
        onclick={(e) => openExternal(e, GOOGLE_TERMS)}>{s.recaptchaNotice[3]}</a
      >{s.recaptchaNotice[4]}
    </p>
  </form>
</main>
