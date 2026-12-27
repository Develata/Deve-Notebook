//! ACL checks on open file and directory descriptors.

use std::fs::File;
use std::io;

#[cfg(target_os = "macos")]
/// Does the file grant access beyond its owner?
pub fn allows_others(file: &File) -> io::Result<bool> {
    macos::allows_others(file)
}

#[cfg(target_os = "macos")]
pub(crate) use macos::{allows_writes_by_others, has_entries};

#[cfg(not(target_os = "macos"))]
pub(crate) fn allows_writes_by_others(_: &File, _: u32, _: bool) -> io::Result<bool> {
    // On Linux the mode already reflects effective write grants through the ACL mask.
    Ok(false)
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::ptr::{self, NonNull};

    use libc::{c_int, c_void};

    const ALLOW: c_int = 1;
    const DENY: c_int = 2;
    const FIRST_ENTRY: c_int = 0;
    const NEXT_ENTRY: c_int = -1;
    const ID_TYPE_UID: c_int = 0;

    // An ancestor is judged by its ALLOW entries alone, read in no order and
    // without their inheritance flags, so this is conservative: an entry that
    // only applies to children (only_inherit) and grants one of these rights
    // is refused too, and the remedy is to remove that entry.
    const WRITE_PERMISSIONS: u64 = (1 << 2) // ACL_WRITE_DATA (add_file)
        | (1 << 4) // ACL_DELETE
        | (1 << 5) // ACL_APPEND_DATA (add_subdirectory)
        | (1 << 6) // ACL_DELETE_CHILD
        | (1 << 8) // ACL_WRITE_ATTRIBUTES
        | (1 << 10) // ACL_WRITE_EXTATTRIBUTES
        | (1 << 12) // ACL_WRITE_SECURITY
        | (1 << 13); // ACL_CHANGE_OWNER

    // On a sticky directory others may add entries, and may change its times
    // or attributes, but the sticky bit does not hold against an ACL: an allowed
    // delete or delete_child on the directory or on an entry overrides it, and
    // writesecurity or chown lets another user change its mode, ACL or owner.
    const STICKY_PERMISSIONS: u64 = (1 << 4) // ACL_DELETE
        | (1 << 6) // ACL_DELETE_CHILD
        | (1 << 12) // ACL_WRITE_SECURITY
        | (1 << 13); // ACL_CHANGE_OWNER

    // Darwin sys/acl.h and membership.h. The ACL and its entries are opaque.
    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn acl_get_fd(fd: c_int) -> *mut c_void;
        fn acl_free(object: *mut c_void) -> c_int;
        fn acl_get_entry(acl: *mut c_void, index: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
        fn acl_get_permset_mask_np(entry: *mut c_void, mask: *mut u64) -> c_int;
        fn acl_get_qualifier(entry: *mut c_void) -> *mut c_void;
        fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> c_int;
        fn mbr_uuid_to_id(uuid: *const u8, id: *mut libc::id_t, id_type: *mut c_int) -> c_int;
    }

    struct AclObject(NonNull<c_void>);

    impl Drop for AclObject {
        fn drop(&mut self) {
            // SAFETY: this object owns an allocation from the Darwin ACL API.
            #[allow(unsafe_code)]
            unsafe {
                acl_free(self.0.as_ptr());
            }
        }
    }

    fn extended_acl(file: &File) -> io::Result<Option<AclObject>> {
        // SAFETY: the descriptor is live and the returned ACL is owned.
        #[allow(unsafe_code)]
        let acl = unsafe { acl_get_fd(file.as_raw_fd()) };
        if let Some(acl) = NonNull::new(acl) {
            return Ok(Some(AclObject(acl)));
        }
        super::no_entry(io::Error::last_os_error())
    }

    pub(crate) fn has_entries(file: &File) -> io::Result<bool> {
        let Some(acl) = extended_acl(file)? else {
            return Ok(false);
        };
        let mut entry = ptr::null_mut();
        // SAFETY: the ACL outlives the borrowed entry and the output pointer
        // is valid. Darwin reports EINVAL at the end of a valid iterator.
        #[allow(unsafe_code)]
        if unsafe { acl_get_entry(acl.0.as_ptr(), FIRST_ENTRY, &mut entry) } == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINVAL) => Ok(false),
            _ => Err(error),
        }
    }

    pub(crate) fn allows_writes_by_others(file: &File, uid: u32, sticky: bool) -> io::Result<bool> {
        let permissions = if sticky {
            STICKY_PERMISSIONS
        } else {
            WRITE_PERMISSIONS
        };
        any_grant(file, permissions, |uuid| {
            let mut id = 0;
            let mut id_type = 0;
            // SAFETY: uuid holds 16 bytes and both output pointers are valid.
            #[allow(unsafe_code)]
            let status = unsafe { mbr_uuid_to_id(uuid.as_ptr(), &mut id, &mut id_type) };
            // Groups and unresolved UUIDs count as other principals.
            Ok(status != 0 || id_type != ID_TYPE_UID || id != uid)
        })
    }

    pub(super) fn allows_others(file: &File) -> io::Result<bool> {
        let mut owner = None;
        any_grant(file, u64::MAX, |principal| {
            let owner = match &mut owner {
                Some(uuid) => uuid,
                slot @ None => {
                    let mut uuid = [0_u8; 16];
                    // SAFETY: uuid has room for the 16-byte result.
                    #[allow(unsafe_code)]
                    let status =
                        unsafe { mbr_uid_to_uuid(crate::key_file::uid(), uuid.as_mut_ptr()) };
                    if status != 0 {
                        return Err(io::Error::from_raw_os_error(status));
                    }
                    slot.insert(uuid)
                }
            };
            Ok(principal != owner)
        })
    }

    fn any_grant(
        file: &File,
        permissions: u64,
        mut matches_principal: impl FnMut(&[u8; 16]) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let Some(acl) = extended_acl(file)? else {
            return Ok(false);
        };
        // SAFETY: entries borrow the live ACL. Each owned qualifier holds a
        // 16-byte UUID and outlives the borrow passed to matches_principal.
        #[allow(unsafe_code)]
        unsafe {
            let mut index = FIRST_ENTRY;
            loop {
                let mut entry = ptr::null_mut();
                if acl_get_entry(acl.0.as_ptr(), index, &mut entry) == -1 {
                    let error = io::Error::last_os_error();
                    // Darwin reports EINVAL when this valid iterator is exhausted.
                    return match error.raw_os_error() {
                        Some(libc::EINVAL) => Ok(false),
                        _ => Err(error),
                    };
                }
                index = NEXT_ENTRY;
                let mut tag = 0;
                crate::key_file::status_ok(acl_get_tag_type(entry, &mut tag))?;
                match tag {
                    DENY => continue,
                    ALLOW => {}
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unknown ACL tag",
                        ));
                    }
                }
                let mut mask = 0;
                crate::key_file::status_ok(acl_get_permset_mask_np(entry, &mut mask))?;
                if mask & permissions == 0 {
                    continue;
                }
                let qualifier = NonNull::new(acl_get_qualifier(entry))
                    .map(AclObject)
                    .ok_or_else(io::Error::last_os_error)?;
                let principal = &*qualifier.0.cast::<[u8; 16]>().as_ptr();
                if matches_principal(principal)? {
                    return Ok(true);
                }
            }
        }
    }
}

