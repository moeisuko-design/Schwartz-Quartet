//! Lightweight local secret encryption using Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`).
//! Keys are bound to the current Windows user profile without requiring external keyring crates.

const DPAPI_PREFIX: &str = "dpapi:";

pub fn protect_secret(plaintext: &str) -> Result<String, String> {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }

    #[cfg(target_os = "windows")]
    {
        let encrypted = win_protect_bytes(trimmed.as_bytes())?;
        Ok(format!("{DPAPI_PREFIX}{}", encode_hex(&encrypted)))
    }

    #[cfg(not(target_os = "windows"))]
    {
        Ok(trimmed.to_string())
    }
}

pub fn unprotect_secret(stored: &str) -> Result<String, String> {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }

    let Some(hex_body) = trimmed.strip_prefix(DPAPI_PREFIX) else {
        // Backwards-compatible fallback for legacy plaintext entries stored prior to DPAPI
        return Ok(trimmed.to_string());
    };

    #[cfg(target_os = "windows")]
    {
        let cipher = decode_hex(hex_body)?;
        let plain = win_unprotect_bytes(&cipher)?;
        String::from_utf8(plain).map_err(|e| format!("decrypted secret is not valid UTF-8: {e}"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hex_body;
        Err("DPAPI secrets can only be decrypted on Windows".to_string())
    }
}

#[cfg(target_os = "windows")]
fn win_protect_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| "secret too large for DPAPI".to_string())?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();

    // SAFETY: `input` points to valid `data` slice for the duration of the call; `output.pbData`
    // is allocated by Windows and freed immediately with `LocalFree` after copying out.
    unsafe {
        CryptProtectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("Windows DPAPI CryptProtectData failed: {e}"))?;

        let result = if output.pbData.is_null() || output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        if !output.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        }
        Ok(result)
    }
}

#[cfg(target_os = "windows")]
fn win_unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(cipher.len())
            .map_err(|_| "cipher blob too large for DPAPI".to_string())?,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();

    // SAFETY: `input` points to valid `cipher` slice for the duration of the call; `output.pbData`
    // is allocated by Windows and freed immediately with `LocalFree` after copying out.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| format!("Windows DPAPI CryptUnprotectData failed: {e}"))?;

        let result = if output.pbData.is_null() || output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        if !output.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        }
        Ok(result)
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(target_os = "windows")]
fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) {
        return Err("invalid DPAPI hex length".to_string());
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

#[cfg(target_os = "windows")]
fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("invalid hex character in DPAPI blob".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_encrypts_and_decrypts_without_plaintext_leak() {
        let secret = "sk-schwartz-quartet-dpapi-test-123456";
        let protected = protect_secret(secret).expect("protect secret");
        #[cfg(target_os = "windows")]
        {
            assert!(protected.starts_with("dpapi:"));
            assert!(!protected.contains(secret));
        }
        let restored = unprotect_secret(&protected).expect("unprotect secret");
        assert_eq!(restored, secret);

        // Legacy plaintext fallback still reads cleanly
        assert_eq!(unprotect_secret("sk-legacy").unwrap(), "sk-legacy");
        assert_eq!(protect_secret("   ").unwrap(), "");
    }
}
