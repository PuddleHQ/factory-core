//! TLS for both gRPC services (J91). When the TLS directory holds no
//! certificate, the core makes a development CA and a server certificate
//! signed by it, and writes `ca.pem` for daemons and the CLI to trust.

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use std::fs::{OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
    pub ca: PathBuf,
}

impl TlsFiles {
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            cert: dir.join("cert.pem"),
            key: dir.join("key.pem"),
            ca: dir.join("ca.pem"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The error of `rcgen` would quote the name.
    #[error("a name in `tls_names` has a character that is not ASCII")]
    Names,
    #[error("generating the development certificate: {0}")]
    Generate(#[from] rcgen::Error),
}

fn io_at(path: &Path) -> impl Fn(std::io::Error) -> TlsError {
    move |source| TlsError::Io {
        path: path.to_owned(),
        source,
    }
}

fn write(path: &Path, contents: &str) -> Result<(), TlsError> {
    std::fs::write(path, contents).map_err(io_at(path))
}

/// Writes a private key that only its owner can read, whatever mode a file
/// of that name had before.
fn write_private(path: &Path, contents: &str) -> Result<(), TlsError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(io_at(path))?;
    file.set_permissions(Permissions::from_mode(0o600))
        .map_err(io_at(path))?;
    file.write_all(contents.as_bytes()).map_err(io_at(path))
}

/// Closes a private key that its group or others can read: a build before
/// `write_private` left the key 0644, and an identity that exists is kept.
fn close_private(path: &Path) -> Result<(), TlsError> {
    let mode = std::fs::metadata(path)
        .map_err(io_at(path))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        std::fs::set_permissions(path, Permissions::from_mode(0o600)).map_err(io_at(path))?;
    }
    Ok(())
}

/// The server identity, generated for `names` when the directory has none.
pub fn ensure(dir: &Path, names: &[String]) -> Result<TlsFiles, TlsError> {
    let files = TlsFiles::in_dir(dir);
    if files.cert.exists() && files.key.exists() {
        close_private(&files.key)?;
        return Ok(files);
    }
    std::fs::create_dir_all(dir).map_err(io_at(dir))?;
    let ca_key = KeyPair::generate()?;
    let mut ca_params = CertificateParams::new(Vec::<String>::new())?;
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "factory-core development CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca_params.self_signed(&ca_key)?;
    let issuer = Issuer::new(ca_params, ca_key);

    let key = KeyPair::generate()?;
    let mut params = CertificateParams::new(names.to_vec()).map_err(|_| TlsError::Names)?;
    params
        .distinguished_name
        .push(DnType::CommonName, "factory-core");
    let cert = params.signed_by(&key, &issuer)?;

    write(&files.ca, &ca_cert.pem())?;
    write_private(&files.key, &key.serialize_pem())?;
    write(&files.cert, &cert.pem())?;
    Ok(files)
}
