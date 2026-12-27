//! Certificate validation uses WebPKI and RustCrypto signature primitives.
extern crate alloc;
use alloc::vec::Vec;
#[cfg(target_arch = "x86")]
use aunivra_tiny_abi::user;
#[cfg(all(test, not(target_arch = "x86")))]
mod user {
    extern crate std;
    pub fn random(out: &mut [u8]) -> Result<usize, i32> {
        use rand_core::RngCore;
        rand_core::OsRng.try_fill_bytes(out).map_err(|_| -1)?;
        Ok(out.len())
    }
    pub fn epoch() -> u32 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap().as_secs() as u32
    }
}
use core::time::Duration;
use core::sync::atomic::{AtomicU8, Ordering};
use embedded_tls::SignatureScheme;
use embedded_tls::blocking::{
    Aes128GcmSha256, CertificateEntryRef, CertificateRef, CertificateVerifyRef, CryptoProvider,
    TlsError, TlsVerifier,
};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use rand_core::{CryptoRng, RngCore};
use rsa::{pkcs1::DecodeRsaPublicKey, traits::PublicKeyParts};
use rustls_pki_types::{
    AlgorithmIdentifier, CertificateDer, InvalidSignature, ServerName,
    SignatureVerificationAlgorithm, UnixTime, alg_id,
};
use sha2::{Digest, Sha256, Sha384, Sha512};

include!(concat!(env!("OUT_DIR"), "/crls.rs"));

pub struct HardwareRng;
static CERT_FAILURE: AtomicU8 = AtomicU8::new(0);

pub fn certificate_error() -> &'static [u8] {
    match CERT_FAILURE.load(Ordering::Relaxed) {
        1 => b"Invalid certificate format",
        2 => b"System clock unavailable",
        3 => b"Certificate expired",
        4 => b"Certificate not valid yet",
        5 => b"Unknown certificate issuer",
        6 => b"Certificate chain rejected",
        7 => b"Certificate name mismatch",
        _ => b"Certificate verification failed",
    }
}

