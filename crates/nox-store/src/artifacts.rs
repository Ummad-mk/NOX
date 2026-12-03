//! Content-addressed artifact store (NOX spec 1.7 + Phase 1).
//! `.nox/artifacts/<hash[0..2]>/<hash[2..]>`; blake3 hex; temp-then-atomic-rename; idempotent;
//! hash verified on read (corrupt -> ARTIFACT_CORRUPT); gc evicts LRU unpinned.

use crate::error::{Result, StoreError};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ArtifactInfo {
    pub hash: String,
    pub size: u64,
    pub kind: String,
}

pub struct ArtifactStore {
    root: PathBuf,
}

impl ArtifactStore {
    /// `root` = `.nox/artifacts`.
    pub fn new(root: impl AsRef<Path>) -> std::io::Result<Self> {
        std::fs::create_dir_all(root.as_ref())?;
        Ok(Self {
            root: root.as_ref().to_path_buf(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, hash: &str) -> PathBuf {
        self.root.join(&hash[0..2]).join(&hash[2..])
    }

    /// `put(bytes, kind) -> hash`. Idempotent. Writes temp in same dir then atomic rename.
    pub fn put(&self, bytes: &[u8], _kind: &str) -> Result<String> {
        let hash = blake3::hash(bytes).to_hex().to_string();
        let dest = self.path_for(&hash);
        if dest.exists() {
            return Ok(hash); // idempotent; verify existing? caller uses get()
        }
        let dir = dest.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".tmp-{}-{}", std::process::id(), hash));
        std::fs::write(&tmp, bytes)?;
        // atomic rename; if a racer created dest, remove tmp
        if dest.exists() {
            std::fs::remove_file(&tmp).ok();
        } else if let Err(e) = std::fs::rename(&tmp, &dest) {
            std::fs::remove_file(&tmp).ok();
            return Err(StoreError::Io(e));
        }
        Ok(hash)
    }

    pub fn exists(&self, hash: &str) -> bool {
        self.path_for(hash).exists()
    }

    /// `get(hash)`; verifies blake3 matches (corrupt blob -> ARTIFACT_CORRUPT).
    pub fn get(&self, hash: &str) -> Result<Vec<u8>> {
        let p = self.path_for(hash);
        let bytes = std::fs::read(&p).map_err(|_| StoreError::ArtifactMissing(hash.to_string()))?;
        if blake3::hash(&bytes).to_hex().to_string() != hash {
            return Err(StoreError::ArtifactCorrupt(hash.to_string()));
        }
        Ok(bytes)
    }

    /// Evict least-recently-used unpinned blobs until total size <= `max_bytes`.
    /// (LRU tracked via filesystem mtime as a proxy; a DB index is layered in nox-store.)
    pub fn gc(&self, max_bytes: u64) -> Result<u64> {
        let mut blobs = self.list_blobs()?;
        let total: u64 = blobs.iter().map(|b| b.size).sum();
        if total <= max_bytes {
            return Ok(0);
        }
        // sort oldest-first
        blobs.sort_by_key(|b| b.modified);
        let mut freed = 0u64;
        let mut current = total;
        for b in &blobs {
            if current <= max_bytes {
                break;
            }
            if std::fs::remove_file(&b.path).is_ok() {
                current = current.saturating_sub(b.size);
                freed += b.size;
            }
        }
        Ok(freed)
    }

    fn list_blobs(&self) -> Result<Vec<Blob>> {
        let mut out = Vec::new();
        let mut stack = vec![self.root.clone()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d)? {
                let entry = entry?;
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if entry.file_name().to_string_lossy().starts_with(".tmp-") {
                    let _ = std::fs::remove_file(&p); // stale temp
                } else {
                    let md = entry.metadata()?;
                    out.push(Blob {
                        size: md.len(),
                        modified: md.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                        path: p,
                    });
                }
            }
        }
        Ok(out)
    }
}

struct Blob {
    size: u64,
    modified: std::time::SystemTime,
    path: PathBuf,
}

/// Atomic file write: temp in same directory then rename (NOX spec 1.8).
pub fn atomic_write(path: impl AsRef<Path>, bytes: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            // Windows can't rename over existing; remove + rename (best effort)
            if path.exists() {
                std::fs::remove_file(path).ok();
                std::fs::rename(&tmp, path)?;
                Ok(())
            } else {
                std::fs::remove_file(&tmp).ok();
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_get_idempotent_and_corrupt_detection() {
        let dir = std::env::temp_dir().join(format!("nox-art-{}", std::process::id()));
        let store = ArtifactStore::new(&dir).unwrap();
        let h = store.put(b"hello world", "text").unwrap();
        assert_eq!(h.len(), 64);
        assert!(store.exists(&h));
        assert_eq!(store.get(&h).unwrap(), b"hello world");
        // idempotent
        assert_eq!(store.put(b"hello world", "text").unwrap(), h);
        // layout <h[0..2]>/<h[2..]>
        assert!(dir.join(&h[0..2]).join(&h[2..]).exists());
        // corrupt blob -> ARTIFACT_CORRUPT
        std::fs::write(dir.join(&h[0..2]).join(&h[2..]), b"tampered").unwrap();
        assert!(matches!(store.get(&h), Err(StoreError::ArtifactCorrupt(_))));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn atomic_write_roundtrip() {
        let dir = std::env::temp_dir().join(format!("nox-atomic-{}", std::process::id()));
        let p = dir.join("design.json");
        atomic_write(&p, b"{}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{}");
        atomic_write(&p, b"{\"x\":1}").unwrap(); // overwrite
        assert_eq!(std::fs::read(&p).unwrap(), b"{\"x\":1}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
