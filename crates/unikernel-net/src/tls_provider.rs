//! `#![no_std]` `rustls` [`CryptoProvider`] backed by the Ring-0 hardware
//! kernels in `offscript-unikernel-crypto`:
//!
//! - AEAD: `TLS13_AES_{128,256}_GCM` and the TLS 1.2 `ECDHE_{ECDSA,RSA}`
//!   AES-GCM suites run AES-NI + `PCLMULQDQ` GHASH ([`hw::aes_gcm`]).
//! - Hash / HMAC / HKDF / TLS 1.2 PRF: SHA-NI SHA-256 and AVX2/BMI2 SHA-384
//!   ([`hw::Hasher`], [`hw::Hmac`]).
//! - `SecureRandom`: `RDRAND` (AES-CTR expanded for large requests).
//! - Key exchange: `X25519` (preferred; [`crate::x25519`], pure 51-bit-limb
//!   integer arithmetic since the soft-float guest cannot use SIMD backends)
//!   and `secp256r1` (`p256`).
//! - Session resumption: [`SessionCache`], a bounded `ClientSessionStore`
//!   (TLS 1.3 tickets and TLS 1.2 sessions for the last
//!   [`SESSION_CACHE_SERVERS`] server names).
//! - Signature verification (certificate chains and `CertificateVerify`):
//!   ECDSA P-256/P-384 (`p256`/`p384`) and RSA PKCS#1 v1.5 / PSS (`rsa`).
//!
//! Each record encrypter/decrypter owns one bounded scratch buffer (one TLS
//! record, at most ~16.6 KiB), so steady-state records allocate only the
//! output payload `rustls` itself requires.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

use offscript_unikernel_crypto::hw_crypto as hw;
use rustls::crypto::cipher::{
    AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, KeyBlockShape, MessageDecrypter,
    MessageEncrypter, NONCE_LEN, Nonce, OutboundOpaqueMessage, OutboundPlainMessage,
    PrefixedPayload, Tls12AeadAlgorithm, Tls13AeadAlgorithm, UnsupportedOperationError,
    make_tls12_aad, make_tls13_aad,
};
use rustls::crypto::tls12::PrfUsingHmac;
use rustls::crypto::tls13::HkdfUsingHmac;
use rustls::crypto::{
    ActiveKeyExchange, CryptoProvider, GetRandomFailed, KeyExchangeAlgorithm, KeyProvider,
    SecureRandom, SharedSecret, SupportedKxGroup, WebPkiSupportedAlgorithms, hash, hmac,
};
use rustls::pki_types::{
    AlgorithmIdentifier, InvalidSignature, PrivateKeyDer, ServerName, SignatureVerificationAlgorithm,
    alg_id,
};
use rustls::{
    CipherSuite, CipherSuiteCommon, ConnectionTrafficSecrets, ContentType, Error, NamedGroup,
    ProtocolVersion, SignatureScheme, SupportedCipherSuite, Tls12CipherSuite, Tls13CipherSuite,
};

/// Web Crypto hash ids used by `offscript_unikernel_crypto::hw_crypto`.
const ALG_SHA256: u8 = 2;
const ALG_SHA384: u8 = 3;
const GCM_TAG_LEN: usize = 16;
const GCM_EXPLICIT_NONCE_LEN: usize = 8;
/// RFC 8446 `TLSPlaintext.length` bound (rustls' `MAX_FRAGMENT_LEN`).
const MAX_FRAGMENT_LEN: usize = 16384;
/// Scratch retained by one encrypter/decrypter: one maximal TLS 1.3 record
/// (`2^14` plaintext + content type + 255 bytes of allowed expansion).
const MAX_SCRATCH: usize = MAX_FRAGMENT_LEN + 256 + GCM_TAG_LEN + GCM_EXPLICIT_NONCE_LEN;

/// The provider used by the Ring-0 HTTPS client.
pub fn provider() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: alloc::vec![
            TLS13_AES_128_GCM_SHA256,
            TLS13_AES_256_GCM_SHA384,
            TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
            TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
            TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
            TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
        ],
        kx_groups: alloc::vec![&X25519 as &dyn SupportedKxGroup, &SECP256R1],
        signature_verification_algorithms: SUPPORTED_SIG_ALGS,
        secure_random: &HwRandom,
        key_provider: &NoKeys,
    }
}

