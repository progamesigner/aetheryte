<script lang="ts">
  import { flushSync, onMount, tick } from 'svelte';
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

  const fieldNames = ['email', 'password', 'otp'] as const;
  type Field = (typeof fieldNames)[number];
  const OTP_PERIOD_SECONDS = 30;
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
  let otpLeft = $state<number | null>(null);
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
  const inputs = {} as Record<Field, HTMLInputElement>;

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

  // Align each tick with the code's expiry, even when a prefill arrives mid-second.
  $effect(() => {
    const expiry = otpExpiresAt;
    if (expiry === null) {
      otpLeft = null;
      return;
    }
    let timer: number | undefined;
    const update = () => {
      const ms = expiry - Date.now();
      otpLeft = Math.max(0, Math.ceil(ms / 1000));
      if (ms > 0) timer = window.setTimeout(update, ms % 1000 || 1000);
    };
    update();
    return () => window.clearTimeout(timer);
  });

  // Judged from the values, not the DOM: a disabled input always passes constraint validation,
  // and checkValidity() fires invalid events back into syncFieldAria.
  function fieldValid(name: Field): boolean {
    switch (name) {
      case 'email':
        return EMAIL_RE.test(email.trim());
      case 'password':
        return password.length > 0;
      case 'otp':
        return /^[0-9]{6}$/.test(otp.trim());
    }
  }

  function reportValidity() {
    postToHost({
      type: 'validity',
      valid: fieldNames.every(fieldValid),
      email: email.trim(),
    });
  }

  // Reset clears :user-invalid. Flush before the host can prefill the same values again.
  function clearSecrets() {
    inputs.email.defaultValue = email;
    form.reset();
    flushSync(() => {
      showPassword = false;
      password = '';
      otp = '';
      otpExpiresAt = null;
      attempted = false;
    });
    fieldNames.forEach(syncFieldAria);
    reportValidity();
  }

  function syncFieldAria(name: Field) {
    const el = inputs[name];
    const invalid =
      el.matches(':user-invalid') || (attempted && !fieldValid(name));
    el.setAttribute('aria-invalid', String(invalid));
    if (invalid) el.setAttribute('aria-describedby', `${name}-error`);
    else el.removeAttribute('aria-describedby');
  }

  function onEdit(name: Field, event: Event) {
    const el = inputs[name];
    if (name === 'email') email = el.value;
    else if (name === 'password') password = el.value;
    else if (!(event instanceof InputEvent && event.isComposing))
      keepDigits(el);
    error = null;
    syncFieldAria(name);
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
    fieldNames.forEach(syncFieldAria);
    const firstInvalid = fieldNames.find((name) => !fieldValid(name));
    if (firstInvalid) {
      inputs[firstInvalid].focus();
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
    if (!focusPasswordOnUnlock || inputs.password.matches(':disabled')) return;
    focusPasswordOnUnlock = false;
    inputs.password.focus();
  }

  // Links must leave the WebView: the host opens them in the default browser.
  function openExternal(event: MouseEvent, url: string) {
    if (!hasHost()) return;
    event.preventDefault();
    postToHost({ type: 'open_url', url });
  }

  // Enter moves to the next field; in the last one the host decides, a plain browser submits.
  function handleKeydown(name: Field, event: KeyboardEvent) {
    if (event.key !== 'Enter' || event.isComposing) return;
    event.preventDefault();
    const next = fieldNames[fieldNames.indexOf(name) + 1];
    if (next) {
      inputs[next].focus();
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
          if (msg.password !== undefined) {
            showPassword = false;
            password = msg.password;
          }
          if (msg.otp !== undefined) otp = msg.otp;
          if (msg.otpExpiresAt !== undefined) otpExpiresAt = msg.otpExpiresAt;
          if (msg.pending !== undefined) pending = msg.pending;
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
    };
  });
</script>

{#snippet field(
  name: Field,
  type: 'email' | 'password' | 'text',
  value: string,
  placeholder: string,
)}
  <div class="field">
    <label class="box">
      <span class="icon" aria-hidden="true">
        <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor">
          {#if name === 'email'}
            <circle cx="8" cy="5" r="3" />
            <path d="M2 14c.7-3 3-4.6 6-4.6s5.3 1.6 6 4.6z" />
          {:else if name === 'password'}
            <circle cx="4.5" cy="8" r="3.2" />
            <path d="M7 7h8v2h-1.5v1.6H12V9h-1v1.2H9.5V9H7z" />
          {:else}
            <path d="M8 1 2.5 3v4.3c0 3.4 2.3 6.4 5.5 7.7 3.2-1.3 5.5-4.3 5.5-7.7V3z" />
          {/if}
        </svg>
      </span>
      <input
        id={name}
        {name}
        {type}
        {value}
        {placeholder}
        autocomplete="off"
        spellcheck={name === 'email' ? false : undefined}
        enterkeyhint={name === 'otp' ? 'done' : 'next'}
        inputmode={name === 'otp' ? 'numeric' : undefined}
        pattern={name === 'otp' ? '[0-9]{6}' : undefined}
        aria-label={s[name]}
        aria-invalid="false"
        required
        bind:this={inputs[name]}
        onblur={() => syncFieldAria(name)}
        oninvalid={() => syncFieldAria(name)}
        oninputcapture={(e) => onEdit(name, e)}
        oncompositionend={() => {
          if (name === 'otp') keepDigits(inputs.otp);
        }}
        onkeydown={(e) => handleKeydown(name, e)}
      />
      {#if name === 'password'}
        {@const label = showPassword ? s.hidePassword : s.showPassword}
        <button
          type="button"
          class="trailing"
          aria-label={label}
          title={label}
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
      {:else if name === 'otp' && otpLeft !== null}
        {@const tip = s.otpTip(otpLeft)}
        <span
          class="trailing ring"
          class:warning={otpLeft <= 5}
          role="img"
          aria-label={tip}
          title={tip}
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
                Math.min(100, (otpLeft * 100) / OTP_PERIOD_SECONDS)}
            />
          </svg>
        </span>
      {/if}
    </label>
    <p id={`${name}-error`} class="field-error">{s[`${name}Error`]}</p>
  </div>
{/snippet}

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
      {@render field('email', 'email', email, s.emailPlaceholder)}
      {@render field(
        'password',
        showPassword ? 'text' : 'password',
        password,
        pending ? s.pending : s.password,
      )}
      {@render field('otp', 'text', otp, pending ? s.pending : s.otp)}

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
