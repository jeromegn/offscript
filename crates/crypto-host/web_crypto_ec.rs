//! Parsed, store-owned NIST keys. All group/scalar/DER operations are library calls.
#[path = "web_crypto_okp.rs"]
mod okp;
#[path = "web_crypto_rsa.rs"]
mod rsa;
use base64ct::{Base64UrlUnpadded, Encoding};
use p256::ecdsa::signature::hazmat::{PrehashVerifier, RandomizedPrehashSigner};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::elliptic_curve::Generate;
use pkcs8::der::Decode;
use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use zeroize::Zeroizing;

pub(super) enum Material {
    Okp(okp::Key),
    Rsa(rsa::Key),
    P256 {
        secret: Option<p256::SecretKey>,
        public: p256::PublicKey,
        signer: Option<p256::ecdsa::SigningKey>,
        verifier: p256::ecdsa::VerifyingKey,
    },
    P384 {
        secret: Option<p384::SecretKey>,
        public: p384::PublicKey,
        signer: Option<p384::ecdsa::SigningKey>,
        verifier: p384::ecdsa::VerifyingKey,
    },
    P521 {
        secret: Option<p521::SecretKey>,
        public: p521::PublicKey,
        signer: Option<p521::ecdsa::SigningKey>,
        verifier: p521::ecdsa::VerifyingKey,
    },
}
#[derive(serde::Deserialize)]
struct Jwk<'a> {
    #[serde(borrow)]
    kty: &'a str,
    crv: &'a str,
    x: &'a str,
    y: &'a str,
    d: Option<&'a str>,
    alg: Option<&'a str>,
}
#[derive(serde::Serialize)]
struct ExportJwk<'a> {
    crv: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    d: Option<&'a str>,
    kty: &'a str,
    x: &'a str,
    y: &'a str,
}
fn decode(s: &str, n: usize) -> Result<Zeroizing<Vec<u8>>, i32> {
    let mut b = Zeroizing::new(vec![0; n]);
    let k = Base64UrlUnpadded::decode(s, &mut b).map_err(|_| 30)?.len();
    if k != n {
        return Err(30);
    }
    Ok(b)
}
impl Material {
    pub fn create(
        curve: u8,
        kind: u8,
        format: u32,
        data: &[u8],
        generate: bool,
    ) -> Result<Self, i32> {
        if kind >= 16 {
            return Ok(Self::Rsa(rsa::Key::create(format, data, generate)?));
        }
        if kind >= 14 {
            return Ok(Self::Okp(okp::Key::create(
                kind,
                format as u8,
                data,
                generate,
            )?));
        }
        macro_rules! make {
            ($c:ident,$v:ident,$name:expr,$n:expr,$alg:expr) => {{
                let mut secret = None;
                let public = if generate {
                    let s = $c::SecretKey::try_generate_from_rng(&mut getrandom::SysRng)
                        .map_err(|_| 3)?;
                    let p = s.public_key();
                    secret = Some(s);
                    p
                } else {
                    match format {
                        0 => $c::PublicKey::from_sec1_bytes(data).map_err(|_| 30)?,
                        1 => $c::PublicKey::from_public_key_der(data).map_err(|_| 30)?,
                        2 => {
                            let info = pkcs8::PrivateKeyInfoRef::from_der(data).map_err(|_| 30)?;
                            let inner = sec1::EcPrivateKey::from_der(info.private_key.as_bytes())
                                .map_err(|_| 30)?;
                            if info.public_key.is_some() || inner.private_key.len() != $n {
                                return Err(30);
                            }
                            let s = $c::SecretKey::from_pkcs8_der(data).map_err(|_| 30)?;
                            let p = s.public_key();
                            secret = Some(s);
                            p
                        }
                        3 => {
                            let j: Jwk = serde_json::from_slice(data).map_err(|_| 30)?;
                            if j.kty != "EC"
                                || j.crv != $name
                                || kind == 12 && j.alg.is_some_and(|a| a != $alg)
                            {
                                return Err(30);
                            }
                            let x = decode(j.x, $n)?;
                            let y = decode(j.y, $n)?;
                            let mut point = vec![4];
                            point.extend_from_slice(&x);
                            point.extend_from_slice(&y);
                            let p = $c::PublicKey::from_sec1_bytes(&point).map_err(|_| 30)?;
                            if let Some(d) = j.d {
                                let b = decode(d, $n)?;
                                let s = $c::SecretKey::from_slice(&b).map_err(|_| 30)?;
                                if s.public_key() != p {
                                    return Err(30);
                                }
                                secret = Some(s)
                            }
                            p
                        }
                        _ => return Err(28),
                    }
                };
                let signer = if kind == 12 {
                    secret
                        .as_ref()
                        .map(|s| {
                            let b = Zeroizing::new(s.to_bytes());
                            $c::ecdsa::SigningKey::from_slice(&b).map_err(|_| 30)
                        })
                        .transpose()?
                } else {
                    None
                };
                let verifier = $c::ecdsa::VerifyingKey::from_sec1_bytes(
                    public.to_sec1_point(false).as_bytes(),
                )
                .map_err(|_| 30)?;
                Ok(Self::$v {
                    secret,
                    public,
                    signer,
                    verifier,
                })
            }};
        }
        match curve {
            1 => make!(p256, P256, "P-256", 32, "ES256"),
            2 => make!(p384, P384, "P-384", 48, "ES384"),
            3 => make!(p521, P521, "P-521", 66, "ES512"),
            _ => Err(28),
        }
    }
    pub fn public_copy(&self) -> Self {
        match self {
            Self::Okp(k) => Self::Okp(k.public_copy()),
            Self::Rsa(k) => Self::Rsa(k.public_copy()),
            Self::P256 {
                public, verifier, ..
            } => Self::P256 {
                secret: None,
                public: *public,
                signer: None,
                verifier: *verifier,
            },
            Self::P384 {
                public, verifier, ..
            } => Self::P384 {
                secret: None,
                public: *public,
                signer: None,
                verifier: *verifier,
            },
            Self::P521 {
                public, verifier, ..
            } => Self::P521 {
                secret: None,
                public: *public,
                signer: None,
                verifier: verifier.clone(),
            },
        }
    }
    pub fn private(&self) -> bool {
        match self {
            Self::Okp(k) => k.private(),
            Self::Rsa(k) => k.private(),
            Self::P256 { secret, .. } => secret.is_some(),
            Self::P384 { secret, .. } => secret.is_some(),
            Self::P521 { secret, .. } => secret.is_some(),
        }
    }
    pub fn sign(&self, hash: u8, data: &[u8], out: &mut [u8; 132]) -> Result<usize, i32> {
        if let Self::Okp(k) = self {
            return k.sign(data, out);
        }
        let mut d = [0; 64];
        let n = super::hash(hash, data, &mut d)?;
        let min = match self {
            Self::Okp(_) | Self::Rsa(_) => return Err(29),
            Self::P256 { .. } => 16,
            Self::P384 { .. } => 24,
            Self::P521 { .. } => 33,
        };
        let mut padded = [0; 64];
        let digest = if n < min {
            padded[min - n..min].copy_from_slice(&d[..n]);
            &padded[..min]
        } else {
            &d[..n]
        };
        macro_rules! s {
            ($key:expr,$t:ty) => {{
                let k = $key.as_ref().ok_or(29)?;
                let sig: $t = k
                    .sign_prehash_with_rng(&mut getrandom::SysRng, digest)
                    .map_err(|_| 3)?;
                let bytes = sig.to_bytes();
                out[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }};
        }
        match self {
            Self::Okp(_) | Self::Rsa(_) => Err(29),
            Self::P256 { signer, .. } => s!(signer, p256::ecdsa::Signature),
            Self::P384 { signer, .. } => s!(signer, p384::ecdsa::Signature),
            Self::P521 { signer, .. } => s!(signer, p521::ecdsa::Signature),
        }
    }
    pub fn verify(&self, hash: u8, data: &[u8], signature: &[u8]) -> Result<bool, i32> {
        if let Self::Okp(k) = self {
            return k.verify(data, signature);
        }
        if self.private() {
            return Err(29);
        }
        let mut d = [0; 64];
        let n = super::hash(hash, data, &mut d)?;
        let min = match self {
            Self::Okp(_) | Self::Rsa(_) => return Err(29),
            Self::P256 { .. } => 16,
            Self::P384 { .. } => 24,
            Self::P521 { .. } => 33,
        };
        let mut padded = [0; 64];
        let digest = if n < min {
            padded[min - n..min].copy_from_slice(&d[..n]);
            &padded[..min]
        } else {
            &d[..n]
        };
        macro_rules! v {
            ($k:expr,$t:ty) => {{
                Ok(
                    <$t>::from_slice(signature)
                        .is_ok_and(|s| $k.verify_prehash(digest, &s).is_ok()),
                )
            }};
        }
        match self {
            Self::Okp(_) | Self::Rsa(_) => Err(29),
            Self::P256 { verifier, .. } => v!(verifier, p256::ecdsa::Signature),
            Self::P384 { verifier, .. } => v!(verifier, p384::ecdsa::Signature),
            Self::P521 { verifier, .. } => v!(verifier, p521::ecdsa::Signature),
        }
    }
    pub fn derive(&self, peer: &Self) -> Result<Zeroizing<Vec<u8>>, i32> {
        macro_rules! dh {
            ($s:expr,$p:expr,$c:ident) => {{
                let s = $s.as_ref().ok_or(29)?;
                let d = $c::ecdh::diffie_hellman(s.to_nonzero_scalar(), $p.as_affine());
                Ok(Zeroizing::new(d.raw_secret_bytes().to_vec()))
            }};
        }
        match (self, peer) {
            (Self::Okp(a), Self::Okp(b)) => a.derive(b),
            (
                Self::P256 { secret, .. },
                Self::P256 {
                    secret: None,
                    public,
                    ..
                },
            ) => dh!(secret, public, p256),
            (
                Self::P384 { secret, .. },
                Self::P384 {
                    secret: None,
                    public,
                    ..
                },
            ) => dh!(secret, public, p384),
            (
                Self::P521 { secret, .. },
                Self::P521 {
                    secret: None,
                    public,
                    ..
                },
            ) => dh!(secret, public, p521),
            _ => Err(29),
        }
    }
    pub fn extra_charge(&self) -> usize {
        if let Self::Rsa(k) = self {
            k.charge()
        } else {
            0
        }
    }
    pub fn export(&self, format: u8) -> Result<Zeroizing<Vec<u8>>, i32> {
        if let Self::Okp(k) = self {
            return k.export(format);
        }
        if let Self::Rsa(k) = self {
            return k.export(format);
        }
        macro_rules! export {
            ($s:expr,$p:expr,$name:expr) => {{
                match format {
                    0 => {
                        if $s.is_some() {
                            return Err(29);
                        }
                        Ok(Zeroizing::new($p.to_sec1_point(false).as_bytes().to_vec()))
                    }
                    1 => {
                        if $s.is_some() {
                            return Err(29);
                        }
                        Ok(Zeroizing::new(
                            $p.to_public_key_der().map_err(|_| 3)?.as_bytes().to_vec(),
                        ))
                    }
                    2 => {
                        let s = $s.as_ref().ok_or(29)?;
                        Ok(Zeroizing::new(
                            s.to_pkcs8_der().map_err(|_| 3)?.as_bytes().to_vec(),
                        ))
                    }
                    3 => {
                        let point = $p.to_sec1_point(false);
                        let d = $s.as_ref().map(|s| {
                            let b = Zeroizing::new(s.to_bytes());
                            Zeroizing::new(Base64UrlUnpadded::encode_string(&b))
                        });
                        let x = Base64UrlUnpadded::encode_string(point.x().ok_or(3)?);
                        let y = Base64UrlUnpadded::encode_string(point.y().ok_or(3)?);
                        let j = ExportJwk {
                            crv: $name,
                            d: d.as_ref().map(|s| s.as_str()),
                            kty: "EC",
                            x: &x,
                            y: &y,
                        };
                        Ok(Zeroizing::new(serde_json::to_vec(&j).map_err(|_| 3)?))
                    }
                    _ => Err(28),
                }
            }};
        }
        match self {
            Self::Okp(_) | Self::Rsa(_) => Err(29),
            Self::P256 { secret, public, .. } => export!(secret, public, "P-256"),
            Self::P384 { secret, public, .. } => export!(secret, public, "P-384"),
            Self::P521 { secret, public, .. } => export!(secret, public, "P-521"),
        }
    }
}