/// `true` when the CPU exposes the AES-NI/PCLMULQDQ and `RDRAND` kernels the
/// provider depends on (always true on the Haswell/Zen+ hosts the guest
/// requires; checked so a missing feature fails the handshake cleanly).
pub fn hardware_supported() -> bool {
    let f = hw::features();
    f & hw::F_AES != 0 && f & hw::F_RDRAND != 0
}

// ---------------------------------------------------------------------------
// Cipher suites
// ---------------------------------------------------------------------------

static SHA256: Sha = Sha(ALG_SHA256);
static SHA384: Sha = Sha(ALG_SHA384);
static HMAC_SHA256: HmacAlg = HmacAlg(ALG_SHA256);
static HMAC_SHA384: HmacAlg = HmacAlg(ALG_SHA384);

pub static TLS13_AES_128_GCM_SHA256: SupportedCipherSuite =
    SupportedCipherSuite::Tls13(&Tls13CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS13_AES_128_GCM_SHA256,
            hash_provider: &SHA256,
            confidentiality_limit: 1 << 24,
        },
        hkdf_provider: &HkdfUsingHmac(&HMAC_SHA256),
        aead_alg: &Gcm { key_len: 16 },
        quic: None,
    });

pub static TLS13_AES_256_GCM_SHA384: SupportedCipherSuite =
    SupportedCipherSuite::Tls13(&Tls13CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS13_AES_256_GCM_SHA384,
            hash_provider: &SHA384,
            confidentiality_limit: 1 << 24,
        },
        hkdf_provider: &HkdfUsingHmac(&HMAC_SHA384),
        aead_alg: &Gcm { key_len: 32 },
        quic: None,
    });

static TLS12_ECDSA_SCHEMES: &[SignatureScheme] = &[
    SignatureScheme::ECDSA_NISTP256_SHA256,
    SignatureScheme::ECDSA_NISTP384_SHA384,
];

static TLS12_RSA_SCHEMES: &[SignatureScheme] = &[
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PKCS1_SHA256,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA512,
];

pub static TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256: SupportedCipherSuite =
    SupportedCipherSuite::Tls12(&Tls12CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
            hash_provider: &SHA256,
            confidentiality_limit: 1 << 24,
        },
        kx: KeyExchangeAlgorithm::ECDHE,
        sign: TLS12_ECDSA_SCHEMES,
        aead_alg: &Gcm { key_len: 16 },
        prf_provider: &PrfUsingHmac(&HMAC_SHA256),
    });

pub static TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256: SupportedCipherSuite =
    SupportedCipherSuite::Tls12(&Tls12CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
            hash_provider: &SHA256,
            confidentiality_limit: 1 << 24,
        },
        kx: KeyExchangeAlgorithm::ECDHE,
        sign: TLS12_RSA_SCHEMES,
        aead_alg: &Gcm { key_len: 16 },
        prf_provider: &PrfUsingHmac(&HMAC_SHA256),
    });

pub static TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384: SupportedCipherSuite =
    SupportedCipherSuite::Tls12(&Tls12CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
            hash_provider: &SHA384,
            confidentiality_limit: 1 << 24,
        },
        kx: KeyExchangeAlgorithm::ECDHE,
        sign: TLS12_ECDSA_SCHEMES,
        aead_alg: &Gcm { key_len: 32 },
        prf_provider: &PrfUsingHmac(&HMAC_SHA384),
    });

pub static TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384: SupportedCipherSuite =
    SupportedCipherSuite::Tls12(&Tls12CipherSuite {
        common: CipherSuiteCommon {
            suite: CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
            hash_provider: &SHA384,
            confidentiality_limit: 1 << 24,
        },
        kx: KeyExchangeAlgorithm::ECDHE,
        sign: TLS12_RSA_SCHEMES,
        aead_alg: &Gcm { key_len: 32 },
        prf_provider: &PrfUsingHmac(&HMAC_SHA384),
    });

// ---------------------------------------------------------------------------
// Hash + HMAC (SHA-NI / AVX2)
// ---------------------------------------------------------------------------

struct Sha(u8);

impl Sha {
    fn hasher(&self) -> hw::Hasher {
        hw::Hasher::new(self.0).expect("SHA-256/384 is always available")
    }
}

impl hash::Hash for Sha {
    fn start(&self) -> Box<dyn hash::Context> {
        Box::new(ShaContext(self.hasher()))
    }

    fn hash(&self, data: &[u8]) -> hash::Output {
        let mut h = self.hasher();
        h.update(data);
        finish_hash(h)
    }

