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
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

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
        Err("Invalid saved host certificate identity.".into())
    }
}

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Secure random generator unavailable.")?;
    Ok(bytes)
}

#[derive(Serialize, Deserialize)]
struct HostIdentity {
    cert: Vec<u8>,
    private_key: Vec<u8>,
}

pub(super) fn new_host_identity() -> Result<(String, Vec<u8>)> {
    let key =
        generate_simple_self_signed(vec!["expanse.local".into()]).map_err(|e| e.to_string())?;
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

pub(super) const MISSING_CREDENTIAL: &str =
    "Saved LAN credentials are missing. Pair the devices again.";
const MAX_CREDENTIAL_BYTES: u64 = 64 * 1024;
#[cfg(windows)]
const MAX_STORED_BYTES: u64 = MAX_CREDENTIAL_BYTES * 2;
#[cfg(not(windows))]
const MAX_STORED_BYTES: u64 = MAX_CREDENTIAL_BYTES;

// The profile stores a random identifier. The associated secret stays in a private directory.
fn credential_directory(dir: &Path, create: bool) -> io::Result<PathBuf> {
    check_directory(dir, 0o022)?;
    let path = dir.join("credentials");
    if create {
        match create_credential_directory(&path) {
            Ok(()) => sync_directory(dir)?,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => (),
            Err(err) => return Err(err),
        }
    }
    check_directory(&path, 0o077)?;
    Ok(path)
}

fn create_credential_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}

fn check_directory(path: &Path, forbidden_mode: u32) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "invalid LAN credential directory",
        ));
    }
    check_owner_and_mode(&metadata, forbidden_mode)
}

fn check_secret_file(metadata: &fs::Metadata) -> io::Result<()> {
    if !metadata.is_file() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "invalid LAN credential file",
        ));
    }
    check_owner_and_mode(metadata, 0o077)
}

#[cfg(unix)]
fn check_owner_and_mode(metadata: &fs::Metadata, forbidden_mode: u32) -> io::Result<()> {
    // SAFETY: geteuid takes no arguments and returns the process's effective user ID.
    let effective_user = unsafe { libc::geteuid() };
    if metadata.uid() != effective_user || metadata.mode() & forbidden_mode != 0 {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "insecure LAN credential permissions",
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn check_owner_and_mode(metadata: &fs::Metadata, _forbidden_mode: u32) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    // DPAPI restricts access to the credential contents. Reject junctions and
    // other reparse points in addition to the ordinary symlink checks.
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(ErrorKind::PermissionDenied, "invalid LAN credential path"));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn check_owner_and_mode(_metadata: &fs::Metadata, _forbidden_mode: u32) -> io::Result<()> {
    if cfg!(test) {
        return Ok(());
    }
    Err(io::Error::new(
        ErrorKind::Unsupported,
        "LAN credentials are unavailable on this platform",
    ))
}

#[cfg(windows)]
fn windows_credential(bytes: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };

    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: DPAPI reads input for the duration of the call. It allocates the
    // output on success, and LocalFree releases it after the copy.
    unsafe {
        let ok = if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if output.pbData.is_null() {
            return Err(io::Error::new(ErrorKind::InvalidData, "missing LAN credential data"));
        }
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(data)
    }
}

fn sync_directory(_dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(_dir)?.sync_all()?;
    Ok(())
}

fn validate_account(account: &str) -> Result<()> {
    if Uuid::parse_str(account).is_ok_and(|id| id.to_string() == account) {
        return Ok(());
    }
    Err("Invalid LAN credential identifier.".into())
}

pub(super) fn store_secret(dir: &Path, account: &str, bytes: &[u8]) -> Result<()> {
    validate_account(account)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_CREDENTIAL_BYTES {
        return Err("Invalid LAN credential size.".into());
    }
    let store = || -> io::Result<()> {
        let directory = credential_directory(dir, true)?;
        let path = directory.join(account);
        // The temporary file defaults to mode 0600 on Unix and is removed on error.
        let mut temporary = tempfile::NamedTempFile::new_in(&directory)?;
        #[cfg(windows)]
        let protected = windows_credential(bytes, true)?;
        #[cfg(windows)]
        let bytes = protected.as_slice();
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist_noclobber(&path)
            .map_err(|err| err.error)?;
        if let Err(err) = sync_directory(&directory) {
            let _ = fs::remove_file(path);
            return Err(err);
        }
        Ok(())
    };
    store().map_err(|err| format!("Cannot save LAN credentials: {err}"))
}

