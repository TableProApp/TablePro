import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ZIG = ROOT / "build-aux" / "zig"
SYS_CRATE = ROOT.parent / "core" / "crates" / "ghostty-vt-sys"
CONTROL = ROOT / "build-aux" / "debian" / "control"
RULES = ROOT / "build-aux" / "debian" / "rules"
SPEC = ROOT / "build-aux" / "rpm" / "tablepro.spec"
SMOKE_TEST = ROOT / "build-aux" / "packaging" / "smoke-test.sh"
BUNDLE = ROOT / "build-aux" / "about" / "bundled" / "ghostty-vt-sys" / "manifest.json"
TERMINAL_UI = ROOT / "crates" / "app" / "src" / "ui" / "terminal"
PROFILE = "pkg.tablepro.terminal"


def records(path):
    found = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            name, file, sha256, url = line.split()
            found[name] = {"file": file, "sha256": sha256, "url": url}
    return found


def zig_version():
    return re.fullmatch(r"zig-(.+)\.tar\.xz", records(ZIG / "zig.lock")["zig-source"]["file"]).group(1)


def series(version):
    return ".".join(version.split(".")[:2])


class ZigPackagesTest(unittest.TestCase):
    # core ADR 0132: the packages build libghostty-vt with the Zig every other build of it uses.
    def test_the_packaged_zig_is_the_one_ghostty_vt_sys_builds_with(self):
        version = zig_version()
        source = records(ZIG / "zig.lock")["zig-source"]
        self.assertEqual(source["url"], f"https://ziglang.org/download/{version}/zig-{version}.tar.xz")
        zig_series = re.search(r'const ZIG_SERIES: &str = "([^"]+)";', (SYS_CRATE / "build.rs").read_text())
        self.assertEqual(zig_series.group(1), series(version) + ".")
        binaries = [record for name, record in records(SYS_CRATE / "ghostty-vt.lock").items() if name.startswith("zig-")]
        self.assertTrue(binaries)
        for record in binaries:
            with self.subTest(file=record["file"]):
                self.assertIn(f"-{version}.", record["file"])

    def test_both_packages_carry_the_series_name_and_the_version(self):
        version = zig_version()
        name = "zig" + series(version)
        spec = (ZIG / "zig0.17.spec").read_text(encoding="utf-8")
        self.assertRegex(spec, rf"(?m)^Name:\s+{re.escape(name)}$")
        self.assertRegex(spec, rf"(?m)^Version:\s+{re.escape(version)}$")
        control = (ZIG / "debian" / "control").read_text(encoding="utf-8")
        self.assertRegex(control, rf"(?m)^Source: {re.escape(name)}$")
        self.assertRegex(control, rf"(?m)^Package: {re.escape(name)}$")
        links = (ZIG / "debian" / f"{name}.links").read_text(encoding="utf-8").split()
        self.assertEqual(links, [f"usr/lib/{name}/bin/zig", f"usr/bin/{name}"])
        self.assertIn(f"ln -s ../lib/{name}/bin/zig %{{buildroot}}%{{_bindir}}/{name}", spec)
        self.assertIn(f"%global zig_prefix %{{_prefix}}/lib/{name}", spec)
        self.assertIn(f"prefix := /usr/lib/{name}", (ZIG / "debian" / "rules").read_text(encoding="utf-8"))

    def test_both_packages_build_against_one_llvm(self):
        control = (ZIG / "debian" / "control").read_text(encoding="utf-8")
        majors = set(re.findall(r"\b(?:llvm-|libclang-|liblld-)(\d+)-dev\b", control))
        majors |= set(re.findall(r"\blibclang-cpp(\d+)-dev\b", control))
        compat = re.search(r"%global llvm_compat (\d+)", (ZIG / "zig0.17.spec").read_text(encoding="utf-8"))
        self.assertEqual(majors, {compat.group(1)})

    # Zig's tree carries Apple's Darwin headers but not the APSL's text, so both packages ship it.
    def test_both_packages_carry_the_apsl_text(self):
        text = (ZIG / "APSL-2.0.txt").read_text(encoding="utf-8")
        copyright_text = (ZIG / "debian" / "copyright").read_text(encoding="utf-8")
        paragraph = copyright_text.split("\nLicense: APSL-2.0\n", 1)[1].split("\n\n", 1)[0]
        self.assertEqual(paragraph.replace(" .\n", "\n").split(), text.split())
        spec = (ZIG / "zig0.17.spec").read_text(encoding="utf-8")
        self.assertRegex(spec, r"(?m)^License:.* AND APSL-2\.0( |$)")
        self.assertRegex(spec, r"(?m)^Source2:\s+APSL-2\.0\.txt$")
        self.assertRegex(spec, r"(?m)^cp -p %\{SOURCE2\} \.$")
        self.assertRegex(spec, r"(?m)^%license LICENSE APSL-2\.0\.txt$")

    # make-sources.sh vendors the tarballs ghostty-vt.lock pins, and debian/copyright and the spec's Provides describe
    # them from the bundle, so the bundle must name the same tarballs and release.
    def test_the_ghostty_vt_bundle_describes_the_tarballs_the_lock_pins(self):
        lock = records(SYS_CRATE / "ghostty-vt.lock")
        bundle = json.loads(BUNDLE.read_text(encoding="utf-8"))
        self.assertEqual(bundle["files"], "vendor/ghostty-vt/*")
        self.assertEqual(bundle["source"], lock["ghostty-vt-source"]["url"])
        components = {component["name"]: component for component in bundle["components"]}
        version = re.fullmatch(r"libghostty-vt-(.+)\.tar\.gz", lock["ghostty-vt-source"]["file"]).group(1)
        self.assertEqual(components["libghostty-vt"]["version"], version)
        for name, component in components.items():
            if "source" in component:
                with self.subTest(component=name):
                    self.assertEqual(component["source"], lock["ghostty-vt-deps"]["url"])

    # The nightly calls linux-packages.yml twice on Sundays, and a second Flatpak upload would clash with the first.
    def test_a_call_with_zig_packages_builds_no_flatpak(self):
        path = ROOT.parent / ".github" / "workflows" / "linux-packages.yml"
        if not path.exists():
            self.skipTest("the workflow is outside this source tree")
        workflow = path.read_text(encoding="utf-8")
        flatpak = workflow.split("\n  flatpak:\n", 1)[1].split("\n  flatpak-test-repo:\n", 1)[0]
        condition = re.search(r"(?m)^    if: (.+)$", flatpak).group(1)
        self.assertIn("!inputs.zig-packages", condition)

    # smoke-test.sh tells a binary with the terminal by a text that only the terminal's own module compiles in.
    def test_the_smoke_tests_probe_is_text_only_the_terminal_builds_in(self):
        probe = re.search(r"grep -qF '([^']+)' /usr/bin/tablepro", SMOKE_TEST.read_text(encoding="utf-8")).group(1)
        holders = {
            path
            for crates in (ROOT / "crates", ROOT.parent / "core" / "crates")
            for path in crates.rglob("*.rs")
            if probe in path.read_text(encoding="utf-8")
        }
        self.assertTrue(holders, f"no source holds {probe!r}")
        gated = (TERMINAL_UI / "mod.rs").read_text(encoding="utf-8")
        for path in holders:
            with self.subTest(path=path):
                self.assertEqual(path.parent, TERMINAL_UI)
                self.assertIn(f'#[cfg(feature = "terminal")]\nmod {path.stem};', gated)

    # Launchpad sets no build profile and the spec's default is off, so the PPA and COPR keep building without the
    # terminal until they carry zig0.17 (Linux ADR 0056).
    def test_the_terminal_needs_the_profile_or_the_bcond_and_is_off_by_default(self):
        name = "zig" + series(zig_version())
        control = CONTROL.read_text(encoding="utf-8")
        self.assertRegex(control, rf"(?m)^ {re.escape(name)} <{re.escape(PROFILE)}>,$")
        rules = RULES.read_text(encoding="utf-8")
        self.assertIn(f"ifneq (,$(filter {PROFILE},$(DEB_BUILD_PROFILES)))", rules)
        self.assertIn(f"export ZIG := /usr/bin/{name}", rules)
        self.assertIn("export GHOSTTY_VT_SOURCES := $(CURDIR)/vendor/ghostty-vt", rules)
        self.assertIn("-Dterminal=$(terminal)", rules)
        spec = SPEC.read_text(encoding="utf-8")
        self.assertRegex(spec, r"(?m)^%bcond terminal 0$")
        self.assertRegex(spec, rf"(?m)^%if %{{with terminal}}\nBuildRequires:\s+{re.escape(name)}\n%endif$")
        self.assertIn(f"export ZIG=%{{_bindir}}/{name}", spec)
        self.assertIn("-Dterminal=%{?with_terminal:true}%{!?with_terminal:false}", spec)
        self.assertEqual(spec.count("%{?terminal_env}"), 2)


if __name__ == "__main__":
    unittest.main()
