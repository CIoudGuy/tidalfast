#!/usr/bin/env python3
"""Build, package and sign a Tidalfast release for the update host.

    python -I scripts/release.py --channel stable [--notes NOTES.md]
    python -I scripts/release.py --channel stable --artifacts-dir ci-dist [--notes NOTES.md]

Builds `cargo build --release` for this computer (or --target), packages it
the way fastframe-update expects (`tidalfast-v<version>-<target>.zip` on
Windows, `.tar.gz` on Linux, each holding `tidalfast-v<version>-<target>/`
with the executable and the portable marker), adds the Inno Setup program
when ISCC is available (--installer), and any prebuilt files passed with
--extra PLATFORM=PATH (an AppImage, an .msi, a macOS disk image). Linux
downloads (x86_64 and/or aarch64 portable archive, AppImage, .deb, .rpm)
join the same release with --linux-dir DIR, or pass --artifacts-dir DIR to
assemble and sign a full multi-architecture release from prebuilt CI
downloads (Windows x86_64/aarch64, Linux x86_64/aarch64, macOS universal)
without building locally. It writes, in dist/<version>/:

    the downloads
    checksums.txt, checksums.txt.sig   sha256sum list + raw Ed25519 signature
    latest.json, latest.json.sig       the channel manifest + base64 signature
    UPLOAD.txt                         what to upload where

Secrets never come from the repository:
    TIDALFAST_SIGNING_KEY       path of the Ed25519 private key (64 hex digits,
                                the 32-byte seed), or --signing-key PATH
    TIDALFAST_UPDATE_KEY        the updater key compiled into the build, or
    TIDALFAST_UPDATE_KEY_FILE   a file holding it (--update-key-file PATH)

Windows builds need the MSVC environment (a Visual Studio developer prompt);
set it up before running this script. Needs the `cryptography` package.
"""

import argparse
import base64
import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import zipfile

ROOT = Path(__file__).resolve().parent.parent
SLUG = "tidalfast"
CHANNELS = ("stable", "beta", "dev")
SEMVER = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?")
# Rust target triple (or macOS universal) -> manifest platform prefix.
PLATFORMS = {
    "x86_64-pc-windows-msvc": "windows-x86_64",
    "aarch64-pc-windows-msvc": "windows-aarch64",
    "x86_64-unknown-linux-gnu": "linux-x86_64",
    "aarch64-unknown-linux-gnu": "linux-aarch64",
    "macos-universal": "macos-universal",
}
PE_MACHINES = {"x86_64": 0x8664, "aarch64": 0xAA64}
ELF_MACHINES = {"x86_64": 62, "aarch64": 183}
IGNORED_ARTIFACT_FILES = frozenset({
    "checksums.txt",
    "checksums.txt.sig",
    "latest.json",
    "latest.json.sig",
    "UPLOAD.txt",
})


HISTORY_LIMIT = 30
# The signed manifest may not pass 256 KiB (the app's limit); the history
# gets at most this much of it, oldest releases dropped first.
HISTORY_BYTES = 128 * 1024


def _prerelease_stage_rank(ident):
    stem = ident.rstrip("0123456789").lower()
    if stem in ("dev", "nightly", "canary", "snapshot"):
        return (0, 0)
    if stem in ("alpha", "a"):
        return (0, 1)
    if stem in ("beta", "b"):
        return (0, 2)
    if stem == "rc":
        return (0, 3)
    return (1, 0)


def version_key(version):
    match = SEMVER.fullmatch(version)
    if not match:
        return None
    major, minor, patch, pre = match.groups()
    # A pre-release sorts below its release; numeric pre-release identifiers
    # sort numerically and below alphanumeric ones, and standard stage names
    # sort by maturity (dev < alpha < beta < rc < other).
    pre_parts = (
        tuple(
            (0, int(part)) if part.isdigit() else (1, _prerelease_stage_rank(part), part)
            for part in pre.split(".")
        )
        if pre is not None
        else ()
    )
    return (int(major), int(minor), int(patch), pre is None, pre_parts)


