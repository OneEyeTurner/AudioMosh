//! The pass: the pass service's signed word that a Discord account holds a device key.
//!
//! A peer can claim any Discord id, so a host believes only a [`VerifiedPass`]. The service
//! (`services/api`) asks Discord whose token the app holds and signs a pass for that account and
//! the app's device key. A host checks the pass offline against the service keys it pins.
//!
//! A pass is [`PASS_LEN`] bytes, every integer big-endian, with one encoding and no optional part:
//!
//! ```text
//!   0..17   b"audiomosh-pass-v1"
//!  17       version, 1
//!  18..22   id of the service key that signed, u32
//!  22..30   Discord user id, u64
//!  30..62   device public key (the PeerId)
//!  62..70   issued at, ms since the Unix epoch, u64
//!  70..78   expires at, ms since the Unix epoch, u64
//!  78..142  Ed25519 signature by the service key over bytes 0..78
//! ```
//!
//! To ask for a pass, the app signs [`request_message`] with its device key, which proves to the
//! service that it holds the key. That message is [`REQUEST_LEN`] bytes:
//!
//! ```text
//!   0..25   b"audiomosh-pass-request-v1"
//!  25..57   device public key
//!  57..65   timestamp, ms since the Unix epoch, u64
//! ```
//!
//! `services/api/test/vectors/pass.json` holds vectors that the service's signer wrote. The tests
//! here and the service's tests both read it, so the two layouts cannot drift.

use ed25519_dalek::{Signature, VerifyingKey};

use crate::ids::PeerId;

const PASS_DOMAIN: &[u8; 17] = b"audiomosh-pass-v1";
const REQUEST_DOMAIN: &[u8; 25] = b"audiomosh-pass-request-v1";
const VERSION: u8 = 1;
const SIGNED_LEN: usize = 78;
const SIGNATURE_LEN: usize = 64;

/// The exact length of an encoded pass.
pub const PASS_LEN: usize = SIGNED_LEN + SIGNATURE_LEN;
/// The exact length of the message a device signs to ask for a pass.
pub const REQUEST_LEN: usize = 65;
/// How long the service makes a pass last.
pub const PASS_LIFETIME_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// How far the checker's clock and the service's clock may disagree.
pub const CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;

/// Names one of the service's signing keys, so the service can change its key while passes
/// signed by the old one are still in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyId(pub u32);

/// A service public key the app pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceKey {
    pub id: KeyId,
    pub public: [u8; 32],
}

/// The service keys this build pins, the one list every host checks a pass against. Key 1 is the
/// public half of the secret `PASS_SIGNING_KEY` of the service at `api.audiomosh.party`, made on
/// 2026-12-27. A new key goes in beside the old one under the next id (`services/api/README.md`).
pub const SERVICE_KEYS: &[ServiceKey] = &[ServiceKey {
    id: KeyId(1),
    public: [
        0x94, 0xc1, 0x74, 0xff, 0x49, 0xb6, 0x22, 0xf3, 0x09, 0x77, 0xfd, 0xed, 0x40, 0xc3, 0x63,
        0xec, 0xea, 0x8e, 0xef, 0x77, 0x86, 0xb3, 0x4a, 0x39, 0xac, 0xd4, 0xcc, 0xdc, 0x3b, 0x18,
        0x49, 0xe0,
    ],
}];

/// A Discord user id that the pass service vouched for. Only [`Pass::verify`] makes one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiscordId(u64);

/// Leaves out the id, which is not for logs, so whatever holds a `DiscordId` can derive `Debug`.
impl std::fmt::Debug for DiscordId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DiscordId(..)")
    }
}

impl DiscordId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PassError {
    #[error("a pass is {PASS_LEN} bytes, got {0}")]
    Length(usize),
    #[error("not a pass")]
    Domain,
    #[error("unknown pass version {0}")]
    Version(u8),
    #[error("the pass expires before it starts")]
    ExpiryBeforeIssue,
    #[error("the pass lasts too long")]
    LifetimeTooLong,
    #[error("the pass was signed by a key this build does not know")]
    UnknownKey(KeyId),
    #[error("the pass's signature is wrong")]
    BadSignature,
    #[error("the pass's device key is not a key anyone can hold")]
    WeakDevice,
    #[error("the pass belongs to another device")]
    WrongDevice,
    #[error("the pass is not valid yet")]
    NotYetValid,
    #[error("the pass has expired")]
    Expired,
}

