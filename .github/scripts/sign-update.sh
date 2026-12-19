#!/bin/sh
# Signs the update manifest for core/src/update.rs, or only checks the public key list.
#   sign-update.sh check          checks AUTO_UPDATE_SIGNING_PUBLIC_KEYS
#   sign-update.sh sign <file>    writes <file>.sig, one "<algorithm> <hex>" line per key in
#                                 AUTO_UPDATE_SIGNING_SECRET_KEY (concatenated PEM blocks)
# Needs OpenSSL 3.5 or later for SLH-DSA.
set -eu

fail() {
  echo "::error::$1" >&2
  exit 1
}

# One "<algorithm>:<hex>" entry per line; anything else fails, as the launcher would reject it.
public_keys() {
  test -n "${AUTO_UPDATE_SIGNING_PUBLIC_KEYS:-}" || fail "AUTO_UPDATE_SIGNING_PUBLIC_KEYS is not set"
  printf '%s\n' "$AUTO_UPDATE_SIGNING_PUBLIC_KEYS" | tr ', \r\t' '\n\n\n\n' | sed '/^$/d' | while read -r entry; do
    printf '%s\n' "$entry" | grep -Eqx '(ed25519|slh-dsa-sha2-128s):[0-9a-f]{64}' \
      || fail "unrecognized entry in AUTO_UPDATE_SIGNING_PUBLIC_KEYS: $entry"
    printf '%s\n' "$entry"
  done
}

hex() {
  od -An -v -tx1 | tr -d ' \n'
}

case "${1:-}" in
check)
  public_keys >/dev/null
  ;;
sign)
  manifest=${2:?sign needs the manifest path}
  keys=$(public_keys)
  test -n "${AUTO_UPDATE_SIGNING_SECRET_KEY:-}" || fail "AUTO_UPDATE_SIGNING_SECRET_KEY is not set"
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  printf '%s\n' "$AUTO_UPDATE_SIGNING_SECRET_KEY" \
    | awk -v dir="$work" '/-----BEGIN/ { n++ } n { print > (dir "/key" n ".pem") }'
  : > "$work/update.sig"
  for key in "$work"/key*.pem; do
    test -f "$key" || fail "AUTO_UPDATE_SIGNING_SECRET_KEY holds no PEM key"
    algorithm=$(openssl pkey -in "$key" -noout -text | head -n 1 | sed 's/ Private-Key:.*//' | tr 'A-Z' 'a-z')
    public=$(openssl pkey -in "$key" -pubout -outform DER | tail -c 32 | hex)
    # A key the launchers do not trust would make every later update fail to verify.
    printf '%s\n' "$keys" | grep -qx "$algorithm:$public" \
      || fail "the $algorithm secret key is not in AUTO_UPDATE_SIGNING_PUBLIC_KEYS"
    openssl pkeyutl -sign -rawin -inkey "$key" -in "$manifest" -out "$work/signature"
    openssl pkeyutl -verify -rawin -inkey "$key" -in "$manifest" -sigfile "$work/signature" >/dev/null
    printf '%s %s\n' "$algorithm" "$(hex < "$work/signature")" >> "$work/update.sig"
  done
  # Launchers require a signature in every algorithm they hold a key for.
  for algorithm in $(printf '%s\n' "$keys" | cut -d: -f1 | sort -u); do
    grep -q "^$algorithm " "$work/update.sig" || fail "no $algorithm secret key to sign with"
  done
  mv "$work/update.sig" "$manifest.sig"
  ;;
*)
  echo "usage: sign-update.sh check | sign <manifest>" >&2
  exit 2
  ;;
esac
