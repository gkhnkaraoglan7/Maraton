use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

const RESOLVE_FLAGS: u64 = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS;
const DIR_FLAGS: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
const FILE_READ_FLAGS: i32 = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
const FILE_WRITE_FLAGS: i32 =
    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;

#[derive(Debug)]
struct RootHandle {
    fd: Mutex<Option<OwnedFd>>,
}

#[derive(Debug, Clone)]
pub struct ProjectScope {
    root: PathBuf,
    handle: Arc<RootHandle>,
}

#[derive(Debug, Clone)]
pub struct DirFd {
    fd: Arc<OwnedFd>,
}

#[derive(Debug, Clone)]
pub struct NodeStat {
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub readonly: bool,
}

impl ProjectScope {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, String> {
        #[cfg(not(target_os = "linux"))]
        {
            let _ = root;
            return Err("linux_dirfd_required".into());
        }
        #[cfg(target_os = "linux")]
        {
            let root = root.as_ref();
            fs::create_dir_all(root).map_err(|err| err.to_string())?;
            let canonical = fs::canonicalize(root).map_err(|err| err.to_string())?;
            let fd = open_root(&canonical)?;
            probe_openat2(fd.as_raw_fd())?;
            Ok(Self {
                root: canonical,
                handle: Arc::new(RootHandle {
                    fd: Mutex::new(Some(fd)),
                }),
            })
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn root_dir(&self) -> Result<DirFd, String> {
        let guard = self
            .handle
            .fd
            .lock()
            .map_err(|_| "directory_handle_invalid")?;
        let Some(fd) = guard.as_ref() else {
            return Err("directory_handle_invalid".into());
        };
        let duplicated = dup_fd(fd.as_raw_fd())?;
        fstat_fd(duplicated.as_raw_fd())?;
        Ok(DirFd {
            fd: Arc::new(duplicated),
        })
    }

    pub fn invalidate_root_handle_for_tests(&self) {
        if let Ok(mut guard) = self.handle.fd.lock() {
            *guard = None;
        }
    }

    pub fn relative_components(&self, raw: &str) -> Result<Vec<String>, String> {
        let joined = self.join_checked(raw)?;
        if joined == self.root {
            return Ok(Vec::new());
        }
        let rest = joined
            .strip_prefix(&self.root)
            .map_err(|_| "path_outside_project".to_string())?;
        let mut parts = Vec::new();
        for component in rest.components() {
            match component {
                Component::Normal(part) => {
                    let text = part.to_str().ok_or_else(|| "invalid_path".to_string())?;
                    if text.is_empty() || text == "." || text == ".." || text.contains('\0') {
                        return Err("invalid_path".into());
                    }
                    parts.push(text.to_string());
                }
                Component::CurDir => {}
                _ => return Err("path_outside_project".into()),
            }
        }
        Ok(parts)
    }

    pub fn open_dir(&self, raw: &str) -> Result<DirFd, String> {
        let parts = self.relative_components(raw)?;
        self.walk_dirs(&parts, false)
    }

    pub fn open_file(&self, raw: &str) -> Result<(File, PathBuf, NodeStat), String> {
        let parts = self.relative_components(raw)?;
        if parts.is_empty() {
            return Err("not_a_file".into());
        }
        let parent = self.walk_dirs(&parts[..parts.len() - 1], false)?;
        let name = parts.last().unwrap();
        let fd = openat2_path(parent.raw(), name, FILE_READ_FLAGS as u64, 0)?;
        let stat = fstat_node(fd.as_raw_fd())?;
        if !stat.is_file {
            return Err("not_a_file".into());
        }
        Ok((File::from(fd), self.display_path(&parts), stat))
    }

    pub fn stat_path(&self, raw: &str) -> Result<(PathBuf, NodeStat), String> {
        let parts = self.relative_components(raw)?;
        if parts.is_empty() {
            let dir = self.root_dir()?;
            return Ok((self.root.clone(), fstat_node(dir.raw())?));
        }
        let parent = self.walk_dirs(&parts[..parts.len() - 1], false)?;
        let stat = fstatat_nofollow(parent.raw(), parts.last().unwrap())?;
        Ok((self.display_path(&parts), stat))
    }

    pub fn ensure_parent_dir(&self, raw: &str) -> Result<(DirFd, String, PathBuf), String> {
        let parts = self.relative_components(raw)?;
        if parts.is_empty() {
            return Err("invalid_path".into());
        }
        let parent = self.walk_dirs(&parts[..parts.len() - 1], true)?;
        let name = parts.last().unwrap().clone();
        Ok((parent, name, self.display_path(&parts)))
    }

    pub fn walk_dirs(&self, parts: &[String], create_missing: bool) -> Result<DirFd, String> {
        let mut current = self.root_dir()?;
        for part in parts {
            current = open_child_dir(&current, part, create_missing)?;
        }
        Ok(current)
    }

    pub fn display_path(&self, parts: &[String]) -> PathBuf {
        let mut path = self.root.clone();
        for part in parts {
            path.push(part);
        }
        path
    }

    pub fn resolve_existing(&self, raw: &str) -> Result<PathBuf, String> {
        let (path, stat) = self.stat_path(raw)?;
        if stat.is_symlink {
            return Err("symlink_escape".into());
        }
        Ok(path)
    }

    pub fn resolve_for_write(&self, raw: &str) -> Result<PathBuf, String> {
        let parts = self.relative_components(raw)?;
        if parts.is_empty() {
            return Err("invalid_path".into());
        }
        match self.stat_path(raw) {
            Ok((_, stat)) if stat.is_symlink => Err("symlink_escape".into()),
            Ok((path, _)) => Ok(path),
            Err(reason) if reason == "path_not_found" => Ok(self.display_path(&parts)),
            Err(reason) => Err(reason),
        }
    }

    pub fn resolve_cwd(&self, raw: Option<&str>) -> Result<PathBuf, String> {
        match raw {
            Some(value) if !value.trim().is_empty() => {
                let dir = self.open_dir(value)?;
                let _ = dir;
                let parts = self.relative_components(value)?;
                Ok(self.display_path(&parts))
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
}

impl DirFd {
    pub fn raw(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

pub fn read_file_bytes(file: &mut File, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; limit + 1];
    let read = file.read(&mut bytes).map_err(|err| err.to_string())?;
    bytes.truncate(read);
    Ok(bytes)
}

pub fn atomic_write(parent: &DirFd, name: &str, content: &[u8]) -> Result<(), String> {
    reject_symlink_leaf(parent, name)?;
    let temp = format!(".maraton-tmp-{}", uuid::Uuid::new_v4());
    let fd = openat_create(parent.raw(), &temp)?;
    let mut file = File::from(fd);
    if let Err(err) = file.write_all(content).and_then(|_| file.sync_all()) {
        let _ = unlinkat(parent.raw(), &temp, 0);
        return Err(err.to_string());
    }
    drop(file);
    if let Err(err) = renameat(parent.raw(), &temp, parent.raw(), name) {
        let _ = unlinkat(parent.raw(), &temp, 0);
        return Err(err);
    }
    Ok(())
}

pub fn mkdir_path(scope: &ProjectScope, raw: &str) -> Result<PathBuf, String> {
    let parts = scope.relative_components(raw)?;
    if parts.is_empty() {
        return Ok(scope.root().to_path_buf());
    }
    let _ = scope.walk_dirs(&parts, true)?;
    Ok(scope.display_path(&parts))
}

pub fn unlink_path(scope: &ProjectScope, raw: &str) -> Result<PathBuf, String> {
    let parts = scope.relative_components(raw)?;
    if parts.is_empty() {
        return Err("invalid_path".into());
    }
    let parent = scope.walk_dirs(&parts[..parts.len() - 1], false)?;
    let name = parts.last().unwrap();
    let stat = fstatat_nofollow(parent.raw(), name)?;
    if stat.is_dir && !stat.is_symlink {
        unlinkat(parent.raw(), name, libc::AT_REMOVEDIR)?;
    } else {
        unlinkat(parent.raw(), name, 0)?;
    }
    Ok(scope.display_path(&parts))
}

pub fn rename_path(
    scope: &ProjectScope,
    from: &str,
    to: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let src_parts = scope.relative_components(from)?;
    if src_parts.is_empty() {
        return Err("invalid_path".into());
    }
    let src_parent = scope.walk_dirs(&src_parts[..src_parts.len() - 1], false)?;
    let src_name = src_parts.last().unwrap();
    let src_stat = fstatat_nofollow(src_parent.raw(), src_name)?;
    if src_stat.is_symlink {
        return Err("symlink_escape".into());
    }
    let (dst_parent, dst_name, dst_path) = scope.ensure_parent_dir(to)?;
    reject_symlink_leaf(&dst_parent, &dst_name)?;
    renameat(src_parent.raw(), src_name, dst_parent.raw(), &dst_name)?;
    Ok((scope.display_path(&src_parts), dst_path))
}

pub fn copy_path(scope: &ProjectScope, from: &str, to: &str) -> Result<(PathBuf, PathBuf), String> {
    let (mut src, src_path, stat) = scope.open_file(from)?;
    if !stat.is_file {
        return Err("not_a_file".into());
    }
    let mut bytes = Vec::new();
    src.read_to_end(&mut bytes).map_err(|err| err.to_string())?;
    let (parent, name, dst_path) = scope.ensure_parent_dir(to)?;
    atomic_write(&parent, &name, &bytes)?;
    Ok((src_path, dst_path))
}

pub fn list_dir_entries(dir: &DirFd, limit: usize) -> Result<(Vec<NodeEntry>, bool), String> {
    // Yeni open file description gerekir; dup aynı dizin offset'ini paylaşır.
    let listing = openat2_path(dir.raw(), ".", DIR_FLAGS as u64, 0)?;
    let raw = listing.as_raw_fd();
    std::mem::forget(listing);
    let dirp = unsafe { libc::fdopendir(raw) };
    if dirp.is_null() {
        unsafe {
            libc::close(raw);
        }
        return Err(last_error());
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    loop {
        let entry = unsafe { libc::readdir(dirp) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        let name = name.to_string_lossy();
        if name == "." || name == ".." {
            continue;
        }
        let stat = match fstatat_nofollow(dir.raw(), &name) {
            Ok(stat) => stat,
            Err(_) => continue,
        };
        entries.push(NodeEntry {
            name: name.into_owned(),
            stat,
        });
        if entries.len() >= limit {
            truncated = true;
            break;
        }
    }
    unsafe {
        libc::closedir(dirp);
    }
    Ok((entries, truncated))
}

#[derive(Debug, Clone)]
pub struct NodeEntry {
    pub name: String,
    pub stat: NodeStat,
}

fn open_root(path: &Path) -> Result<OwnedFd, String> {
    let c_path = cstring(path.as_os_str().as_bytes())?;
    let fd = unsafe { libc::open(c_path.as_ptr(), DIR_FLAGS) };
    owned_fd(fd)
}

fn probe_openat2(dirfd: RawFd) -> Result<(), String> {
    match openat2_path(dirfd, ".", DIR_FLAGS as u64, 0) {
        Ok(_) => Ok(()),
        Err(reason) if reason == "openat2_unavailable" => Err(reason),
        Err(_) => {
            // `.` openat2 destekleniyorsa dizin açılır. Başka hata kök sorunudur.
            let how_ok = openat2_raw(dirfd, ".", DIR_FLAGS as u64, 0);
            match how_ok {
                Ok(fd) => {
                    drop(fd);
                    Ok(())
                }
                Err(reason) => Err(reason),
            }
        }
    }
}

fn open_child_dir(parent: &DirFd, name: &str, create_missing: bool) -> Result<DirFd, String> {
    match openat2_path(
        parent.raw(),
        name,
        (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) as u64,
        0,
    ) {
        Ok(fd) => Ok(DirFd { fd: Arc::new(fd) }),
        Err(reason) if reason == "path_not_found" && create_missing => {
            mkdirat(parent.raw(), name)?;
            let fd = openat2_path(
                parent.raw(),
                name,
                (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) as u64,
                0,
            )?;
            Ok(DirFd { fd: Arc::new(fd) })
        }
        Err(reason) => Err(reason),
    }
}

fn openat2_path(dirfd: RawFd, name: &str, flags: u64, mode: u64) -> Result<OwnedFd, String> {
    openat2_raw(dirfd, name, flags, mode)
}

fn openat2_raw(dirfd: RawFd, name: &str, flags: u64, mode: u64) -> Result<OwnedFd, String> {
    if name.contains('/') || name.contains('\0') {
        return Err("invalid_path".into());
    }
    let c_name = cstring(name.as_bytes())?;
    let mut how = unsafe { std::mem::zeroed::<libc::open_how>() };
    how.flags = flags;
    how.mode = mode;
    how.resolve = RESOLVE_FLAGS | libc::RESOLVE_NO_MAGICLINKS;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dirfd,
            c_name.as_ptr(),
            &how as *const libc::open_how,
            std::mem::size_of::<libc::open_how>(),
        ) as i32
    };
    owned_fd(fd)
}

fn openat_create(dirfd: RawFd, name: &str) -> Result<OwnedFd, String> {
    let c_name = cstring(name.as_bytes())?;
    let fd = unsafe { libc::openat(dirfd, c_name.as_ptr(), FILE_WRITE_FLAGS, 0o644) };
    owned_fd(fd)
}

fn reject_symlink_leaf(parent: &DirFd, name: &str) -> Result<(), String> {
    match fstatat_nofollow(parent.raw(), name) {
        Ok(stat) if stat.is_symlink => Err("symlink_escape".into()),
        Ok(_) => Ok(()),
        Err(reason) if reason == "path_not_found" => Ok(()),
        Err(reason) => Err(reason),
    }
}

fn fstatat_nofollow(dirfd: RawFd, name: &str) -> Result<NodeStat, String> {
    let c_name = cstring(name.as_bytes())?;
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let rc = unsafe { libc::fstatat(dirfd, c_name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) };
    if rc != 0 {
        return Err(map_errno());
    }
    Ok(stat_to_node(&stat))
}

fn fstat_fd(fd: RawFd) -> Result<NodeStat, String> {
    let mut stat = unsafe { std::mem::zeroed::<libc::stat>() };
    let rc = unsafe { libc::fstat(fd, &mut stat) };
    if rc != 0 {
        return Err("directory_handle_invalid".into());
    }
    Ok(stat_to_node(&stat))
}

fn fstat_node(fd: RawFd) -> Result<NodeStat, String> {
    fstat_fd(fd)
}

fn stat_to_node(stat: &libc::stat) -> NodeStat {
    let file_type = stat.st_mode & libc::S_IFMT;
    NodeStat {
        is_dir: file_type == libc::S_IFDIR,
        is_file: file_type == libc::S_IFREG,
        is_symlink: file_type == libc::S_IFLNK,
        size: stat.st_size as u64,
        readonly: stat.st_mode & 0o222 == 0,
    }
}

fn mkdirat(dirfd: RawFd, name: &str) -> Result<(), String> {
    let c_name = cstring(name.as_bytes())?;
    let rc = unsafe { libc::mkdirat(dirfd, c_name.as_ptr(), 0o755) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EEXIST) {
            return Ok(());
        }
        return Err(map_io(err));
    }
    Ok(())
}

fn unlinkat(dirfd: RawFd, name: &str, flags: i32) -> Result<(), String> {
    let c_name = cstring(name.as_bytes())?;
    let rc = unsafe { libc::unlinkat(dirfd, c_name.as_ptr(), flags) };
    if rc != 0 {
        return Err(map_errno());
    }
    Ok(())
}

fn renameat(old_dir: RawFd, old_name: &str, new_dir: RawFd, new_name: &str) -> Result<(), String> {
    let old = cstring(old_name.as_bytes())?;
    let new = cstring(new_name.as_bytes())?;
    let rc = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            old_dir,
            old.as_ptr(),
            new_dir,
            new.as_ptr(),
            0,
        ) as i32
    };
    if rc != 0 {
        return Err(map_errno());
    }
    Ok(())
}

fn dup_fd(fd: RawFd) -> Result<OwnedFd, String> {
    let duplicated = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    owned_fd(duplicated).map_err(|_| "directory_handle_invalid".into())
}

fn owned_fd(fd: i32) -> Result<OwnedFd, String> {
    if fd < 0 {
        Err(map_errno())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

fn cstring(bytes: &[u8]) -> Result<CString, String> {
    CString::new(bytes).map_err(|_| "invalid_path".into())
}

fn map_errno() -> String {
    map_io(std::io::Error::last_os_error())
}

fn last_error() -> String {
    map_errno()
}

fn map_io(err: std::io::Error) -> String {
    match err.raw_os_error() {
        Some(libc::ENOSYS) => "openat2_unavailable".into(),
        Some(libc::ENOENT) => "path_not_found".into(),
        Some(libc::ELOOP) | Some(libc::EXDEV) => "symlink_escape".into(),
        Some(libc::ENOTDIR) => "not_a_directory".into(),
        Some(libc::EBADF) => "directory_handle_invalid".into(),
        Some(libc::EEXIST) => "path_exists".into(),
        _ => err.to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "maraton-scope-{name}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn lost_directory_handle_returns_error() {
        let root = temp_root("lost");
        fs::write(root.join("notes.txt"), "ok").unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        scope.invalidate_root_handle_for_tests();
        let err = scope.open_file("notes.txt").unwrap_err();
        assert_eq!(err, "directory_handle_invalid");
    }

    #[test]
    fn nested_symlink_escape_is_rejected() {
        let root = temp_root("nested");
        let outside = temp_root("nested-out");
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        fs::create_dir(root.join("inner")).unwrap();
        symlink(&outside, root.join("inner/link")).unwrap();
        symlink(root.join("inner/link"), root.join("chain")).unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        assert!(scope.open_file("chain/secret.txt").is_err());
        assert!(scope.open_file("inner/link/secret.txt").is_err());
    }
}