/// A well-formed pass that nobody has checked. It gives no Discord id: [`Pass::verify`] does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pass {
    key: KeyId,
    discord: u64,
    device: PeerId,
    issued_at_ms: u64,
    expires_at_ms: u64,
    signature: [u8; SIGNATURE_LEN],
}

/// Leaves out the Discord id, which is not for logs.
impl std::fmt::Debug for Pass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pass")
            .field("key", &self.key)
            .field("device", &self.device)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

/// What a checked pass says: the service saw that `discord` holds `device`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedPass {
    discord: DiscordId,
    device: PeerId,
    expires_at_ms: u64,
}

impl VerifiedPass {
    /// What a host believes of the pass a `Hello` brought. `device` is the key the connection
    /// proved, never one the peer states. A pass that fails any check counts as none: its sender
    /// is a guest who has not signed in, and is refused nothing for it.
    pub fn of(
        pass: Option<Pass>,
        keys: &[ServiceKey],
        device: &PeerId,
        now_ms: u64,
    ) -> Option<VerifiedPass> {
        pass?.verify(keys, device, now_ms).ok()
    }

    pub fn discord(&self) -> DiscordId {
        self.discord
    }

    pub fn device(&self) -> PeerId {
        self.device
    }

    /// The pass stops counting [`CLOCK_SKEW_MS`] after this.
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }
}

#[cfg(test)]
impl VerifiedPass {
    /// A pass as [`Pass::verify`] would return it, for the tests of the rules that read one.
    pub(crate) fn for_test(discord: u64, device: PeerId, expires_at_ms: u64) -> Self {
        Self {
            discord: DiscordId(discord),
            device,
            expires_at_ms,
        }
    }
}

impl Pass {
    /// Reads the fixed layout. Refuses any other length, so there are no trailing bytes.
    pub fn parse(bytes: &[u8]) -> Result<Self, PassError> {
        let bytes: &[u8; PASS_LEN] = bytes
            .try_into()
            .map_err(|_| PassError::Length(bytes.len()))?;
        if &bytes[..17] != PASS_DOMAIN {
            return Err(PassError::Domain);
        }
        if bytes[17] != VERSION {
            return Err(PassError::Version(bytes[17]));
        }
        let pass = Self {
            key: KeyId(u32::from_be_bytes(array(&bytes[18..22]))),
            discord: u64::from_be_bytes(array(&bytes[22..30])),
            device: PeerId(array(&bytes[30..62])),
            issued_at_ms: u64::from_be_bytes(array(&bytes[62..70])),
            expires_at_ms: u64::from_be_bytes(array(&bytes[70..78])),
            signature: array(&bytes[SIGNED_LEN..]),
        };
        let lifetime = pass
            .expires_at_ms
            .checked_sub(pass.issued_at_ms)
            .filter(|ms| *ms > 0)
            .ok_or(PassError::ExpiryBeforeIssue)?;
        if lifetime > PASS_LIFETIME_MS + CLOCK_SKEW_MS {
            return Err(PassError::LifetimeTooLong);
        }
        Ok(pass)
    }

    /// Builds a pass the way the service does, with `sign` making the Ed25519 signature over the
    /// signed bytes. The service is the only signer of real passes: this is for tests and for
    /// `mosh`, which sign with a key of their own and pin it.
    pub fn sign_with(
        key: KeyId,
        discord: u64,
        device: PeerId,
        issued_at_ms: u64,
        expires_at_ms: u64,
        sign: impl FnOnce(&[u8]) -> [u8; SIGNATURE_LEN],
    ) -> Result<Self, PassError> {
        let mut pass = Self {
            key,
            discord,
            device,
            issued_at_ms,
            expires_at_ms,
            signature: [0; SIGNATURE_LEN],
        };
        pass.signature = sign(&pass.signed());
        Self::parse(&pass.to_bytes())
    }

    /// The bytes [`Pass::parse`] reads back.
    pub fn to_bytes(&self) -> [u8; PASS_LEN] {
        let mut out = [0; PASS_LEN];
        out[..SIGNED_LEN].copy_from_slice(&self.signed());
        out[SIGNED_LEN..].copy_from_slice(&self.signature);
        out
    }

