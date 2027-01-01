"""Tests for scripts/release.py: python -I scripts/test_release.py"""
import base64
import io
import json
import shutil
import struct
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402

try:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    HAS_CRYPTOGRAPHY = True
except ImportError:
    HAS_CRYPTOGRAPHY = False


def fake_elf(machine):
    """Minimal 64-byte little-endian ELF64 header with the given e_machine."""
    header = bytearray(64)
    header[0:4] = b"\x7fELF"
    header[4] = 2  # ELFCLASS64
    header[5] = 1  # ELFDATA2LSB
    struct.pack_into("<H", header, 18, machine)
    return bytes(header)


def fake_pe(machine):
    """Minimal DOS + PE header with the given Machine field."""
    header = bytearray(0x88)
    header[0:2] = b"MZ"
    struct.pack_into("<I", header, 0x3C, 0x80)
    header[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<H", header, 0x84, machine)
    return bytes(header)


def make_linux_tar(path, version, arch, executable=True, elf_machine=None):
    stem = f"tidalfast-v{version}-{arch}-unknown-linux-gnu"
    data = fake_elf(release.ELF_MACHINES[arch] if elf_machine is None else elf_machine)
    with tarfile.open(path, "w:gz") as tarred:
        info = tarfile.TarInfo(f"{stem}/tidalfast")
        info.size = len(data)
        info.mode = 0o755 if executable else 0o644
        tarred.addfile(info, io.BytesIO(data))
        marker = b"tidalfast-portable-v1\n"
        minfo = tarfile.TarInfo(f"{stem}/tidalfast-portable.txt")
        minfo.size = len(marker)
        minfo.mode = 0o644
        tarred.addfile(minfo, io.BytesIO(marker))


def make_windows_zip(path, version, arch, pe_machine=None, with_marker=True):
    stem = f"tidalfast-v{version}-{arch}-pc-windows-msvc"
    data = fake_pe(release.PE_MACHINES[arch] if pe_machine is None else pe_machine)
    with zipfile.ZipFile(path, "w") as zipped:
        zipped.writestr(f"{stem}/tidalfast.exe", data)
        if with_marker:
            zipped.writestr(f"{stem}/tidalfast-portable.txt", "tidalfast-portable-v1\n")


def populate_linux_arch(directory, version, arch):
    make_linux_tar(directory / f"tidalfast-v{version}-{arch}-unknown-linux-gnu.tar.gz", version, arch)
    (directory / f"tidalfast-v{version}-{arch}.AppImage").write_bytes(fake_elf(release.ELF_MACHINES[arch]))
    (directory / f"tidalfast-v{version}-{arch}.deb").write_bytes(b"deb-bytes")
    (directory / f"tidalfast-v{version}-{arch}.rpm").write_bytes(b"rpm-bytes")


class History(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        for version in ("7.9.0", "7.10.0", "7.10.5", "7.11.0", "8.0.0-beta.1", "8.0.0"):
            (self.dir / f"v{version}.md").write_text(f"Notes {version}\n", encoding="utf-8")
        self.meta = self.dir / "meta.xml"
        self.meta.write_text(
            '<releases>\n  <release version="7.11.0" date="2026-10-01">\n  </release>\n'
            '  <release version="7.10.5" date="2026-09-20">\n  </release>\n</releases>\n',
            encoding="utf-8",
        )

    def history(self, version, **kwargs):
        return release.release_history(version, self.dir, self.meta, **kwargs)

    def test_newest_first_up_to_the_release_with_dates(self):
        found = self.history("7.11.0")
        self.assertEqual([e["version"] for e in found], ["7.11.0", "7.10.5", "7.10.0", "7.9.0"])
        self.assertEqual(found[0], {"version": "7.11.0", "date": "2026-10-01", "notes": "Notes 7.11.0"})
        self.assertEqual(found[2]["date"], "")

    def test_a_stable_release_leaves_out_prereleases(self):
        found = self.history("8.0.0")
        self.assertNotIn("8.0.0-beta.1", [e["version"] for e in found])
        self.assertEqual(found[0]["version"], "8.0.0")

    def test_a_prerelease_lists_its_channel_and_sorts_below_its_release(self):
        (self.dir / "v8.0.0-alpha.1.md").write_text("Notes 8.0.0-alpha.1\n", encoding="utf-8")
        (self.dir / "v8.0.0-dev.1.md").write_text("Notes 8.0.0-dev.1\n", encoding="utf-8")
        (self.dir / "v8.0.0-beta.1.dev.1.md").write_text("Notes 8.0.0-beta.1.dev.1\n", encoding="utf-8")
        found = self.history("8.0.0-beta.1")
        versions = [e["version"] for e in found]
        self.assertEqual(versions[0], "8.0.0-beta.1")
        self.assertNotIn("8.0.0-alpha.1", versions)
        self.assertNotIn("8.0.0-dev.1", versions)
        self.assertNotIn("8.0.0-beta.1.dev.1", versions)
        self.assertIn("7.11.0", versions)
        order = [
            "8.0.0-dev.1",
            "8.0.0-alpha.1",
            "8.0.0-beta.1",
            "8.0.0-beta.1.dev.1",
            "8.0.0-beta.2",
            "8.0.0-rc.1",
            "8.0.0",
        ]
        keys = [release.version_key(v) for v in order]
        self.assertEqual(keys, sorted(keys))
        self.assertEqual(release.version_channel("8.0.0-dev.1"), "dev")
        self.assertEqual(release.version_channel("8.0.0-beta.1.dev.1"), "dev")
        self.assertEqual(release.version_channel("8.0.0-beta.2"), "beta")
        self.assertEqual(release.version_channel("8.0.0-rc.1"), "beta")
        self.assertEqual(release.version_channel("8.0.0"), "stable")

    def test_prerelease_numbers_sort_numerically(self):
        for version in ("8.0.0-alpha.2", "8.0.0-alpha.9", "8.0.0-alpha.10"):
            (self.dir / f"v{version}.md").write_text(f"Notes {version}\n", encoding="utf-8")
        found = self.history("8.0.0-alpha.10")
        versions = [e["version"] for e in found[:3]]
        self.assertEqual(versions, ["8.0.0-alpha.10", "8.0.0-alpha.9", "8.0.0-alpha.2"])
        earlier = self.history("8.0.0-alpha.9")
        self.assertNotIn("8.0.0-alpha.10", [e["version"] for e in earlier])

    def test_limit(self):
        self.assertEqual(len(self.history("8.0.0", limit=2)), 2)

    def test_the_real_notes_include_the_release_itself(self):
        version = release.cargo_version()
        found = release.release_history(version)
        self.assertEqual(found[0]["version"], version)
        self.assertTrue(found[0]["notes"])
        # 1.0.0 is the first public release, so it may be the only one.
        self.assertTrue(all(entry["notes"] for entry in found))


class MultiArchDownloads(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)

    def test_linux_downloads_accepts_x86_64_only_backwards_compat(self):
        populate_linux_arch(self.dir, "1.5.3", "x86_64")
        found = release.linux_downloads(self.dir, "1.5.3")
        self.assertEqual(
            sorted(tag for tag, _ in found),
            ["linux-x86_64-appimage", "linux-x86_64-deb", "linux-x86_64-rpm", "linux-x86_64-tar"],
        )

    def test_linux_downloads_accepts_both_x86_64_and_aarch64(self):
        populate_linux_arch(self.dir, "1.5.3", "x86_64")
        populate_linux_arch(self.dir, "1.5.3", "aarch64")
        found = release.linux_downloads(self.dir, "1.5.3")
        self.assertEqual(
            sorted(tag for tag, _ in found),
            [
                "linux-aarch64-appimage",
                "linux-aarch64-deb",
                "linux-aarch64-rpm",
                "linux-aarch64-tar",
                "linux-x86_64-appimage",
                "linux-x86_64-deb",
                "linux-x86_64-rpm",
                "linux-x86_64-tar",
            ],
        )

    def test_linux_downloads_rejects_incomplete_aarch64_set(self):
        populate_linux_arch(self.dir, "1.5.3", "x86_64")
        make_linux_tar(self.dir / "tidalfast-v1.5.3-aarch64-unknown-linux-gnu.tar.gz", "1.5.3", "aarch64")
        with self.assertRaises(SystemExit):
            release.linux_downloads(self.dir, "1.5.3")

    def test_linux_downloads_rejects_non_executable_or_wrong_arch_elf(self):
        populate_linux_arch(self.dir, "1.5.3", "aarch64")
        make_linux_tar(
            self.dir / "tidalfast-v1.5.3-aarch64-unknown-linux-gnu.tar.gz",
            "1.5.3",
            "aarch64",
            executable=False,
        )
        with self.assertRaises(SystemExit):
            release.linux_downloads(self.dir, "1.5.3")

        make_linux_tar(
            self.dir / "tidalfast-v1.5.3-aarch64-unknown-linux-gnu.tar.gz",
            "1.5.3",
            "aarch64",
            elf_machine=release.ELF_MACHINES["x86_64"],
        )
        with self.assertRaises(SystemExit):
            release.linux_downloads(self.dir, "1.5.3")

    def test_artifacts_dir_ingests_nested_multi_arch_ci_bundle(self):
        ver = "1.5.3"
        for arch in ("x86_64", "aarch64"):
            win = self.dir / f"{arch}-pc-windows-msvc"
            win.mkdir()
            make_windows_zip(win / f"tidalfast-v{ver}-{arch}-pc-windows-msvc.zip", ver, arch)
            (win / f"tidalfast-v{ver}-{arch}-pc-windows-msvc-setup.exe").write_bytes(b"setup")
            (win / f"tidalfast-v{ver}-{arch}-pc-windows-msvc.msi").write_bytes(b"msi")

            lin = self.dir / f"{arch}-unknown-linux-gnu"
            lin.mkdir()
            make_linux_tar(lin / f"tidalfast-v{ver}-{arch}-unknown-linux-gnu.tar.gz", ver, arch)

            pkgs = self.dir / f"linux-packages-{arch}"
            pkgs.mkdir()
            (pkgs / f"tidalfast-v{ver}-{arch}.AppImage").write_bytes(fake_elf(release.ELF_MACHINES[arch]))
            (pkgs / f"tidalfast-v{ver}-{arch}.deb").write_bytes(b"deb")
            (pkgs / f"tidalfast-v{ver}-{arch}.rpm").write_bytes(b"rpm")

            fp = self.dir / f"flatpak-{arch}"
            fp.mkdir()
            (fp / f"tidalfast-v{ver}-{arch}.flatpak").write_bytes(b"flatpak")

        mac = self.dir / "macos-universal"
        mac.mkdir()
        (mac / f"tidalfast-v{ver}-macos-universal.dmg").write_bytes(b"dmg")
        # Metadata and source archive should be ignored cleanly.
        (self.dir / "checksums.txt").write_text("old", encoding="utf-8")
        (self.dir / f"tidalfast-v{ver}-source.tar.gz").write_bytes(b"src")

        found = release.artifacts_downloads(self.dir, ver)
        by_platform = {platform: canonical for platform, canonical, _ in found}
        self.assertEqual(
            by_platform,
            {
                "windows-x86_64": f"tidalfast-v{ver}-x86_64-pc-windows-msvc.zip",
                "windows-x86_64-installer": f"tidalfast-v{ver}-x86_64-pc-windows-msvc-setup.exe",
                "windows-x86_64-msi": f"tidalfast-v{ver}-x86_64-pc-windows-msvc.msi",
                "windows-aarch64": f"tidalfast-v{ver}-aarch64-pc-windows-msvc.zip",
                "windows-aarch64-installer": f"tidalfast-v{ver}-aarch64-pc-windows-msvc-setup.exe",
                "windows-aarch64-msi": f"tidalfast-v{ver}-aarch64-pc-windows-msvc.msi",
                "linux-x86_64-tar": f"tidalfast-v{ver}-x86_64-unknown-linux-gnu.tar.gz",
                "linux-x86_64-appimage": f"tidalfast-v{ver}-x86_64.AppImage",
                "linux-x86_64-deb": f"tidalfast-v{ver}-x86_64.deb",
                "linux-x86_64-rpm": f"tidalfast-v{ver}-x86_64.rpm",
                "linux-x86_64-flatpak": f"tidalfast-v{ver}-x86_64.flatpak",
                "linux-aarch64-tar": f"tidalfast-v{ver}-aarch64-unknown-linux-gnu.tar.gz",
                "linux-aarch64-appimage": f"tidalfast-v{ver}-aarch64.AppImage",
                "linux-aarch64-deb": f"tidalfast-v{ver}-aarch64.deb",
                "linux-aarch64-rpm": f"tidalfast-v{ver}-aarch64.rpm",
                "linux-aarch64-flatpak": f"tidalfast-v{ver}-aarch64.flatpak",
                "macos-universal": f"tidalfast-v{ver}-macos-universal.dmg",
            },
        )

    def test_artifacts_dir_normalizes_nfpm_package_names(self):
        ver = "1.5.3"
        (self.dir / f"tidalfast_{ver}_arm64.deb").write_bytes(b"deb")
        (self.dir / f"tidalfast-{ver}-1.aarch64.rpm").write_bytes(b"rpm")
        (self.dir / f"tidalfast-{ver}-x86_64.AppImage").write_bytes(fake_elf(release.ELF_MACHINES["x86_64"]))
        (self.dir / f"tidalfast-{ver}-aarch64.AppImage").write_bytes(fake_elf(release.ELF_MACHINES["aarch64"]))
        found = release.artifacts_downloads(self.dir, ver)
        self.assertEqual(
            [(platform, canonical) for platform, canonical, _ in found],
            [
                ("linux-aarch64-rpm", f"tidalfast-v{ver}-aarch64.rpm"),
                ("linux-aarch64-appimage", f"tidalfast-v{ver}-aarch64.AppImage"),
                ("linux-x86_64-appimage", f"tidalfast-v{ver}-x86_64.AppImage"),
                ("linux-aarch64-deb", f"tidalfast-v{ver}-aarch64.deb"),
            ],
        )

        alt = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, alt, ignore_errors=True)
        (alt / f"tidalfast-v{ver}-amd64.AppImage").write_bytes(fake_elf(release.ELF_MACHINES["x86_64"]))
        (alt / f"tidalfast-v{ver}-arm64.AppImage").write_bytes(fake_elf(release.ELF_MACHINES["aarch64"]))
        alt_found = release.artifacts_downloads(alt, ver)
        self.assertEqual(
            [(platform, canonical) for platform, canonical, _ in alt_found],
            [
                ("linux-x86_64-appimage", f"tidalfast-v{ver}-x86_64.AppImage"),
                ("linux-aarch64-appimage", f"tidalfast-v{ver}-aarch64.AppImage"),
            ],
        )

    def test_artifacts_dir_rejects_wrong_pe_arch_and_wrong_version(self):
        ver = "1.5.3"
        make_windows_zip(
            self.dir / f"tidalfast-v{ver}-aarch64-pc-windows-msvc.zip",
            ver,
            "aarch64",
            pe_machine=release.PE_MACHINES["x86_64"],
        )
        with self.assertRaises(SystemExit):
            release.artifacts_downloads(self.dir, ver)

        stale = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, stale, ignore_errors=True)
        (stale / "tidalfast-v1.5.2-macos-universal.dmg").write_bytes(b"old")
        with self.assertRaises(SystemExit):
            release.artifacts_downloads(stale, ver)

    @unittest.skipUnless(HAS_CRYPTOGRAPHY, "requires cryptography")
    def test_write_signed_release_emits_verifiable_multi_arch_manifest(self):
        ver = "1.5.3"
        out = self.dir / "out"
        out.mkdir()
        win_arm = out / f"tidalfast-v{ver}-aarch64-pc-windows-msvc.zip"
        win_msi = out / f"tidalfast-v{ver}-aarch64-pc-windows-msvc.msi"
        mac_dmg = out / f"tidalfast-v{ver}-macos-universal.dmg"
        make_windows_zip(win_arm, ver, "aarch64")
        win_msi.write_bytes(b"msi-payload")
        mac_dmg.write_bytes(b"dmg-payload")

        private = Ed25519PrivateKey.generate()
        assets = [
            ("windows-aarch64", win_arm),
            ("windows-aarch64-msi", win_msi),
            ("macos-universal", mac_dmg),
        ]
        _, manifest = release.write_signed_release(assets, ver, "stable", "Notes", out, private)
        latest_bytes = (out / "latest.json").read_bytes()
        latest_sig = base64.b64decode((out / "latest.json.sig").read_text(encoding="ascii"))
        private.public_key().verify(latest_sig, latest_bytes)
        private.public_key().verify((out / "checksums.txt.sig").read_bytes(), (out / "checksums.txt").read_bytes())

        parsed = json.loads(latest_bytes.decode("utf-8"))
        self.assertEqual(parsed["version"], ver)
        platforms = {a["platform"]: a["filename"] for a in parsed["assets"]}
        self.assertEqual(platforms["windows-aarch64"], win_arm.name)
        self.assertEqual(platforms["windows-aarch64-msi"], win_msi.name)
        self.assertEqual(platforms["macos-universal"], mac_dmg.name)
        self.assertIn("checksums", platforms)
        self.assertIn("checksums-signature", platforms)
        self.assertEqual(manifest["version"], ver)


if __name__ == "__main__":
    unittest.main()
