//! Addresses for the stylesheets and scripts pages load. Each carries a hash of
//! the file's contents, so a browser can keep the file for good: a changed file
//! has a new address. Without one, every page asked about every file again.
use crate::crypto::{hex, sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

pub const KEPT: &str = "public, max-age=31536000, immutable";

struct Version {
    modified: SystemTime,
    size: u64,
    hash: String,
}

/// Maps URL prefixes to the folders served there, longest prefix first.
pub struct Assets {
    roots: Vec<(String, PathBuf)>,
    versions: Mutex<HashMap<PathBuf, Version>>,
}

impl Assets {
    pub fn new(roots: Vec<(String, PathBuf)>) -> Self {
        Assets { roots, versions: Mutex::default() }
    }

    /// A file edited while reddont runs, such as a custom theme, gets a new
    /// version, as its time or size changes. Both come from the opened file, so
    /// they belong to the contents read even if the file is replaced meanwhile.
    fn file_version(&self, file: &Path) -> io::Result<String> {
        let mut opened = File::open(file)?;
        let metadata = opened.metadata()?;
        let (modified, size) = (metadata.modified()?, metadata.len());
        let mut versions = self.versions.lock().unwrap();
        if let Some(known) = versions.get(file).filter(|known| known.modified == modified && known.size == size) {
            return Ok(known.hash.clone());
        }
        let mut contents = Vec::new();
        opened.read_to_end(&mut contents)?;
        let hash = hex(&sha256(&contents)[..6]);
        versions.insert(file.to_path_buf(), Version { modified, size, hash: hash.clone() });
        Ok(hash)
    }

    /// The address to load `url` from; unchanged when there's no such file.
    pub fn asset_url(&self, url: &str) -> String {
        let root =
            self.roots.iter().find_map(|(prefix, dir)| url.strip_prefix(prefix.as_str()).map(|rest| dir.join(rest)));
        match root.map(|file| self.file_version(&file)) {
            Some(Ok(version)) => format!("{url}?v={version}"),
            _ => url.to_string(),
        }
    }

    /// Whether `version` is the file's current one. Only its address may be
    /// kept: an old page's address serves the new contents.
    pub fn is_current(&self, file: &Path, version: Option<&str>) -> bool {
        version.is_some_and(|version| self.file_version(file).is_ok_and(|current| current == version))
    }
}
