//! The token a bridge has to present before the endpoint says anything.
//!
//! The endpoint listens on the loopback interface, so nothing off the machine
//! can reach it, but anything on the machine can: another user's process, a
//! browser page making requests to localhost, a program that scans ports. The
//! token is what separates "a process that could read this user's config
//! folder" from "a process that can open a socket", and only the first is
//! allowed to drive the application.

/// How many random bytes a token holds: 256 bits, far past guessing.
pub const TOKEN_BYTES: usize = 32;

/// A fresh token, as lower case hex.
///
/// Fails only when the operating system cannot supply randomness, which is a
/// machine that should not be handing out secrets at all.
pub fn fresh_token() -> std::io::Result<String> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether two tokens are the same, taking the same time whatever they hold.
///
/// An ordinary comparison stops at the first byte that differs, and how long
/// it took says how many leading bytes were right. Over a local socket that
/// timing is measurable, so the comparison looks at every byte every time.
/// A length mismatch is answered at once: the length is not a secret, every
/// token this writes has the same one.
pub fn same(offered: &str, expected: &str) -> bool {
    let (offered, expected) = (offered.as_bytes(), expected.as_bytes());
    if offered.len() != expected.len() {
        return false;
    }
    offered
        .iter()
        .zip(expected)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_long_random_hex() {
        let one = fresh_token().expect("randomness");
        let two = fresh_token().expect("randomness");
        assert_eq!(one.len(), TOKEN_BYTES * 2);
        assert!(one.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(one, two, "two tokens drawn in a row must differ");
    }

    #[test]
    fn only_the_exact_token_matches() {
        let token = fresh_token().expect("randomness");
        assert!(same(&token, &token));
        let mut wrong = token.clone().into_bytes();
        wrong[10] = if wrong[10] == b'a' { b'b' } else { b'a' };
        assert!(!same(&String::from_utf8(wrong).expect("hex"), &token));
        assert!(!same("", &token));
        assert!(!same(&token[..10], &token));
    }
}