def version_channel(version):
    if "-" not in version:
        return "stable"
    pre = version.split("-", 1)[1].lower()
    for part in pre.split("."):
        stem = part.rstrip("0123456789")
        if stem in ("dev", "alpha", "nightly", "canary", "snapshot"):
            return "dev"
    if pre.startswith("beta") or pre.startswith("rc"):
        return "beta"
    return "dev"


def channel_allows(release_ch, target_ch):
    if target_ch == "stable":
        return release_ch == "stable"
    if target_ch == "beta":
        return release_ch in ("stable", "beta")
    return True


def release_history(version, notes_dir=None, metainfo=None, limit=HISTORY_LIMIT):
    """The notes of the releases up to `version`, newest first, as
    [{"version", "date", "notes"}], so an update dialog can show every release
    a person skipped. Dates come from the Flatpak metainfo, as in the app."""
    notes_dir = notes_dir or ROOT / "packaging" / "release-notes"
    metainfo = metainfo or ROOT / "packaging" / "flatpak" / "rocks.tidalfast.Tidalfast.metainfo.xml"
    dates = {}
    if metainfo.is_file():
        for line in metainfo.read_text(encoding="utf-8").splitlines():
            found = re.match(r'\s*<release\b[^>]*\bversion="([^"]+)"[^>]*\bdate="([^"]+)"', line)
            if found:
                dates[found.group(1)] = found.group(2)
    top = version_key(version)
    target_ch = version_channel(version)
    found = []
    for path in notes_dir.glob("v*.md"):
        name = path.stem[1:]
        key = version_key(name)
        if key is None or (top is not None and key > top):
            continue
        # Match the app's What's New channel rules: stable sees stable only,
        # beta sees beta + stable (never dev/alpha), dev sees all channels.
        if not channel_allows(version_channel(name), target_ch):
            continue
        found.append((key, name, path))
    found.sort(reverse=True)
    history = []
    used = 0
    for _, name, path in found[:limit]:
        entry = {"version": name, "date": dates.get(name, ""), "notes": path.read_text(encoding="utf-8").strip()}
        used += len(json.dumps(entry, ensure_ascii=True, separators=(",", ":")))
        if used > HISTORY_BYTES and history:
            break
        history.append(entry)
    return history


def fail(message):
    sys.exit(f"release: {message}")


def cargo_version():
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        fail("no version in Cargo.toml")
    return match.group(1)


def host_target():
    output = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    for line in output.splitlines():
        if line.startswith("host: "):
            return line.split(": ", 1)[1].strip()
    fail("rustc -vV did not name the host")


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def load_signing_key(path):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    text = Path(path).read_text(encoding="ascii").strip()
    if not re.fullmatch(r"[0-9a-fA-F]{64}", text):
        fail("the signing key must be 64 hexadecimal digits (the Ed25519 seed)")
    return Ed25519PrivateKey.from_private_bytes(bytes.fromhex(text))


def check_public_key(private):
    from cryptography.hazmat.primitives import serialization

    public = private.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    bundled = (ROOT / "assets" / "update-public-key.hex").read_text(encoding="ascii").strip()
    if public.hex() != bundled.lower():
        fail("the signing key does not match assets/update-public-key.hex")


def update_key(args):
    key = os.environ.get("TIDALFAST_UPDATE_KEY", "").strip()
    path = args.update_key_file or os.environ.get("TIDALFAST_UPDATE_KEY_FILE")
    if not key and path:
        key = Path(path).read_text(encoding="utf-8").strip()
    return key


def build(args, target, key):
    env = dict(os.environ)
    if key:
        env["TIDALFAST_UPDATE_KEY"] = key
    else:
        env.pop("TIDALFAST_UPDATE_KEY", None)
    command = ["cargo", "build", "--release", "--target", target, *args.cargo_arg]
    print("release: " + " ".join(command), flush=True)
    subprocess.run(command, cwd=ROOT, env=env, check=True)


def executable(target):
    name = SLUG + (".exe" if "windows" in target else "")
    path = ROOT / "target" / target / "release" / name
    if not path.is_file():
        fail(f"{path.relative_to(ROOT)} is missing; build first or drop --skip-build")
    return path


