//! The development TLS identity: made once in an empty directory, kept
//! after, and an unwritable directory named in the error.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a panic is how a test fails"
)]

use fc_core::tls::{TlsFiles, ensure};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn names() -> Vec<String> {
    vec!["localhost".into(), "127.0.0.1".into()]
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn an_empty_directory_gets_a_ca_and_a_server_identity_signed_by_it() {
    let dir = tempfile::tempdir().unwrap();
    let tls_dir = dir.path().join("tls");
    let files = ensure(&tls_dir, &names()).unwrap();
    assert_eq!(
        (&files.cert, &files.key, &files.ca),
        (
            &tls_dir.join("cert.pem"),
            &tls_dir.join("key.pem"),
            &tls_dir.join("ca.pem")
        )
    );
    assert!(read(&files.cert).starts_with("-----BEGIN CERTIFICATE-----\n"));
    assert!(read(&files.ca).starts_with("-----BEGIN CERTIFICATE-----\n"));
    // Built from parts so the secret scan does not read a key header as a key.
    assert!(read(&files.key).starts_with(concat!("-----BEGIN PRIVATE", " KEY-----\n")));
    assert_ne!(read(&files.cert), read(&files.ca));
}

#[test]
fn an_existing_identity_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let first = ensure(dir.path(), &names()).unwrap();
    let cert = read(&first.cert);
    let again = ensure(dir.path(), &names()).unwrap();
    assert_eq!(read(&again.cert), cert);
}

#[test]
fn a_certificate_without_its_key_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let files = TlsFiles::in_dir(dir.path());
    std::fs::write(&files.cert, "stale").unwrap();
    ensure(dir.path(), &names()).unwrap();
    assert!(read(&files.cert).starts_with("-----BEGIN CERTIFICATE-----\n"));
    std::fs::remove_file(&files.cert).unwrap();
    std::fs::write(&files.key, "stale").unwrap();
    ensure(dir.path(), &names()).unwrap();
    // Built from parts so the secret scan does not read a key header as a key.
    assert!(read(&files.key).starts_with(concat!("-----BEGIN PRIVATE", " KEY-----\n")));
}

#[test]
fn a_name_that_no_certificate_can_have_is_not_quoted() {
    let dir = tempfile::tempdir().unwrap();
    let error = ensure(dir.path(), &["hunter\u{e9}".into()]).err().unwrap();
    assert_eq!(
        error.to_string(),
        "a name in `tls_names` has a character that is not ASCII"
    );
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_private_key_is_readable_by_its_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let files = TlsFiles::in_dir(dir.path());

    ensure(dir.path(), &names()).unwrap();

    assert_eq!(mode(&files.key), 0o600);
}

#[test]
fn a_key_file_left_readable_by_others_is_closed_when_the_key_is_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let files = TlsFiles::in_dir(dir.path());
    std::fs::write(&files.key, "stale").unwrap();
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o644)).unwrap();

    ensure(dir.path(), &names()).unwrap();

    assert_eq!(mode(&files.key), 0o600);
    assert_ne!(read(&files.key), "stale");
}

/// A build before the key was written 0600 left it 0644, and an identity
/// that exists is kept, so only a start can close it.
#[test]
fn the_key_of_an_existing_identity_is_closed_to_others() {
    let dir = tempfile::tempdir().unwrap();
    let files = ensure(dir.path(), &names()).unwrap();
    let key = read(&files.key);
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o644)).unwrap();

    ensure(dir.path(), &names()).unwrap();

    assert_eq!(mode(&files.key), 0o600);
    assert_eq!(read(&files.key), key);
}

#[test]
fn a_key_that_only_its_owner_can_read_keeps_its_mode() {
    let dir = tempfile::tempdir().unwrap();
    let files = ensure(dir.path(), &names()).unwrap();
    std::fs::set_permissions(&files.key, std::fs::Permissions::from_mode(0o400)).unwrap();

    ensure(dir.path(), &names()).unwrap();

    assert_eq!(mode(&files.key), 0o400);
}

#[test]
fn a_key_file_that_cannot_be_written_is_named() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("key.pem")).unwrap();

    let error = ensure(dir.path(), &names()).err().unwrap();

    assert_eq!(
        error.to_string(),
        format!(
            "{}/key.pem: Is a directory (os error 21)",
            dir.path().display()
        )
    );
}

#[test]
fn a_directory_that_cannot_be_made_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let error = ensure(&file.join("tls"), &names()).err().unwrap();
    assert_eq!(
        error.to_string(),
        format!("{}/tls: Not a directory (os error 20)", file.display())
    );
}

#[test]
fn a_file_that_cannot_be_written_is_named() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("ca.pem")).unwrap();
    let error = ensure(dir.path(), &names()).err().unwrap();
    assert_eq!(
        error.to_string(),
        format!(
            "{}/ca.pem: Is a directory (os error 21)",
            dir.path().display()
        )
    );
}