    /// When to ask the service for a new pass. Unchecked: it decides nothing about trust.
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    /// Checks that one of `keys` signed this pass for `device`, and that it is in date at
    /// `now_ms`. `device` is the key the peer proved it holds, the connection's own.
    ///
    /// Every key in `keys` with the pass's key id is tried, so a list that names one id twice
    /// gives the same answer in any order.
    ///
    /// A device key that is no curve point or has small order is refused: some signature
    /// verifies under such a key for anyone, so it proves nobody holds it.
    pub fn verify(
        &self,
        keys: &[ServiceKey],
        device: &PeerId,
        now_ms: u64,
    ) -> Result<VerifiedPass, PassError> {
        let mut pinned = keys.iter().filter(|key| key.id == self.key).peekable();
        if pinned.peek().is_none() {
            return Err(PassError::UnknownKey(self.key));
        }
        let signed = self.signed();
        let signature = Signature::from_bytes(&self.signature);
        let signed_by = |key: &ServiceKey| {
            VerifyingKey::from_bytes(&key.public)
                .is_ok_and(|key| key.verify_strict(&signed, &signature).is_ok())
        };
        if !pinned.any(signed_by) {
            return Err(PassError::BadSignature);
        }
        if !VerifyingKey::from_bytes(&self.device.0).is_ok_and(|key| !key.is_weak()) {
            return Err(PassError::WeakDevice);
        }
        if self.device != *device {
            return Err(PassError::WrongDevice);
        }
        if self.issued_at_ms > now_ms.saturating_add(CLOCK_SKEW_MS) {
            return Err(PassError::NotYetValid);
        }
        if now_ms >= self.expires_at_ms.saturating_add(CLOCK_SKEW_MS) {
            return Err(PassError::Expired);
        }
        Ok(VerifiedPass {
            discord: DiscordId(self.discord),
            device: self.device,
            expires_at_ms: self.expires_at_ms,
        })
    }

    fn signed(&self) -> [u8; SIGNED_LEN] {
        let mut out = [0; SIGNED_LEN];
        out[..17].copy_from_slice(PASS_DOMAIN);
        out[17] = VERSION;
        out[18..22].copy_from_slice(&self.key.0.to_be_bytes());
        out[22..30].copy_from_slice(&self.discord.to_be_bytes());
        out[30..62].copy_from_slice(&self.device.0);
        out[62..70].copy_from_slice(&self.issued_at_ms.to_be_bytes());
        out[70..78].copy_from_slice(&self.expires_at_ms.to_be_bytes());
        out
    }
}

/// How `Hello` carries a pass: an optional byte string. Bytes that are no well-formed pass read
/// as no pass, whatever their length, so a peer with a broken pass, or one in a layout a later
/// build writes, still joins as a guest with none. The frame's own limit bounds the bytes.
pub(crate) mod optional {
    use serde::de::{Deserializer, Error, Visitor};
    use serde::ser::{Serialize, Serializer};

    use super::Pass;

    struct Bytes<'a>(&'a [u8]);

    impl Serialize for Bytes<'_> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(self.0)
        }
    }

    pub fn serialize<S: Serializer>(pass: &Option<Pass>, s: S) -> Result<S::Ok, S::Error> {
        match pass {
            Some(pass) => s.serialize_some(&Bytes(&pass.to_bytes())),
            None => s.serialize_none(),
        }
    }

    struct Read;

    impl<'de> Visitor<'de> for Read {
        type Value = Option<Pass>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an optional pass")
        }

        fn visit_none<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_bytes(Read)
        }

        fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Self::Value, E> {
            Ok(Pass::parse(bytes).ok())
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Pass>, D::Error> {
        d.deserialize_option(Read)
    }
}

/// The message a device signs with its own key to ask the service for a pass.
pub fn request_message(device: &PeerId, timestamp_ms: u64) -> [u8; REQUEST_LEN] {
    let mut out = [0; REQUEST_LEN];
    out[..25].copy_from_slice(REQUEST_DOMAIN);
    out[25..57].copy_from_slice(&device.0);
    out[57..].copy_from_slice(&timestamp_ms.to_be_bytes());
    out
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    bytes.try_into().expect("a slice of the fixed layout")
}