    fn output_len(&self) -> usize {
        hw::digest_len(self.0)
    }

    fn algorithm(&self) -> rustls::crypto::hash::HashAlgorithm {
        match self.0 {
            ALG_SHA256 => rustls::crypto::hash::HashAlgorithm::SHA256,
            _ => rustls::crypto::hash::HashAlgorithm::SHA384,
        }
    }
}

fn finish_hash(h: hw::Hasher) -> hash::Output {
    let mut out = [0u8; 64];
    let n = h.finalize(&mut out);
    hash::Output::new(&out[..n])
}

struct ShaContext(hw::Hasher);

impl hash::Context for ShaContext {
    fn fork_finish(&self) -> hash::Output {
        finish_hash(self.0.clone())
    }

    fn fork(&self) -> Box<dyn hash::Context> {
        Box::new(ShaContext(self.0.clone()))
    }

    fn finish(self: Box<Self>) -> hash::Output {
        finish_hash(self.0)
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }
}

struct HmacAlg(u8);

impl hmac::Hmac for HmacAlg {
    fn with_key(&self, key: &[u8]) -> Box<dyn hmac::Key> {
        Box::new(HmacKey(
            hw::Hmac::new(self.0, key).expect("HMAC-SHA-256/384 is always available"),
            hw::digest_len(self.0),
        ))
    }

    fn hash_output_len(&self) -> usize {
        hw::digest_len(self.0)
    }
}

/// Keyed HMAC with its inner/outer pad states precomputed once per key, so
/// every HKDF-Expand / PRF block costs two compressions per input block.
struct HmacKey(hw::Hmac, usize);

impl hmac::Key for HmacKey {
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> hmac::Tag {
        let mut mac = self.0.clone();
        mac.update(first);
        for m in middle {
            mac.update(m);
        }
        mac.update(last);
        let mut out = [0u8; 64];
        let n = mac.finalize(&mut out);
        let tag = hmac::Tag::new(&out[..n]);
        hw::zeroize(&mut out);
        tag
    }

    fn tag_len(&self) -> usize {
        self.1
    }
}

// ---------------------------------------------------------------------------
// AES-GCM records (AES-NI + PCLMULQDQ)
// ---------------------------------------------------------------------------

struct Gcm {
    key_len: usize,
}

impl Gcm {
    fn secrets(&self, key: AeadKey, iv: Iv) -> ConnectionTrafficSecrets {
        if self.key_len == 16 {
            ConnectionTrafficSecrets::Aes128Gcm { key, iv }
        } else {
            ConnectionTrafficSecrets::Aes256Gcm { key, iv }
        }
    }
}

/// One direction's AES-GCM key plus a bounded scratch buffer.
struct GcmKey {
    key: [u8; 32],
    key_len: usize,
    iv: Iv,
    scratch: Vec<u8>,
}

impl Drop for GcmKey {
    fn drop(&mut self) {
        hw::zeroize(&mut self.key);
        hw::zeroize(&mut self.scratch);
    }
}

impl GcmKey {
    fn new(key: &AeadKey, key_len: usize, iv: Iv) -> Self {
        let mut k = [0u8; 32];
        k[..key_len].copy_from_slice(&key.as_ref()[..key_len]);
        Self {
            key: k,
            key_len,
            iv,
            scratch: Vec::new(),
        }
    }

    /// `out[..len+16] = GCM-Seal(scratch[..len])` (`out` holds exactly the
    /// ciphertext + tag span).
    fn seal_scratch(
        &self,
        nonce: &[u8; NONCE_LEN],
        aad: &[u8],
        out: &mut [u8],
    ) -> Result<(), Error> {
        let n = hw::aes_gcm(
            &self.key[..self.key_len],
            false,
            &self.scratch,
            nonce,
            aad,
            128,
            out,
        )
        .map_err(|_| Error::EncryptError)?;
        debug_assert_eq!(n, out.len());
        Ok(())
    }

    /// Open the sealed record `buf[sealed_start..]` (`ciphertext || tag`)
    /// so the plaintext lands at `buf[..n]`; returns `n`. The record is
    /// copied into the scratch buffer first because the AES-GCM kernel takes
    /// distinct input and output slices.
    fn open_in_place(
        &mut self,
        nonce: &[u8; NONCE_LEN],
        aad: &[u8],
        buf: &mut [u8],
        sealed_start: usize,
    ) -> Result<usize, Error> {
        self.scratch.clear();
        self.scratch.extend_from_slice(&buf[sealed_start..]);
        let r = hw::aes_gcm(
            &self.key[..self.key_len],
            true,
            &self.scratch,
            nonce,
            aad,
            128,
            buf,
        )
        .map_err(|_| Error::DecryptError);
        self.trim_scratch();
        r
    }

