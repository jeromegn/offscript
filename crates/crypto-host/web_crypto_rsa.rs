//! RSA 0.10's patched constant-time private operations, with explicit OS blinding.
use ::rsa::{
    traits::{PrivateKeyParts, PublicKeyParts},
    BoxedUint, Oaep, Pkcs1v15Sign, PrivateKey, Pss, PublicKey,
};
use base64ct::{Base64UrlUnpadded, Encoding};
use pkcs8::{der::Decode, DecodePublicKey, EncodePrivateKey, EncodePublicKey};
use zeroize::Zeroizing;
const MAX_BITS: usize = 8192;
pub(crate) struct Key {
    secret: Option<PrivateKey>,
    public: PublicKey,
}
#[derive(serde::Deserialize)]
struct Jwk<'a> {
    #[serde(borrow)]
    kty: &'a str,
    n: &'a str,
    e: &'a str,
    d: Option<&'a str>,
    p: Option<&'a str>,
    q: Option<&'a str>,
    dp: Option<&'a str>,
    dq: Option<&'a str>,
    qi: Option<&'a str>,
}
#[derive(serde::Serialize)]
struct Export<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    d: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dp: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dq: Option<&'a str>,
    e: &'a str,
    kty: &'a str,
    n: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    p: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    q: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qi: Option<&'a str>,
}
fn decoded(s: &str) -> Result<Zeroizing<Vec<u8>>, i32> {
    if s.len() > ((MAX_BITS / 8 + 2) * 4 / 3 + 4) {
        return Err(30);
    }
    let b = Zeroizing::new(Base64UrlUnpadded::decode_vec(s).map_err(|_| 30)?);
    if b.is_empty() || b.len() > 1 && b[0] == 0 {
        return Err(30);
    }
    Ok(b)
}
fn public_int(b: &[u8]) -> Result<BoxedUint, i32> {
    if b.is_empty() || b.len() > MAX_BITS / 8 {
        return Err(30);
    }
    Ok(BoxedUint::from_be_slice_vartime(b))
}
fn private_int(b: &[u8], bits: u32) -> Result<BoxedUint, i32> {
    BoxedUint::from_be_slice(b, bits).map_err(|_| 30)
}
fn private(
    n: &[u8],
    e: &[u8],
    d: &[u8],
    p: &[u8],
    q: &[u8],
    dp: &[u8],
    dq: &[u8],
    qi: &[u8],
) -> Result<PrivateKey, i32> {
    let n = public_int(n)?;
    let e = public_int(e)?;
    let bits = n.bits_precision();
    if !(1024..=MAX_BITS).contains(&(n.bit_width_vartime() as usize)) {
        return Err(30);
    }
    let dp = Zeroizing::new(private_int(dp, bits)?);
    let dq = Zeroizing::new(private_int(dq, bits)?);
    let qi = Zeroizing::new(private_int(qi, bits)?);
    // Public-modulus-width precision also supports unbalanced imported factors.
    let key = PrivateKey::from_components_with_wide_primes(
        n,
        e,
        private_int(d, bits)?,
        vec![private_int(p, bits)?, private_int(q, bits)?],
    )
    .map_err(|_| 30)?;
    let actual = Zeroizing::new(key.qinv().ok_or(30)?.retrieve());
    if key.dp() != Some(&*dp) || key.dq() != Some(&*dq) || *actual != *qi {
        return Err(30);
    }
    Ok(key)
}
impl Key {
    pub fn create(format: u32, data: &[u8], generate: bool) -> Result<Self, i32> {
        if data.len() > 32768 {
            return Err(30);
        }
        let mut secret = None;
        let public = if generate {
            let bits = format as usize;
            if !(1024..=MAX_BITS).contains(&bits) {
                return Err(3);
            }
            let e = public_int(data).map_err(|_| 3)?;
            if e < BoxedUint::from(3u32)
                || e > BoxedUint::from(PublicKey::MAX_PUB_EXPONENT)
                || data.last().is_none_or(|v| v & 1 == 0)
            {
                return Err(3);
            }
            let k = PrivateKey::new_with_exp(&mut getrandom::SysRng, bits, e).map_err(|_| 3)?;
            let p = k.to_public_key();
            secret = Some(k);
            p
        } else {
            match format {
                1 => {
                    let info =
                        pkcs8::spki::SubjectPublicKeyInfoRef::from_der(data).map_err(|_| 30)?;
                    if info.algorithm.oid != ::rsa::pkcs1::ALGORITHM_OID
                        || info.algorithm.parameters != Some(pkcs8::der::asn1::Null.into())
                    {
                        return Err(30);
                    }
                    PublicKey::from_public_key_der(data).map_err(|_| 30)?
                }
                2 => {
                    let info = pkcs8::PrivateKeyInfoRef::from_der(data).map_err(|_| 30)?;
                    if info.algorithm.oid != ::rsa::pkcs1::ALGORITHM_OID
                        || info.algorithm.parameters != Some(pkcs8::der::asn1::Null.into())
                        || info.public_key.is_some()
                    {
                        return Err(30);
                    }
                    let k = ::rsa::pkcs1::RsaPrivateKeyRef::from_der(info.private_key.as_bytes())
                        .map_err(|_| 30)?;
                    if k.other_prime_infos.is_some() {
                        return Err(30);
                    }
                    let k = private(
                        k.modulus.as_bytes(),
                        k.public_exponent.as_bytes(),
                        k.private_exponent.as_bytes(),
                        k.prime1.as_bytes(),
                        k.prime2.as_bytes(),
                        k.exponent1.as_bytes(),
                        k.exponent2.as_bytes(),
                        k.coefficient.as_bytes(),
                    )?;
                    let p = k.to_public_key();
                    secret = Some(k);
                    p
                }
                3 => {
                    let j: Jwk = serde_json::from_slice(data).map_err(|_| 30)?;
                    if j.kty != "RSA" {
                        return Err(30);
                    }
                    let n = decoded(j.n)?;
                    let e = decoded(j.e)?;
                    if let Some(d) = j.d {
                        let d = decoded(d)?;
                        let p = decoded(j.p.ok_or(30)?)?;
                        let q = decoded(j.q.ok_or(30)?)?;
                        let dp = decoded(j.dp.ok_or(30)?)?;
                        let dq = decoded(j.dq.ok_or(30)?)?;
                        let qi = decoded(j.qi.ok_or(30)?)?;
                        let k = private(&n, &e, &d, &p, &q, &dp, &dq, &qi)?;
                        let public = k.to_public_key();
                        secret = Some(k);
                        public
                    } else {
                        PublicKey::new(public_int(&n)?, public_int(&e)?).map_err(|_| 30)?
                    }
                }
                _ => return Err(28),
            }
        };
        if !(1024..=MAX_BITS).contains(&(public.n().bit_width() as usize)) {
            return Err(30);
        }
        Ok(Self { secret, public })
    }
    pub fn public_copy(&self) -> Self {
        Self {
            secret: None,
            public: self.public.clone(),
        }
    }
    pub fn private(&self) -> bool {
        self.secret.is_some()
    }
    pub fn bits(&self) -> u32 {
        self.public.n().bit_width()
    }
    pub fn exponent(&self) -> Box<[u8]> {
        self.public.e_bytes()
    }
    pub fn charge(&self) -> usize {
        self.public.size() * 64
    }
    pub fn sign(&self, kind: u8, hash: u8, salt: u32, data: &[u8]) -> Result<Vec<u8>, i32> {
        let key = self.secret.as_ref().ok_or(29)?;
        let mut d = [0; 64];
        let n = super::super::hash(hash, data, &mut d)?;
        if kind == 17 && salt as usize > ((self.bits() as usize - 1 + 7) / 8).saturating_sub(n + 2)
        {
            return Err(3);
        }
        macro_rules! sign {
            ($h:ty) => {
                if kind == 16 {
                    key.sign_with_rng(&mut getrandom::SysRng, Pkcs1v15Sign::new::<$h>(), &d[..n])
                } else {
                    key.sign_with_rng(
                        &mut getrandom::SysRng,
                        Pss::<$h>::new_with_salt(salt as usize),
                        &d[..n],
                    )
                }
                .map_err(|_| 3)
            };
        }
        match hash {
            1 => sign!(sha1_crypto::Sha1),
            2 => sign!(sha2_crypto::Sha256),
            3 => sign!(sha2_crypto::Sha384),
            4 => sign!(sha2_crypto::Sha512),
            _ => Err(28),
        }
    }
    pub fn verify(
        &self,
        kind: u8,
        hash: u8,
        salt: u32,
        data: &[u8],
        sig: &[u8],
    ) -> Result<bool, i32> {
        if self.secret.is_some() {
            return Err(29);
        }
        let mut d = [0; 64];
        let n = super::super::hash(hash, data, &mut d)?;
        if kind == 17 && salt as usize > ((self.bits() as usize - 1 + 7) / 8).saturating_sub(n + 2)
        {
            return Ok(false);
        }
        macro_rules! verify {
            ($h:ty) => {
                Ok(if kind == 16 {
                    self.public.verify(Pkcs1v15Sign::new::<$h>(), &d[..n], sig)
                } else {
                    self.public
                        .verify(Pss::<$h>::new_with_salt(salt as usize), &d[..n], sig)
                }
                .is_ok())
            };
        }
        match hash {
            1 => verify!(sha1_crypto::Sha1),
            2 => verify!(sha2_crypto::Sha256),
            3 => verify!(sha2_crypto::Sha384),
            4 => verify!(sha2_crypto::Sha512),
            _ => Err(28),
        }
    }
    pub fn crypt(
        &self,
        hash: u8,
        decrypt: bool,
        data: &[u8],
        label: &[u8],
        out: &mut [u8],
    ) -> Result<usize, i32> {
        macro_rules! crypt {
            ($h:ty) => {{
                let padding = Oaep::<$h>::new_with_label(label.to_vec());
                let result = if decrypt {
                    self.secret.as_ref().ok_or(29)?.decrypt_blinded(
                        &mut getrandom::SysRng,
                        padding,
                        data,
                    )
                } else {
                    if self.secret.is_some() {
                        return Err(29);
                    }
                    self.public.encrypt(&mut getrandom::SysRng, padding, data)
                }
                .map_err(|_| 3)?;
                let result = Zeroizing::new(result);
                let n = result.len();
                out.get_mut(..n).ok_or(3)?.copy_from_slice(&result);
                Ok(n)
            }};
        }
        match hash {
            1 => crypt!(sha1_crypto::Sha1),
            2 => crypt!(sha2_crypto::Sha256),
            3 => crypt!(sha2_crypto::Sha384),
            4 => crypt!(sha2_crypto::Sha512),
            _ => Err(28),
        }
    }
    pub fn export(&self, format: u8) -> Result<Zeroizing<Vec<u8>>, i32> {
        match format {
            1 => {
                if self.secret.is_some() {
                    return Err(29);
                }
                Ok(Zeroizing::new(
                    self.public
                        .to_public_key_der()
                        .map_err(|_| 3)?
                        .as_bytes()
                        .to_vec(),
                ))
            }
            2 => Ok(Zeroizing::new(
                self.secret
                    .as_ref()
                    .ok_or(29)?
                    .to_pkcs8_der()
                    .map_err(|_| 3)?
                    .as_bytes()
                    .to_vec(),
            )),
            3 => {
                let n = Base64UrlUnpadded::encode_string(&self.public.n_bytes());
                let e = Base64UrlUnpadded::encode_string(&self.public.e_bytes());
                fn enc(x: &BoxedUint) -> Zeroizing<String> {
                    let b = Zeroizing::new(x.to_be_bytes_trimmed_vartime());
                    Zeroizing::new(Base64UrlUnpadded::encode_string(&b))
                }
                let mut values: [Option<Zeroizing<String>>; 6] = std::array::from_fn(|_| None);
                if let Some(k) = &self.secret {
                    values[0] = Some(enc(k.d()));
                    values[1] = Some(enc(k.dp().ok_or(3)?));
                    values[2] = Some(enc(k.dq().ok_or(3)?));
                    values[3] = Some(enc(k.primes()[0].as_ref()));
                    values[4] = Some(enc(k.primes()[1].as_ref()));
                    values[5] = Some(enc(&Zeroizing::new(k.qinv().ok_or(3)?.retrieve())));
                }
                let get = |i: usize| values[i].as_ref().map(|s| s.as_str());
                let j = Export {
                    d: get(0),
                    dp: get(1),
                    dq: get(2),
                    e: &e,
                    kty: "RSA",
                    n: &n,
                    p: get(3),
                    q: get(4),
                    qi: get(5),
                };
                Ok(Zeroizing::new(serde_json::to_vec(&j).map_err(|_| 3)?))
            }
            _ => Err(28),
        }
    }
}
