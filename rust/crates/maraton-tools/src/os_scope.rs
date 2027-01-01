use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

const ROOT_RESOLVE_FLAGS: u64 =
    libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
const DESCENDANT_RESOLVE_FLAGS: u64 = ROOT_RESOLVE_FLAGS | libc::RESOLVE_NO_XDEV;
const DIR_FLAGS: i32 = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
const FILE_READ_FLAGS: i32 = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW;
const FILE_READ_NONBLOCK_FLAGS: i32 = FILE_READ_FLAGS | libc::O_NONBLOCK;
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
    pub nlink: u64,
    pub hardlink_risk: bool,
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
            let (fd, opened) = open_root(root, true)?;
            probe_openat2(fd.as_raw_fd())?;
            Ok(Self {
                root: opened,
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
        self.open_file_with_flags(raw, FILE_READ_FLAGS)
    }

    pub fn open_regular_file(&self, raw: &str) -> Result<(File, PathBuf, NodeStat), String> {
        self.open_file_with_flags(raw, FILE_READ_NONBLOCK_FLAGS)
    }

    fn open_file_with_flags(
        &self,
        raw: &str,
        flags: i32,
    ) -> Result<(File, PathBuf, NodeStat), String> {
        let parts = self.relative_components(raw)?;
        if parts.is_empty() {
            return Err("not_a_file".into());
        }
        let parent = self.walk_dirs(&parts[..parts.len() - 1], false)?;
        let name = parts.last().unwrap();
        let fd = openat2_path(parent.raw(), name, flags as u64, 0)?;
        let stat = fstat_node(fd.as_raw_fd())?;
        if !stat.is_file {
            return Err("not_a_file".into());
        }
        reject_hardlinked_regular(&stat)?;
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
        reject_hardlinked_regular(&stat)?;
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

pub fn reject_hardlink_on_file(file: &File) -> Result<NodeStat, String> {
    let stat = fstat_node(file.as_raw_fd())?;
    reject_hardlinked_regular(&stat)?;
    Ok(stat)
}

pub fn read_file_bytes(file: &mut File, limit: usize) -> Result<Vec<u8>, String> {
    read_bytes_limited(file, limit)
}

pub fn read_bytes_limited<R: Read>(reader: &mut R, limit: usize) -> Result<Vec<u8>, String> {
    let cap = limit
        .checked_add(1)
        .ok_or_else(|| "okuma sınırı geçersiz".to_string())?;
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    while bytes.len() < cap {
        let want = (cap - bytes.len()).min(buf.len());
        match reader.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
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
    reject_hardlink_on_file(&src)?;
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

fn descendant_openat2_resolve_flags() -> u64 {
    DESCENDANT_RESOLVE_FLAGS
}

fn root_openat2_resolve_flags() -> u64 {
    ROOT_RESOLVE_FLAGS
}

fn reject_hardlinked_regular(stat: &NodeStat) -> Result<(), String> {
    if stat.is_file && stat.nlink > 1 {
        return Err("hardlink_rejected".into());
    }
    Ok(())
}

fn open_root(path: &Path, create_missing: bool) -> Result<(OwnedFd, PathBuf), String> {
    let absolute = absolute_walk_path(path)?;
    let slash = cstring(b"/")?;
    let mut current = owned_fd(unsafe { libc::open(slash.as_ptr(), DIR_FLAGS) })?;
    for component in absolute.components() {
        match component {
            Component::RootDir | Component::CurDir => {}
            Component::Prefix(_) | Component::ParentDir => {
                return Err("invalid_path".into());
            }
            Component::Normal(name) => {
                let name = name.to_str().ok_or_else(|| "invalid_path".to_string())?;
                current = open_root_component(
                    current.as_raw_fd(),
                    name,
                    create_missing,
                    root_openat2_resolve_flags(),
                )?;
            }
        }
    }
    let opened = fd_kernel_path(current.as_raw_fd()).unwrap_or(absolute);
    Ok((current, opened))
}

fn open_root_component(
    dirfd: RawFd,
    name: &str,
    create_missing: bool,
    resolve: u64,
) -> Result<OwnedFd, String> {
    match openat2_with(dirfd, name, DIR_FLAGS as u64, 0, resolve) {
        Ok(fd) => Ok(fd),
        Err(reason) if reason == "path_not_found" && create_missing => {
            mkdirat(dirfd, name)?;
            openat2_with(dirfd, name, DIR_FLAGS as u64, 0, resolve)
        }
        Err(reason) => Err(reason),
    }
}

fn absolute_walk_path(path: &Path) -> Result<PathBuf, String> {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|err| err.to_string())?
            .join(path)
    };
    let normalized = normalize(&joined);
    if !normalized.is_absolute() {
        return Err("invalid_path".into());
    }
    Ok(normalized)
}

fn fd_kernel_path(fd: RawFd) -> Option<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{fd}")).ok()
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
    openat2_with(dirfd, name, flags, mode, descendant_openat2_resolve_flags())
}

fn openat2_raw(dirfd: RawFd, name: &str, flags: u64, mode: u64) -> Result<OwnedFd, String> {
    openat2_path(dirfd, name, flags, mode)
}

fn openat2_with(
    dirfd: RawFd,
    name: &str,
    flags: u64,
    mode: u64,
    resolve: u64,
) -> Result<OwnedFd, String> {
    if name.contains('/') || name.contains('\0') {
        return Err("invalid_path".into());
    }
    let c_name = cstring(name.as_bytes())?;
    let mut how = unsafe { std::mem::zeroed::<libc::open_how>() };
    how.flags = flags;
    how.mode = mode;
    how.resolve = resolve;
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
        nlink: stat.st_nlink,
        hardlink_risk: file_type == libc::S_IFREG && stat.st_nlink > 1,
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
        Some(libc::ELOOP) => "symlink_escape".into(),
        Some(libc::EXDEV) => "mount_crossing".into(),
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
    let mut spans = Vec::new();
    collect_assignment_spans(&lowered, "api_key", &mut spans);
    collect_assignment_spans(&lowered, "apikey", &mut spans);
    collect_assignment_spans(&lowered, "api-key", &mut spans);
    collect_assignment_spans(&lowered, "password", &mut spans);
    collect_assignment_spans(&lowered, "passwd", &mut spans);
    collect_assignment_spans(&lowered, "secret", &mut spans);
    collect_assignment_spans(&lowered, "token", &mut spans);
    collect_prefixed_spans(&lowered, "authorization:", &mut spans);
    collect_prefixed_spans(&lowered, "bearer ", &mut spans);
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort_by_key(|span| span.0);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for span in spans {
        if let Some(last) = merged.last_mut() {
            if span.0 <= last.1 {
                last.1 = last.1.max(span.1);
                continue;
            }
        }
        merged.push(span);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end) in merged {
        if start > text.len() || end > text.len() || start > end {
            continue;
        }
        out.push_str(&text[cursor..start]);
        out.push_str("[redacted]");
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn collect_assignment_spans(lowered: &str, key: &str, spans: &mut Vec<(usize, usize)>) {
    let mut from = 0usize;
    while let Some(rel) = lowered[from..].find(key) {
        let start = from + rel;
        let after_key = start + key.len();
        let rest = &lowered[after_key..];
        let trimmed = rest.trim_start();
        let skipped = rest.len() - trimmed.len();
        if let Some(sep) = trimmed.chars().next() {
            if sep == '=' || sep == ':' {
                let value_at = after_key + skipped + sep.len_utf8();
                let value_rel = lowered[value_at..].len() - lowered[value_at..].trim_start().len();
                let value_start = value_at + value_rel;
                let value_end = secret_value_end(lowered, value_start);
                if value_end > value_start {
                    spans.push((value_start, value_end));
                }
            }
        }
        from = after_key;
    }
}

fn collect_prefixed_spans(lowered: &str, prefix: &str, spans: &mut Vec<(usize, usize)>) {
    let mut from = 0usize;
    while let Some(rel) = lowered[from..].find(prefix) {
        let value_start = from + rel + prefix.len();
        let value_end = secret_value_end(lowered, value_start);
        if value_end > value_start {
            spans.push((from + rel, value_end));
        }
        from = value_start;
    }
}

fn secret_value_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() {
        let ch = bytes[index];
        if ch.is_ascii_whitespace() || matches!(ch, b'"' | b'\'' | b'<' | b'>' | b',' | b';') {
            break;
        }
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, MetadataExt};
    use std::process::Command;

    struct NestedMountGuard {
        path: PathBuf,
    }

    impl Drop for NestedMountGuard {
        fn drop(&mut self) {
            let _ = Command::new("sudo")
                .args(["-n", "umount"])
                .arg(&self.path)
                .status();
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn try_mount_tmpfs(path: &Path) -> bool {
        fs::create_dir_all(path).is_ok()
            && Command::new("sudo")
                .args(["-n", "mount", "-t", "tmpfs", "tmpfs"])
                .arg(path)
                .status()
                .map(|status| status.success())
                .unwrap_or(false)
    }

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
    fn docs_mentioning_api_key_name_are_not_fully_redacted() {
        let text = "API anahtarı MARATON_MODEL_API_KEY ortam değişkeninden alınır.";
        assert_eq!(redact_secrets(text), text);
    }

    #[test]
    fn assigned_secret_values_are_redacted() {
        let redacted = redact_secrets("api_key=supersecret-token and keep");
        assert!(!redacted.contains("supersecret-token"));
        assert!(redacted.contains("[redacted]"));
        assert!(redacted.contains("keep"));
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

    #[test]
    fn regular_single_link_file_can_be_opened() {
        let root = temp_root("single-link");
        fs::write(root.join("notes.txt"), "ok").unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let (_file, _path, stat) = scope.open_file("notes.txt").unwrap();
        assert!(stat.is_file);
        assert_eq!(stat.nlink, 1);
        assert!(!stat.hardlink_risk);
    }

    #[test]
    fn hardlinked_regular_file_is_rejected_on_open() {
        let root = temp_root("hard-open");
        let outside = temp_root("hard-open-out");
        fs::write(outside.join("secret.txt"), "gizli-icerik").unwrap();
        fs::hard_link(outside.join("secret.txt"), root.join("alias.txt")).unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let err = scope.open_file("alias.txt").unwrap_err();
        assert_eq!(err, "hardlink_rejected");
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "gizli-icerik"
        );
    }

    #[test]
    fn openat2_security_flags_are_applied() {
        let descendant = descendant_openat2_resolve_flags();
        let root = root_openat2_resolve_flags();
        assert_eq!(
            descendant,
            libc::RESOLVE_BENEATH
                | libc::RESOLVE_NO_SYMLINKS
                | libc::RESOLVE_NO_MAGICLINKS
                | libc::RESOLVE_NO_XDEV
        );
        assert_eq!(
            root,
            libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS
        );
        assert_eq!(root & libc::RESOLVE_NO_XDEV, 0);
        assert_ne!(descendant & libc::RESOLVE_NO_XDEV, 0);
    }

    #[test]
    fn nested_mount_crossing_is_rejected() {
        let proc_dev = match fs::metadata("/proc") {
            Ok(meta) => meta.dev(),
            Err(err) => {
                panic!("nested mount test ortamı /proc metadata okuyamadı: {err}");
            }
        };
        let root_dev = fs::metadata("/").unwrap().dev();
        if proc_dev == root_dev {
            panic!(
                "nested mount test ortamı izin vermiyor: /proc ile / aynı filesystem; test çalıştırılmadı"
            );
        }
        let scope = ProjectScope::new("/").expect("kök mount noktası proje kökü olabilir");
        let err = scope.open_dir("proc").unwrap_err();
        assert_eq!(err, "mount_crossing");

        let isolated = temp_root("nested-mount");
        let nested = isolated.join("nested");
        if try_mount_tmpfs(&nested) {
            let _guard = NestedMountGuard {
                path: nested.clone(),
            };
            assert_ne!(
                fs::metadata(&nested).unwrap().dev(),
                fs::metadata(&isolated).unwrap().dev(),
                "tmpfs nested mount ayrı filesystem olmalı"
            );
            let isolated_scope = ProjectScope::new(&isolated).unwrap();
            let nested_err = isolated_scope.open_dir("nested").unwrap_err();
            assert_eq!(nested_err, "mount_crossing");
            fs::create_dir(isolated.join("same")).unwrap();
            isolated_scope
                .open_dir("same")
                .expect("aynı filesystem alt dizini açılabilmeli");
        } else {
            let second_mount = ["tmp", "run", "sys", "dev/shm"]
                .into_iter()
                .find(|name| {
                    fs::metadata(format!("/{name}"))
                        .map(|meta| meta.dev() != root_dev)
                        .unwrap_or(false)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "nested mount test ortamı ikinci geçişi doğrulayamadı: tmpfs kurulamadı ve /tmp, /run, /sys, /dev/shm aynı filesystem"
                    )
                });
            let second_err = scope.open_dir(second_mount).unwrap_err();
            assert_eq!(second_err, "mount_crossing");
        }

        let same = scope.open_dir("usr");
        assert!(
            same.is_ok(),
            "aynı filesystem alt dizini açılabilmeli: {same:?}"
        );
        let _ = fs::remove_dir_all(&isolated);
    }

    #[test]
    fn root_mount_point_itself_is_allowed() {
        let root = temp_root("root-mount");
        fs::write(root.join("notes.txt"), "ok").unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let (_file, _path, stat) = scope.open_file("notes.txt").unwrap();
        assert!(stat.is_file);
    }

    #[test]
    fn root_descriptor_rejects_symlink_root() {
        let real = temp_root("root-real");
        let outside = temp_root("root-out");
        fs::write(outside.join("secret.txt"), "disari").unwrap();
        fs::write(real.join("marker.txt"), "icerde").unwrap();
        let link = std::env::temp_dir().join(format!(
            "maraton-scope-root-link-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        symlink(&outside, &link).unwrap();
        let err = ProjectScope::new(&link).unwrap_err();
        assert!(
            err == "symlink_escape" || err == "not_a_directory" || err.contains("symlink"),
            "symlink kök takip edilmemeli: {err}"
        );
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "disari"
        );
        let _ = fs::remove_file(&link);
        let _ = fs::remove_dir_all(&real);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn root_descriptor_symlink_race_cannot_open_outside() {
        let parent = temp_root("root-race-parent");
        let real = parent.join("project");
        let outside = temp_root("root-race-out");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("marker.txt"), "icerde").unwrap();
        fs::write(outside.join("secret.txt"), "disari").unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&stop);
        let real_clone = real.clone();
        let outside_clone = outside.clone();
        let attacker = std::thread::spawn(move || {
            let backup = real_clone.with_extension("bak");
            while !flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = fs::rename(&real_clone, &backup);
                let _ = symlink(&outside_clone, &real_clone);
                let _ = fs::remove_file(&real_clone);
                let _ = fs::rename(&backup, &real_clone);
            }
        });
        for _ in 0..50 {
            if let Ok(scope) = ProjectScope::new(&real) {
                if let Ok((mut file, _path, _stat)) = scope.open_file("secret.txt") {
                    let mut buf = String::new();
                    let _ = std::io::Read::read_to_string(&mut file, &mut buf);
                    assert_ne!(buf, "disari", "symlink yarışı dış kökü açtı");
                }
                if let Ok((mut file, _path, _stat)) = scope.open_file("marker.txt") {
                    let mut buf = String::new();
                    let _ = std::io::Read::read_to_string(&mut file, &mut buf);
                    assert_eq!(buf, "icerde");
                }
            }
            assert_eq!(
                fs::read_to_string(outside.join("secret.txt")).unwrap(),
                "disari"
            );
        }
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        attacker.join().unwrap();
        assert_eq!(
            fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "disari"
        );
    }

    #[test]
    fn non_linux_platform_has_no_path_fallback() {
        let source = include_str!("os_scope.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        assert!(production.contains("linux_dirfd_required"));
        assert!(production.contains("openat2_unavailable"));
        assert!(!production.contains("std::fs::read("));
        assert!(!production.contains("fs::read_to_string("));
        assert!(!production.contains("fs::read("));
        #[cfg(not(target_os = "linux"))]
        {
            let err = ProjectScope::new(std::env::temp_dir()).unwrap_err();
            assert_eq!(err, "linux_dirfd_required");
        }
        #[cfg(target_os = "linux")]
        {
            let root = temp_root("linux-ok");
            assert!(ProjectScope::new(&root).is_ok());
        }
    }

    struct ChunkedReader {
        data: Vec<u8>,
        pos: usize,
        chunk: usize,
        interrupts_left: usize,
        fail_after: Option<usize>,
        reads: usize,
    }

    impl ChunkedReader {
        fn new(data: &[u8], chunk: usize) -> Self {
            Self {
                data: data.to_vec(),
                pos: 0,
                chunk,
                interrupts_left: 0,
                fail_after: None,
                reads: 0,
            }
        }
    }

    impl Read for ChunkedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.interrupts_left > 0 {
                self.interrupts_left -= 1;
                return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));
            }
            if self.fail_after.is_some_and(|limit| self.pos >= limit) {
                return Err(std::io::Error::other("kontrollü okuma hatası"));
            }
            if self.pos >= self.data.len() || buf.is_empty() {
                return Ok(0);
            }
            let mut take = self.chunk.min(buf.len()).min(self.data.len() - self.pos);
            if let Some(limit) = self.fail_after {
                take = take.min(limit.saturating_sub(self.pos));
                if take == 0 {
                    return Err(std::io::Error::other("kontrollü okuma hatası"));
                }
            }
            buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
            self.pos += take;
            self.reads += 1;
            Ok(take)
        }
    }

    #[test]
    fn short_reads_continue_until_eof() {
        let payload = b"kisa-okuma-kaniti-0123456789";
        let mut reader = ChunkedReader::new(payload, 3);
        let bytes = read_bytes_limited(&mut reader, 64).expect("kısa okumalar birleşmeli");
        assert_eq!(bytes, payload);
        assert!(
            reader.reads > 1,
            "kontrollü okuyucu birden fazla kısa okuma üretmeli"
        );
        assert_eq!(reader.pos, payload.len());
    }

    #[test]
    fn interrupted_reads_are_retried() {
        let payload = b"interrupt-sonrasi";
        let mut reader = ChunkedReader::new(payload, 4);
        reader.interrupts_left = 2;
        let bytes = read_bytes_limited(&mut reader, 64).expect("Interrupted yeniden denenmeli");
        assert_eq!(bytes, payload);
    }

    #[test]
    fn read_error_does_not_return_partial_success() {
        let mut reader = ChunkedReader::new(b"abcdef", 2);
        reader.fail_after = Some(2);
        let err = read_bytes_limited(&mut reader, 64).unwrap_err();
        assert!(
            err.contains("kontrollü okuma hatası") || err.contains("okuma"),
            "{err}"
        );
    }

    #[test]
    fn disk_file_is_read_fully_until_eof() {
        let root = temp_root("full-read");
        let payload: Vec<u8> = (0..10_000).map(|i| (i % 251) as u8).collect();
        fs::write(root.join("full.bin"), &payload).unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let (mut file, _, _) = scope.open_regular_file("full.bin").unwrap();
        let bytes = read_file_bytes(&mut file, payload.len()).unwrap();
        assert_eq!(bytes, payload);
    }

    #[test]
    fn exact_limit_file_is_accepted() {
        let root = temp_root("exact-limit");
        let payload = vec![7u8; 32];
        fs::write(root.join("exact.bin"), &payload).unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let (mut file, _, _) = scope.open_regular_file("exact.bin").unwrap();
        let bytes = read_file_bytes(&mut file, 32).unwrap();
        assert_eq!(bytes.len(), 32);
        assert_eq!(bytes, payload);
    }

    #[test]
    fn limit_plus_one_file_exceeds_limit() {
        let root = temp_root("over-limit");
        let payload = vec![9u8; 33];
        fs::write(root.join("over.bin"), &payload).unwrap();
        let scope = ProjectScope::new(&root).unwrap();
        let (mut file, _, _) = scope.open_regular_file("over.bin").unwrap();
        let bytes = read_file_bytes(&mut file, 32).unwrap();
        assert_eq!(bytes.len(), 33);
        assert!(bytes.len() > 32);
    }
}