/// The length of a POSIX ACL, which also goes into `buffer` unless that is empty. `None`
/// means that there is no entry.
#[cfg(target_os = "linux")]
fn posix_acl(file: &File, name: &std::ffi::CStr, buffer: &mut [u8]) -> io::Result<Option<usize>> {
    use std::os::fd::AsRawFd;

    // SAFETY: the descriptor is live, the name is terminated, and buffer is valid for
    // writes up to its length (a zero length only queries the size).
    #[allow(unsafe_code)]
    let size = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    };
    usize::try_from(size).map_or_else(
        |_| no_entry(io::Error::last_os_error()),
        |size| Ok(Some(size)),
    )
}

/// What the system says of a file that has no ACL. On Linux (D105) also a file system without
/// POSIX ACLs says so. One with ACLs of another kind, such as NFSv4, answers in the same way,
/// and those are not seen here.
#[cfg(target_os = "linux")]
const NONE: &[libc::c_int] = &[libc::ENODATA, libc::EOPNOTSUPP];
#[cfg(target_os = "macos")]
const NONE: &[libc::c_int] = &[libc::ENOENT];

/// Whether an ACL that could not be read is one without an entry.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn no_entry<T>(error: io::Error) -> io::Result<Option<T>> {
    match error.raw_os_error() {
        Some(errno) if NONE.contains(&errno) => Ok(None),
        _ => Err(error),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn has_entries(file: &File) -> io::Result<bool> {
    // Linux exports a four-byte version followed by eight bytes per entry.
    // Only the kernel's three mode entries may be present on the access ACL.
    let count = |name| match posix_acl(file, name, &mut [])? {
        None => Ok(0),
        Some(size) if size >= 28 && (size - 4) % 8 == 0 => Ok((size - 4) / 8),
        Some(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid POSIX ACL size",
        )),
    };
    Ok(count(c"system.posix_acl_access")? > 3 || count(c"system.posix_acl_default")? > 0)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn has_entries(_: &File) -> io::Result<bool> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(target_os = "linux")]
/// Does the file grant access beyond its owner?
pub fn allows_others(file: &File) -> io::Result<bool> {
    const NAME: &std::ffi::CStr = c"system.posix_acl_access";
    // Linux limits xattrs to 64 KiB. Query the size first so the common case
    // (no ACL) allocates nothing and a grown one fails closed.
    let mut bytes = match posix_acl(file, NAME, &mut [])? {
        None => return Ok(false),
        Some(size @ 1..=65536) => vec![0; size],
        Some(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid ACL size",
            ));
        }
    };
    match posix_acl(file, NAME, &mut bytes)? {
        None => Ok(false),
        Some(len) => posix_allows_others(&bytes[..len], crate::key_file::uid()),
    }
}