def check_reported_version(binary, version, target):
    if target != host_target():
        return
    output = subprocess.run([str(binary), "--version"], capture_output=True, text=True).stdout.strip()
    if output != f"{SLUG} {version}":
        fail(f"the build reports {output!r}, expected '{SLUG} {version}'")


# Linux downloads of --linux-dir: filename suffix -> manifest platform suffix.
# The updater picks its download by file name (the portable archive, the
# AppImage); the .deb and .rpm are plain downloads for a package manager, and
# their own tags keep them out of anything that looks for -tar or -appimage.
LINUX_DOWNLOADS = {
    ".tar.gz": "tar",
    ".AppImage": "appimage",
    ".deb": "deb",
    ".rpm": "rpm",
}


def linux_payload():
    """Desktop integration files shipped in the Linux archive (as release.yml does)."""
    packaging = ROOT / "packaging"
    paths = [
        packaging / "applications" / f"{SLUG}.desktop",
        packaging / "icons" / f"{SLUG}.svg",
        *sorted((packaging / "icons" / "hicolor").rglob("*")),
    ]
    return [
        (path, path.relative_to(ROOT).as_posix())
        for path in paths
        if path.is_file()
    ]


def package(binary, version, target, out):
    stem = f"{SLUG}-v{version}-{target}"
    files = [
        # Always the app's own name: a binary passed with --binary may be
        # called anything, and the updater and installer look for this one.
        (binary, SLUG + (".exe" if "windows" in target else "")),
        (ROOT / "README.md", "README.md"),
        (ROOT / "LICENSE", "LICENSE"),
        (ROOT / "packaging" / f"{SLUG}-portable.txt", f"{SLUG}-portable.txt"),
    ]
    if "linux" in target:
        files += linux_payload()
    if "windows" in target:
        archive = out / f"{stem}.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zipped:
            for source, name in files:
                zipped.write(source, f"{stem}/{name}")
    else:
        archive = out / f"{stem}.tar.gz"
        with tarfile.open(archive, "w:gz") as tarred:
            for source, name in files:
                info = tarred.gettarinfo(str(source), f"{stem}/{name}")
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                info.mode = 0o755 if name == SLUG else 0o644
                with source.open("rb") as stream:
                    tarred.addfile(info, stream)
    return archive


def _pe_machine_bytes(data):
    """PE machine type from a Windows executable header, or None if not PE."""
    if len(data) < 64 or data[:2] != b"MZ":
        return None
    offset = struct.unpack_from("<I", data, 0x3C)[0]
    if offset + 6 > len(data) or data[offset:offset + 4] != b"PE\0\0":
        return None
    return struct.unpack_from("<H", data, offset + 4)[0]


def _elf_machine_bytes(data):
    """ELF e_machine from a Linux binary header, or None if not ELF."""
    if len(data) < 20 or data[:4] != b"\x7fELF":
        return None
    endian = "<" if data[5] == 1 else ">"
    return struct.unpack_from(f"{endian}H", data, 18)[0]


def _validate_linux_tar(path, version, arch):
    expected = f"{SLUG}-v{version}-{arch}-unknown-linux-gnu"
    if path.name != expected + ".tar.gz":
        fail(f"{path.name} should be called {expected}.tar.gz")
    with tarfile.open(path) as tarred:
        try:
            member = tarred.getmember(f"{expected}/{SLUG}")
        except KeyError:
            fail(f"{path.name}: missing {expected}/{SLUG}")
        if not member.isfile() or not member.mode & 0o111:
            fail(f"{path.name}: {SLUG} is not an executable file")
        extracted = tarred.extractfile(member)
        head = extracted.read(64) if extracted else b""
        machine = _elf_machine_bytes(head)
        if machine is not None and machine != ELF_MACHINES[arch]:
            fail(f"{path.name}: ELF machine {machine} does not match {arch}")


