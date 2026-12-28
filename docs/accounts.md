# Accounts

Aetheryte can remember several game accounts. You pick one in the login area and its email
fills in. Each account can also save its password and, if you choose, the key that generates its
one-time password. Open the settings and go to 帳號 (accounts) to add or change one.

If you pick an account when Aetheryte offers to install the game, the login form shows that
account when the installation finishes.

## What is stored where

| What | Where |
|---|---|
| Account name and email, and whether a password or key is saved | Aetheryte's own settings |
| Password | The system keychain |
| One-time password key | The system keychain |

The keychain is the Keychain on macOS, Credential Manager on Windows, and a Secret Service
keyring such as GNOME Keyring or KWallet on Linux. Entries are filed under the service name
`Aetheryte`. Aetheryte's settings never hold a password or a one-time password key. With the
[confirmation setting](#confirming-it-is-you-before-the-login-fills-in) on, the keychain holds
both only in encrypted form.

On Linux, saving needs a running keyring. Without one the launcher says it cannot find the
keyring and saves nothing; you can still type your password each time.

## Adding and changing an account

- After a successful login with an email the launcher has not seen, it adds an account that
  holds only that email and picks it. The password and key are not saved.
- 新增帳號 (add account) takes a name, an email and an optional password. A password you fill in
  is saved. An empty field saves none.
- An existing account has three separate edits: name and email, password, and one-time password
  key. Changing one leaves the others alone. The password and key edits can also remove what was
  saved and keep the account.
- Changing a saved password only changes the copy on this computer, not the password of the game
  account.
- Removing an account removes its password and key from the keychain too. If you remove the
  selected account, the login form keeps the email and clears the password and one-time password.
  You can type them yourself once the launcher is ready. Removing another account leaves the
  form unchanged.

## Letting Aetheryte generate the one-time password

This is off by default. To turn it on, paste the key from your authenticator setup, either an
`otpauth://` link or the Base32 text. While you enter it, Aetheryte shows the current code so
you can compare it with the one on your phone. After that, the code fills in when you pick the
account and changes every 30 seconds.

Think before you turn it on. The one-time password is the second step of the login, and it
normally lives on your phone. With the key saved, the password and the second step sit on the
same computer, so anyone who can use your account on that computer can log in to your game
account. Turn it on only on a computer that only you use and that asks for a password to log
in. Keep the authenticator on your phone: you need it on a new computer or after a reinstall.

Aetheryte supports the kind of code the Taiwan authenticator issues: six digits, a new one every
30 seconds. A key it cannot read is refused when you save it.

## Confirming it is you before the login fills in

On macOS and Windows a setting in 帳號 asks you to confirm with Touch ID (or your Mac password)
or with Windows Hello when you press 啟動遊戲. It is off by default and applies to accounts that
save both a password and a one-time password key. Their login fields stay locked until you
confirm, then fill in and log in.

While the setting is on, the password and the one-time password key of those accounts are
encrypted, and decrypting them takes your confirmation. On macOS the encryption key belongs to the
Mac's Secure Enclave; on Windows it is protected by a Windows Hello key. Aetheryte's settings keep
a copy of the encryption key that is useless without them. An account that saves only one of the
two fills in without asking, so it is not encrypted this way.

- If the setting was already on before version 0.4.6, an account is encrypted the first time you
  confirm at 啟動遊戲.
- Turning the setting off, or removing only the password or only the key, asks you to confirm
  first, because what stays is stored without this encryption again.
- Turn the setting off before you go back to a version older than 0.4.6. Older versions cannot read
  the encrypted password.

If the system cannot confirm you at that moment, nothing is filled in and the fields unlock so
you can type the login yourself. The same happens when the encrypted password can no longer be
decrypted, for example after you reset Windows Hello or copy the settings to another computer. To
fill in automatically again, turn the setting off in 帳號, agree to remove what cannot be read, and
save the password and key again.

Linux has no such setting, because it has no Touch ID or Windows Hello.

## What leaves your computer

Your email, password and one-time password go to the game's login server over HTTPS, and nowhere
else. The launcher does not follow redirects on that request, so a login can never be passed on
to another host. The login form also loads Google's reCAPTCHA, which the game's login requires.