    fn trim_scratch(&mut self) {
        if self.scratch.capacity() > MAX_SCRATCH {
            self.scratch = Vec::new();
        }
    }
}

impl Tls13AeadAlgorithm for Gcm {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Tls13Gcm(GcmKey::new(&key, self.key_len, iv)))
    }

    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Tls13Gcm(GcmKey::new(&key, self.key_len, iv)))
    }

    fn key_len(&self) -> usize {
        self.key_len
    }

    fn extract_keys(
        &self,
        key: AeadKey,
        iv: Iv,
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Ok(self.secrets(key, iv))
    }
}

struct Tls13Gcm(GcmKey);

impl MessageEncrypter for Tls13Gcm {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let total_len = self.encrypted_payload_len(msg.payload.len());
        let nonce = Nonce::new(&self.0.iv, seq).0;
        let aad = make_tls13_aad(total_len);
        // Inner plaintext = payload || content type.
        let k = &mut self.0;
        k.scratch.clear();
        msg.payload.copy_to_vec(&mut k.scratch);
        k.scratch.push(u8::from(msg.typ));
        let mut payload = PrefixedPayload::with_capacity(total_len);
        grow_zeroed(&mut payload, total_len);
        let r = k.seal_scratch(&nonce, &aad, payload.as_mut());
        k.trim_scratch();
        r?;
        Ok(OutboundOpaqueMessage::new(
            ContentType::ApplicationData,
            ProtocolVersion::TLSv1_2,
            payload,
        ))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + 1 + GCM_TAG_LEN
    }
}

impl MessageDecrypter for Tls13Gcm {
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let payload = &mut msg.payload;
        if payload.len() < GCM_TAG_LEN {
            return Err(Error::DecryptError);
        }
        let nonce = Nonce::new(&self.0.iv, seq).0;
        let aad = make_tls13_aad(payload.len());
        let plain = self.0.open_in_place(&nonce, &aad, &mut payload[..], 0)?;
        payload.truncate(plain);
        msg.into_tls13_unpadded_message()
    }
}

impl Tls12AeadAlgorithm for Gcm {
    fn encrypter(&self, key: AeadKey, iv: &[u8], extra: &[u8]) -> Box<dyn MessageEncrypter> {
        Box::new(Tls12Gcm(GcmKey::new(&key, self.key_len, gcm_iv(iv, extra))))
    }

    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        let mut salt = [0u8; NONCE_LEN];
        salt[..4].copy_from_slice(&iv[..4]);
        Box::new(Tls12Gcm(GcmKey::new(&key, self.key_len, Iv::new(salt))))
    }

    fn key_block_shape(&self) -> KeyBlockShape {
        KeyBlockShape {
            enc_key_len: self.key_len,
            fixed_iv_len: 4,
            explicit_nonce_len: GCM_EXPLICIT_NONCE_LEN,
        }
    }

    fn extract_keys(
        &self,
        key: AeadKey,
        iv: &[u8],
        explicit: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Ok(self.secrets(key, gcm_iv(iv, explicit)))
    }
}

/// The same nonce construction as rustls' TLS 1.2 GCM: the 4-byte salt plus
/// an 8-byte explicit part XORed with the record sequence number.
fn gcm_iv(write_iv: &[u8], explicit: &[u8]) -> Iv {
    let mut iv = [0u8; NONCE_LEN];
    iv[..4].copy_from_slice(&write_iv[..4]);
    iv[4..].copy_from_slice(&explicit[..8]);
    Iv::new(iv)
}

struct Tls12Gcm(GcmKey);

impl MessageEncrypter for Tls12Gcm {
    fn encrypt(
        &mut self,
        msg: OutboundPlainMessage<'_>,
        seq: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let total_len = self.encrypted_payload_len(msg.payload.len());
        let nonce = Nonce::new(&self.0.iv, seq).0;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, msg.payload.len());
        let k = &mut self.0;
        k.scratch.clear();
        msg.payload.copy_to_vec(&mut k.scratch);
        let mut payload = PrefixedPayload::with_capacity(total_len);
        payload.extend_from_slice(&nonce[4..]);
        grow_zeroed(&mut payload, total_len);
        let r = k.seal_scratch(
            &nonce,
            &aad,
            &mut payload.as_mut()[GCM_EXPLICIT_NONCE_LEN..],
        );
        k.trim_scratch();
        r?;
        Ok(OutboundOpaqueMessage::new(msg.typ, msg.version, payload))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + GCM_EXPLICIT_NONCE_LEN + GCM_TAG_LEN
    }
}