def _validate_windows_zip(path, version, arch):
    expected = f"{SLUG}-v{version}-{arch}-pc-windows-msvc"
    if path.name != expected + ".zip":
        fail(f"{path.name} should be called {expected}.zip")
    with zipfile.ZipFile(path) as zipped:
        names = set(zipped.namelist())
        exe_member = f"{expected}/{SLUG}.exe"
        marker_member = f"{expected}/{SLUG}-portable.txt"
        if exe_member not in names:
            fail(f"{path.name}: missing {exe_member}")
        if marker_member not in names:
            fail(f"{path.name}: missing {marker_member}")
        head = zipped.read(exe_member)[:4096]
        machine = _pe_machine_bytes(head)
        if machine is not None and machine != PE_MACHINES[arch]:
            fail(f"{path.name}: PE machine 0x{machine:04x} does not match {arch}")


def _validate_appimage(path, arch):
    with path.open("rb") as stream:
        head = stream.read(64)
    machine = _elf_machine_bytes(head)
    if machine is not None and machine != ELF_MACHINES[arch]:
        fail(f"{path.name}: ELF machine {machine} does not match {arch}")


def _linux_arch_of(filename):
    """Infers `x86_64` or `aarch64` from a Linux download file name."""
    if re.search(r"(?:^|[-_.])(aarch64|arm64)(?:$|[-_.])", filename):
        return "aarch64"
    if re.search(r"(?:^|[-_.])(x86_64|amd64)(?:$|[-_.])", filename):
        return "x86_64"
    return None


def classify_artifact(path, version):
    """Maps a prebuilt download file for `version` to `(platform_tag, canonical_name)`.

    Returns `None` for non-download files (checksums, manifests, source/recipe
    archives) and fails on wrong-version or unrecognized release downloads.
    """
    name = path.name
    if name in IGNORED_ARTIFACT_FILES or name.endswith((".sig", ".sha256", ".sha256sum")):
        return None
    stem = f"{SLUG}-v{version}-"
    if name == f"{stem}source.tar.gz" or "-recipes." in name or name.endswith("-recipes.tar.gz"):
        return None

    # Exact canonical release download names.
    for arch in ("x86_64", "aarch64"):
        windows_stem = f"{stem}{arch}-pc-windows-msvc"
        if name == f"{windows_stem}.zip":
            return (f"windows-{arch}", name)
        if name == f"{windows_stem}-setup.exe":
            return (f"windows-{arch}-installer", name)
        if name == f"{windows_stem}.msi":
            return (f"windows-{arch}-msi", name)
        if name == f"{stem}{arch}-unknown-linux-gnu.tar.gz":
            return (f"linux-{arch}-tar", name)
        if name == f"{stem}{arch}.AppImage":
            return (f"linux-{arch}-appimage", name)
        if name == f"{stem}{arch}.deb":
            return (f"linux-{arch}-deb", name)
        if name == f"{stem}{arch}.rpm":
            return (f"linux-{arch}-rpm", name)
        if name == f"{stem}{arch}.flatpak":
            return (f"linux-{arch}-flatpak", name)

    if name == f"{stem}macos-universal.dmg":
        return ("macos-universal", name)

    # Native-packages / nFPM package filenames for the exact version.
    nfpm_patterns = (
        (rf"^{re.escape(SLUG)}[_-](?:v)?{re.escape(version)}[_-](amd64|x86_64)\.deb$", "linux-x86_64-deb", f"{stem}x86_64.deb"),
        (rf"^{re.escape(SLUG)}[_-](?:v)?{re.escape(version)}[_-](arm64|aarch64)\.deb$", "linux-aarch64-deb", f"{stem}aarch64.deb"),
        (rf"^{re.escape(SLUG)}-{re.escape(version)}-\d+\.(x86_64|amd64)\.rpm$", "linux-x86_64-rpm", f"{stem}x86_64.rpm"),
        (rf"^{re.escape(SLUG)}-{re.escape(version)}-\d+\.(aarch64|arm64)\.rpm$", "linux-aarch64-rpm", f"{stem}aarch64.rpm"),
        (rf"^{re.escape(SLUG)}-(?:v)?{re.escape(version)}-(x86_64|amd64)\.AppImage$", "linux-x86_64-appimage", f"{stem}x86_64.AppImage"),
        (rf"^{re.escape(SLUG)}-(?:v)?{re.escape(version)}-(aarch64|arm64)\.AppImage$", "linux-aarch64-appimage", f"{stem}aarch64.AppImage"),
    )
    for pattern, tag, canonical in nfpm_patterns:
        if re.fullmatch(pattern, name):
            return (tag, canonical)

    if name.startswith(f"{SLUG}-v") and not name.startswith(stem):
        fail(f"{name} does not start with {stem}; it is for another version")
    if name.endswith((".zip", ".tar.gz", ".exe", ".msi", ".AppImage", ".deb", ".rpm", ".flatpak", ".dmg")):
        fail(f"{name}: unrecognized release download for version {version}")
    return None