#[cfg(any(target_os = "linux", test))]
fn posix_allows_others(bytes: &[u8], owner: u32) -> io::Result<bool> {
    const ACL_USER_OBJ: u16 = 0x01;
    const ACL_USER: u16 = 0x02;
    const ACL_GROUP_OBJ: u16 = 0x04;
    const ACL_GROUP: u16 = 0x08;
    const ACL_MASK: u16 = 0x10;
    const ACL_OTHER: u16 = 0x20;

    let malformed = || io::Error::new(io::ErrorKind::InvalidData, "invalid POSIX ACL");
    let entries = bytes
        .strip_prefix(&2_u32.to_le_bytes())
        .ok_or_else(malformed)?;
    let (entries, trailing) = entries.as_chunks::<8>();
    if entries.is_empty() || !trailing.is_empty() {
        return Err(malformed());
    }

    let mut grants = false;
    for &[tag_lo, tag_hi, perm_lo, perm_hi, a, b, c, d] in entries {
        let tag = u16::from_le_bytes([tag_lo, tag_hi]);
        let permissions = u16::from_le_bytes([perm_lo, perm_hi]);
        let id = u32::from_le_bytes([a, b, c, d]);
        if permissions > 7 {
            return Err(malformed());
        }
        let other = match tag {
            ACL_USER_OBJ => false,
            ACL_USER => id != owner,
            ACL_GROUP_OBJ | ACL_GROUP | ACL_MASK | ACL_OTHER => true,
            _ => return Err(malformed()),
        };
        // Refuse a named/group grant even when a zero mask would hide it.
        grants |= other && permissions != 0;
    }
    Ok(grants)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
/// Does the file grant access beyond its owner?
pub fn allows_others(_: &File) -> io::Result<bool> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "cannot verify key file ACLs on this platform",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_acl_that_cannot_be_read_is_no_entry_only_where_there_is_none() {
        let read = |errno| no_entry::<()>(io::Error::from_raw_os_error(errno));
        let none = match cfg!(target_os = "macos") {
            true => &[libc::ENOENT][..],
            false => &[libc::ENODATA, libc::EOPNOTSUPP],
        };
        // The last one that the system has: `ENOTCAPABLE`, and `EHWPOISON`.
        let last = match cfg!(target_os = "macos") {
            true => 107,
            false => 133,
        };
        for errno in 1..=last {
            match read(errno) {
                Ok(found) => assert!(found.is_none() && none.contains(&errno), "{errno}"),
                Err(error) => {
                    assert_eq!(error.raw_os_error(), Some(errno));
                    assert!(!none.contains(&errno), "{errno}");
                }
            }
        }
    }

    /// `/proc` has no POSIX ACLs on any Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_system_without_acls_has_no_entry() {
        use std::os::fd::AsRawFd;

        let file = File::open("/proc/self").unwrap();
        // SAFETY: the descriptor is live, the name is terminated, and a zero length only
        // queries the size.
        #[allow(unsafe_code)]
        let size = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                c"system.posix_acl_access".as_ptr(),
                std::ptr::null_mut(),
                0,
            )
        };
        let error = io::Error::last_os_error();
        assert_eq!((size, error.raw_os_error()), (-1, Some(libc::EOPNOTSUPP)));
        assert!(!allows_others(&file).unwrap());
        assert!(!has_entries(&file).unwrap());
    }

    #[test]
    fn linux_acl_wire_format_and_permissions() {
        let check = |entries: &[(u16, u16, u32)]| {
            let mut acl = 2_u32.to_le_bytes().to_vec();
            for &(tag, permissions, id) in entries {
                acl.extend(tag.to_le_bytes());
                acl.extend(permissions.to_le_bytes());
                acl.extend(id.to_le_bytes());
            }
            posix_allows_others(&acl, 1000)
        };

        let undefined = u32::MAX;
        // A Linux ACL with these owner, mask and other entries reports mode 0600.
        let base = [
            (1, 6, undefined),
            (2, 0, 1001),
            (4, 0, undefined),
            (8, 0, 1000),
            (16, 0, undefined),
            (32, 0, undefined),
        ];
        assert!(!check(&base).unwrap());
        for (index, name) in [
            "ACL_USER",
            "ACL_GROUP_OBJ",
            "ACL_GROUP",
            "ACL_MASK",
            "ACL_OTHER",
        ]
        .into_iter()
        .enumerate()
        {
            let mut grant = base;
            grant[index + 1].1 = 4;
            assert!(check(&grant).unwrap(), "non-zero {name}");
        }
        let mut named_owner = base;
        named_owner[1] = (2, 4, 1000);
        assert!(!check(&named_owner).unwrap());
        assert!(check(&[(64, 0, undefined)]).is_err());
        assert!(check(&[(1, 8, undefined)]).is_err());
        assert!(posix_allows_others(&[2, 0, 0, 0, 1], 1000).is_err());
        assert!(posix_allows_others(&[1, 0, 0, 0, 1], 1000).is_err());
    }
}
