//! A checkout's bytes, and the one new file that they go to (P7, "Checkout").

use crate::key_file::Publish;
use crate::key_file::Temp;
#[cfg(feature = "testkit")]
use crate::steps::reached;
use deve_local::key_file::{Directory, parent_directory};
use deve_model::{DocId, Frontier, json::Encode, wire::ExportPart};
use std::{
    ffi::CString,
    fs::File,
    io::{self, BufWriter, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

/// Why there is no file.
#[derive(Debug, thiserror::Error)]
pub enum CheckoutError {
    /// Something has the name.
    #[error("CheckoutRefused:Exists: {}", .0.display())]
    Exists(PathBuf),
    /// The place belongs to a store or to the state root.
    #[error("CheckoutRefused:InsideData: {}", .0.display())]
    InsideData(PathBuf),
    /// Another failure at the target.
    #[error("CheckoutIo: {}: {source}", path.display())]
    Io {
        /// The target.
        path: PathBuf,
        /// The system's error.
        source: io::Error,
    },
    /// The file was whole, and its name could not be given.
    #[error("CheckoutIo: {}: {source}", path.display())]
    Link {
        /// The target.
        path: PathBuf,
        /// The system's error.
        source: io::Error,
    },
}

/// A name that nothing has, in a directory outside the data.
#[derive(Debug)]
pub struct Target {
    path: PathBuf,
    directory: Directory,
    name: CString,
}

impl Target {
    /// Check the place of a new file. `data` are the directories that no export goes
    /// into, neither directly nor below them.
    pub fn find(path: &Path, data: &[&Path]) -> Result<Self, CheckoutError> {
        let failed = |source| CheckoutError::Io {
            path: path.to_owned(),
            source,
        };
        match path.symlink_metadata() {
            // A link that leads nowhere has the name too.
            Ok(_) => return Err(CheckoutError::Exists(path.to_owned())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(failed(error)),
        }
        // `new/` names a directory, and `missing/..` nothing.
        let name = path
            .file_name()
            .filter(|name| path.as_os_str().as_bytes().ends_with(name.as_bytes()))
            .ok_or_else(|| failed(io::ErrorKind::NotADirectory.into()))?;
        let place = parent_directory(path);
        let directory = Directory::open_followed(place).map_err(failed)?;
        if directory.inside(data).map_err(failed)? {
            return Err(CheckoutError::InsideData(path.to_owned()));
        }
        Ok(Self {
            path: path.to_owned(),
            directory,
            name: CString::new(name.as_bytes()).map_err(|error| failed(error.into()))?,
        })
    }

    /// Start the file, under a temporary name beside the target.
    pub fn begin(&self) -> Result<Draft<'_>, CheckoutError> {
        let (temp, file) = self
            .directory
            .create_temp(b".deve-checkout-")
            .map_err(|source| self.failed(source))?;
        #[cfg(feature = "testkit")]
        reached("created");
        Ok(Draft {
            target: self,
            temp,
            file: BufWriter::new(file),
        })
    }

    fn failed(&self, source: io::Error) -> CheckoutError {
        CheckoutError::Io {
            path: self.path.clone(),
            source,
        }
    }
}

/// A checkout's file until it has its name. Dropped before that, it leaves nothing.
#[derive(Debug)]
pub struct Draft<'t> {
    target: &'t Target,
    temp: Temp<'t>,
    file: BufWriter<File>,
}

impl Draft<'_> {
    /// Append to it.
    pub fn write(&mut self, text: &str) -> Result<(), CheckoutError> {
        self.write_bytes(text.as_bytes())
    }

    /// A preserved folder version can contain any bytes, even a NUL.
    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), CheckoutError> {
        let written = self.file.write_all(bytes);
        #[cfg(feature = "testkit")]
        reached("written");
        written.map_err(|source| self.target.failed(source))
    }

    /// Give the whole file its name, which nothing else may have by now. When this
    /// returns, both are durable. `may` is asked at the last moment at which there need not
    /// be a file.
    pub fn publish<E: From<CheckoutError>>(
        mut self,
        may: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        let target = self.target;
        let failed = |source| target.failed(source);
        self.file.flush().map_err(failed)?;
        let result = self.file.get_ref().sync_all();
        #[cfg(test)]
        let result = crate::test_support::synced(self.file.get_ref(), result, None);
        result.map_err(failed)?;
        #[cfg(feature = "testkit")]
        reached("synced");
        may()?;
        match target.directory.link(self.temp.name(), &target.name) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(CheckoutError::Exists(target.path.clone()).into());
            }
            Err(source) => {
                let path = target.path.clone();
                return Err(CheckoutError::Link { path, source }.into());
            }
        }
        #[cfg(feature = "testkit")]
        reached("linked");
        self.temp.remove().map_err(failed)?;
        target.directory.sync().map_err(failed)?;
        #[cfg(feature = "testkit")]
        reached("published");
        Ok(())
    }
}