def validate_artifact(platform, path, version):
    """Sanity-checks a prebuilt download before it enters a signed manifest."""
    if path.is_symlink() or not path.is_file():
        fail(f"{path.name} is not a regular file")
    if path.stat().st_size == 0:
        fail(f"{path.name} is empty")
    for arch in ("x86_64", "aarch64"):
        if platform == f"linux-{arch}-tar":
            _validate_linux_tar(path, version, arch)
        elif platform == f"windows-{arch}":
            _validate_windows_zip(path, version, arch)
        elif platform == f"linux-{arch}-appimage":
            _validate_appimage(path, arch)


def linux_downloads(directory, version):
    """The Linux files in `directory`: (platform tag, path), checked.

    Accepts `x86_64` alone, `aarch64` alone, or both together. Each
    architecture present must supply all four formats (tar, AppImage, deb, rpm).
    """
    found = []
    stem = f"{SLUG}-v{version}-"
    arches_seen = set()
    for path in sorted(directory.iterdir()):
        if not path.is_file():
            continue
        for suffix, kind in LINUX_DOWNLOADS.items():
            if path.name.endswith(suffix):
                break
        else:
            continue
        if not path.name.startswith(stem):
            fail(f"{path.name} does not start with {stem}; it is for another version")
        arch = _linux_arch_of(path.name[len(stem):])
        if arch is None:
            fail(f"{path.name}: could not determine Linux architecture (expected x86_64 or aarch64)")
        arches_seen.add(arch)
        found.append((f"linux-{arch}-{kind}", path))
    if not arches_seen:
        fail(f"{directory} has no Linux downloads for version {version}")
    tags = [tag for tag, _ in found]
    for arch in sorted(arches_seen):
        for kind in LINUX_DOWNLOADS.values():
            expected_tag = f"linux-{arch}-{kind}"
            if tags.count(expected_tag) != 1:
                fail(f"{directory} needs exactly one {expected_tag} download")
    for tag, path in found:
        validate_artifact(tag, path, version)
    return found


def artifacts_downloads(directory, version):
    """Finds and validates prebuilt downloads inside `directory` (flat or nested)."""
    found = []
    for path in sorted(directory.rglob("*")):
        if not path.is_file() and not path.is_symlink():
            continue
        classified = classify_artifact(path, version)
        if classified is None:
            continue
        platform, canonical = classified
        validate_artifact(platform, path, version)
        found.append((platform, canonical, path))
    if not found:
        fail(f"{directory} has no release downloads for version {version}")
    seen_tags = {}
    seen_names = {}
    for platform, canonical, path in found:
        if platform in seen_tags:
            fail(f"duplicate download for {platform}: {seen_tags[platform]} and {path}")
        if canonical in seen_names:
            fail(f"two downloads share file name {canonical}: {seen_names[canonical]} and {path}")
        seen_tags[platform] = path
        seen_names[canonical] = path
    return found


def installer(binary, version, target, out, iscc):
    arch = target.split("-")[0]
    # The setup program installs the file under the name it is given.
    named = out / "staging" / (SLUG + ".exe")
    named.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(binary, named)
    binary = named
    command = [
        iscc,
        f"/DVersion={version}",
        f"/DArch={arch}",
        f"/DBinary={binary}",
        f"/DOutputDir={out}",
        str(ROOT / "packaging" / "windows" / f"{SLUG}.iss"),
    ]
    subprocess.run(command, check=True)
    shutil.rmtree(named.parent, ignore_errors=True)
    path = out / f"{SLUG}-v{version}-{target}-setup.exe"
    if not path.is_file():
        fail(f"Inno Setup did not write {path.name}")
    return path


