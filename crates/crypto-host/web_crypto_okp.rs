//! RFC 8032/7748 operations and RFC 8410 formats, using library primitives.
use base64ct::{Base64UrlUnpadded, Encoding};
use ed25519_dalek::Signer;
use pkcs8::der::{
    asn1::{BitStringRef, OctetStringRef},
    Decode, Encode,
};
use zeroize::Zeroizing;

pub(super) enum Key {
    Ed {
        secret: Option<ed25519_dalek::SigningKey>,
        public: [u8; 32],
        verifier: Option<ed25519_dalek::VerifyingKey>,
    },
    X {
        secret: Option<x25519_dalek::StaticSecret>,
        public: x25519_dalek::PublicKey,
    },
}
#[derive(serde::Deserialize)]
struct Jwk<'a> {
    #[serde(borrow)]
    kty: &'a str,
    crv: &'a str,
    x: &'a str,
    d: Option<&'a str>,
    alg: Option<&'a str>,
}
#[derive(serde::Serialize)]
struct Export<'a> {
    crv: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    d: Option<&'a str>,
    kty: &'a str,
    x: &'a str,
}
fn decode(s: &str) -> Result<Zeroizing<[u8; 32]>, i32> {
    let mut b = Zeroizing::new([0; 32]);
    if Base64UrlUnpadded::decode(s, b.as_mut())
        .map_err(|_| 30)?
        .len()
        != 32
    {
        return Err(30);
    }
    Ok(b)
}
fn oid(ed: bool) -> pkcs8::ObjectIdentifier {
    pkcs8::ObjectIdentifier::new_unwrap(if ed { "1.3.101.112" } else { "1.3.101.110" })
}
impl Key {
    pub fn create(kind: u8, format: u8, data: &[u8], generate: bool) -> Result<Self, i32> {
        let ed = kind == 14;
        let mut seed = None;
        let mut public = None;
        if generate {
            let mut b = Zeroizing::new([0; 32]);
            getrandom::fill(b.as_mut()).map_err(|_| 3)?;
            seed = Some(b)
        } else {
            match format {
                0 => public = Some(<[u8; 32]>::try_from(data).map_err(|_| 30)?),
                1 => {
                    let info =
                        pkcs8::spki::SubjectPublicKeyInfoRef::from_der(data).map_err(|_| 30)?;
                    if info.algorithm.oid != oid(ed) || info.algorithm.parameters.is_some() {
                        return Err(30);
                    }
                    public = Some(
                        info.subject_public_key
                            .as_bytes()
                            .ok_or(30)?
                            .try_into()
                            .map_err(|_| 30)?,
                    );
                }
                2 => {
                    let info = pkcs8::PrivateKeyInfoRef::from_der(data).map_err(|_| 30)?;
                    if info.algorithm.oid != oid(ed)
                        || info.algorithm.parameters.is_some()
                        || info.public_key.is_some()
                    {
                        return Err(30);
                    }
                    let inner =
                        <&OctetStringRef>::from_der(info.private_key.as_bytes()).map_err(|_| 30)?;
                    seed = Some(Zeroizing::new(inner.as_bytes().try_into().map_err(|_| 30)?));
                }
                3 => {
                    let j: Jwk = serde_json::from_slice(data).map_err(|_| 30)?;
                    if j.kty != "OKP"
                        || j.crv != if ed { "Ed25519" } else { "X25519" }
                        || ed && j.alg.is_some_and(|a| a != "Ed25519" && a != "EdDSA")
                    {
                        return Err(30);
                    }
                    public = Some(*decode(j.x)?);
                    if let Some(d) = j.d {
                        seed = Some(decode(d)?)
                    }
                }
                _ => return Err(28),
            }
        }
        if ed {
            let secret = seed
                .as_ref()
                .map(|s| ed25519_dalek::SigningKey::from_bytes(s));
            let actual = secret.as_ref().map(|s| s.verifying_key().to_bytes());
            if public.is_some() && actual.is_some() && public != actual {
                return Err(30);
            }
            let public = actual.or(public).ok_or(30)?;
            let verifier = ed25519_dalek::VerifyingKey::from_bytes(&public)
                .ok()
                .filter(|v| v.to_edwards().compress().as_bytes() == &public);
            Ok(Self::Ed {
                secret,
                public,
                verifier,
            })
        } else {
            let secret = seed.as_ref().map(|s| x25519_dalek::StaticSecret::from(**s));
            let actual = secret
                .as_ref()
                .map(|s| x25519_dalek::PublicKey::from(s).to_bytes());
            if public.is_some() && actual.is_some() && public != actual {
                return Err(30);
            }
            let public = x25519_dalek::PublicKey::from(actual.or(public).ok_or(30)?);
            Ok(Self::X { secret, public })
        }
    }
    pub fn public_copy(&self) -> Self {
        match self {
            Self::Ed {
                public, verifier, ..
            } => Self::Ed {
                secret: None,
                public: *public,
                verifier: *verifier,
            },
            Self::X { public, .. } => Self::X {
                secret: None,
                public: *public,
            },
        }
    }
    pub fn private(&self) -> bool {
        match self {
            Self::Ed { secret, .. } => secret.is_some(),
            Self::X { secret, .. } => secret.is_some(),
        }
    }
    pub fn sign(&self, data: &[u8], out: &mut [u8; 132]) -> Result<usize, i32> {
        if let Self::Ed {
            secret: Some(s), ..
        } = self
        {
            out[..64].copy_from_slice(&s.sign(data).to_bytes());
            Ok(64)
        } else {
            Err(29)
        }
    }
    pub fn verify(&self, data: &[u8], signature: &[u8]) -> Result<bool, i32> {
        if let Self::Ed {
            secret: None,
            verifier,
            ..
        } = self
        {
            Ok(verifier.as_ref().is_some_and(|v| {
                ed25519_dalek::Signature::from_slice(signature)
                    .is_ok_and(|s| v.verify_strict(data, &s).is_ok())
            }))
        } else {
            Err(29)
        }
    }
    pub fn derive(&self, peer: &Self) -> Result<Zeroizing<Vec<u8>>, i32> {
        if let (
            Self::X {
                secret: Some(s), ..
            },
            Self::X {
                secret: None,
                public,
            },
        ) = (self, peer)
        {
            let d = s.diffie_hellman(public);
            if !d.was_contributory() {
                return Err(3);
            }
            Ok(Zeroizing::new(d.as_bytes().to_vec()))
        } else {
            Err(29)
        }
    }
    pub fn export(&self, format: u8) -> Result<Zeroizing<Vec<u8>>, i32> {
        let (ed, public, secret) = match self {
            Self::Ed { secret, public, .. } => (
                true,
                *public,
                secret.as_ref().map(|s| Zeroizing::new(s.to_bytes())),
            ),
            Self::X { secret, public } => (
                false,
                public.to_bytes(),
                secret.as_ref().map(|s| Zeroizing::new(s.to_bytes())),
            ),
        };
        let algorithm = pkcs8::AlgorithmIdentifierRef {
            oid: oid(ed),
            parameters: None,
        };
        match format {
            0 => {
                if secret.is_some() {
                    return Err(29);
                }
                Ok(Zeroizing::new(public.to_vec()))
            }
            1 => {
                if secret.is_some() {
                    return Err(29);
                }
                let info = pkcs8::spki::SubjectPublicKeyInfoRef {
                    algorithm,
                    subject_public_key: BitStringRef::from_bytes(&public).map_err(|_| 3)?,
                };
                Ok(Zeroizing::new(info.to_der().map_err(|_| 3)?))
            }
            2 => {
                let s = secret.as_ref().ok_or(29)?;
                let inner = Zeroizing::new(
                    OctetStringRef::new(s.as_ref())
                        .map_err(|_| 3)?
                        .to_der()
                        .map_err(|_| 3)?,
                );
                let info: pkcs8::PrivateKeyInfoRef<'_> = pkcs8::PrivateKeyInfo::new(
                    algorithm,
                    OctetStringRef::new(&inner).map_err(|_| 3)?,
                );
                Ok(Zeroizing::new(info.to_der().map_err(|_| 3)?))
            }
            3 => {
                let d = secret
                    .as_ref()
                    .map(|s| Zeroizing::new(Base64UrlUnpadded::encode_string(s.as_ref())));
                let x = Base64UrlUnpadded::encode_string(&public);
                let j = Export {
                    crv: if ed { "Ed25519" } else { "X25519" },
                    d: d.as_ref().map(|s| s.as_str()),
                    kty: "OKP",
                    x: &x,
                };
                Ok(Zeroizing::new(serde_json::to_vec(&j).map_err(|_| 3)?))
            }
            _ => Err(28),
        }
    }
}