impl MessageDecrypter for Tls12Gcm {
    fn decrypt<'a>(
        &mut self,
        mut msg: InboundOpaqueMessage<'a>,
        seq: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len();
        if len < GCM_EXPLICIT_NONCE_LEN + GCM_TAG_LEN {
            return Err(Error::DecryptError);
        }
        let mut nonce = [0u8; NONCE_LEN];
        nonce[..4].copy_from_slice(&self.0.iv.as_ref()[..4]);
        nonce[4..].copy_from_slice(&msg.payload[..GCM_EXPLICIT_NONCE_LEN]);
        let plain_len = len - GCM_EXPLICIT_NONCE_LEN - GCM_TAG_LEN;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, plain_len);
        let n = self
            .0
            .open_in_place(&nonce, &aad, &mut msg.payload[..], GCM_EXPLICIT_NONCE_LEN)?;
        if n > MAX_FRAGMENT_LEN {
            return Err(Error::PeerSentOversizedRecord);
        }
        msg.payload.truncate(n);
        Ok(msg.into_plain_message())
    }
}

static ZEROS: [u8; 64] = [0u8; 64];

/// Extend `payload` with zero bytes up to `len` (filled by the AEAD output).
fn grow_zeroed(payload: &mut PrefixedPayload, len: usize) {
    let have = payload.as_ref().len();
    let mut need = len.saturating_sub(have);
    while need > 0 {
        let n = need.min(ZEROS.len());
        payload.extend_from_slice(&ZEROS[..n]);
        need -= n;
    }
}

// ---------------------------------------------------------------------------
// Randomness + key provider
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct HwRandom;

impl SecureRandom for HwRandom {
    fn fill(&self, buf: &mut [u8]) -> Result<(), GetRandomFailed> {
        if hw::random_fill(buf) {
            Ok(())
        } else {
            Err(GetRandomFailed)
        }
    }
}

/// Fill `buf` from the hardware DRBG (`RDRAND`).
pub fn fill_random(buf: &mut [u8]) -> bool {
    hw::random_fill(buf)
}

/// The client never loads private keys (no client certificates).
#[derive(Debug)]
struct NoKeys;

impl KeyProvider for NoKeys {
    fn load_private_key(
        &self,
        _key_der: PrivateKeyDer<'static>,
    ) -> Result<Arc<dyn rustls::sign::SigningKey>, Error> {
        Err(Error::General(
            "private keys are not supported in Ring 0".into(),
        ))
    }
}

// ---------------------------------------------------------------------------
// X25519 ECDHE
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct X25519Group;

static X25519: X25519Group = X25519Group;

struct X25519Exchange {
    secret: [u8; 32],
    public: [u8; 32],
}

impl Drop for X25519Exchange {
    fn drop(&mut self) {
        hw::zeroize(&mut self.secret);
    }
}

impl SupportedKxGroup for X25519Group {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let mut secret = [0u8; 32];
        if !hw::random_fill(&mut secret) {
            return Err(Error::FailedToGetRandomBytes);
        }
        crate::x25519::clamp(&mut secret);
        let public = crate::x25519::public_key(&secret);
        Ok(Box::new(X25519Exchange { secret, public }))
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519
    }
}

impl ActiveKeyExchange for X25519Exchange {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        let peer: &[u8; 32] = peer_pub_key
            .try_into()
            .map_err(|_| Error::from(rustls::PeerMisbehaved::InvalidKeyShare))?;
        let mut shared = crate::x25519::x25519(&self.secret, peer);
        // RFC 8446 7.4.2 / RFC 7748 6.1: reject the all-zero (small-order) output.
        let zero = shared.iter().fold(0u8, |acc, b| acc | b) == 0;
        let out = SharedSecret::from(&shared[..]);
        hw::zeroize(&mut shared);
        if zero {
            return Err(Error::from(rustls::PeerMisbehaved::InvalidKeyShare));
        }
        Ok(out)
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519
    }
}