def write_signed_release(assets, version, channel, notes_text, out, private):
    """Writes checksums.txt(.sig), latest.json(.sig) and UPLOAD.txt into `out`."""
    names = [path.name for _, path in assets]
    if len(set(names)) != len(names):
        fail("two downloads share a file name")
    tags = [name for name, _ in assets]
    if len(set(tags)) != len(tags):
        fail("two downloads share a platform tag")

    checksums = out / "checksums.txt"
    checksums.write_bytes(
        "".join(f"{sha256(path)}  {path.name}\n" for _, path in sorted(assets, key=lambda a: a[1].name)).encode("ascii")
    )
    signature = out / "checksums.txt.sig"
    signature.write_bytes(private.sign(checksums.read_bytes()))
    assets = [*assets, ("checksums", checksums), ("checksums-signature", signature)]

    manifest = {
        "version": version,
        "channel": channel,
        "notes": notes_text,
        # Older apps ignore this; newer ones show every release they skipped.
        "history": release_history(version),
        "published_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "assets": [
            {
                "platform": name,
                "filename": path.name,
                "url": f"v/{version}/{path.name}",
                "size": path.stat().st_size,
                "sha256": sha256(path),
            }
            for name, path in assets
        ],
    }
    # UTF-8 without escapes and with no trailing newline: the host serves the
    # exact text it is given (its upload decodes escapes, which would change
    # the bytes), and the signature covers exactly these bytes.
    latest = out / "latest.json"
    latest.write_bytes(json.dumps(manifest, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    latest_signature = base64.b64encode(private.sign(latest.read_bytes())).decode("ascii")
    (out / "latest.json.sig").write_text(latest_signature, encoding="ascii", newline="")
    private.public_key().verify(base64.b64decode(latest_signature), latest.read_bytes())

    lines = [
        f"Tidalfast {version} for the {channel} channel",
        "",
        f"1. Create version {version} (channel: {channel}) on the tidalfast resource",
        "   and attach these files to it (served at v/<version>/<filename>):",
        *[f"     {path.name}  ({path.stat().st_size} bytes, platform {name})" for name, path in assets],
        "",
        f"2. Set the signed manifest for channel '{channel}':",
        "     manifest_json = the exact contents of latest.json (no edits, no added newline)",
        "     signature     = the contents of latest.json.sig (base64)",
        "",
        "3. Save (publish) the draft, then check with the updater key that",
        f"   channels/{channel}/latest.json and latest.json.sig answer 200.",
        "",
        "Files are only offered once both steps are live: the app downloads",
        "nothing the signed manifest does not list with this size and digest.",
    ]
    (out / "UPLOAD.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    return lines, manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--channel", choices=CHANNELS, default="stable")
    parser.add_argument("--target", help="Rust target triple (default: this computer)")
    parser.add_argument("--notes", type=Path, help="release notes (Markdown file)")
    parser.add_argument("--signing-key", help="private key path (default: $TIDALFAST_SIGNING_KEY)")
    parser.add_argument("--update-key-file", help="file holding the updater key")
    parser.add_argument("--skip-build", action="store_true", help="package the existing release build")
    parser.add_argument("--binary", type=Path, help="package this executable instead of building (implies --skip-build)")
    parser.add_argument("--allow-no-key", action="store_true", help="build without an update channel")
    parser.add_argument("--installer", action="store_true", help="also build the Inno Setup program (Windows)")
    parser.add_argument("--iscc", default=shutil.which("iscc") or r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe")
    parser.add_argument(
        "--extra",
        action="append",
        default=[],
        metavar="PLATFORM=PATH",
        help="a prebuilt download, e.g. linux-x86_64-appimage=path/to.AppImage",
    )
    parser.add_argument(
        "--linux-dir",
        type=Path,
        help="folder holding Linux downloads (x86_64 and/or aarch64 archive, AppImage, .deb and .rpm)",
    )
    parser.add_argument(
        "--artifacts-dir",
        type=Path,
        help="folder of prebuilt CI downloads (flat or nested) to validate and sign without building locally",
    )
    parser.add_argument(
        "--package-only",
        action="store_true",
        help="only write the portable archive of --binary (or the existing build) into --out, unsigned",
    )
    parser.add_argument("--cargo-arg", action="append", default=[], help="passed to cargo build")
    parser.add_argument("--out", type=Path, default=ROOT / "dist")
    args = parser.parse_args()

    if args.package_only:
        if args.artifacts_dir:
            fail("--package-only cannot be combined with --artifacts-dir")
        target = args.target or host_target()
        version = cargo_version()
        binary = args.binary.resolve() if args.binary else executable(target)
        check_reported_version(binary, version, target)
        args.out.mkdir(parents=True, exist_ok=True)
        print(package(binary, version, target, args.out))
        return

    signing_path = args.signing_key or os.environ.get("TIDALFAST_SIGNING_KEY")
    if not signing_path:
        fail("set TIDALFAST_SIGNING_KEY or pass --signing-key")
    private = load_signing_key(signing_path)
    check_public_key(private)

    version = cargo_version()
    match = SEMVER.fullmatch(version)
    if not match:
        fail(f"Cargo.toml version {version!r} is not a semantic version")
    if args.channel == "stable" and match.group(4):
        fail(f"{version} is a pre-release; publish it on beta or dev")

    out = args.out / version
    if out.exists() and any(out.iterdir()):
        fail(f"{out} is not empty; remove it first")
    out.mkdir(parents=True, exist_ok=True)

    assets = []
    target = None
    if args.artifacts_dir:
        if args.binary or args.installer:
            fail("--artifacts-dir cannot be combined with --binary or --installer")
        if not args.artifacts_dir.is_dir():
            fail(f"--artifacts-dir {args.artifacts_dir} is not a folder")
        for name, canonical, source in artifacts_downloads(args.artifacts_dir, version):
            destination = out / canonical
            shutil.copyfile(source, destination)
            if canonical.endswith(".AppImage"):
                os.chmod(destination, 0o755)
            assets.append((name, destination))
    else:
        target = args.target or host_target()
        if target not in PLATFORMS:
            fail(f"no update platform for {target}")
        platform = PLATFORMS[target]

        if not args.skip_build and not args.binary:
            key = update_key(args)
            if not key and not args.allow_no_key:
                fail("no updater key (TIDALFAST_UPDATE_KEY / TIDALFAST_UPDATE_KEY_FILE); "
                     "pass --allow-no-key for a build without updates")
            build(args, target, key)
        binary = args.binary.resolve() if args.binary else executable(target)
        check_reported_version(binary, version, target)

        archive = package(binary, version, target, out)
        assets.append((platform if "windows" in target else f"{platform}-tar", archive))
        if args.installer:
            if "windows" not in target:
                fail("--installer is for Windows targets")
            assets.append((f"{platform}-installer", installer(binary, version, target, out, args.iscc)))

    for extra in args.extra:
        name, _, source = extra.partition("=")
        source = Path(source)
        if not re.fullmatch(r"[a-z0-9_-]+", name) or not source.is_file():
            fail(f"--extra needs PLATFORM=PATH to an existing file: {extra}")
        destination = out / source.name
        if not destination.name.startswith(f"{SLUG}-v{version}-"):
            destination = out / f"{SLUG}-v{version}-{source.name}"
        shutil.copyfile(source, destination)
        assets.append((name, destination))

    if args.linux_dir:
        if target and "linux" in target:
            fail("--linux-dir adds Linux downloads to a Windows release; this target is Linux")
        if not args.linux_dir.is_dir():
            fail(f"--linux-dir {args.linux_dir} is not a folder")
        for name, source in linux_downloads(args.linux_dir, version):
            destination = out / source.name
            shutil.copyfile(source, destination)
            assets.append((name, destination))

    notes = args.notes.read_text(encoding="utf-8").strip() if args.notes else ""
    lines, _ = write_signed_release(assets, version, args.channel, notes, out, private)
    print("\n".join(lines))
    print(f"\nrelease: wrote {out}")


if __name__ == "__main__":
    main()
