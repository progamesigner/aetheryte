import type { Locale } from './bridge';

export interface Strings {
  email: string;
  emailPlaceholder: string;
  emailError: string;
  password: string;
  passwordError: string;
  showPassword: string;
  hidePassword: string;
  otp: string;
  otpError: string;
  otpTip: (seconds: number) => string;
  /** Placeholder for a saved secret the host fills in after unlocking. */
  pending: string;
  loginFailed: string;
  recaptchaMissing: string;
  recaptchaFailed: string;
  /** Google's required notice when the badge is hidden: before, privacy, middle, terms, after. */
  recaptchaNotice: [string, string, string, string, string];
}

export const STRINGS: Record<Locale, Strings> = {
  'zh-TW': {
    email: '電子郵件',
    emailPlaceholder: '電子郵件',
    emailError: '請輸入正確的電子郵件，例如 you@example.com。',
    password: '密碼',
    passwordError: '請輸入密碼。',
    showPassword: '顯示密碼',
    hidePassword: '隱藏密碼',
    otp: '一次性密碼',
    otpError: '請輸入 6 位數字的一次性密碼。',
    otpTip: (n) => `${n} 秒後換新的驗證碼`,
    pending: '按啟動遊戲後填入',
    loginFailed: '登入失敗',
    recaptchaMissing: '無法載入安全驗證，請確認網路連線後重新開啟 Aetheryte',
    recaptchaFailed: '安全驗證失敗',
    recaptchaNotice: [
      '受 reCAPTCHA 保護，適用 Google ',
      '隱私權政策',
      '與',
      '服務條款',
      '。',
    ],
  },
  en: {
    email: 'Email',
    emailPlaceholder: 'Email',
    emailError: 'Enter a valid email, like you@example.com.',
    password: 'Password',
    passwordError: 'Enter your password.',
    showPassword: 'Show password',
    hidePassword: 'Hide password',
    otp: 'One-time password',
    otpError: 'Enter the 6-digit one-time password.',
    otpTip: (n) => `New code in ${n} s`,
    pending: 'Fills in when you press Start Game',
    loginFailed: 'Login failed',
    recaptchaMissing:
      'Couldn’t load the security check. Check your connection and reopen Aetheryte',
    recaptchaFailed: 'Security check failed',
    recaptchaNotice: [
      'Protected by reCAPTCHA; Google ',
      'Privacy Policy',
      ' and ',
      'Terms of Service',
      ' apply.',
    ],
  },
  ja: {
    email: 'メールアドレス',
    emailPlaceholder: 'メールアドレス',
    emailError:
      '正しいメールアドレスを入力してください（例：you@example.com）。',
    password: 'パスワード',
    passwordError: 'パスワードを入力してください。',
    showPassword: 'パスワードを表示',
    hidePassword: 'パスワードを隠す',
    otp: 'ワンタイムパスワード',
    otpError: '6桁のワンタイムパスワードを入力してください。',
    otpTip: (n) => `${n}秒後に新しいコード`,
    pending: '「ゲームを起動」を押すと入力',
    loginFailed: 'ログインに失敗しました',
    recaptchaMissing:
      'セキュリティ確認を読み込めません。ネットワーク接続を確認して、Aetheryteを開き直してください',
    recaptchaFailed: 'セキュリティ確認に失敗しました',
    recaptchaNotice: [
      'reCAPTCHAで保護されています。Googleの',
      'プライバシーポリシー',
      'と',
      '利用規約',
      'が適用されます。',
    ],
  },
};
