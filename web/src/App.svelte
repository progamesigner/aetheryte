<script lang="ts">
  import { onMount } from 'svelte';
  import {
    executeRecaptchaLogin,
    onHostMessage,
    postToHost,
    toHex,
    waitForRecaptcha,
  } from './bridge';

  let email = $state('');
  let password = $state('');
  let otp = $state('');
  let showPassword = $state(false);
  let recaptchaReady = $state(false);
  let submitting = $state(false);
  let statusMessage = $state('正在載入驗證元件...');
  let form: HTMLFormElement;
  let emailInput: HTMLInputElement;

  // form.reset() also clears :user-invalid, which emptying the bound values alone keeps.
  function clearSecrets() {
    emailInput.defaultValue = email;
    form.reset();
    password = '';
    otp = '';
    for (const el of form.querySelectorAll('input')) syncFieldAria(el);
  }

  function syncFieldAria(el: HTMLInputElement) {
    const invalid = el.matches(':user-invalid');
    el.setAttribute('aria-invalid', invalid ? 'true' : 'false');
    const errorId = el.dataset['error'];
    if (!errorId) return;
    if (invalid) {
      el.setAttribute('aria-describedby', errorId);
    } else {
      el.removeAttribute('aria-describedby');
    }
  }

  onMount(() => {
    const dispose = onHostMessage((msg) => {
      if (msg.type === 'prefill') {
        if (msg.email !== undefined) email = msg.email;
        if (msg.password !== undefined) password = msg.password;
        if (msg.otp !== undefined) otp = msg.otp;
      } else if (msg.type === 'login_result') {
        submitting = false;
        statusMessage = msg.ok
          ? '登入成功，準備啟動遊戲...'
          : (msg.message ?? '登入失敗');
        if (msg.ok) clearSecrets();
      } else if (msg.type === 'reset') {
        submitting = false;
        statusMessage = '';
        clearSecrets();
      }
    });

    void waitForRecaptcha().then((loaded) => {
      recaptchaReady = loaded;
      statusMessage = loaded
        ? ''
        : '無法載入 reCAPTCHA Enterprise，請檢查網路連線。';
      postToHost({
        type: 'ready',
        origin: window.location.origin,
        recaptchaLoaded: loaded,
      });
    });

    return dispose;
  });

  async function handleSubmit(event: SubmitEvent) {
    event.preventDefault();
    if (submitting || !recaptchaReady) return;

    submitting = true;
    statusMessage = '正在進行安全驗證...';

    try {
      const recaptchaToken = await executeRecaptchaLogin();
      statusMessage = '正在登入伺服器...';
      postToHost({
        type: 'submit_login',
        email: toHex(email.trim()),
        password: toHex(password),
        otp: otp.trim(),
        recaptchaToken,
      });
    } catch (err) {
      submitting = false;
      statusMessage = err instanceof Error ? err.message : '安全驗證失敗';
    }
  }
</script>

<main class="mx-auto max-w-sm p-6">
  <h1 class="mb-4 text-xl font-semibold">登入 Aetheryte</h1>

  <form class="space-y-4" bind:this={form} onsubmit={handleSubmit}>
    <div>
      <label class="mb-1 block text-sm font-medium" for="email">帳號（Email）</label>
      <input
        id="email"
        name="email"
        type="email"
        autocomplete="username"
        spellcheck="false"
        enterkeyhint="next"
        aria-invalid="false"
        data-error="email-error"
        required
        bind:this={emailInput}
        bind:value={email}
        onblur={(e) => syncFieldAria(e.currentTarget)}
        oninput={(e) => syncFieldAria(e.currentTarget)}
        oninvalid={(e) => syncFieldAria(e.currentTarget)}
        class="w-full rounded-md border border-neutral-400/50 bg-transparent px-3 py-2 text-sm"
      />
      <p id="email-error" class="field-error mt-1 text-xs text-red-500">
        請輸入正確的 Email 格式（例如 you@example.com）。
      </p>
    </div>

    <div>
      <div class="mb-1 flex items-center justify-between">
        <label class="text-sm font-medium" for="password">密碼</label>
        <button
          type="button"
          class="text-xs underline opacity-80"
          onclick={() => (showPassword = !showPassword)}
        >
          {showPassword ? '隱藏密碼' : '顯示密碼'}
        </button>
      </div>
      <input
        id="password"
        name="password"
        type={showPassword ? 'text' : 'password'}
        autocomplete="current-password"
        enterkeyhint="next"
        aria-invalid="false"
        data-error="password-error"
        required
        bind:value={password}
        onblur={(e) => syncFieldAria(e.currentTarget)}
        oninput={(e) => syncFieldAria(e.currentTarget)}
        oninvalid={(e) => syncFieldAria(e.currentTarget)}
        class="w-full rounded-md border border-neutral-400/50 bg-transparent px-3 py-2 text-sm"
      />
      <p id="password-error" class="field-error mt-1 text-xs text-red-500">
        請輸入密碼。
      </p>
    </div>

    <div>
      <label class="mb-1 block text-sm font-medium" for="otp">OTP（6 位數字）</label>
      <input
        id="otp"
        name="otp"
        type="text"
        inputmode="numeric"
        pattern={'[0-9]{6}'}
        maxlength="6"
        autocomplete="one-time-code"
        enterkeyhint="done"
        aria-invalid="false"
        data-error="otp-error"
        required
        bind:value={otp}
        onblur={(e) => syncFieldAria(e.currentTarget)}
        oninput={(e) => syncFieldAria(e.currentTarget)}
        oninvalid={(e) => syncFieldAria(e.currentTarget)}
        class="w-full rounded-md border border-neutral-400/50 bg-transparent px-3 py-2 text-sm tracking-widest"
      />
      <p id="otp-error" class="field-error mt-1 text-xs text-red-500">
        請輸入 6 位數字的 OTP 驗證碼。
      </p>
    </div>

    <button
      type="submit"
      disabled={submitting || !recaptchaReady}
      class="w-full rounded-md bg-blue-600 px-4 py-2 text-sm font-medium text-white disabled:opacity-50"
    >
      {submitting ? '登入中...' : '登入'}
    </button>

    <p role="status" aria-live="polite" class="min-h-5 text-xs opacity-80">
      {statusMessage}
    </p>
  </form>
</main>
