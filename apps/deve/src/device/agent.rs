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
    deve_local::key_file::sync_parent(path)?;
    Ok(device)
}

fn checked(child: std::io::Result<Directory>) -> Result<Directory, DeviceKeyError> {
    let child = child.map_err(directory_error)?;
    if child.file().metadata()?.mode() & 0o7777 != 0o700 {
        return Err(DeviceKeyError::InsecureDirectory);
    }
    Ok(child)
}

fn folder(parent: &Directory, name: &CStr) -> Result<Directory, DeviceKeyError> {
    let child = checked(parent.open_or_create_private_child(name))?;
    parent.sync()?;
    Ok(child)
}

pub(crate) fn create(device: &Directory, name: &Name) -> Result<SignerKey, DeviceKeyError> {
    let agents = folder(device, c"agents")?;
    let keys = folder(&agents, &name.0)?;
    Ok(DeviceKey::publish(&keys, None, || Ok(()))?.public_key())
}

fn agents(device: &Path) -> Result<Directory, DeviceKeyError> {
    let device = Directory::open_private(device).map_err(directory_error)?;
    checked(device.private_child(c"agents"))
}

fn key_in(agents: &Directory, name: &Name) -> Result<DeviceKey, DeviceKeyError> {
    DeviceKey::open_in(&checked(agents.private_child(&name.0))?)
}

/// The client's proof uses the same checked directories as the host lookup.
pub(crate) fn open(device: &Path, name: &Name) -> Result<DeviceKey, DeviceKeyError> {
    key_in(&agents(device)?, name)
}

/// The wire proves a public key, never a local name. Open candidates one
/// by one at bind and at the writer's cut. A missing or unreadable key
/// conveys no authority. An unrelated bad entry cannot mask a good one.
pub(crate) fn find(device: &Path, key: SignerKey) -> Option<DeviceKey> {
    let agents = agents(device).ok()?;
    agents
        .find_map(|entry| {
            let name = Name::parse(entry.to_str().ok()?).ok()?;
            let candidate = key_in(&agents, &name).ok()?;
            (candidate.public_key() == key).then_some(candidate)
        })
        .ok()
        .flatten()
}
