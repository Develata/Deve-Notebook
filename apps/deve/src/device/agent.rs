//! A named key below the device directory. The directory descriptors, ownership
//! checks and publication protocol are the device key's.

use super::{DeviceKey, DeviceKeyError, Directory, KeyStore, SignerKey, directory_error};
use std::{
    ffi::{CStr, CString},
    os::unix::fs::MetadataExt,
    path::Path,
};

#[derive(Clone)]
pub(crate) struct Name(CString);

impl Name {
    pub(crate) fn parse(name: &str) -> Result<Self, &'static str> {
        if !(1..=32).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("expected an agent name matching [a-z0-9-]{1,32}");
        }
        Ok(Self(CString::new(name).expect("ASCII name")))
    }
}

pub(crate) fn device(path: &Path) -> Result<Directory, DeviceKeyError> {
    let device = Directory::open_or_create_private(path).map_err(directory_error)?;
    crate::key_file::sync_parent(path)?;
    Ok(device)
}

fn folder(parent: &Directory, name: &CStr) -> Result<Directory, DeviceKeyError> {
    let child = parent
        .open_or_create_private_child(name)
        .map_err(directory_error)?;
    if child.file().metadata()?.mode() & 0o7777 != 0o700 {
        return Err(DeviceKeyError::InsecureDirectory);
    }
    parent.sync()?;
    Ok(child)
}

pub(crate) fn create(device: &Directory, name: &Name) -> Result<SignerKey, DeviceKeyError> {
    let agents = folder(device, c"agents")?;
    let keys = folder(&agents, &name.0)?;
    Ok(DeviceKey::publish(&keys, || Ok(()))?.public_key())
}