// ---------------------------------------------------------------------------
// Bounded client session cache (TLS 1.3 tickets + TLS 1.2 sessions)
// ---------------------------------------------------------------------------

/// Server names remembered by [`SessionCache`] (oldest evicted first).
pub const SESSION_CACHE_SERVERS: usize = 16;
/// TLS 1.3 tickets kept per server (each resumption consumes one).
pub const SESSION_TICKETS_PER_SERVER: usize = 4;

struct SessionEntry {
    name: ServerName<'static>,
    kx_hint: Option<NamedGroup>,
    tls12: Option<rustls::client::Tls12ClientSessionValue>,
    tls13: alloc::collections::VecDeque<rustls::client::Tls13ClientSessionValue>,
}

/// A bounded [`rustls::client::ClientSessionStore`] for `no_std`. A tiny
/// spin lock provides the `Sync` interior mutability (`std::sync::Mutex` is
/// unavailable; contention is impossible on the single guest vCPU).
pub struct SessionCache {
    lock: core::sync::atomic::AtomicBool,
    entries: core::cell::UnsafeCell<Vec<SessionEntry>>,
}

// SAFETY: every access to `entries` holds `lock`.
unsafe impl Sync for SessionCache {}
unsafe impl Send for SessionCache {}

impl fmt::Debug for SessionCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ring0SessionCache")
    }
}

impl Default for SessionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionCache {
    pub const fn new() -> Self {
        Self {
            lock: core::sync::atomic::AtomicBool::new(false),
            entries: core::cell::UnsafeCell::new(Vec::new()),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Vec<SessionEntry>) -> R) -> R {
        use core::sync::atomic::Ordering;
        while self
            .lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        // SAFETY: `lock` is held.
        let r = f(unsafe { &mut *self.entries.get() });
        self.lock.store(false, Ordering::Release);
        r
    }

    fn edit(&self, name: ServerName<'static>, f: impl FnOnce(&mut SessionEntry)) {
        self.with(|v| {
            let i = match v.iter().position(|e| e.name == name) {
                Some(i) => i,
                None => {
                    if v.len() >= SESSION_CACHE_SERVERS {
                        v.remove(0);
                    }
                    v.push(SessionEntry {
                        name,
                        kx_hint: None,
                        tls12: None,
                        tls13: alloc::collections::VecDeque::new(),
                    });
                    v.len() - 1
                }
            };
            f(&mut v[i]);
        })
    }

    fn get<R>(&self, name: &ServerName<'_>, f: impl FnOnce(&mut SessionEntry) -> R) -> Option<R> {
        self.with(|v| v.iter_mut().find(|e| e.name == *name).map(f))
    }

    /// Number of TLS 1.3 tickets currently cached (all servers).
    pub fn tls13_tickets(&self) -> usize {
        self.with(|v| v.iter().map(|e| e.tls13.len()).sum())
    }

    /// Drop every cached session (e.g. after a snapshot restore).
    pub fn clear(&self) {
        self.with(|v| *v = Vec::new());
    }
}

impl rustls::client::ClientSessionStore for SessionCache {
    fn set_kx_hint(&self, name: ServerName<'static>, group: NamedGroup) {
        self.edit(name, |e| e.kx_hint = Some(group));
    }

    fn kx_hint(&self, name: &ServerName<'_>) -> Option<NamedGroup> {
        self.get(name, |e| e.kx_hint).flatten()
    }

    fn set_tls12_session(
        &self,
        name: ServerName<'static>,
        value: rustls::client::Tls12ClientSessionValue,
    ) {
        self.edit(name, |e| e.tls12 = Some(value));
    }

    fn tls12_session(&self, name: &ServerName<'_>) -> Option<rustls::client::Tls12ClientSessionValue> {
        self.get(name, |e| e.tls12.clone()).flatten()
    }

    fn remove_tls12_session(&self, name: &ServerName<'static>) {
        self.get(name, |e| e.tls12 = None);
    }

    fn insert_tls13_ticket(
        &self,
        name: ServerName<'static>,
        value: rustls::client::Tls13ClientSessionValue,
    ) {
        self.edit(name, |e| {
            if e.tls13.len() >= SESSION_TICKETS_PER_SERVER {
                e.tls13.pop_front();
            }
            e.tls13.push_back(value);
        });
    }

    fn take_tls13_ticket(
        &self,
        name: &ServerName<'static>,
    ) -> Option<rustls::client::Tls13ClientSessionValue> {
        self.get(name, |e| e.tls13.pop_back()).flatten()
    }
}

