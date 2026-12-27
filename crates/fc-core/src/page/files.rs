//! The files of the built page, read once when the core starts. A request looks its
//! path up in a table and opens nothing, so no path leaves the folder.

use crate::folder::Folder;
use axum::body::Bytes;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// The file that starts the page.
const START: &str = "/index.html";
/// The most bytes of all files together, which the core holds in memory. A built page
/// has less than one of these MiB.
const SIZE_MAX: u64 = 32 * 1024 * 1024;

/// A path can hold a line break, so each one stands between quotes, with that escaped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum FilesError {
    #[error("reading {path:?}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0:?} is no file and no folder that the core can read. A link and a pipe are neither")]
    NoFile(PathBuf),
    #[error("{0:?} has a name or a type that the page does not have")]
    Unknown(PathBuf),
    #[error("{0:?} has more than 32 MiB, so it is no built page")]
    TooLarge(PathBuf),
    #[error("{0:?} has no index.html: build the page first")]
    NoStart(PathBuf),
}

pub(super) struct File {
    /// Its `Content-Type`.
    pub(super) kind: &'static str,
    pub(super) content: Bytes,
}

pub(super) struct Files {
    start: File,
    /// By the path of the request.
    others: BTreeMap<String, File>,
}

impl Files {
    pub(super) fn read(dir: &Path) -> Result<Self, FilesError> {
        let mut others = BTreeMap::new();
        let mut room = SIZE_MAX;
        // The path of each folder, and what it is called in a request.
        let mut folders = vec![(dir.to_owned(), String::new())];
        while let Some((path, prefix)) = folders.pop() {
            let at = |path: &Path, source| FilesError::Read {
                path: path.to_owned(),
                source,
            };
            let folder = Folder::open(&path).map_err(|source| at(&path, source))?;
            let names = folder.names().map_err(|source| at(&path, source))?;
            for name in names
                .iter()
                .filter(|name| !matches!(name.as_str(), "." | ".."))
            {
                let path = path.join(name);
                if !is_plain(name) {
                    return Err(FilesError::Unknown(path));
                }
                let request = format!("{prefix}/{name}");
                let Some(file) = folder.read(name) else {
                    if Folder::open(&path).is_err() {
                        return Err(FilesError::NoFile(path));
                    }
                    folders.push((path, request));
                    continue;
                };
                let Some(kind) = kind_of(name) else {
                    return Err(FilesError::Unknown(path));
                };
                let mut content = Vec::new();
                let read = file.take(room + 1).read_to_end(&mut content);
                read.map_err(|source| at(&path, source))?;
                room = u64::try_from(content.len())
                    .ok()
                    .and_then(|size| room.checked_sub(size))
                    .ok_or_else(|| FilesError::TooLarge(dir.to_owned()))?;
                let content = content.into();
                others.insert(request, File { kind, content });
            }
        }
        let start = others
            .remove(START)
            .ok_or_else(|| FilesError::NoStart(dir.to_owned()))?;
        Ok(Self { start, others })
    }

    pub(super) fn start(&self) -> &File {
        &self.start
    }

    pub(super) fn get(&self, path: &str) -> Option<&File> {
        self.others.get(path)
    }

    /// The scripts that stand in the start file itself, as a policy names them.
    pub(super) fn inline_scripts(&self) -> String {
        // A browser takes every line end for one `\n` before it computes the hash.
        let html = String::from_utf8_lossy(&self.start.content);
        let html = html.replace("\r\n", "\n").replace('\r', "\n");
        // ASCII alone changes, so a place in it is the same place in `html`.
        let lower = html.to_ascii_lowercase();
        let mut hashes = String::new();
        let mut from = 0;
        while let Some((start, end)) = next_script(&lower, from) {
            let script = html.get(start..end).unwrap_or_default();
            let hash = BASE64_STANDARD.encode(Sha256::digest(script));
            hashes.extend([" 'sha256-", &hash, "'"]);
            from = end;
        }
        hashes
    }
}

/// Where the text of the next script is. What this takes for a script and a browser does
/// not, such as one in a comment, lets a text run that the build itself wrote. One that it
/// misses does not run.
fn next_script(html: &str, from: usize) -> Option<(usize, usize)> {
    let tag = from + html.get(from..)?.find("<script")?;
    let start = tag + html.get(tag..)?.find('>')? + 1;
    let end = start + html.get(start..)?.find("</script")?;
    Some((start, end))
}

/// Whether a build gives such a name. A hidden file is none of its files.
fn is_plain(name: &str) -> bool {
    let of_a_build = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    !name.starts_with('.') && name.chars().all(of_a_build)
}

fn kind_of(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}
