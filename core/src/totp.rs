//! One-time passwords for the login page: RFC 6238 with SHA-1, six digits and 30-second steps,
//! the only kind the Taiwan authenticator issues.

use ring::hmac;
use serde::Serialize;

const PERIOD_SECS: u64 = 30;
const DIGITS: u32 = 6;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TotpError {
    #[error("not a Base32 key or otpauth:// link")]
    Malformed,
    #[error("unsupported one-time password: {0}")]
    Unsupported(String),
}

/// A code and when it stops being valid, in Unix milliseconds as the login page counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Code {
    pub code: String,
    pub expires_at: u64,
}

/// Reads a pasted key, Base32 or an otpauth:// link, and returns it as unpadded upper-case
/// Base32, the form kept in the credential store.
pub fn normalize(input: &str) -> Result<String, TotpError> {
    let input = input.trim();
    let secret = if input
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("otpauth://"))
    {
        from_uri(input)?
    } else {
        input.to_owned()
    };
    let clean: String = secret
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '='))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let key = decode_base32(&clean)?;
    // Under 80 bits is no authenticator's key; it is more likely a typo or a six-digit code.
    if key.len() < 10 {
        return Err(TotpError::Malformed);
    }
    Ok(clean)
}

/// The code for `unix_ms` from a key that `normalize` accepted.
pub fn code(secret: &str, unix_ms: u64) -> Result<Code, TotpError> {
    let key = decode_base32(&normalize(secret)?)?;
    let step = unix_ms / 1000 / PERIOD_SECS;
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key),
        &step.to_be_bytes(),
    );
    let mac = tag.as_ref();
    let offset = usize::from(mac[mac.len() - 1] & 0x0f);
    let value = u32::from_be_bytes([
        mac[offset],
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]) & 0x7fff_ffff;
    Ok(Code {
        code: format!("{:06}", value % 10u32.pow(DIGITS)),
        expires_at: (step + 1) * PERIOD_SECS * 1000,
    })
}

/// The code for now, by the system clock.
pub fn code_now(secret: &str) -> Result<Code, TotpError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    code(secret, now)
}

fn from_uri(input: &str) -> Result<String, TotpError> {
    let url = url::Url::parse(input).map_err(|_| TotpError::Malformed)?;
    if !url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
    {
        return Err(TotpError::Unsupported("only TOTP links".into()));
    }
    let mut secret = None;
    for (name, value) in url.query_pairs() {
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "secret" => secret = Some(value.to_owned()),
            "algorithm" if !value.eq_ignore_ascii_case("SHA1") => {
                return Err(TotpError::Unsupported(format!("algorithm {value}")));
            }
            "digits" if value != DIGITS.to_string() => {
                return Err(TotpError::Unsupported(format!("{value} digits")));
            }
            "period" if value != PERIOD_SECS.to_string() => {
                return Err(TotpError::Unsupported(format!("{value}-second period")));
            }
            _ => {}
        }
    }
    secret.ok_or(TotpError::Malformed)
}

fn decode_base32(text: &str) -> Result<Vec<u8>, TotpError> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return Err(TotpError::Malformed),
        };
        buffer = (buffer << 5) | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    // RFC 6238 appendix B's SHA-1 key, "12345678901234567890", in Base32.
    const RFC_KEY: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn matches_the_rfc_6238_sha1_vectors() {
        // The RFC lists eight digits; six are their last six.
        for (secs, code) in [
            (59u64, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(
                super::code(RFC_KEY, secs * 1000).unwrap().code,
                code,
                "at {secs}"
            );
        }
    }

    #[test]
    fn a_code_expires_at_the_end_of_its_step() {
        let c = super::code(RFC_KEY, 59_000).unwrap();
        assert_eq!(c.expires_at, 60_000);
        let c = super::code(RFC_KEY, 60_000).unwrap();
        assert_eq!(c.expires_at, 90_000);
    }

    #[test]
    fn accepts_keys_as_authenticators_show_them() {
        for input in [
            "gezd gnbv gy3t qojq gezd gnbv gy3t qojq",
            "GEZD-GNBV-GY3T-QOJQ-GEZD-GNBV-GY3T-QOJQ",
            "  GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ====\n",
            "otpauth://totp/FFXIV:me%40example.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=FFXIV",
            "OTPAUTH://TOTP/x?SECRET=gezdgnbvgy3tqojqgezdgnbvgy3tqojq&algorithm=sha1&digits=6&period=30",
        ] {
            assert_eq!(normalize(input).unwrap(), RFC_KEY, "{input:?}");
        }
    }

    #[test]
    fn refuses_what_is_not_a_usable_key() {
        for input in [
            "",
            "123456",
            "GEZDGNBV",
            "GEZDGNBVGY3TQOJQ1EZDGNBV",
            "otpauth://hotp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&counter=1",
            "otpauth://totp/x?issuer=FFXIV",
            "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8",
            "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&algorithm=SHA256",
            "otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=60",
        ] {
            assert!(normalize(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn refuses_multibyte_utf8_across_prefix_boundary() {
        for input in [
            "123456789\u{4c327}",
            "123456789é",
            "otpauth:/中",
            "認證金鑰一二三四五",
        ] {
            assert_eq!(normalize(input), Err(TotpError::Malformed), "{input:?}");
        }
    }

    #[test]
    fn errors_do_not_contain_the_secret() {
        for input in [
            format!("{RFC_KEY}!"),
            format!("otpauth://hotp/x?secret={RFC_KEY}&counter=1"),
            format!("otpauth://totp/x?secret={RFC_KEY}&algorithm=SHA256"),
            format!("otpauth://totp/x?secret={RFC_KEY}&digits=8"),
            format!("otpauth://totp/x?secret={RFC_KEY}&period=60"),
        ] {
            let err = normalize(&input).unwrap_err();
            assert!(!err.to_string().contains(RFC_KEY), "{err}");
        }
    }

    proptest! {
        #[test]
        fn normalize_never_panics_on_arbitrary_utf8(input in any::<String>()) {
            let _ = normalize(&input);
        }

        #[test]
        fn any_key_gives_six_digits_valid_until_its_step_ends(
            key in proptest::collection::vec(any::<u8>(), 10..64),
            ms in 0u64..4_102_444_800_000,
        ) {
            let c = super::code(&encode_base32(&key), ms).unwrap();
            prop_assert_eq!(c.code.len(), 6);
            prop_assert!(c.code.bytes().all(|b| b.is_ascii_digit()));
            prop_assert!(c.expires_at > ms && c.expires_at - ms <= 30_000);
            prop_assert_eq!(c.expires_at % 30_000, 0);
        }

        #[test]
        fn base32_round_trips(key in proptest::collection::vec(any::<u8>(), 10..64)) {
            prop_assert_eq!(decode_base32(&encode_base32(&key)).unwrap(), key);
        }
    }

    fn encode_base32(bytes: &[u8]) -> String {
        const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let (mut out, mut buffer, mut bits) = (String::new(), 0u32, 0u32);
        for &b in bytes {
            buffer = (buffer << 8) | u32::from(b);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
            }
            buffer &= (1 << bits) - 1;
        }
        if bits > 0 {
            out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
        }
        out
    }
}