fn certificate_failure(code: u8) -> TlsError {
    CERT_FAILURE.store(code, Ordering::Relaxed);
    TlsError::InvalidCertificate
}
impl CryptoRng for HardwareRng {}
impl RngCore for HardwareRng {
    fn next_u32(&mut self) -> u32 {
        let mut out = [0; 4];
        self.fill_bytes(&mut out);
        u32::from_le_bytes(out)
    }
    fn next_u64(&mut self) -> u64 {
        let mut out = [0; 8];
        self.fill_bytes(&mut out);
        u64::from_le_bytes(out)
    }
    fn fill_bytes(&mut self, out: &mut [u8]) {
        self.try_fill_bytes(out)
            .expect("hardware entropy unavailable");
    }
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), rand_core::Error> {
        for chunk in out.chunks_mut(4096) {
            user::random(chunk).map_err(|_| {
                rand_core::Error::from(
                    core::num::NonZeroU32::new(rand_core::Error::CUSTOM_START).unwrap(),
                )
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum Primitive {
    P256,
    P256Sha384,
    P384Sha256,
    P384,
    Ed,
    Rsa256,
    Rsa384,
    Rsa512,
    Pss256,
    Pss384,
    Pss512,
}

#[derive(Debug)]
struct Algorithm {
    key: AlgorithmIdentifier,
    sig: AlgorithmIdentifier,
    primitive: Primitive,
}

impl SignatureVerificationAlgorithm for Algorithm {
    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        self.key
    }
    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        self.sig
    }
    fn verify_signature(&self, key: &[u8], msg: &[u8], sig: &[u8]) -> Result<(), InvalidSignature> {
        use Primitive::*;
        match self.primitive {
            P256 | P256Sha384 => {
                let key = p256::ecdsa::VerifyingKey::from_sec1_bytes(key)
                    .map_err(|_| InvalidSignature)?;
                let sig = p256::ecdsa::Signature::from_der(sig).map_err(|_| InvalidSignature)?;
                let r = if matches!(self.primitive, P256) {
                    key.verify_prehash(&Sha256::digest(msg), &sig)
                } else {
                    key.verify_prehash(&Sha384::digest(msg), &sig)
                };
                r.map_err(|_| InvalidSignature)
            }
            P384Sha256 | P384 => {
                let key = p384::ecdsa::VerifyingKey::from_sec1_bytes(key)
                    .map_err(|_| InvalidSignature)?;
                let sig = p384::ecdsa::Signature::from_der(sig).map_err(|_| InvalidSignature)?;
                let r = if matches!(self.primitive, P384) {
                    key.verify_prehash(&Sha384::digest(msg), &sig)
                } else {
                    key.verify_prehash(&Sha256::digest(msg), &sig)
                };
                r.map_err(|_| InvalidSignature)
            }
            Ed => {
                let key = ed25519_dalek::VerifyingKey::from_bytes(
                    key.try_into().map_err(|_| InvalidSignature)?,
                )
                .map_err(|_| InvalidSignature)?;
                let sig =
                    ed25519_dalek::Signature::from_slice(sig).map_err(|_| InvalidSignature)?;
                key.verify_strict(msg, &sig).map_err(|_| InvalidSignature)
            }
            primitive => {
                if key.len() > 1100 {
                    return Err(InvalidSignature);
                }
                let key = rsa::PublicKey::from_pkcs1_der(key).map_err(|_| InvalidSignature)?;
                if !(2048..=8192).contains(&key.n().bit_width())
                    || key.e().bit_width() > 33
                    || sig.len() != key.size()
                {
                    return Err(InvalidSignature);
                }
                let result = match primitive {
                    Rsa256 => key.verify(
                        rsa::Pkcs1v15Sign::new::<Sha256>(),
                        &Sha256::digest(msg),
                        sig,
                    ),
                    Rsa384 => key.verify(
                        rsa::Pkcs1v15Sign::new::<Sha384>(),
                        &Sha384::digest(msg),
                        sig,
                    ),
                    Rsa512 => key.verify(
                        rsa::Pkcs1v15Sign::new::<Sha512>(),
                        &Sha512::digest(msg),
                        sig,
                    ),
                    Pss256 => key.pss_verify::<Sha256>(msg, sig),
                    Pss384 => key.pss_verify::<Sha384>(msg, sig),
                    Pss512 => key.pss_verify::<Sha512>(msg, sig),
                    _ => return Err(InvalidSignature),
                };
                result.map_err(|_| InvalidSignature)
            }
        }
    }
}

macro_rules! algorithm {
    ($name:ident,$key:ident,$sig:ident,$primitive:ident) => {
        static $name: Algorithm = Algorithm {
            key: alg_id::$key,
            sig: alg_id::$sig,
            primitive: Primitive::$primitive,
        };
    };
}
algorithm!(EC256, ECDSA_P256, ECDSA_SHA256, P256);
algorithm!(EC256_384, ECDSA_P256, ECDSA_SHA384, P256Sha384);
algorithm!(EC384_256, ECDSA_P384, ECDSA_SHA256, P384Sha256);
algorithm!(EC384, ECDSA_P384, ECDSA_SHA384, P384);
algorithm!(ED, ED25519, ED25519, Ed);
algorithm!(RSA256, RSA_ENCRYPTION, RSA_PKCS1_SHA256, Rsa256);
algorithm!(RSA384, RSA_ENCRYPTION, RSA_PKCS1_SHA384, Rsa384);
algorithm!(RSA512, RSA_ENCRYPTION, RSA_PKCS1_SHA512, Rsa512);
algorithm!(PSS256, RSA_ENCRYPTION, RSA_PSS_SHA256, Pss256);
algorithm!(PSS384, RSA_ENCRYPTION, RSA_PSS_SHA384, Pss384);
algorithm!(PSS512, RSA_ENCRYPTION, RSA_PSS_SHA512, Pss512);
static ALGORITHMS: &[&dyn SignatureVerificationAlgorithm] = &[
    &EC256, &EC256_384, &EC384_256, &EC384, &ED, &RSA256, &RSA384, &RSA512, &PSS256, &PSS384,
    &PSS512,
];

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    struct Socket(std::net::TcpStream);
    #[derive(Debug)]
    struct SocketError;
    impl core::fmt::Display for SocketError {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.write_str("socket error") }
    }
    impl core::error::Error for SocketError {}
    impl embedded_io::Error for SocketError {
        fn kind(&self) -> embedded_io::ErrorKind { embedded_io::ErrorKind::Other }
    }
    impl embedded_io::ErrorType for Socket { type Error = SocketError; }
    impl embedded_io::Read for Socket {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, SocketError> {
            std::io::Read::read(&mut self.0, buf).map_err(|_| SocketError)
        }
    }
    impl embedded_io::Write for Socket {
        fn write(&mut self, buf: &[u8]) -> Result<usize, SocketError> {
            std::io::Write::write(&mut self.0, buf).map_err(|_| SocketError)
        }
        fn flush(&mut self) -> Result<(), SocketError> {
            std::io::Write::flush(&mut self.0).map_err(|_| SocketError)
        }
    }

    #[test]
    #[ignore = "requires public network access"]
    fn live_tls_handshake() {
        use embedded_tls::blocking::{TlsConfig, TlsConnection, TlsContext};
        let host = "www.instagram.com";
        let socket = std::net::TcpStream::connect((host, 443)).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        socket.set_write_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut read = [0; 16640];
        let mut write = [0; 4096];
        let mut tls = TlsConnection::<_, Aes128GcmSha256>::new(Socket(socket), &mut read, &mut write);
        let config = TlsConfig::new().with_server_name(host);
        let result = tls.open(TlsContext::new(&config, Provider::new(host)));
        assert!(result.is_ok(), "{result:?}: {:?}", certificate_error());
    }

    #[test]
    fn instagram_chain_is_valid_at_capture_time() {
        let leaf = CertificateDer::from(&include_bytes!("../../../tests/fixtures/instagram/0.der")[..]);
        let intermediate = CertificateDer::from(&include_bytes!("../../../tests/fixtures/instagram/1.der")[..]);
        let cert = webpki::EndEntityCert::try_from(&leaf).unwrap();
        let time = UnixTime::since_unix_epoch(Duration::from_secs(1_797_768_000));
        cert.verify_for_usage(ALGORITHMS, webpki_roots::TLS_SERVER_ROOTS,
            &[intermediate], time, webpki::KeyUsage::server_auth(), None, None).unwrap();
        cert.verify_is_valid_for_subject_name(&ServerName::try_from("www.instagram.com").unwrap()).unwrap();
        assert!(cert.verify_is_valid_for_subject_name(&ServerName::try_from("evil.example").unwrap()).is_err());
    }

    #[test]
    fn configured_crl_rejects_revoked_certificates() {
        let root = CertificateDer::from(&include_bytes!("../../../tests/fixtures/browser-crl/root.der")[..]);
        let leaf = CertificateDer::from(&include_bytes!("../../../tests/fixtures/browser-crl/leaf.der")[..]);
        let anchor = webpki::anchor_from_trusted_cert(&root).unwrap();
        let cert = webpki::EndEntityCert::try_from(&leaf).unwrap();
        let time = UnixTime::since_unix_epoch(Duration::from_secs(1_800_000_000));
        for (bytes, expected) in [
            (&include_bytes!("../../../tests/fixtures/browser-crl/good.der")[..], true),
            (&include_bytes!("../../../tests/fixtures/browser-crl/revoked.der")[..], false),
        ] {
            let crl: webpki::CertRevocationList<'_> =
                webpki::BorrowedCertRevocationList::from_der(bytes).unwrap().into();
            let refs = [&crl];
            let options = webpki::RevocationOptionsBuilder::new(&refs).unwrap()
                .with_expiration_policy(webpki::ExpirationPolicy::Enforce).build();
            assert_eq!(cert.verify_for_usage(ALGORITHMS, core::slice::from_ref(&anchor),
                &[], time, webpki::KeyUsage::server_auth(), Some(options), None).is_ok(), expected);
        }
    }
}

