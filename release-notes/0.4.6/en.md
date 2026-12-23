# 0.4.6

- Encrypt the saved password and one-time password key while "confirm before Start Game" is on, so that only Touch ID (or your Mac password) or Windows Hello can unlock them. Accounts that save only a password never ask, and are stored as before
- Encrypt existing accounts the first time you confirm at Start Game after updating, if the setting is already on
- Ask you to confirm before turning the setting off, or before removing only the password or only the key
- Let you type your password when the encrypted one cannot be recovered, as after resetting Windows Hello or moving to another computer. To fill in automatically again, turn the setting off under Accounts and save them again
- Turn the setting off before going back to an older version, which cannot read the encrypted password
