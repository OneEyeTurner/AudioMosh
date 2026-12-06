//! yt-dlp's OpenPGP signature on `SHA2-256SUMS`, checked against the key compiled into the app.
//!
//! yt-dlp signs that file with one RSA key (`gpg --detach-sign`). This reads just what that
//! check needs: v4 RSA public keys from an armored key block, and one v4 detached signature over
//! binary data with SHA-256, SHA-384 or SHA-512. `ring`, which TLS already links, does the RSA
//! verification. The OpenPGP crates (rpgp, Sequoia) bring dozens of crates for formats and
//! algorithms this never meets. Anything outside that subset is refused, so a parsing gap can
//! only fail an install, never pass a file.

use ring::signature::{self, RsaParameters, RsaPublicKeyComponents};
use thiserror::Error;

/// The public key yt-dlp signs releases with: `public.key` in the yt-dlp repository, fingerprint
/// AC0C BBE6 848D 6A87 3464 AF4E 57CF 6593 3B5A 7581.
pub(crate) const YTDLP_KEY: &str = include_str!("ytdlp-signing.key");

/// A signature file is a few hundred bytes. Anything far larger is not one.
pub(crate) const MAX_SIG: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum PgpError {
    #[error("malformed OpenPGP data: {0}")]
    Malformed(&'static str),
    #[error("unsupported OpenPGP data: {0}")]
    Unsupported(&'static str),
    #[error("no RSA key")]
    NoKey,
    #[error("the signature does not match")]
    Bad,
}

use PgpError::{Malformed, Unsupported};

/// An RSA public key: modulus and exponent, big-endian without leading zeros.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    n: Vec<u8>,
    e: Vec<u8>,
}

impl Key {
    #[cfg(test)]
    fn bits(&self) -> usize {
        self.n.len() * 8 - self.n[0].leading_zeros() as usize
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], PgpError> {
        if n > self.0.len() {
            return Err(Malformed("truncated"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, PgpError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<usize, PgpError> {
        let b = self.take(2)?;
        Ok(usize::from(u16::from_be_bytes([b[0], b[1]])))
    }

    fn u32(&mut self) -> Result<usize, PgpError> {
        let b = self.take(4)?;
        usize::try_from(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
            .map_err(|_| Malformed("length"))
    }

    /// A multiprecision integer: a bit count, then that many bits, most significant first.
    fn mpi(&mut self) -> Result<&'a [u8], PgpError> {
        let bits = self.u16()?;
        let bytes = self.take(bits.div_ceil(8))?;
        let top = bytes.first().map_or(0, |b| 8 - b.leading_zeros() as usize);
        if bits == 0 || top != bits - (bytes.len() - 1) * 8 {
            return Err(Malformed("integer length"));
        }
        Ok(bytes)
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Splits binary OpenPGP data into `(tag, body)` packets, in either header format. Partial and
/// indeterminate lengths belong to streamed data, never to keys or signatures.
fn packets(data: &[u8]) -> Result<Vec<(u8, &[u8])>, PgpError> {
    let mut r = Reader(data);
    let mut out = Vec::new();
    while !r.is_empty() {
        let b = r.u8()?;
        if b & 0x80 == 0 {
            return Err(Malformed("packet header"));
        }
        let (tag, len) = if b & 0x40 != 0 {
            let len = match r.u8()? {
                o @ 0..=191 => usize::from(o),
                o @ 192..=223 => ((usize::from(o) - 192) << 8) + usize::from(r.u8()?) + 192,
                255 => r.u32()?,
                _ => return Err(Unsupported("partial packet length")),
            };
            (b & 0x3f, len)
        } else {
            let len = match b & 0x03 {
                0 => usize::from(r.u8()?),
                1 => r.u16()?,
                2 => r.u32()?,
                _ => return Err(Unsupported("indeterminate packet length")),
            };
            ((b >> 2) & 0x0f, len)
        };
        out.push((tag, r.take(len)?));
    }
    Ok(out)
}

/// OpenPGP's CRC-24 of armored data.
fn crc24(data: &[u8]) -> u32 {
    let mut crc: u32 = 0x00B7_04CE;
    for &b in data {
        crc ^= u32::from(b) << 16;
        for _ in 0..8 {
            crc <<= 1;
            if crc & 0x0100_0000 != 0 {
                crc ^= 0x0186_4CFB;
            }
        }
    }
    crc & 0x00FF_FFFF
}

/// The binary data of the first `-----BEGIN PGP <kind>-----` block in `text`.
fn dearmor(text: &str, kind: &str) -> Result<Vec<u8>, PgpError> {
    let begin = format!("-----BEGIN PGP {kind}-----");
    let mut lines = text.lines().map(str::trim);
    if !lines.any(|l| l == begin) {
        return Err(Malformed("no armor"));
    }
    let (mut body, mut crc, mut headers, mut ended) = (String::new(), None, true, false);
    for line in lines {
        if line.starts_with("-----END PGP ") {
            ended = true;
            break;
        }
        if headers {
            // Armor headers such as `Comment: ...` run to the first blank line.
            if line.is_empty() {
                headers = false;
            }
            if line.is_empty() || line.contains(": ") {
                continue;
            }
            headers = false;
        }
        match line.strip_prefix('=') {
            Some(c) if line.len() == 5 => crc = Some(c.to_owned()),
            _ => body.push_str(line),
        }
    }
    if !ended {
        return Err(Malformed("unterminated armor"));
    }
    let data = data_encoding::BASE64
        .decode(body.as_bytes())
        .map_err(|_| Malformed("armor"))?;
    if let Some(c) = crc {
        let c = data_encoding::BASE64
            .decode(c.as_bytes())
            .map_err(|_| Malformed("armor checksum"))?;
        if c.len() != 3 || u32::from_be_bytes([0, c[0], c[1], c[2]]) != crc24(&data) {
            return Err(Malformed("armor checksum"));
        }
    }
    Ok(data)
}

/// The RSA primary keys of an armored key block. User IDs, their self-signatures and any subkeys
/// are skipped: the block is compiled into the app, so it is trusted as it stands.
pub(crate) fn parse_keys(armored: &str) -> Result<Vec<Key>, PgpError> {
    let data = dearmor(armored, "PUBLIC KEY BLOCK")?;
    let mut keys = Vec::new();
    for (tag, body) in packets(&data)? {
        if tag != 6 {
            continue;
        }
        let mut r = Reader(body);
        if r.u8()? != 4 {
            return Err(Unsupported("key version"));
        }
        r.take(4)?; // creation time
        // 1: RSA, 3: RSA sign-only.
        if !matches!(r.u8()?, 1 | 3) {
            continue;
        }
        let n = r.mpi()?.to_vec();
        let e = r.mpi()?.to_vec();
        if !r.is_empty() {
            return Err(Malformed("key packet"));
        }
        keys.push(Key { n, e });
    }
    if keys.is_empty() {
        return Err(PgpError::NoKey);
    }
    Ok(keys)
}

/// Refuses a signature that marks as critical anything but its creation time and issuer: a
/// critical subpacket this code does not understand could limit what the signature means.
fn check_subpackets(area: &[u8]) -> Result<(), PgpError> {
    let mut r = Reader(area);
    while !r.is_empty() {
        let len = match r.u8()? {
            o @ 0..=191 => usize::from(o),
            o @ 192..=254 => ((usize::from(o) - 192) << 8) + usize::from(r.u8()?) + 192,
            255 => r.u32()?,
        };
        let body = r.take(len)?;
        let (&kind, _) = body.split_first().ok_or(Malformed("subpacket"))?;
        // 2: creation time, 16: issuer key id, 33: issuer fingerprint.
        if kind & 0x80 != 0 && !matches!(kind & 0x7f, 2 | 16 | 33) {
            return Err(Unsupported("critical subpacket"));
        }
    }
    Ok(())
}

/// Checks that `sig`, binary or armored, is a valid signature by one of `keys` over `data`.
pub(crate) fn verify(keys: &[Key], data: &[u8], sig: &[u8]) -> Result<(), PgpError> {
    let binary;
    let sig = if sig.starts_with(b"-----BEGIN PGP SIGNATURE-----") {
        let text = std::str::from_utf8(sig).map_err(|_| Malformed("armor"))?;
        binary = dearmor(text, "SIGNATURE")?;
        &binary[..]
    } else {
        sig
    };
    let packets = packets(sig)?;
    let [(2, body)] = packets[..] else {
        return Err(Malformed("not one signature packet"));
    };
    let mut r = Reader(body);
    if r.u8()? != 4 {
        return Err(Unsupported("signature version"));
    }
    if r.u8()? != 0x00 {
        return Err(Unsupported("signature type")); // 0x00: a binary document
    }
    if !matches!(r.u8()?, 1 | 3) {
        return Err(Unsupported("signature algorithm"));
    }
    let params: &RsaParameters = match r.u8()? {
        8 => &signature::RSA_PKCS1_2048_8192_SHA256,
        9 => &signature::RSA_PKCS1_2048_8192_SHA384,
        10 => &signature::RSA_PKCS1_2048_8192_SHA512,
        _ => return Err(Unsupported("hash algorithm")),
    };
    let hashed_len = r.u16()?;
    check_subpackets(r.take(hashed_len)?)?;
    let unhashed_len = r.u16()?;
    r.take(unhashed_len)?;
    r.take(2)?; // the digest's first two bytes, a hint only
    let s = r.mpi()?;
    if !r.is_empty() {
        return Err(Malformed("signature packet"));
    }
    // What was signed: the data, the signature's version through its hashed subpackets, then a
    // trailer of 0x04 0xFF and that part's length.
    let signed_part = &body[..6 + hashed_len];
    let mut message = Vec::with_capacity(data.len() + signed_part.len() + 6);
    message.extend_from_slice(data);
    message.extend_from_slice(signed_part);
    message.extend_from_slice(&[0x04, 0xff]);
    message.extend_from_slice(&(signed_part.len() as u32).to_be_bytes());
    if keys.is_empty() {
        return Err(PgpError::NoKey);
    }
    let ok = keys.iter().any(|k| {
        // An integer drops leading zeros, and ring wants the signature as long as the modulus.
        let Some(pad) = k.n.len().checked_sub(s.len()) else {
            return false;
        };
        let mut padded = vec![0u8; pad];
        padded.extend_from_slice(s);
        RsaPublicKeyComponents { n: &k.n, e: &k.e }
            .verify(params, &message, &padded)
            .is_ok()
    });
    if ok { Ok(()) } else { Err(PgpError::Bad) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &[u8] = include_bytes!("testdata/ytdlp-2026.12.06.SHA2-256SUMS");
    const SUMS_SIG: &[u8] = include_bytes!("testdata/ytdlp-2026.12.06.SHA2-256SUMS.sig");
    const TEST_KEY: &str = include_str!("testdata/test.key");
    const TEST_SUMS: &[u8] = include_bytes!("testdata/SHA2-256SUMS");
    const TEST_SIG: &[u8] = include_bytes!("testdata/SHA2-256SUMS.sig");

    fn ytdlp() -> Vec<Key> {
        parse_keys(YTDLP_KEY).unwrap()
    }

    #[test]
    fn the_ytdlp_key_is_one_rsa_4096_key() {
        let keys = ytdlp();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].bits(), 4096);
        assert_eq!(keys[0].e, [1, 0, 1]);
        assert_eq!(parse_keys(TEST_KEY).unwrap()[0].bits(), 2048);
    }

    #[test]
    fn a_real_ytdlp_release_signature_verifies() {
        // SHA2-256SUMS and its .sig from yt-dlp 2026.12.06, which `gpg --verify` accepts.
        assert_eq!(verify(&ytdlp(), SUMS, SUMS_SIG), Ok(()));
    }

    #[test]
    fn a_changed_byte_or_another_key_fails() {
        let keys = ytdlp();
        for at in [0, SUMS.len() / 2, SUMS.len() - 1] {
            let mut tampered = SUMS.to_vec();
            tampered[at] ^= 0x01;
            assert_eq!(
                verify(&keys, &tampered, SUMS_SIG),
                Err(PgpError::Bad),
                "{at}"
            );
        }
        assert_eq!(
            verify(&keys, &SUMS[..SUMS.len() - 1], SUMS_SIG),
            Err(PgpError::Bad)
        );
        let mut sig = SUMS_SIG.to_vec();
        let last = sig.len() - 1;
        sig[last] ^= 0x01;
        assert_eq!(verify(&keys, SUMS, &sig), Err(PgpError::Bad));
        // GnuPG made the test signature with the test key, which yt-dlp's key does not match.
        let test = parse_keys(TEST_KEY).unwrap();
        assert_eq!(verify(&test, TEST_SUMS, TEST_SIG), Ok(()));
        assert_eq!(verify(&keys, TEST_SUMS, TEST_SIG), Err(PgpError::Bad));
        assert_eq!(verify(&test, SUMS, SUMS_SIG), Err(PgpError::Bad));
        assert_eq!(verify(&[], SUMS, SUMS_SIG), Err(PgpError::NoKey));
    }

    #[test]
    fn an_armored_signature_verifies_and_a_bad_checksum_is_refused() {
        let b64 = data_encoding::BASE64.encode(SUMS_SIG);
        let crc = crc24(SUMS_SIG).to_be_bytes();
        let crc = data_encoding::BASE64.encode(&crc[1..]);
        let lines: Vec<&str> = b64
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        let armored = format!(
            "-----BEGIN PGP SIGNATURE-----\r\nComment: test\r\n\r\n{}\r\n={crc}\r\n-----END PGP SIGNATURE-----\r\n",
            lines.join("\r\n")
        );
        assert_eq!(verify(&ytdlp(), SUMS, armored.as_bytes()), Ok(()));
        let wrong = armored.replace(&format!("={crc}"), "=AAAA");
        assert_eq!(
            verify(&ytdlp(), SUMS, wrong.as_bytes()),
            Err(Malformed("armor checksum"))
        );
        let open = armored.replace("-----END PGP SIGNATURE-----", "");
        assert!(verify(&ytdlp(), SUMS, open.as_bytes()).is_err());
    }

    #[test]
    fn cut_or_garbled_signatures_fail_without_panicking() {
        let keys = ytdlp();
        for n in 0..SUMS_SIG.len() {
            assert!(verify(&keys, SUMS, &SUMS_SIG[..n]).is_err(), "{n}");
        }
        let mut extra = SUMS_SIG.to_vec();
        extra.push(0);
        assert!(verify(&keys, SUMS, &extra).is_err(), "trailing byte");
        let twice = [SUMS_SIG, SUMS_SIG].concat();
        assert_eq!(
            verify(&keys, SUMS, &twice),
            Err(Malformed("not one signature packet"))
        );
        for b in 0..=255u8 {
            let _ = verify(&keys, SUMS, &[b, 0xff, 0xff, 0xff, 0xff, 0xff]);
            let _ = parse_keys(&format!(
                "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\n{}\n-----END PGP PUBLIC KEY BLOCK-----",
                data_encoding::BASE64.encode(&[b, 1, 4, 0, 0, 0, 0, 1, 0])
            ));
        }
        assert!(parse_keys("not a key").is_err());
    }

    /// The real signature with one header field changed. The packet starts with an old-format
    /// header of three bytes, then version, type, key algorithm and hash algorithm.
    fn with(at: usize, value: u8) -> Vec<u8> {
        assert_eq!(SUMS_SIG[0], 0x89, "old format, two-byte length");
        let mut sig = SUMS_SIG.to_vec();
        sig[3 + at] = value;
        sig
    }

    #[test]
    fn only_v4_rsa_signatures_of_binary_data_with_sha2_pass() {
        let keys = ytdlp();
        let err = |sig: Vec<u8>| verify(&keys, SUMS, &sig).unwrap_err();
        assert_eq!(err(with(0, 3)), Unsupported("signature version"));
        assert_eq!(err(with(0, 5)), Unsupported("signature version"));
        assert_eq!(err(with(1, 0x01)), Unsupported("signature type"));
        assert_eq!(err(with(2, 17)), Unsupported("signature algorithm"));
        assert_eq!(err(with(3, 2)), Unsupported("hash algorithm"), "SHA-1");
        assert_eq!(
            err(with(3, 8)),
            PgpError::Bad,
            "SHA-256 is read, but not what was signed"
        );
        // The first hashed subpacket is the issuer fingerprint (33). Marked critical it passes
        // the subpacket check; any other critical type does not.
        let sub = 3 + 6 + 1;
        assert_eq!(SUMS_SIG[sub], 33);
        let mut critical = SUMS_SIG.to_vec();
        critical[sub] = 33 | 0x80;
        assert_eq!(verify(&keys, SUMS, &critical), Err(PgpError::Bad));
        critical[sub] = 20 | 0x80;
        assert_eq!(
            verify(&keys, SUMS, &critical),
            Err(Unsupported("critical subpacket"))
        );
    }

    #[test]
    fn crc24_matches_the_rfc() {
        assert_eq!(crc24(b""), 0xB704CE);
        // The armor checksum GnuPG wrote for the test key.
        let line = TEST_KEY.lines().find(|l| l.starts_with('=')).unwrap();
        assert!(dearmor(TEST_KEY, "PUBLIC KEY BLOCK").is_ok(), "{line}");
    }
}