/// A checked pass for tests elsewhere in the crate, signed and verified as a real one is.
#[cfg(test)]
pub(crate) fn test_pass(discord: u64, device: PeerId) -> VerifiedPass {
    use ed25519_dalek::{Signer, SigningKey};

    let service = SigningKey::from_bytes(&[7; 32]);
    let mut pass = Pass {
        key: KeyId(1),
        discord,
        device,
        issued_at_ms: 0,
        expires_at_ms: PASS_LIFETIME_MS,
        signature: [0; SIGNATURE_LEN],
    };
    pass.signature = service.sign(&pass.signed()).to_bytes();
    let pinned = ServiceKey {
        id: pass.key,
        public: service.verifying_key().to_bytes(),
    };
    pass.verify(&[pinned], &device, 0)
        .expect("a pass for a key someone can hold")
}

#[cfg(test)]
pub(crate) mod tests {
    use ed25519_dalek::{Signer, SigningKey, Verifier};
    use serde::Deserialize;

    use super::*;

    const NOW: u64 = 1_800_000_000_000;
    const DISCORD: u64 = 80_351_110_224_678_912;

    fn service() -> SigningKey {
        SigningKey::from_bytes(&[7; 32])
    }

    fn device() -> PeerId {
        PeerId(SigningKey::from_bytes(&[9; 32]).verifying_key().to_bytes())
    }

    fn pinned() -> [ServiceKey; 1] {
        [ServiceKey {
            id: KeyId(1),
            public: service().verifying_key().to_bytes(),
        }]
    }

    /// A pass as the service would sign it at `NOW`.
    fn fresh() -> Pass {
        Pass {
            key: KeyId(1),
            discord: DISCORD,
            device: device(),
            issued_at_ms: NOW,
            expires_at_ms: NOW + PASS_LIFETIME_MS,
            signature: [0; SIGNATURE_LEN],
        }
    }

    fn sign(mut pass: Pass, key: &SigningKey) -> [u8; PASS_LEN] {
        pass.signature = key.sign(&pass.signed()).to_bytes();
        pass.to_bytes()
    }

    fn check(bytes: &[u8], now_ms: u64) -> Result<VerifiedPass, PassError> {
        Pass::parse(bytes)?.verify(&pinned(), &device(), now_ms)
    }

    /// A checked pass for the Discord account `discord`, for tests that need a [`DiscordId`].
    pub(crate) fn verified_for(discord: u64) -> VerifiedPass {
        let pass = Pass { discord, ..fresh() };
        check(&sign(pass, &service()), NOW).unwrap()
    }

