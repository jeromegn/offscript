#!/usr/bin/env python3
"""Verify or regenerate the cumulative patches for vendored crates offline."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib


MANIFEST = "offscript-provenance.json"
ROOT = Path(__file__).resolve().parent.parent


def git(*args, cwd=ROOT, data=None):
    env = None
    if cwd != ROOT:
        # Scratch Git operations must never use the caller's index or worktree.
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        env.update(
            GIT_CEILING_DIRECTORIES=str(cwd.parent),
            GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=os.devnull,
        )
    result = subprocess.run(["git", *args], cwd=cwd, input=data, capture_output=True, env=env)
    if result.returncode:
        raise ValueError(result.stderr.decode(errors="replace").strip())
    return result.stdout


def inventory():
    crates = {}
    for entry in git("ls-files", "-z", "vendor").split(b"\0"):
        parts = Path(os.fsdecode(entry)).parts
        if len(parts) >= 3:
            crates.setdefault(parts[1], set()).add(Path(*parts[2:]))
    for crate, files in sorted(crates.items()):
        patches = sorted(path for path in files if path.suffix in {".patch", ".diff"})
        if patches or Path(MANIFEST) in files:
            if len(patches) != 1 or patches[0].parent != Path("."):
                raise ValueError(f"vendor/{crate}: expected one cumulative patch beside Cargo.toml")
            patch = patches[0]
            # Exclude the record itself and Cargo's cache stamp.
            yield crate, patch, files - {patch, Path(MANIFEST), Path(".cargo-ok")}


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def tree_hashes(root, files=None):
    if files is None:
        files = (path.relative_to(root) for path in root.rglob("*") if path.is_file())
    return {
        path: sha256(root / path)
        for path in sorted(files, key=Path.as_posix)
        if (root / path).is_file()
    }


def archive_candidates(package):
    name = f"{package}.crate"
    directory = os.environ.get("OFFSCRIPT_VENDOR_ARCHIVES")
    if directory:
        return [Path(directory).expanduser().resolve() / name]
    cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).expanduser()
    return sorted((cargo / "registry/cache").glob(f"*/{name}"))


def archives_optional():
    """Fresh clones and CI checkouts build the path-patched crates without ever
    downloading their pinned .crate archives, so the replay check can only run
    where they are cached, unless a directory or strict mode is requested."""
    return (
        not os.environ.get("OFFSCRIPT_VENDOR_ARCHIVES")
        and os.environ.get("OFFSCRIPT_REQUIRE_VENDOR_ARCHIVES") != "1"
    )


def pinned_package(crate):
    package = tomllib.loads((ROOT / "vendor" / crate / "Cargo.toml").read_text())["package"]
    return f"{package['name']}-{package['version']}"


def resolve_archive(package, expected):
    name = f"{package}.crate"
    existing = [path for path in archive_candidates(package) if path.is_file()]
    for path in existing:
        if sha256(path) == expected:
            return path
    if existing:
        raise ValueError(f"SHA-256 mismatch for {name}. Expected {expected} in {existing}")
    raise ValueError(
        f"missing offline archive {name}. Put it in Cargo's registry/cache or set "
        "OFFSCRIPT_VENDOR_ARCHIVES to a directory containing the pinned .crate files"
    )


def extract(archive, scratch, package):
    with tarfile.open(archive) as tar:
        tar.extractall(scratch, filter="data")
    return scratch / package


def record_fields(pristine, vendored, patch):
    added = vendored.keys() - pristine.keys()
    removed = pristine.keys() - vendored.keys()
    modified = {path for path in vendored.keys() & pristine.keys() if vendored[path] != pristine[path]}
    return {
        "pristine_sha256": {path.as_posix(): value for path, value in pristine.items()},
        "modified_files": sorted(path.as_posix() for path in modified),
        "added_files": sorted(path.as_posix() for path in added),
        "removed_files": sorted(path.as_posix() for path in removed),
        "patch_sha256": hashlib.sha256(patch).hexdigest(),
        "patched_sha256": {
            path.as_posix(): vendored[path]
            for path in sorted(added | modified, key=Path.as_posix)
        },
    }


def replay(pristine, patch, vendored):
    if patch:
        git("apply", "--whitespace=nowarn", "-", cwd=pristine, data=patch)
    actual = tree_hashes(pristine)
    differences = (
        [("missing after patch", key) for key in vendored.keys() - actual.keys()]
        + [("extra after patch", key) for key in actual.keys() - vendored.keys()]
        + [("content mismatch", key) for key in actual.keys() & vendored.keys()
           if actual[key] != vendored[key]]
    )
    if differences:
        raise ValueError("\n".join(f"{message}: {path}" for message, path in sorted(differences)))


def make_patch(pristine, source, old_files, new_files):
    # Index the pinned tree in scratch space so Git can represent empty files,
    # removals and binary changes as well as ordinary text edits.
    git("init", "--quiet", "--template=", cwd=pristine)
    git("config", "core.autocrlf", "false", cwd=pristine)
    git("add", "--force", "--", ".", cwd=pristine)
    old_tree = git("write-tree", cwd=pristine).decode().strip()
    for path in old_files - new_files:
        (pristine / path).unlink()
    for path in new_files:
        destination = pristine / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source / path, destination)
    git("add", "--all", "--force", "--", ".", cwd=pristine)
    return git(
        "diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", "--no-renames",
        "--no-color", "--src-prefix=a/", "--dst-prefix=b/", old_tree, "--", cwd=pristine,
    )


def process(crate, patch_name, source_files, regenerate):
    source = ROOT / "vendor" / crate
    manifest = source / MANIFEST
    patch_path = source / patch_name
    record = json.loads(manifest.read_text())
    package = tomllib.loads((source / "Cargo.toml").read_text())["package"]
    name, version = package["name"], package["version"]
    pinned = f"{name}-{version}"
    url = f"https://static.crates.io/crates/{name}/{pinned}.crate"
    if (record.get("crate"), record.get("version"), record.get("source")) != (name, version, url):
        raise ValueError(f"manifest identity must match {name} {version} and {url}")
    archive = resolve_archive(pinned, record["archive_sha256"])
    patch = patch_path.read_bytes()
    vendored = tree_hashes(source, source_files)
    with tempfile.TemporaryDirectory(prefix="offscript-vendor-") as directory:
        scratch = Path(directory)
        pristine = extract(archive, scratch / "replay", pinned)
        original = tree_hashes(pristine)
        if regenerate:
            try:
                replay(pristine, patch, vendored)
            except ValueError:
                snapshot = extract(archive, scratch / "diff", pinned)
                patch = make_patch(snapshot, source, original.keys(), vendored.keys())
                fresh = extract(archive, scratch / "verify", pinned)
                replay(fresh, patch, vendored)
            for field, value in record_fields(original, vendored, patch).items():
                if isinstance(value, dict):
                    # Keep existing key order so a new digest produces a small diff.
                    existing = {key: value[key] for key in record.get(field, {}) if key in value}
                    value = existing | value
                record[field] = value
            patch_path.write_bytes(patch)
            manifest.write_text(json.dumps(record, indent=2) + "\n")
        else:
            replay(pristine, patch, vendored)
            expected = record_fields(original, vendored, patch)
            stale = [field for field, value in expected.items() if record.get(field) != value]
            if stale:
                raise ValueError(f"stale manifest fields: {', '.join(stale)}")
    print(f"{crate}: {len(vendored)} files {'recorded' if regenerate else 'replayed'}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check", help="replay every tracked vendor patch and verify its manifest")
    commands.add_parser("regenerate", help="refresh one crate's patch and manifest").add_argument("crate")
    args = parser.parse_args()
    try:
        records = list(inventory())
    except (OSError, ValueError) as error:
        parser.error(str(error))
    regenerate = args.command == "regenerate"
    if regenerate:
        records = [record for record in records if record[0] == args.crate]
    if not records:
        if not regenerate:
            # Every patched crate may live in an external fork instead.
            print("no vendor patch records to check")
            return 0
        parser.error("no matching vendor patch records")
    if not regenerate and archives_optional():
        try:
            missing = [
                crate for crate, _, _ in records
                if not any(path.is_file() for path in archive_candidates(pinned_package(crate)))
            ]
        except (OSError, KeyError, tomllib.TOMLDecodeError) as error:
            parser.error(str(error))
        if missing:
            print(
                "skipping vendor archive replay check: cached .crate archives not present "
                "(set OFFSCRIPT_REQUIRE_VENDOR_ARCHIVES=1 to require); missing for "
                + ", ".join(missing)
            )
            return 0
    failed = False
    for crate, patch, files in records:
        try:
            process(crate, patch, files, regenerate)
        except (OSError, ValueError, KeyError, tarfile.TarError) as error:
            print(f"vendor/{crate}/{patch}: {error}", file=sys.stderr)
            failed = True
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
