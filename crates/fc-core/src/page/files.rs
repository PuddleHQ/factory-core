//! The files of the built page, read once when the core starts. A request looks its
//! path up in a table and opens nothing, so no path leaves the folder.

use axum::body::Bytes;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The file that starts the page.
const START: &str = "/index.html";

#[derive(Debug, thiserror::Error)]
pub(crate) enum FilesError {
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0} is a link, and the page has only files")]
    Link(PathBuf),
    #[error("{0} is of a type that the page does not have")]
    Unknown(PathBuf),
    #[error("{0} has no index.html: build the page first")]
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
        let mut folders = vec![dir.to_owned()];
        while let Some(folder) = folders.pop() {
            let at = |source| FilesError::Read {
                path: folder.clone(),
                source,
            };
            for entry in std::fs::read_dir(&folder).map_err(at)? {
                let entry = entry.map_err(at)?;
                let path = entry.path();
                let kind = entry.file_type().map_err(at)?;
                if kind.is_symlink() {
                    return Err(FilesError::Link(path));
                }
                if kind.is_dir() {
                    folders.push(path);
                    continue;
                }
                let (name, file) = read_file(dir, &path)?;
                others.insert(name, file);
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
}

/// The path of the request that asks for it, and the file.
fn read_file(dir: &Path, path: &Path) -> Result<(String, File), FilesError> {
    let unknown = || FilesError::Unknown(path.to_owned());
    let name = path.strip_prefix(dir).ok().and_then(Path::to_str);
    let name = format!("/{}", name.ok_or_else(unknown)?);
    let kind = kind_of(path).ok_or_else(unknown)?;
    let content = std::fs::read(path).map_err(|source| FilesError::Read {
        path: path.to_owned(),
        source,
    })?;
    let content = content.into();
    Ok((name, File { kind, content }))
}

fn kind_of(path: &Path) -> Option<&'static str> {
    Some(match path.extension().and_then(OsStr::to_str)? {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}