/// The bytes of an export, made of its pages. They do not depend on how those were cut.
#[derive(Debug)]
pub enum Export {
    /// One document: its text.
    Text,
    /// One JSON object on each line: the version, every node, every document.
    Lines {
        /// The document whose line is not at its end.
        open: Option<DocId>,
    },
}

impl Export {
    /// An export in lines, which starts with its version: every head, and no reference,
    /// since that would mean nothing outside this host. There may be many, so they are
    /// written one by one.
    pub fn lines<E>(
        heads: &Frontier,
        fingerprint: &impl Encode,
        put: &mut impl FnMut(&str) -> Result<(), E>,
    ) -> Result<Self, E> {
        let (count, fingerprint) = (heads.len(), fingerprint.to_json());
        put(&format!(
            "{{\"version\":{{\"count\":{count},\"fingerprint\":{fingerprint},\"heads\":["
        ))?;
        for (n, head) in heads.iter().enumerate() {
            let comma = if n == 0 { "" } else { "," };
            put(&format!("{comma}{}", head.to_json()))?;
        }
        put("]}}\n")?;
        Ok(Self::Lines { open: None })
    }

    /// The bytes of the next part.
    pub fn part<E>(
        &mut self,
        part: &ExportPart<'_>,
        put: &mut impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        let Self::Lines { open } = self else {
            return match part {
                ExportPart::Doc(slice) => put(&slice.text),
                ExportPart::Tree(_) => Ok(()),
            };
        };
        match part {
            ExportPart::Tree(nodes) => {
                for node in nodes {
                    put(&format!("{{\"node\":{}}}\n", node.to_json()))?;
                }
            }
            ExportPart::Doc(slice) => {
                if *open != Some(slice.doc) {
                    Self::close(open, put)?;
                    *open = Some(slice.doc);
                    let doc = slice.doc.to_json();
                    put(&format!("{{\"doc\":{{\"doc\":{doc},\"text\":\""))?;
                }
                let text = slice.text.to_json();
                put(&text[1..text.len() - 1])?;
            }
        }
        Ok(())
    }

    /// The last bytes.
    pub fn end<E>(mut self, put: &mut impl FnMut(&str) -> Result<(), E>) -> Result<(), E> {
        match &mut self {
            Self::Text => Ok(()),
            Self::Lines { open } => Self::close(open, put),
        }
    }

