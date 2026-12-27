//! What an exchange and a rename without replacement do, case by case.

use crate::sys::{self, errno_name};
use std::fs::{self, File, Metadata};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const ATTR: &std::ffi::CStr = c"user.deve-trial";

fn row(case: &str, result: &io::Result<()>, seen: &str) {
    let result = match result {
        Ok(()) => "ok".to_owned(),
        Err(error) => errno_name(error),
    };
    println!("| {case} | {result} | {seen} |");
}

fn read(path: &Path) -> String {
    match fs::read_to_string(path) {
        Ok(text) => format!("`{text}`"),
        Err(error) => errno_name(&error),
    }
}

/// A fresh directory for one case, with `P` (old) and `S` (new) in it.
fn case(dir: &Path, name: &str) -> io::Result<(PathBuf, PathBuf, PathBuf)> {
    let at = dir.join(name);
    fs::create_dir_all(&at)?;
    let (p, s) = (at.join("p.md"), at.join("s.tmp"));
    fs::write(&p, "old")?;
    fs::write(&s, "new")?;
    Ok((at, p, s))
}

fn times(meta: &Metadata) -> (i64, i64, i64, i64) {
    (
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    )
}

pub fn run(dir: &Path) -> io::Result<()> {
    println!("| Case | Result | Seen |\n|---|---|---|");

    let (at, p, s) = case(dir, "same")?;
    let before = (fs::metadata(&p)?, fs::metadata(&s)?);
    std::thread::sleep(std::time::Duration::from_millis(20));
    let result = sys::exchange(&s, &p);
    let after = (fs::metadata(&p)?, fs::metadata(&s)?);
    let inodes = after.0.ino() == before.1.ino() && after.1.ino() == before.0.ino();
    let (was, is) = (times(&before.1), times(&after.0));
    row(
        "exchange in one directory",
        &result,
        &format!(
            "P {} S {}; inodes went along: {inodes}; mtime kept: {}; ctime kept: {}",
            read(&p),
            read(&s),
            was.0 == is.0 && was.1 == is.1,
            was.2 == is.2 && was.3 == is.3
        ),
    );
    row("fsync of the directory", &File::open(&at)?.sync_all(), "");

    let (at, p, s) = case(dir, "cross")?;
    fs::create_dir(at.join(".hidden"))?;
    let hidden = at.join(".hidden/s.tmp");
    fs::rename(&s, &hidden)?;
    let result = sys::exchange(&hidden, &p);
    row(
        "exchange across directories",
        &result,
        &format!("P {} S {}", read(&p), read(&hidden)),
    );

    let (_, p, s) = case(dir, "absent")?;
    fs::remove_file(&p)?;
    let result = sys::exchange(&s, &p);
    row(
        "P is missing",
        &result,
        &format!("P {} S {}", read(&p), read(&s)),
    );

    let (_, p, s) = case(dir, "directory")?;
    fs::remove_file(&p)?;
    fs::create_dir(&p)?;
    let result = sys::exchange(&s, &p);
    row(
        "P is a directory",
        &result,
        &format!(
            "P is a file now: {}; S is a directory: {}",
            p.is_file(),
            s.is_dir()
        ),
    );

    let (at, p, s) = case(dir, "symlink")?;
    fs::rename(&p, at.join("target.md"))?;
    match symlink("target.md", &p) {
        Ok(()) => {
            let result = sys::exchange(&s, &p);
            row(
                "P is a symbolic link",
                &result,
                &format!(
                    "P is a link: {}; S is a link: {}; its target {}",
                    p.is_symlink(),
                    s.is_symlink(),
                    read(&at.join("target.md"))
                ),
            );
        }
        Err(error) => row("making a symbolic link", &Err(error), ""),
    }

    let (at, p, s) = case(dir, "hardlink")?;
    match fs::hard_link(&p, at.join("other.md")) {
        Ok(()) => {
            let result = sys::exchange(&s, &p);
            row(
                "P has a second hard link",
                &result,
                &format!(
                    "P {}; the other name {}",
                    read(&p),
                    read(&at.join("other.md"))
                ),
            );
        }
        Err(error) => row("making a hard link", &Err(error), ""),
    }

    let (_, p, s) = case(dir, "attributes")?;
    let chmod = fs::set_permissions(&p, fs::Permissions::from_mode(0o640));
    let attr = sys::set_xattr(&p, ATTR, b"1");
    let result = sys::exchange(&s, &p);
    row(
        "P has mode 0640 and an extended attribute",
        &result,
        &format!(
            "chmod {}; setxattr {}; P then: mode {:o}, attribute {}; S: mode {:o}, attribute {}",
            chmod.is_ok(),
            attr.is_ok(),
            fs::metadata(&p)?.mode() & 0o777,
            sys::has_xattr(&p, ATTR),
            fs::metadata(&s)?.mode() & 0o777,
            sys::has_xattr(&s, ATTR)
        ),
    );

    let (_, p, s) = case(dir, "readonly-file")?;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o444))?;
    let result = sys::exchange(&s, &p);
    row("P has mode 0444", &result, &format!("P {}", read(&p)));

    let (at, p, s) = case(dir, "readonly-dir")?;
    fs::set_permissions(&at, fs::Permissions::from_mode(0o555))?;
    let result = sys::exchange(&s, &p);
    row(
        "the directory has mode 0555",
        &result,
        &format!("P {}", read(&p)),
    );
    fs::set_permissions(&at, fs::Permissions::from_mode(0o755))?;

    #[cfg(target_os = "macos")]
    {
        let (_, p, s) = case(dir, "immutable")?;
        if sys::set_immutable(&p, true).is_ok() {
            let result = sys::exchange(&s, &p);
            row("P is locked (uchg)", &result, &format!("P {}", read(&p)));
            sys::set_immutable(&p, false)?;
        }
    }

    let (_, p, s) = case(dir, "new-taken")?;
    let result = sys::rename_new(&s, &p);
    row(
        "rename without replacing, P exists",
        &result,
        &format!("P {}", read(&p)),
    );

    let (_, p, s) = case(dir, "new-free")?;
    fs::remove_file(&p)?;
    let result = sys::rename_new(&s, &p);
    row(
        "rename without replacing, P is free",
        &result,
        &format!("P {}", read(&p)),
    );

    let (_, p, s) = case(dir, "link-taken")?;
    row(
        "hard link S to P, P exists",
        &fs::hard_link(&s, &p),
        &format!("P {}", read(&p)),
    );

    let (at, p, s) = case(dir, "two-steps")?;
    let out = at.join("out.tmp");
    let first = sys::rename_new(&p, &out);
    let second = sys::rename_new(&s, &p);
    row(
        "in two steps: P to OUT, then S to P",
        &first.and(second),
        &format!("P {} OUT {}", read(&p), read(&out)),
    );

    let (at, _, _) = case(dir, "dirs")?;
    fs::create_dir_all(at.join("a/sub"))?;
    fs::write(at.join("a/pic.png"), "png")?;
    let result = sys::rename_new(&at.join("a"), &at.join("b"));
    row(
        "rename a directory without replacing",
        &result,
        &format!("its other file {}", read(&at.join("b/pic.png"))),
    );
    Ok(())
}

