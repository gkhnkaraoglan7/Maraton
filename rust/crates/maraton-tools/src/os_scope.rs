use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ProjectScope {
    root: PathBuf,
}

impl ProjectScope {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref();
        fs::create_dir_all(root).map_err(|err| err.to_string())?;
        let canonical = fs::canonicalize(root).map_err(|err| err.to_string())?;
        Ok(Self { root: canonical })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve_existing(&self, raw: &str) -> Result<PathBuf, String> {
        let candidate = self.join_checked(raw)?;
        self.reject_symlink_escape(&candidate)?;
        let canonical = fs::canonicalize(&candidate).map_err(|_| "path_not_found".to_string())?;
        self.ensure_inside(&canonical)?;
        Ok(canonical)
    }

    pub fn resolve_for_write(&self, raw: &str) -> Result<PathBuf, String> {
        let candidate = self.join_checked(raw)?;
        if candidate.exists() {
            self.reject_symlink_escape(&candidate)?;
            let canonical = fs::canonicalize(&candidate).map_err(|err| err.to_string())?;
            self.ensure_inside(&canonical)?;
            return Ok(canonical);
        }
        let parent = candidate
            .parent()
            .ok_or_else(|| "path_outside_project".to_string())?;
        if parent.exists() {
            self.reject_symlink_escape(parent)?;
            let canonical_parent = fs::canonicalize(parent).map_err(|err| err.to_string())?;
            self.ensure_inside(&canonical_parent)?;
            let name = candidate
                .file_name()
                .ok_or_else(|| "invalid_path".to_string())?;
            return Ok(canonical_parent.join(name));
        }
        self.ensure_inside(&candidate)?;
        Ok(candidate)
    }

    pub fn resolve_cwd(&self, raw: Option<&str>) -> Result<PathBuf, String> {
        match raw {
            Some(value) if !value.trim().is_empty() => {
                let resolved = self.resolve_existing(value)?;
                if !resolved.is_dir() {
                    return Err("cwd_not_directory".into());
                }
                Ok(resolved)
            }
            _ => Ok(self.root.clone()),
        }
    }

    fn join_checked(&self, raw: &str) -> Result<PathBuf, String> {
        if raw.trim().is_empty() || raw.contains('\0') {
            return Err("invalid_path".into());
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            let normalized = normalize(path);
            self.ensure_inside(&normalized)?;
            return Ok(normalized);
        }
        let mut joined = self.root.clone();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => return Err("path_traversal".into()),
                Component::Normal(part) => joined.push(part),
                Component::RootDir | Component::Prefix(_) => {
                    return Err("path_outside_project".into())
                }
            }
        }
        Ok(joined)
    }

    fn ensure_inside(&self, path: &Path) -> Result<(), String> {
        if path == self.root || path.starts_with(&self.root) {
            Ok(())
        } else {
            Err("path_outside_project".into())
        }
    }

    fn reject_symlink_escape(&self, path: &Path) -> Result<(), String> {
        let rest = if path.starts_with(&self.root) {
            path.strip_prefix(&self.root).unwrap_or(path)
        } else {
            return Err("path_outside_project".into());
        };
        let mut current = self.root.clone();
        for component in rest.components() {
            current.push(component);
            let meta = match fs::symlink_metadata(&current) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            if meta.file_type().is_symlink() {
                let target =
                    fs::canonicalize(&current).map_err(|_| "symlink_escape".to_string())?;
                self.ensure_inside(&target)?;
            }
        }
        Ok(())
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|byte| *byte == 0)
}

pub fn redact_secrets(text: &str) -> String {
    let lowered = text.to_ascii_lowercase();
    for needle in [
        "api_key",
        "apikey",
        "token=",
        "password=",
        "passwd=",
        "secret=",
        "authorization:",
        "bearer ",
    ] {
        if lowered.contains(needle) {
            return "[redacted]".into();
        }
    }
    text.to_string()
}
