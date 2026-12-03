use super::Result;
use rcgen::generate_simple_self_signed;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{ring::default_provider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, Error, ServerConfig, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc};

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn fingerprint(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

pub(super) fn normalize_pin(input: &str) -> Result<String> {
    let pin: String = input
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | ' '))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if pin.len() == 64 && pin.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(pin)
    } else {
        Err("Enter the complete SHA-256 fingerprint shown on the host.".into())
    }
}

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Secure random generator unavailable.")?;
    Ok(bytes)
}

pub(super) fn pairing_code() -> Result<String> {
    // Rejection sampling keeps all six-digit values equally likely.
    loop {
        let n = u32::from_le_bytes(random()?);
        if n < u32::MAX - (u32::MAX % 1_000_000) {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}

#[derive(Serialize, Deserialize)]
struct HostIdentity {
    cert: Vec<u8>,
    private_key: Vec<u8>,
}

pub(super) fn new_host_identity() -> Result<(String, Vec<u8>)> {
    let key =
        generate_simple_self_signed(vec!["yonder.local".into()]).map_err(|e| e.to_string())?;
    let cert = key.cert.der().to_vec();
    let pin = fingerprint(&cert);
    let identity = HostIdentity {
        cert,
        private_key: key.key_pair.serialize_der(),
    };
    Ok((
        pin,
        serde_json::to_vec(&identity).map_err(|e| e.to_string())?,
    ))
}

pub(super) fn server_config(bytes: &[u8], pin: &str) -> Result<Arc<ServerConfig>> {
    let identity: HostIdentity =
        serde_json::from_slice(bytes).map_err(|_| "Invalid stored host identity.")?;
    if fingerprint(&identity.cert) != pin {
        return Err("Stored host identity has changed.".into());
    }
    let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(identity.cert)],
            PrivatePkcs8KeyDer::from(identity.private_key).into(),
        )
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(config))
}

#[derive(Debug)]
struct Pinned(String);

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        if fingerprint(cert.as_ref()) != self.0 {
            return Err(Error::General(
                "Host certificate fingerprint does not match.".into(),
            ));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            msg,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            msg,
            cert,
            dss,
            &default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub(super) fn client_config(pin: &str) -> Result<Arc<ClientConfig>> {
    let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned(normalize_pin(pin)?)))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

// Distinct random accounts isolate groups. Only the account identifier is written in profile.json.
#[cfg(all(target_os = "macos", not(test)))]
const SERVICE: &str = "io.github.dump-hack.yonder-lan-sync.credentials.v1";

// Legacy login-keychain ACLs (including after an ad-hoc rebuild) can prompt
// before returning password data. Serialize this module's Keychain calls while
// changing Security.framework's process-local UI policy for one automatic read.
#[cfg(all(target_os = "macos", not(test)))]
static KEYCHAIN_ACCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn store_secret(_dir: &Path, _account: &str, _bytes: &[u8]) -> Result<()> {
    #[cfg(test)]
    return std::fs::write(_dir.join(_account), _bytes).map_err(|e| e.to_string());
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let _access = KEYCHAIN_ACCESS.lock().unwrap();
        return security_framework::passwords::set_generic_password(SERVICE, _account, _bytes)
            .map_err(|e| format!("Keychain: {e}"));
    }
    #[cfg(all(not(target_os = "macos"), not(test)))]
    Err("LAN pairing currently requires macOS Keychain.".into())
}

pub(super) fn load_secret(_dir: &Path, _account: &str, _interactive: bool) -> Result<Vec<u8>> {
    #[cfg(test)]
    return std::fs::read(_dir.join(_account)).map_err(|e| e.to_string());
    #[cfg(all(target_os = "macos", not(test)))]
    {
        use security_framework::item::{ItemClass, ItemSearchOptions, SearchResult};
        use security_framework::os::macos::keychain::SecKeychain;

        if _interactive {
            let _access = KEYCHAIN_ACCESS.lock().unwrap();
            return security_framework::passwords::get_generic_password(SERVICE, _account)
                .map_err(|e| format!("Keychain: {e}"));
        }
        let guidance =
            "Keychain access is unavailable. Use Retry connection to authorize the saved identity.";
        let _access = KEYCHAIN_ACCESS.try_lock().map_err(|_| guidance)?;
        let _ui_guard = if SecKeychain::user_interaction_allowed().map_err(|_| guidance)? {
            Some(SecKeychain::disable_user_interaction().map_err(|_| guidance)?)
        } else {
            None
        };
        return ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(_account)
            .load_data(true)
            .skip_authenticated_items(true)
            .search()
            .map_err(|_| guidance)?
            .into_iter()
            .find_map(|item| match item {
                SearchResult::Data(bytes) => Some(bytes),
                _ => None,
            })
            .ok_or_else(|| guidance.into());
    }
    #[cfg(all(not(target_os = "macos"), not(test)))]
    Err("LAN pairing currently requires macOS Keychain.".into())
}

pub(super) fn delete_secret(_dir: &Path, _account: &str) -> Result<()> {
    #[cfg(test)]
    return std::fs::remove_file(_dir.join(_account))
        .or_else(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(e)
            }
        })
        .map_err(|e| e.to_string());
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let _access = KEYCHAIN_ACCESS.lock().unwrap();
        return match security_framework::passwords::delete_generic_password(SERVICE, _account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == -25300 => Ok(()),
            Err(e) => Err(format!("Keychain: {e}")),
        };
    }
    #[cfg(all(not(target_os = "macos"), not(test)))]
    Err("LAN pairing currently requires macOS Keychain.".into())
}
