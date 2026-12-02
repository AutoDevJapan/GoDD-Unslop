use std::{
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs::{File, Permissions},
    io,
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::{MetadataExt, PermissionsExt, fchown},
    },
    ptr,
};

pub(super) fn copy(source: &File, staged: &File) -> io::Result<()> {
    let original = source.metadata()?;
    let current = staged.metadata()?;
    #[cfg(target_os = "macos")]
    {
        use std::os::darwin::fs::MetadataExt;
        if original.st_flags() != current.st_flags() {
            return Err(io::Error::other("Cannot preserve the original file flags"));
        }
    }
    let uid = (original.uid() != current.uid()).then(|| original.uid());
    let gid = (original.gid() != current.gid()).then(|| original.gid());
    if uid.is_some() || gid.is_some() {
        fchown(staged, uid, gid)?;
    }
    staged.set_permissions(Permissions::from_mode(original.mode() & 0o7777))?;
    let attrs = read_attributes(source.as_raw_fd())?;
    write_attributes(staged.as_raw_fd(), &attrs)?;
    if read_attributes(staged.as_raw_fd())? != attrs {
        return Err(io::Error::other(
            "Extended attributes changed while staging",
        ));
    }
    #[cfg(target_os = "macos")]
    copy_acl(source.as_raw_fd(), staged.as_raw_fd())?;

    let current = staged.metadata()?;
    if current.mode() != original.mode()
        || current.uid() != original.uid()
        || current.gid() != original.gid()
    {
        return Err(io::Error::other(
            "File ownership or mode changed while staging",
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn flistxattr(fd: c_int, list: *mut c_char, len: usize) -> isize;
    fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, len: usize) -> isize;
    fn fsetxattr(
        fd: c_int,
        name: *const c_char,
        value: *const c_void,
        len: usize,
        flags: c_int,
    ) -> c_int;
    fn fremovexattr(fd: c_int, name: *const c_char) -> c_int;
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn flistxattr(fd: c_int, list: *mut c_char, len: usize, options: c_int) -> isize;
    fn fgetxattr(
        fd: c_int,
        name: *const c_char,
        value: *mut c_void,
        len: usize,
        position: u32,
        options: c_int,
    ) -> isize;
    fn fsetxattr(
        fd: c_int,
        name: *const c_char,
        value: *const c_void,
        len: usize,
        position: u32,
        options: c_int,
    ) -> c_int;
    fn fremovexattr(fd: c_int, name: *const c_char, options: c_int) -> c_int;
    fn acl_get_fd(fd: c_int) -> *mut c_void;
    fn acl_set_fd(fd: c_int, acl: *mut c_void) -> c_int;
    fn acl_init(count: c_int) -> *mut c_void;
    fn acl_free(acl: *mut c_void) -> c_int;
}

type Attributes = BTreeMap<CString, Vec<u8>>;

fn attribute_names(fd: RawFd) -> io::Result<Vec<CString>> {
    let names = read_bytes(|buffer, len| {
        // SAFETY: read_bytes supplies null for a sizing call or a buffer of len bytes.
        #[cfg(target_os = "linux")]
        let result = unsafe { flistxattr(fd, buffer.cast(), len) };
        #[cfg(target_os = "macos")]
        let result = unsafe { flistxattr(fd, buffer.cast(), len, 0) };
        result
    });
    let names = match names {
        Ok(names) => names,
        Err(error) if error.kind() == io::ErrorKind::Unsupported => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    names
        .split_inclusive(|&byte| byte == 0)
        .map(|name| {
            CStr::from_bytes_with_nul(name)
                .map(CStr::to_owned)
                .map_err(|_| io::ErrorKind::InvalidData.into())
        })
        .collect()
}

fn read_attributes(fd: RawFd) -> io::Result<Attributes> {
    let mut attrs = BTreeMap::new();
    for name in attribute_names(fd)? {
        let value = read_bytes(|buffer, len| {
            // SAFETY: name is NUL-terminated, and read_bytes bounds the buffer.
            #[cfg(target_os = "linux")]
            let result = unsafe { fgetxattr(fd, name.as_ptr(), buffer, len) };
            #[cfg(target_os = "macos")]
            let result = unsafe { fgetxattr(fd, name.as_ptr(), buffer, len, 0, 0) };
            result
        })?;
        attrs.insert(name, value);
    }
    Ok(attrs)
}

fn write_attributes(fd: RawFd, attrs: &Attributes) -> io::Result<()> {
    let current = read_attributes(fd)?;
    for name in current.keys() {
        if !attrs.contains_key(name) {
            // SAFETY: name is NUL-terminated and fd belongs to the staged file.
            #[cfg(target_os = "linux")]
            let result = unsafe { fremovexattr(fd, name.as_ptr()) };
            #[cfg(target_os = "macos")]
            let result = unsafe { fremovexattr(fd, name.as_ptr(), 0) };
            check_result(result)?;
        }
    }
    for (name, value) in attrs {
        if current.get(name) == Some(value) {
            continue;
        }
        // SAFETY: name is NUL-terminated and value has value.len() bytes.
        #[cfg(target_os = "linux")]
        let result = unsafe { fsetxattr(fd, name.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
        #[cfg(target_os = "macos")]
        let result =
            unsafe { fsetxattr(fd, name.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) };
        check_result(result)?;
    }
    Ok(())
}

fn read_bytes(read: impl Fn(*mut c_void, usize) -> isize) -> io::Result<Vec<u8>> {
    let size = read(ptr::null_mut(), 0);
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    if size == 0 {
        return Ok(Vec::new());
    }
    let mut bytes = vec![0; size as usize];
    let read = read(bytes.as_mut_ptr().cast(), bytes.len());
    if read < 0 {
        return Err(io::Error::last_os_error());
    }
    bytes.truncate(read as usize);
    Ok(bytes)
}

fn check_result(result: c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "macos")]
struct Acl(*mut c_void);

#[cfg(target_os = "macos")]
impl Acl {
    fn read(fd: RawFd) -> io::Result<Option<Self>> {
        // SAFETY: fd belongs to an open file. A non-null result is owned.
        let acl = unsafe { acl_get_fd(fd) };
        if !acl.is_null() {
            return Ok(Some(Self(acl)));
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            // Darwin reports ENOENT when a valid descriptor has no ACL.
            io::ErrorKind::NotFound | io::ErrorKind::Unsupported => Ok(None),
            _ => Err(error),
        }
    }

    fn apply(&self, fd: RawFd) -> io::Result<()> {
        // SAFETY: this is an owned ACL and fd is open for the staged file.
        check_result(unsafe { acl_set_fd(fd, self.0) })
    }
}

#[cfg(target_os = "macos")]
impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: drop releases the ACL returned by acl_get_fd or acl_init.
        unsafe { acl_free(self.0) };
    }
}

#[cfg(target_os = "macos")]
fn clear_acl(fd: RawFd) -> io::Result<()> {
    if Acl::read(fd)?.is_some() {
        // SAFETY: acl_init allocates an empty ACL, which is used to clear inherited ACEs.
        let acl = unsafe { acl_init(0) };
        if acl.is_null() {
            return Err(io::Error::last_os_error());
        }
        Acl(acl).apply(fd)?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn copy_acl(source: RawFd, staged: RawFd) -> io::Result<()> {
    match Acl::read(source)? {
        // Copy the entire ACL, including inherited entries. copyfile(3)
        // would substitute the stage directory's inherited entries.
        Some(acl) => acl.apply(staged),
        None => clear_acl(staged),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn make_private(directory: &std::path::Path) -> io::Result<()> {
    let directory = File::open(directory)?;
    clear_acl(directory.as_raw_fd())
}
