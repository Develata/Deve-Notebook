#!/usr/bin/env python3
"""Build a local, ad-hoc signed macOS application. Never invoke Launch Services."""
import argparse
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
NAME = "Deve Notebook"
IDENTIFIER = "org.deve.notebook"
PROGRAMS = {"deve", "deve-desktop"}


def run(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, check=True, timeout=1800, **kwargs)


def build():
    env = os.environ.copy()
    flags = [f"--remap-path-prefix={p}={label}" for p, label in (
        (Path.home(), "home"), (ROOT, "source"))]
    # Stripping proc-macro dylibs broke macro loading in the release build.
    # Strip only the copies of the two executables, before signing them.
    env.update(MACOSX_DEPLOYMENT_TARGET="26.0", CARGO_PROFILE_RELEASE_STRIP="none", CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    output = run("cargo", "build", "--locked", "--release", "--target", "aarch64-apple-darwin", "--message-format=json-render-diagnostics",
                 "-p", "deve", "-p", "deve-desktop", env=env, stdout=subprocess.PIPE)
    crates, binaries = {}, {}
    for line in output.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] != "compiler-artifact":
            continue
        manifest = Path(item["manifest_path"])
        package = tomllib.loads(manifest.read_text())["package"]
        name = package["name"]
        version = package["version"]
        if isinstance(version, dict):
            version = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"]
        crates[(name, version)] = (manifest.parent, package)
        if item["executable"] and name in PROGRAMS and item["target"]["name"] == name:
            binaries[name] = (Path(item["executable"]), version)
    if binaries.keys() != PROGRAMS or len({v for _, v in binaries.values()}) != 1:
        raise ValueError("Missing binary or inconsistent Cargo versions")
    return crates, binaries


def notices(dest, crates):
    shutil.copytree(ROOT / "crates/deve-render/licenses", dest)
    shutil.copyfile(ROOT / "LICENSE", dest / "Deve.txt")
    index = []
    shared = []
    mit = (ROOT / "LICENSE").read_text().split("Permission is hereby", 1)[1]
    for (name, version), (directory, package) in sorted(crates.items()):
        if directory.is_relative_to(ROOT):
            continue
        license_id = package.get("license") or package.get("license-file")
        if not license_id:
            raise ValueError(f"No licence declared for {name}")
        key = f"{name}-{version}"
        index.append(f"{key}  {license_id}")
        files = [p for p in directory.iterdir() if p.is_file() and
                 p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
        if "license-file" in package:
            files.append(directory / package["license-file"])
        if not files:
            # Several published archives omit their workspace-level licence.
            # Include the declared terms and attribution without inventing dates.
            authors = ", ".join(package.get("authors", []))
            if "MIT" in license_id:
                shared.append(f"{key}  {authors}  {package.get('repository', '')}")
            elif license_id == "CC0-1.0":
                shared.append(f"{key}  CC0-1.0 (see CC0.txt)")
            else:
                raise ValueError(f"Missing licence text for {key}")
        for source in files:
            shutil.copyfile(source, dest / f"{key}-{source.name}.txt")
    if any("CC0-1.0" in row for row in shared):
        source = next(dest.glob("*LICENSE*CC0*.txt"))
        shutil.copyfile(source, dest / "CC0.txt")
    (dest / "Shared.txt").write_text("\n".join(shared) + "\n\nMIT License\n\nPermission is hereby" + mit)
    (dest / "Crates.txt").write_text("\n".join(index) + "\n")


def assemble(app, builder=None):
    app.parent.mkdir(parents=True, exist_ok=True)
    if app.exists() or app.is_symlink():
        raise FileExistsError(app)
    with tempfile.TemporaryDirectory(dir=app.parent) as directory:
        staged = Path(directory) / app.name
        (builder or build_and_check)(staged)
        if app.exists() or app.is_symlink():
            raise FileExistsError(app)
        staged.rename(app)


def check_interruption(app):
    def interrupt(staged):
        (staged / "Contents").mkdir(parents=True)
        raise InterruptedError

    try:
        assemble(app, interrupt)
    except InterruptedError:
        if any(app.parent.iterdir()):
            raise ValueError("Interrupted assembly left a partial application")
    else:
        raise ValueError("Interrupted assembly returned success")


def build_and_check(app):
    if app.exists() or app.is_symlink():
        raise FileExistsError(app)
    crates, binaries = build()
    version = binaries["deve"][1]
    info = dict(CFBundleIdentifier=IDENTIFIER, CFBundleName=NAME, CFBundlePackageType="APPL",
                CFBundleExecutable="deve-desktop", CFBundleVersion=version,
                CFBundleShortVersionString=version, LSMinimumSystemVersion="26.0",
                CFBundleDocumentTypes=[dict(CFBundleTypeName="Folder", CFBundleTypeRole="Viewer",
                                            LSHandlerRank="Alternate", LSItemContentTypes=["public.folder"])],
                NSAppTransportSecurity=dict(NSAllowsArbitraryLoads=True),
                NSLocalNetworkUsageDescription="Load an image you chose from a local server.")
    contents = app / "Contents"
    programs = contents / "MacOS"
    programs.mkdir(parents=True)
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    notices(contents / "Resources/Licenses", crates)
    for name, (source, _) in binaries.items():
        target = programs / name
        shutil.copy(source, target)
        # The linker may already have signed each Mach-O. Only re-sign staged copies.
        if subprocess.run(["codesign", "-d", target], stderr=subprocess.DEVNULL, timeout=30).returncode == 0:
            run("codesign", "--remove-signature", target)
        run("strip", "-S", target)
    run("codesign", "--sign", "-", programs / "deve")
    run("codesign", "--sign", "-", app)
    run("codesign", "--verify", "--deep", "--strict", app)
    actual = plistlib.loads((contents / "Info.plist").read_bytes())
    if actual != info or actual["CFBundleVersion"] != binaries["deve-desktop"][1]:
        raise ValueError("Bundle metadata mismatch")
    for path in app.rglob("*"):
        if path.is_symlink():
            raise ValueError("Symlink in bundle")
        if path.is_file():
            data = path.read_bytes()
            if any(os.fsencode(p) in data for p in (Path.home(), ROOT)):
                raise ValueError(f"Local path in {path.name}")
    print(f"{NAME} {version}, {len(crates)} packages, verified")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=ROOT / "target")
    parser.add_argument("--test", action="store_true")
    args = parser.parse_args()
    if args.test:
        (ROOT / "target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=ROOT / "target") as staging:
            app = Path(staging) / (NAME + ".app")
            check_interruption(app)
            assemble(app)
            info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            if (info["CFBundleIdentifier"] != "org.deve.notebook" or
                    info["CFBundleExecutable"] != "deve-desktop" or
                    info["LSMinimumSystemVersion"] != "26.0" or
                    "public.folder" not in info["CFBundleDocumentTypes"][0]["LSItemContentTypes"] or
                    not (app / "Contents/Resources/Licenses/KaTeX-fonts.txt").is_file()):
                raise ValueError("Incomplete application")
            env = dict(os.environ, DEVE_BUNDLE_TEST=str(app / "Contents/MacOS"))
            run("cargo", "test", "--locked", "-p", "deve-desktop", "--bin", "deve-desktop",
                "bundled_host_is_absolute", env=env)
    else:
        assemble(args.directory.resolve() / (NAME + ".app"))


if __name__ == "__main__":
    main()