fn listed(dir: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        names.push(name.to_string_lossy().escape_unicode_marks());
    }
    names.sort();
    Ok(names)
}

/// Combining marks are invisible in a table, so they are spelled out.
trait Spelled {
    fn escape_unicode_marks(&self) -> String;
}

impl Spelled for str {
    fn escape_unicode_marks(&self) -> String {
        self.chars()
            .map(|c| match c {
                '\u{300}'..='\u{36f}' | '\0'..='\u{1f}' => format!("<{:04X}>", c as u32),
                'é' => "<é, one char>".to_owned(),
                _ => c.to_string(),
            })
            .collect()
    }
}

/// Which names are one name here, and which are refused.
pub fn names(dir: &Path) -> io::Result<()> {
    println!(
        "| First, then second by a rename without replacing | Result | The directory lists |\n|---|---|---|"
    );
    let pairs = [
        ("Plan.md", "plan.md"),
        ("caf\u{e9}.md", "cafe\u{301}.md"),
        ("straße.md", "STRASSE.md"),
        ("İ.md", "i\u{307}.md"),
        ("ß.md", "ẞ.md"),
        ("计划.md", "計劃.md"),
        ("ﬁ.md", "fi.md"),
    ];
    for (index, (first, second)) in pairs.iter().enumerate() {
        let at = dir.join(format!("pair{index}"));
        fs::create_dir_all(&at)?;
        fs::write(at.join(first), "first")?;
        fs::write(at.join("s.tmp"), "second")?;
        let result = sys::rename_new(&at.join("s.tmp"), &at.join(second));
        let _ = fs::remove_file(at.join("s.tmp"));
        row(
            &format!(
                "`{}`, `{}`",
                first.escape_unicode_marks(),
                second.escape_unicode_marks()
            ),
            &result,
            &listed(&at)?.join(", "),
        );
    }
    println!("\n| Name | Create | The directory lists |\n|---|---|---|");
    let long = "文".repeat(84) + ".md";
    let too_long = "文".repeat(85);
    let names: [(&str, &str); 11] = [
        ("`a\\b.md`", "a\\b.md"),
        ("`CON.md`", "CON.md"),
        ("`x:y.md`", "x:y.md"),
        ("`x?.md`", "x?.md"),
        ("`x.`", "x."),
        ("`x `", "x "),
        ("a newline", "a\nb.md"),
        ("255 bytes in 87 characters", &long),
        ("255 bytes in 85 characters", &too_long),
        ("`cafe<0301>.md`", "cafe\u{301}.md"),
        ("an unassigned character, U+0378", "\u{378}.md"),
    ];
    for (index, (label, name)) in names.iter().enumerate() {
        let at = dir.join(format!("name{index}"));
        fs::create_dir_all(&at)?;
        let result = fs::write(at.join(name), "x");
        let seen = listed(&at)?.join(", ");
        let seen: String = seen.chars().take(40).collect();
        row(label, &result, &seen);
    }
    let at = dir.join("bytes");
    fs::create_dir_all(&at)?;
    let raw = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"a\xffb.md");
    row(
        "bytes that are not UTF-8",
        &fs::write(at.join(raw), "x"),
        &listed(&at)?.join(", "),
    );
    Ok(())
}

/// A file that only the image's layer has: its inode before and after the
/// exchange, which first copies it up.
pub fn lower(file: &Path) -> io::Result<()> {
    let before = fs::metadata(file)?;
    let staged = file.with_extension("staged");
    fs::write(&staged, "new")?;
    let staged_ino = fs::metadata(&staged)?.ino();
    let result = sys::exchange(&staged, file);
    let (p, s) = (fs::metadata(file)?, fs::metadata(&staged)?);
    println!(
        "lower file: exchange {}; P has the staged inode: {}; S has P's old inode: {}; dev {} then {}",
        match &result {
            Ok(()) => "ok".to_owned(),
            Err(error) => errno_name(error),
        },
        p.ino() == staged_ino,
        s.ino() == before.ino(),
        before.dev(),
        p.dev()
    );
    Ok(())
}