    /// A `Hello`'s pass field alone, as the wire carries it.
    #[derive(serde::Serialize, Deserialize)]
    struct Carried(#[serde(with = "optional")] Option<Pass>);

    /// What a host believes of `bytes` sent as a `Hello`'s pass by a connection that proved
    /// `from`.
    fn believed(bytes: Option<&[u8]>, from: &PeerId, now_ms: u64) -> Option<VerifiedPass> {
        let sent = postcard::to_stdvec(&bytes.map(<[u8]>::to_vec)).unwrap();
        let Carried(pass) = postcard::from_bytes(&sent).unwrap();
        VerifiedPass::of(pass, &pinned(), from, now_ms)
    }

    #[test]
    fn a_host_believes_only_a_pass_in_date_from_a_pinned_key_for_the_connections_device() {
        let good = sign(fresh(), &service());
        let other = PeerId(SigningKey::from_bytes(&[10; 32]).verifying_key().to_bytes());
        let stranger = SigningKey::from_bytes(&[8; 32]);

        assert_eq!(believed(None, &device(), NOW), None);
        let pass = believed(Some(&good), &device(), NOW).expect("a good pass");
        assert_eq!(pass.discord().get(), DISCORD);
        assert_eq!(believed(Some(&good), &other, NOW), None, "wrong device");
        let late = NOW + PASS_LIFETIME_MS + CLOCK_SKEW_MS;
        assert!(believed(Some(&good), &device(), late - 1).is_some());
        assert_eq!(believed(Some(&good), &device(), late), None, "expired");
        let unknown = sign(
            Pass {
                key: KeyId(2),
                ..fresh()
            },
            &service(),
        );
        assert_eq!(
            believed(Some(&unknown), &device(), NOW),
            None,
            "unknown key"
        );
        let forged = sign(fresh(), &stranger);
        assert_eq!(believed(Some(&forged), &device(), NOW), None, "forged");

        assert_eq!(believed(Some(&[0xa5; PASS_LEN]), &device(), NOW), None);
        assert_eq!(believed(Some(&[]), &device(), NOW), None, "empty");
        assert_eq!(believed(Some(&good[..PASS_LEN - 1]), &device(), NOW), None);
        let mut long = good.to_vec();
        long.push(0);
        assert_eq!(believed(Some(&long), &device(), NOW), None, "one byte over");
        long.resize(64 * 1024, 0);
        assert_eq!(believed(Some(&long), &device(), NOW), None, "oversize");
    }

    #[test]
    fn the_wire_carries_a_pass_as_its_bytes_and_none_as_one_zero() {
        let good = sign(fresh(), &service());
        let pass = Pass::parse(&good).unwrap();
        let sent = postcard::to_stdvec(&Carried(Some(pass))).unwrap();
        assert_eq!(sent, postcard::to_stdvec(&Some(good.to_vec())).unwrap());
        assert_eq!(sent.len(), 1 + 2 + PASS_LEN);
        let Carried(read) = postcard::from_bytes(&sent).unwrap();
        assert_eq!(read, Some(pass));
        assert_eq!(postcard::to_stdvec(&Carried(None)).unwrap(), [0]);
    }

    #[test]
    fn every_key_this_build_pins_can_sign() {
        assert!(!SERVICE_KEYS.is_empty());
        for key in SERVICE_KEYS {
            let point = VerifyingKey::from_bytes(&key.public).expect("a curve point");
            assert!(!point.is_weak(), "key {} has small order", key.id.0);
        }
    }

    #[test]
    fn this_build_pins_no_service_key_twice() {
        let mut ids: Vec<u32> = SERVICE_KEYS.iter().map(|key| key.id.0).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), SERVICE_KEYS.len());
    }

    #[test]
    fn a_signed_pass_gives_the_discord_id() {
        let bytes = sign(fresh(), &service());
        let pass = check(&bytes, NOW).unwrap();
        assert_eq!(pass.discord().get(), DISCORD);
        assert_eq!(pass.device(), device());
        assert_eq!(pass.expires_at_ms(), NOW + PASS_LIFETIME_MS);
        assert_eq!(Pass::parse(&bytes).unwrap().to_bytes(), bytes);
    }

    #[test]
    fn refuses_any_other_length() {
        let bytes = sign(fresh(), &service());
        let mut longer = bytes.to_vec();
        longer.push(0);
        assert_eq!(check(&longer, NOW), Err(PassError::Length(PASS_LEN + 1)));
        assert_eq!(
            check(&bytes[..PASS_LEN - 1], NOW),
            Err(PassError::Length(PASS_LEN - 1))
        );
        assert_eq!(check(&[], NOW), Err(PassError::Length(0)));
    }

    #[test]
    fn refuses_another_domain_or_version() {
        let mut bytes = sign(fresh(), &service());
        bytes[17] = 2;
        assert_eq!(check(&bytes, NOW), Err(PassError::Version(2)));
        bytes[0] ^= 1;
        assert_eq!(check(&bytes, NOW), Err(PassError::Domain));
    }

    #[test]
    fn refuses_a_lifetime_the_service_never_signs() {
        let backwards = Pass {
            expires_at_ms: NOW - 1,
            ..fresh()
        };
        let empty = Pass {
            expires_at_ms: NOW,
            ..fresh()
        };
        let long = Pass {
            expires_at_ms: NOW + PASS_LIFETIME_MS + CLOCK_SKEW_MS + 1,
            ..fresh()
        };
        let longest = Pass {
            expires_at_ms: NOW + PASS_LIFETIME_MS + CLOCK_SKEW_MS,
            ..fresh()
        };
        let key = service();
        assert_eq!(
            check(&sign(backwards, &key), NOW),
            Err(PassError::ExpiryBeforeIssue)
        );
        assert_eq!(
            check(&sign(empty, &key), NOW),
            Err(PassError::ExpiryBeforeIssue)
        );
        assert_eq!(
            check(&sign(long, &key), NOW),
            Err(PassError::LifetimeTooLong)
        );
        assert!(check(&sign(longest, &key), NOW).is_ok());
    }

    #[test]
    fn refuses_a_pass_out_of_date() {
        let bytes = sign(fresh(), &service());
        let expires = NOW + PASS_LIFETIME_MS;
        assert!(check(&bytes, NOW - CLOCK_SKEW_MS).is_ok());
        assert_eq!(
            check(&bytes, NOW - CLOCK_SKEW_MS - 1),
            Err(PassError::NotYetValid)
        );
        assert!(check(&bytes, expires + CLOCK_SKEW_MS - 1).is_ok());
        assert_eq!(
            check(&bytes, expires + CLOCK_SKEW_MS),
            Err(PassError::Expired)
        );
        assert_eq!(check(&bytes, u64::MAX), Err(PassError::Expired));
    }

    #[test]
    fn refuses_another_device() {
        let pass = Pass::parse(&sign(fresh(), &service())).unwrap();
        let other = PeerId([3; 32]);
        assert_eq!(
            pass.verify(&pinned(), &other, NOW),
            Err(PassError::WrongDevice)
        );
    }

    #[test]
    fn refuses_a_key_that_is_not_pinned() {
        let unknown = Pass {
            key: KeyId(2),
            ..fresh()
        };
        assert_eq!(
            check(&sign(unknown, &service()), NOW),
            Err(PassError::UnknownKey(KeyId(2)))
        );
        let pass = Pass::parse(&sign(fresh(), &service())).unwrap();
        assert_eq!(
            pass.verify(&[], &device(), NOW),
            Err(PassError::UnknownKey(KeyId(1)))
        );
    }

    #[test]
    fn refuses_a_signature_by_anyone_else() {
        let forger = SigningKey::from_bytes(&[8; 32]);
        assert_eq!(
            check(&sign(fresh(), &forger), NOW),
            Err(PassError::BadSignature)
        );
        // A pinned key that is no curve point signs nothing.
        let pass = Pass::parse(&sign(fresh(), &service())).unwrap();
        let broken = [ServiceKey {
            id: KeyId(1),
            public: [2; 32],
        }];
        assert_eq!(
            pass.verify(&broken, &device(), NOW),
            Err(PassError::BadSignature)
        );
    }

    /// Flips one bit in each byte of a signed pass in turn. No changed pass may verify, whichever
    /// field or signature byte the bit is in.
    #[test]
    fn refuses_a_change_to_any_byte() {
        let bytes = sign(fresh(), &service());
        for at in 0..PASS_LEN {
            let mut changed = bytes;
            changed[at] ^= 1 << (at % 8);
            assert!(check(&changed, NOW).is_err(), "byte {at}");
        }
    }

    #[test]
    fn debug_leaves_out_the_discord_id() {
        let verified = check(&sign(fresh(), &service()), NOW).unwrap();
        for shown in [
            format!("{:?}", fresh()),
            format!("{verified:?}"),
            format!("{:?}", verified.discord()),
        ] {
            assert!(!shown.contains(&DISCORD.to_string()), "{shown}");
        }
    }

    /// Every encoding of a point of order 1, 2, 4 or 8: the eight canonical ones, then the six
    /// that write the same points with a y of p or more, or with the sign bit on an x of zero.
    /// `services/api/src/pass.ts` refuses the same list as `SMALL_ORDER_KEYS`.
    const SMALL_ORDER: [&str; 14] = [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000080",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
        "0100000000000000000000000000000000000000000000000000000000000080",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
    ];

    /// The identity point as a key, and the signature that verifies under it for any message
    /// where the check is not strict: R the identity, S zero.
    const IDENTITY: [u8; 32] = {
        let mut point = [0; 32];
        point[0] = 1;
        point
    };
    const IDENTITY_SIGNATURE: [u8; SIGNATURE_LEN] = {
        let mut signature = [0; SIGNATURE_LEN];
        signature[0] = 1;
        signature
    };

    #[test]
    fn refuses_a_device_key_nobody_holds() {
        for hex in SMALL_ORDER {
            let weak = PeerId(unhex(hex));
            let pass = Pass {
                device: weak,
                ..fresh()
            };
            let pass = Pass::parse(&sign(pass, &service())).unwrap();
            assert_eq!(
                pass.verify(&pinned(), &weak, NOW),
                Err(PassError::WeakDevice),
                "{hex}"
            );
        }
        // No curve point has this y.
        let off_curve = PeerId([2; 32]);
        assert!(VerifyingKey::from_bytes(&off_curve.0).is_err());
        let pass = Pass {
            device: off_curve,
            ..fresh()
        };
        let pass = Pass::parse(&sign(pass, &service())).unwrap();
        assert_eq!(
            pass.verify(&pinned(), &off_curve, NOW),
            Err(PassError::WeakDevice)
        );
    }

    #[test]
    fn refuses_a_pinned_key_of_small_order() {
        let pass = Pass {
            signature: IDENTITY_SIGNATURE,
            ..fresh()
        };
        let weak = [ServiceKey {
            id: KeyId(1),
            public: IDENTITY,
        }];
        // The loose check takes this pass, which nobody signed.
        assert!(
            VerifyingKey::from_bytes(&IDENTITY)
                .unwrap()
                .verify(&pass.signed(), &Signature::from_bytes(&pass.signature))
                .is_ok()
        );
        assert_eq!(
            pass.verify(&weak, &device(), NOW),
            Err(PassError::BadSignature)
        );
    }

    /// The order of the base point, little-endian.
    const L: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];

    #[test]
    fn refuses_a_signature_whose_s_is_not_reduced() {
        let mut bytes = sign(fresh(), &service());
        let mut carry = 0;
        for (s, l) in bytes[SIGNED_LEN + 32..].iter_mut().zip(L) {
            let sum = u16::from(*s) + u16::from(l) + carry;
            *s = sum as u8;
            carry = sum >> 8;
        }
        assert_eq!(carry, 0);
        assert_eq!(check(&bytes, NOW), Err(PassError::BadSignature));
    }

    #[test]
    fn tries_every_pinned_key_with_the_id() {
        let pass = Pass::parse(&sign(fresh(), &service())).unwrap();
        let [right] = pinned();
        let wrong = ServiceKey {
            id: KeyId(1),
            public: SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes(),
        };
        assert!(pass.verify(&[wrong, right], &device(), NOW).is_ok());
        assert!(pass.verify(&[right, wrong], &device(), NOW).is_ok());
        assert_eq!(
            pass.verify(&[wrong, wrong], &device(), NOW),
            Err(PassError::BadSignature)
        );
    }

    #[derive(Deserialize)]
    struct Vectors {
        constants: Constants,
        service_key: Key,
        device_key: Key,
        request: RequestVector,
        passes: Vec<PassVector>,
    }

    #[derive(Deserialize)]
    struct Constants {
        pass_len: usize,
        request_len: usize,
        pass_lifetime_ms: u64,
        clock_skew_ms: u64,
    }

    #[derive(Deserialize)]
    struct Key {
        public: String,
    }

    #[derive(Deserialize)]
    struct RequestVector {
        timestamp_ms: u64,
        message: String,
        signature: String,
    }

    #[derive(Deserialize)]
    struct PassVector {
        key_id: u32,
        discord_id: String,
        issued_at_ms: u64,
        expires_at_ms: u64,
        bytes: String,
    }

    fn unhex<const N: usize>(hex: &str) -> [u8; N] {
        assert_eq!(hex.len(), N * 2, "{hex}");
        std::array::from_fn(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
    }

    fn vectors() -> Vectors {
        let json = include_str!("../../../services/api/test/vectors/pass.json");
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn the_service_and_this_crate_agree_on_the_constants() {
        let constants = vectors().constants;
        assert_eq!(constants.pass_len, PASS_LEN);
        assert_eq!(constants.request_len, REQUEST_LEN);
        assert_eq!(constants.pass_lifetime_ms, PASS_LIFETIME_MS);
        assert_eq!(constants.clock_skew_ms, CLOCK_SKEW_MS);
    }

    #[test]
    fn verifies_the_passes_the_service_signed() {
        let vectors = vectors();
        let device = PeerId(unhex(&vectors.device_key.public));
        assert!(!vectors.passes.is_empty());
        for vector in vectors.passes {
            let keys = [ServiceKey {
                id: KeyId(vector.key_id),
                public: unhex(&vectors.service_key.public),
            }];
            let bytes: [u8; PASS_LEN] = unhex(&vector.bytes);
            let pass = Pass::parse(&bytes)
                .unwrap()
                .verify(&keys, &device, vector.issued_at_ms)
                .unwrap();
            assert_eq!(pass.discord().get().to_string(), vector.discord_id);
            assert_eq!(pass.device(), device);
            assert_eq!(pass.expires_at_ms(), vector.expires_at_ms);
        }
    }

    #[test]
    fn builds_the_request_the_service_checks() {
        let vectors = vectors();
        let public: [u8; 32] = unhex(&vectors.device_key.public);
        let message = request_message(&PeerId(public), vectors.request.timestamp_ms);
        assert_eq!(message, unhex::<REQUEST_LEN>(&vectors.request.message));
        let signature = Signature::from_bytes(&unhex(&vectors.request.signature));
        VerifyingKey::from_bytes(&public)
            .unwrap()
            .verify_strict(&message, &signature)
            .unwrap();
    }
}