pub(super) fn load_secret(dir: &Path, account: &str, _interactive: bool) -> Result<Vec<u8>> {
    validate_account(account)?;
    let read = || -> io::Result<Vec<u8>> {
        let path = credential_directory(dir, false)?.join(account);
        check_secret_file(&fs::symlink_metadata(&path)?)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path)?;
        check_secret_file(&file.metadata()?)?;
        let mut bytes = Vec::new();
        file.take(MAX_STORED_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_STORED_BYTES {
            return Err(io::Error::new(ErrorKind::InvalidData, "invalid stored LAN credential size"));
        }
        #[cfg(windows)]
        let bytes = windows_credential(&bytes, false)?;
        if bytes.is_empty() || bytes.len() as u64 > MAX_CREDENTIAL_BYTES {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "invalid LAN credential size",
            ));
        }
        Ok(bytes)
    };
    read().map_err(|err| match err.kind() {
        ErrorKind::NotFound => MISSING_CREDENTIAL.into(),
        _ => format!("Cannot read LAN credentials: {err}"),
    })
}

pub(super) fn delete_secret(dir: &Path, account: &str) -> Result<()> {
    validate_account(account)?;
    let delete = || -> io::Result<()> {
        let directory = credential_directory(dir, false)?;
        let path = directory.join(account);
        check_secret_file(&fs::symlink_metadata(&path)?)?;
        fs::remove_file(path)?;
        sync_directory(&directory)
    };
    match delete() {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("Cannot remove LAN credentials: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_is_published_once_and_removed_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let account = Uuid::new_v4().to_string();
        for interactive in [false, true] {
            assert_eq!(
                load_secret(dir, &account, interactive).unwrap_err(),
                MISSING_CREDENTIAL
            );
        }
        delete_secret(dir, &account).unwrap();
        assert!(!dir.join("credentials").exists());
        store_secret(dir, &account, b"credential").unwrap();
        assert!(store_secret(dir, &account, b"replacement").is_err());
        assert_eq!(load_secret(dir, &account, false).unwrap(), b"credential");
        let credentials = dir.join("credentials");
        assert_eq!(fs::read_dir(&credentials).unwrap().count(), 1);
        #[cfg(unix)]
        {
            assert_eq!(fs::metadata(&credentials).unwrap().mode() & 0o077, 0);
            assert_eq!(
                fs::metadata(credentials.join(&account)).unwrap().mode() & 0o077,
                0
            );
        }
        delete_secret(dir, &account).unwrap();
        delete_secret(dir, &account).unwrap();
        assert_eq!(
            load_secret(dir, &account, true).unwrap_err(),
            MISSING_CREDENTIAL
        );
        assert_eq!(fs::read_dir(credentials).unwrap().count(), 0);
    }

    #[test]
    fn account_must_be_a_canonical_uuid() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        assert!(store_secret(dir, "../profile.json", b"credential").is_err());
        assert!(load_secret(dir, "../profile.json", true).is_err());
        assert!(delete_secret(dir, "../profile.json").is_err());
        assert!(!dir.join("credentials").exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_credentials_require_valid_dpapi_ciphertext() {
        let dir = tempfile::tempdir().unwrap();
        let account = Uuid::new_v4().to_string();
        let plain = b"private LAN credential";
        store_secret(dir.path(), &account, plain).unwrap();

        let path = dir.path().join("credentials").join(&account);
        let stored = fs::read(&path).unwrap();
        assert!(!stored.windows(plain.len()).any(|window| window == plain));
        fs::write(&path, plain).unwrap();
        assert!(load_secret(dir.path(), &account, false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn credentials_reject_open_permissions_and_symbolic_links() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let account = Uuid::new_v4().to_string();
        let directory = dir.join("credentials");
        let file = directory.join(&account);
        store_secret(dir, &account, b"credential").unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(load_secret(dir, &account, false).is_err());
        assert!(store_secret(dir, &Uuid::new_v4().to_string(), b"credential").is_err());
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_secret(dir, &account, false).is_err());

        let other_file = dir.join("other-file");
        fs::rename(&file, &other_file).unwrap();
        symlink(&other_file, &file).unwrap();
        assert!(load_secret(dir, &account, false).is_err());
        assert!(delete_secret(dir, &account).is_err());
        assert_eq!(fs::read(other_file).unwrap(), b"credential");

        let other_directory = dir.join("other-directory");
        fs::rename(&directory, &other_directory).unwrap();
        symlink(other_directory, &directory).unwrap();
        assert!(load_secret(dir, &account, false).is_err());
        assert!(store_secret(dir, &Uuid::new_v4().to_string(), b"credential").is_err());
    }
}