// ---------------------------------------------------------------------------
// secp256r1 ECDHE
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Secp256r1;

static SECP256R1: Secp256r1 = Secp256r1;

struct P256Exchange {
    secret: p256::NonZeroScalar,
    public: Vec<u8>,
}

impl SupportedKxGroup for Secp256r1 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        // Rejection-sample a scalar in [1, n).
        for _ in 0..8 {
            let mut bytes = [0u8; 32];
            if !hw::random_fill(&mut bytes) {
                return Err(Error::FailedToGetRandomBytes);
            }
            let candidate = p256::SecretKey::from_slice(&bytes);
            hw::zeroize(&mut bytes);
            if let Ok(sk) = candidate {
                let public = p256::EncodedPoint::from(sk.public_key())
                    .as_bytes()
                    .to_vec();
                return Ok(Box::new(P256Exchange {
                    secret: sk.to_nonzero_scalar(),
                    public,
                }));
            }
        }
        Err(Error::FailedToGetRandomBytes)
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

impl ActiveKeyExchange for P256Exchange {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        // RFC 8446 4.2.8.2: uncompressed points only.
        if peer_pub_key.first() != Some(&0x04) {
            return Err(Error::from(rustls::PeerMisbehaved::InvalidKeyShare));
        }
        let peer = p256::PublicKey::from_sec1_bytes(peer_pub_key)
            .map_err(|_| Error::from(rustls::PeerMisbehaved::InvalidKeyShare))?;
        let shared = p256::ecdh::diffie_hellman(self.secret, peer.as_affine());
        Ok(SharedSecret::from(&shared.raw_secret_bytes()[..]))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

// ---------------------------------------------------------------------------
// Signature verification (webpki chains + TLS CertificateVerify)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Digest {
    Sha256,
    Sha384,
    Sha512,
}

#[derive(Clone, Copy)]
enum Kind {
    EcdsaP256(Digest),
    EcdsaP384(Digest),
    RsaPkcs1(Digest),
    RsaPss(Digest),
}

struct SigAlg {
    kind: Kind,
    public_key_alg_id: AlgorithmIdentifier,
    signature_alg_id: AlgorithmIdentifier,
}

impl fmt::Debug for SigAlg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ring0SigAlg")
    }
}

impl SignatureVerificationAlgorithm for SigAlg {
    fn verify_signature(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        verify(self.kind, public_key, message, signature).ok_or(InvalidSignature)
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        self.public_key_alg_id
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        self.signature_alg_id
    }
}

fn verify(kind: Kind, public_key: &[u8], message: &[u8], signature: &[u8]) -> Option<()> {
    use ecdsa::signature::hazmat::PrehashVerifier;
    match kind {
        Kind::EcdsaP256(d) => {
            let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(public_key).ok()?;
            let sig = p256::ecdsa::Signature::from_der(signature).ok()?;
            let mut h = [0u8; 64];
            let n = prehash(d, message, &mut h)?;
            key.verify_prehash(&h[..n], &sig).ok()
        }
        Kind::EcdsaP384(d) => {
            let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(public_key).ok()?;
            let sig = p384::ecdsa::Signature::from_der(signature).ok()?;
            let mut h = [0u8; 64];
            let n = prehash(d, message, &mut h)?;
            key.verify_prehash(&h[..n], &sig).ok()
        }
        Kind::RsaPkcs1(d) | Kind::RsaPss(d) => {
            use rsa::pkcs1::DecodeRsaPublicKey;
            let key = rsa::RsaPublicKey::from_pkcs1_der(public_key).ok()?;
            // webpki's floor (2048 bits) and ceiling (8192 bits).
            let bits = rsa::traits::PublicKeyParts::size(&key) * 8;
            if !(2048..=8192).contains(&bits) {
                return None;
            }
            let mut h = [0u8; 64];
            let n = prehash(d, message, &mut h)?;
            let hashed = &h[..n];
            let pss = matches!(kind, Kind::RsaPss(_));
            match (d, pss) {
                (Digest::Sha256, false) => {
                    key.verify(rsa::Pkcs1v15Sign::new::<sha2::Sha256>(), hashed, signature)
                }
                (Digest::Sha384, false) => {
                    key.verify(rsa::Pkcs1v15Sign::new::<sha2::Sha384>(), hashed, signature)
                }
                (Digest::Sha512, false) => {
                    key.verify(rsa::Pkcs1v15Sign::new::<sha2::Sha512>(), hashed, signature)
                }
                (Digest::Sha256, true) => {
                    key.verify(rsa::Pss::new::<sha2::Sha256>(), hashed, signature)
                }
                (Digest::Sha384, true) => {
                    key.verify(rsa::Pss::new::<sha2::Sha384>(), hashed, signature)
                }
                (Digest::Sha512, true) => {
                    key.verify(rsa::Pss::new::<sha2::Sha512>(), hashed, signature)
                }
            }
            .ok()
        }
    }
}

