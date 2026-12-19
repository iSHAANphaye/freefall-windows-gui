//! Secret redaction (pure, zero extra crates) and Windows Credential Manager
//! storage (`Freefall/*`).

use std::collections::BTreeSet;

/// Scrubs explicit secrets (>= 8 chars, longest first), `scheme://user:pass@`
/// proxy credentials, `Bearer`/`Basic` auth tokens, and common API key / JWT
/// prefixes from logs and UI strings.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    let mut uniq: Vec<&str> = secrets
        .iter()
        .map(String::as_str)
        .filter(|s| s.len() >= 8)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    uniq.sort_by_key(|a| std::cmp::Reverse(a.len()));
    for s in uniq {
        out = out.replace(s, "[redacted]");
    }
    out = scrub_url_credentials(&out);
    out = scrub_auth_headers(&out);
    scrub_token_prefixes(&out)
}

fn scrub_url_credentials(text: &str) -> String {
    if !text.contains("://") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let Some(ws) = rest.find(char::is_whitespace) else {
            push_scrubbed_token(rest, &mut out);
            break;
        };
        push_scrubbed_token(&rest[..ws], &mut out);
        let ws_end = rest[ws..]
            .find(|c: char| !c.is_whitespace())
            .map_or(rest.len(), |i| ws + i);
        out.push_str(&rest[ws..ws_end]);
        rest = &rest[ws_end..];
    }
    out
}

fn push_scrubbed_token(tok: &str, out: &mut String) {
    if let Some(scheme) = tok.find("://") {
        let after = scheme + 3;
        if let Some(at) = tok[after..].rfind('@') {
            let at_abs = after + at;
            out.push_str(&tok[..after]);
            out.push_str("[redacted]");
            out.push_str(&tok[at_abs..]);
            return;
        }
    }
    out.push_str(tok);
}

fn scrub_auth_headers(text: &str) -> String {
    let mut out = text.to_string();
    for scheme in ["Bearer ", "bearer ", "BEARER ", "Basic ", "basic ", "BASIC "] {
        let mut rebuilt = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(pos) = rest.find(scheme) {
            rebuilt.push_str(&rest[..pos + scheme.len()]);
            let after = &rest[pos + scheme.len()..];
            let tok_len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '=' | '-')))
                .unwrap_or(after.len());
            if tok_len >= 6 {
                rebuilt.push_str("[redacted]");
            } else {
                rebuilt.push_str(&after[..tok_len]);
            }
            rest = &after[tok_len..];
        }
        rebuilt.push_str(rest);
        out = rebuilt;
    }
    out
}

fn scrub_token_prefixes(text: &str) -> String {
    const PREFIXES: [(&str, usize); 6] = [
        ("sk-", 11),
        ("gsk_", 20),
        ("xai-", 20),
        ("xox", 12),
        ("vck_", 20),
        ("AIza", 34),
    ];
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let tail = &text[i..];
        let boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let mut matched = false;
        if boundary {
            for (prefix, min_len) in PREFIXES {
                if tail.starts_with(prefix) {
                    let len = tail
                        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                        .unwrap_or(tail.len());
                    if len >= min_len {
                        out.push_str("[redacted]");
                        i += len;
                        matched = true;
                        break;
                    }
                }
            }
            if !matched && tail.starts_with("eyJ") {
                let len = tail
                    .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
                    .unwrap_or(tail.len());
                if tail[..len].matches('.').count() >= 2 && len >= 20 {
                    out.push_str("[redacted]");
                    i += len;
                    matched = true;
                }
            }
        }
        if !matched {
            let ch = tail.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[cfg(windows)]
fn target_name(account: &str) -> Vec<u16> {
    format!("Freefall/{account}\0").encode_utf16().collect()
}

#[cfg(windows)]
pub fn save_secret(account: &str, value: &str) -> Result<(), String> {
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
    };
    use windows::core::PWSTR;

    if account.trim().is_empty() {
        return Err("empty secret account".into());
    }
    let mut name = target_name(account.trim());
    let mut blob = value.as_bytes().to_vec();
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: if blob.is_empty() {
            std::ptr::null_mut()
        } else {
            blob.as_mut_ptr()
        },
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: `cred` points to live `name` and `blob` buffers for the duration of CredWriteW.
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| format!("CredWriteW: {e}"))
}

#[cfg(windows)]
pub fn read_secret(account: &str) -> Result<Option<String>, String> {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW};
    use windows::core::PCWSTR;

    if account.trim().is_empty() {
        return Ok(None);
    }
    let name = target_name(account.trim());
    let mut ptr: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `name` is null-terminated UTF-16; `ptr` is freed via CredFree on success.
    let res = unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut ptr) };
    if let Err(e) = res {
        if e.code() == ERROR_NOT_FOUND.to_hresult() {
            return Ok(None);
        }
        return Err(format!("CredReadW: {e}"));
    }
    if ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: `ptr` is non-null from CredReadW and freed right after reading bytes.
    let val = unsafe {
        let cred = &*ptr;
        let bytes = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
        };
        let s = String::from_utf8_lossy(bytes).into_owned();
        CredFree(ptr.cast());
        s
    };
    Ok(Some(val))
}

#[cfg(windows)]
pub fn delete_secret(account: &str) -> Result<(), String> {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
    use windows::core::PCWSTR;

    if account.trim().is_empty() {
        return Ok(());
    }
    let name = target_name(account.trim());
    // SAFETY: `name` is null-terminated UTF-16.
    match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
        Err(e) => Err(format!("CredDeleteW: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_literal_keys_url_passwords_bearer_and_common_prefixes() {
        let secrets = vec!["my-secret-token-value".to_string(), "short".to_string()];
        let input = "err: Bearer abcdef123456 at https://user:superpass@proxy.local:8080/v1 key=sk-proj-1234567890abcd and AIzaSyD-123456789012345678901234567890 and my-secret-token-value";
        let out = redact(input, &secrets);
        assert!(!out.contains("abcdef123456"), "{out}");
        assert!(!out.contains("superpass"), "{out}");
        assert!(!out.contains("sk-proj-1234567890abcd"), "{out}");
        assert!(!out.contains("AIzaSyD-123456789012345678901234567890"), "{out}");
        assert!(!out.contains("my-secret-token-value"), "{out}");
        assert!(out.contains("proxy.local:8080"), "{out}");
    }
}
