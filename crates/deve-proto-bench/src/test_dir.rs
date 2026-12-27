//! Scratch directories owned by a single benchmark test.
use std::{fs, io, path::PathBuf};

pub(crate) struct TestDir(PathBuf);

impl TestDir {
    pub(crate) fn create(label: &str) -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!("p5-{label}-{}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_name_collision_leaves_the_other_directory_alone() -> io::Result<()> {
    let owner = TestDir::create("collision")?;
    let file = owner.path().join("sentinel");
    fs::write(&file, b"kept")?;
    assert!(
        matches!(TestDir::create("collision"), Err(e) if e.kind() == io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read(file)?, b"kept");
    Ok(())
}