    fn close<E>(
        open: &mut Option<DocId>,
        put: &mut impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        match open.take() {
            Some(_) => put("\"}}\n"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{
        NodeId, NodeKind, OpId,
        wire::{ExportDoc, Node},
    };
    use std::{
        convert::Infallible,
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    };

    fn may() -> Result<(), CheckoutError> {
        Ok(())
    }

    fn refused(result: Result<Target, CheckoutError>) -> String {
        let text = result.unwrap_err().to_string();
        text.split(": ").next().unwrap().to_owned()
    }

    #[test]
    fn a_target_is_a_new_name_outside_the_data() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path();
        let (store, root) = (base.join("store"), base.join("root"));
        fs::create_dir_all(store.join("below")).unwrap();
        // The state root is not there yet.
        let data = [store.as_path(), root.as_path()];
        fs::write(base.join("file"), "mine").unwrap();
        symlink("nowhere", base.join("dangling")).unwrap();
        symlink(store.join("below"), base.join("aside")).unwrap();
        let find = |path: &str| Target::find(&base.join(path), &data);

        for taken in ["file", "dangling", "store", "aside", "."] {
            assert_eq!(refused(find(taken)), "CheckoutRefused:Exists", "{taken}");
        }
        for inside in ["store/new", "store/below/new", "aside/new", "aside/../new"] {
            assert_eq!(
                refused(find(inside)),
                "CheckoutRefused:InsideData",
                "{inside}"
            );
        }
        for nowhere in ["new/", "new/.", "missing/new", "missing/..", "file/new"] {
            assert_eq!(refused(find(nowhere)), "CheckoutIo", "{nowhere}");
        }
        assert_eq!(refused(Target::find(Path::new(""), &data)), "CheckoutIo");
        find("new").unwrap();
        find("store/../new").unwrap();
        // A link of the user's own is no reason to refuse, nor a directory above that
        // cannot be read.
        let closed = base.join("closed");
        fs::create_dir_all(closed.join("place")).unwrap();
        symlink("closed/place", base.join("link")).unwrap();
        let mode = |bits| fs::set_permissions(&closed, fs::Permissions::from_mode(bits)).unwrap();
        mode(0o100);
        let found = ["closed/place/new", "link/new"].map(find);
        mode(0o700);
        for found in found {
            found.unwrap();
        }
        assert_eq!(
            fs::read_dir(base).unwrap().count(),
            6,
            "a look makes nothing"
        );
        assert_eq!(fs::read_dir(&store).unwrap().count(), 1);

        fs::create_dir(&root).unwrap();
        assert_eq!(refused(find("root/new")), "CheckoutRefused:InsideData");
    }

    /// What counts is the open directory, which gets the file, and not what its path has come
    /// to mean.
    #[test]
    fn a_directory_is_judged_by_where_it_is() {
        let scratch = tempfile::tempdir().unwrap();
        let [store, outside, way] = ["store", "outside", "way"].map(|to| scratch.path().join(to));
        fs::create_dir_all(store.join("below")).unwrap();
        fs::create_dir(&outside).unwrap();
        for (first, then, inside) in [
            (&store.join("below"), &outside, true),
            (&outside, &store, false),
        ] {
            symlink(first, &way).unwrap();
            let opened = Directory::open_followed(&way).unwrap();
            fs::remove_file(&way).unwrap();
            symlink(then, &way).unwrap();
            assert_eq!(opened.inside(&[&store]).unwrap(), inside);
            let now = Directory::open_followed(&way).unwrap();
            assert_eq!(now.inside(&[&store]).unwrap(), !inside);
            fs::remove_file(&way).unwrap();
        }
    }

    #[cfg(feature = "testkit")]
    #[test]
    fn the_text_is_durable_before_its_name_and_the_name_at_the_end() {
        crate::test_support::forget_synced();
        use crate::test_support::{is_durable, is_durably_gone};
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("new");
        let bytes = |path: &Path| is_durable(path, path, true);
        let named = path.clone();
        crate::steps::observe(move |step| {
            if step == "linked" {
                assert!(bytes(&named));
            }
        });
        let target = Target::find(&path, &[]).unwrap();
        let mut draft = target.begin().unwrap();
        draft.write("whole").unwrap();
        let temporary = draft.temp.name().to_str().unwrap().to_owned();
        draft.publish(may).unwrap();
        assert!(is_durable(scratch.path(), &path, true));
        assert!(is_durably_gone(&scratch.path().join(temporary)));
    }

    #[test]
    fn a_draft_leaves_nothing_until_it_has_its_name() {
        let scratch = tempfile::tempdir().unwrap();
        let names = || {
            let names = fs::read_dir(scratch.path()).unwrap();
            names
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>()
        };
        let path = scratch.path().join("new");
        let target = Target::find(&path, &[]).unwrap();
        let mut draft = target.begin().unwrap();
        draft.write("half").unwrap();
        let [temporary] = &names()[..] else {
            panic!("{:?}", names())
        };
        let digits = temporary
            .strip_prefix(".deve-checkout-")
            .and_then(|rest| rest.strip_suffix(".tmp"))
            .unwrap();
        assert!(digits.len() == 16 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()));
        drop(draft);
        assert!(names().is_empty());

        // Somebody takes the name meanwhile.
        let mut draft = target.begin().unwrap();
        draft.write("ours").unwrap();
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(draft.publish(may), Err(CheckoutError::Exists(at)) if at == path));
        assert_eq!(names(), ["new"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
        fs::remove_file(&path).unwrap();

        let mut draft = target.begin().unwrap();
        draft.write("one ").unwrap();
        draft.write("two").unwrap();
        draft.publish(may).unwrap();
        assert_eq!(names(), ["new"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "one two");
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o600);
    }

    #[test]
    fn the_bytes_do_not_depend_on_the_pages() {
        let id = NodeId::from_u64;
        let node = |n, name: &'static str| Node {
            id: id(n),
            parent: NodeId::ROOT,
            name: name.into(),
            kind: NodeKind::Doc,
        };
        let doc = |n, text: &'static str| {
            ExportPart::Doc(ExportDoc {
                doc: id(n),
                text: text.into(),
            })
        };
        let bytes = |parts: Vec<ExportPart<'_>>| {
            let mut bytes = String::new();
            let mut put = |text: &str| {
                bytes.push_str(text);
                Ok::<_, Infallible>(())
            };
            let heads: Frontier = [OpId::from_u64(1)].into();
            let mut export = Export::lines(&heads, &[7_u8; 32], &mut put).unwrap();
            for part in &parts {
                export.part(part, &mut put).unwrap();
            }
            export.end(&mut put).unwrap();
            bytes
        };
        let whole = bytes(vec![
            ExportPart::Tree(vec![node(1, "a\n"), node(2, "b"), node(3, "c")]),
            doc(1, "one \"line\"\nand \u{1f600}"),
            doc(2, ""),
            doc(3, "last"),
        ]);
        let cut = bytes(vec![
            ExportPart::Tree(vec![node(1, "a\n")]),
            ExportPart::Tree(vec![node(2, "b"), node(3, "c")]),
            doc(1, "one \""),
            doc(1, "line\"\nand "),
            doc(1, "\u{1f600}"),
            doc(2, ""),
            doc(3, "la"),
            doc(3, "st"),
        ]);
        assert_eq!(whole, cut);
        let lines: Vec<serde_json::Value> = whole
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0]["version"]["count"], 1);
        assert_eq!(lines[0]["version"]["heads"].as_array().unwrap().len(), 1);
        assert_eq!(lines[1]["node"]["name"], "a\n");
        assert_eq!(lines[4]["doc"]["text"], "one \"line\"\nand \u{1f600}");
        assert_eq!(lines[5]["doc"]["text"], "");
        assert_eq!(lines[6]["doc"]["doc"], format!("{}03", "0".repeat(62)));
    }
}