/// Hash `message` with the hardware SHA kernels (`SHA-512` for RSA-SHA512).
fn prehash(d: Digest, message: &[u8], out: &mut [u8; 64]) -> Option<usize> {
    let alg = match d {
        Digest::Sha256 => 2,
        Digest::Sha384 => 3,
        Digest::Sha512 => 4,
    };
    hw::digest(alg, message, out)
}

macro_rules! sig_alg {
    ($name:ident, $kind:expr, $pk:expr, $sig:expr) => {
        static $name: SigAlg = SigAlg {
            kind: $kind,
            public_key_alg_id: $pk,
            signature_alg_id: $sig,
        };
    };
}

sig_alg!(
    ECDSA_P256_SHA256,
    Kind::EcdsaP256(Digest::Sha256),
    alg_id::ECDSA_P256,
    alg_id::ECDSA_SHA256
);
sig_alg!(
    ECDSA_P256_SHA384,
    Kind::EcdsaP256(Digest::Sha384),
    alg_id::ECDSA_P256,
    alg_id::ECDSA_SHA384
);
sig_alg!(
    ECDSA_P384_SHA384,
    Kind::EcdsaP384(Digest::Sha384),
    alg_id::ECDSA_P384,
    alg_id::ECDSA_SHA384
);
sig_alg!(
    ECDSA_P384_SHA256,
    Kind::EcdsaP384(Digest::Sha256),
    alg_id::ECDSA_P384,
    alg_id::ECDSA_SHA256
);
sig_alg!(
    RSA_PKCS1_SHA256,
    Kind::RsaPkcs1(Digest::Sha256),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PKCS1_SHA256
);
sig_alg!(
    RSA_PKCS1_SHA384,
    Kind::RsaPkcs1(Digest::Sha384),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PKCS1_SHA384
);
sig_alg!(
    RSA_PKCS1_SHA512,
    Kind::RsaPkcs1(Digest::Sha512),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PKCS1_SHA512
);
sig_alg!(
    RSA_PSS_SHA256,
    Kind::RsaPss(Digest::Sha256),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA256
);
sig_alg!(
    RSA_PSS_SHA384,
    Kind::RsaPss(Digest::Sha384),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA384
);
sig_alg!(
    RSA_PSS_SHA512,
    Kind::RsaPss(Digest::Sha512),
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA512
);

static SUPPORTED_SIG_ALGS: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[
        &ECDSA_P256_SHA256,
        &ECDSA_P256_SHA384,
        &ECDSA_P384_SHA384,
        &ECDSA_P384_SHA256,
        &RSA_PKCS1_SHA256,
        &RSA_PKCS1_SHA384,
        &RSA_PKCS1_SHA512,
        &RSA_PSS_SHA256,
        &RSA_PSS_SHA384,
        &RSA_PSS_SHA512,
    ],
    mapping: &[
        (
            SignatureScheme::ECDSA_NISTP256_SHA256,
            &[&ECDSA_P256_SHA256, &ECDSA_P384_SHA256],
        ),
        (
            SignatureScheme::ECDSA_NISTP384_SHA384,
            &[&ECDSA_P384_SHA384, &ECDSA_P256_SHA384],
        ),
        (SignatureScheme::RSA_PSS_SHA512, &[&RSA_PSS_SHA512]),
        (SignatureScheme::RSA_PSS_SHA384, &[&RSA_PSS_SHA384]),
        (SignatureScheme::RSA_PSS_SHA256, &[&RSA_PSS_SHA256]),
        (SignatureScheme::RSA_PKCS1_SHA512, &[&RSA_PKCS1_SHA512]),
        (SignatureScheme::RSA_PKCS1_SHA384, &[&RSA_PKCS1_SHA384]),
        (SignatureScheme::RSA_PKCS1_SHA256, &[&RSA_PKCS1_SHA256]),
    ],
};