pub struct Verifier<'a> {
    host: &'a str,
    leaf: Vec<u8>,
    transcript: [u8; 32],
}
impl<'a> Verifier<'a> {
    pub fn new(host: &'a str) -> Self {
        Self {
            host,
            leaf: Vec::new(),
            transcript: [0; 32],
        }
    }
}
impl TlsVerifier<Aes128GcmSha256> for Verifier<'_> {
    fn set_hostname_verification(&mut self, host: &str) -> Result<(), TlsError> {
        if host == self.host {
            Ok(())
        } else {
            Err(TlsError::InvalidCertificate)
        }
    }
    fn verify_certificate(
        &mut self,
        transcript: &transcript_hash::Sha256,
        cert: CertificateRef<'_>,
    ) -> Result<(), TlsError> {
        let Some(CertificateEntryRef::X509(leaf)) = cert.entries.first() else {
            return Err(certificate_failure(1));
        };
        if leaf.len() > 16384 {
            return Err(certificate_failure(1));
        }
        let leaf_der = CertificateDer::from(*leaf);
        let end =
            webpki::EndEntityCert::try_from(&leaf_der).map_err(|_| certificate_failure(1))?;
        let mut intermediates: [CertificateDer<'_>; 15] =
            core::array::from_fn(|_| CertificateDer::from(&[][..]));
        let mut n = 0;
        for entry in cert.entries.iter().skip(1) {
            if n == intermediates.len() {
                return Err(TlsError::InvalidCertificate);
            }
            let CertificateEntryRef::X509(der) = entry else {
                return Err(TlsError::InvalidCertificate);
            };
            intermediates[n] = CertificateDer::from(*der);
            n += 1;
        }
        let epoch = user::epoch();
        if epoch == 0 || epoch >= u32::MAX - 16 {
            return Err(certificate_failure(2));
        }
        let time = UnixTime::since_unix_epoch(Duration::from_secs(u64::from(epoch)));
        // Configured CRLs are checked for the entire chain. Missing, malformed,
        // expired or unverifiable CRLs cause the connection to fail closed.
        let crls = CRL_BYTES.iter().map(|bytes| {
            webpki::BorrowedCertRevocationList::from_der(bytes).map(Into::into)
        }).collect::<Result<Vec<webpki::CertRevocationList<'_>>, _>>()
            .map_err(|_| certificate_failure(6))?;
        let crl_refs: Vec<_> = crls.iter().collect();
        let revocation = if crl_refs.is_empty() { None } else {
            Some(webpki::RevocationOptionsBuilder::new(&crl_refs)
                .map_err(|_| certificate_failure(6))?
                .with_expiration_policy(webpki::ExpirationPolicy::Enforce)
                .build())
        };
        end.verify_for_usage(
            ALGORITHMS,
            webpki_roots::TLS_SERVER_ROOTS,
            &intermediates[..n],
            time,
            webpki::KeyUsage::server_auth(),
            revocation,
            None,
        )
        .map_err(|error| certificate_failure(match error {
            webpki::Error::CertExpired { .. } => 3,
            webpki::Error::CertNotValidYet { .. } => 4,
            webpki::Error::UnknownIssuer => 5,
            _ => 6,
        }))?;
        let name = ServerName::try_from(self.host).map_err(|_| TlsError::InvalidCertificate)?;
        end.verify_is_valid_for_subject_name(&name)
            .map_err(|_| certificate_failure(7))?;
        self.leaf.clear();
        self.leaf.extend_from_slice(leaf);
        self.transcript
            .copy_from_slice(&transcript_hash::Digest::finalize(transcript.clone()));
        Ok(())
    }
    fn verify_signature(&mut self, verify: CertificateVerifyRef<'_>) -> Result<(), TlsError> {
        use SignatureScheme::*;
        let algorithm: &dyn SignatureVerificationAlgorithm = match verify.signature_scheme {
            EcdsaSecp256r1Sha256 => &EC256,
            EcdsaSecp384r1Sha384 => &EC384,
            Ed25519 => &ED,
            RsaPssRsaeSha256 => &PSS256,
            RsaPssRsaeSha384 => &PSS384,
            RsaPssRsaeSha512 => &PSS512,
            _ => return Err(TlsError::InvalidSignatureScheme),
        };
        let der = CertificateDer::from(self.leaf.as_slice());
        let cert =
            webpki::EndEntityCert::try_from(&der).map_err(|_| TlsError::InvalidCertificate)?;
        let context = b"TLS 1.3, server CertificateVerify\0";
        let mut message = [0u8; 130];
        message[..64].fill(0x20);
        message[64..64 + context.len()].copy_from_slice(context);
        let n = 64 + context.len();
        message[n..n + 32].copy_from_slice(&self.transcript);
        cert.verify_signature(algorithm, &message[..n + 32], verify.signature)
            .map_err(|_| TlsError::InvalidSignature)
    }
}

pub struct Provider<'a> {
    rng: HardwareRng,
    verifier: Verifier<'a>,
}
impl<'a> Provider<'a> {
    pub fn new(host: &'a str) -> Self {
        CERT_FAILURE.store(0, Ordering::Relaxed);
        Self {
            rng: HardwareRng,
            verifier: Verifier::new(host),
        }
    }
}
impl CryptoProvider for Provider<'_> {
    type CipherSuite = Aes128GcmSha256;
    type Signature = &'static [u8];
    fn rng(&mut self) -> impl rand_core::CryptoRngCore {
        &mut self.rng
    }
    fn verifier(&mut self) -> Result<&mut impl TlsVerifier<Aes128GcmSha256>, TlsError> {
        Ok(&mut self.verifier)
    }
}
