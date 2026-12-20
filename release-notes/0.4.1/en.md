# 0.4.1

- An account can let Aetheryte generate its one-time password: paste the authenticator key (an otpauth:// link or Base32), and the code fills in when you pick the account, changing every 30 seconds. It is off by default, and turning it on explains the risk first
- The key stays in the system keychain (Credential Manager on Windows), like the password, and Aetheryte's settings never hold it
- While you enter the key, Aetheryte shows the current code so you can compare it with the authenticator on your phone
