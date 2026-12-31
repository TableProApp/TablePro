#!/usr/bin/env python3
"""Tests detect-changed-paths.sh against throwaway git repositories."""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("detect-changed-paths.sh")
ZERO = "0" * 40

SEED = [
    "apple/TablePro/App.swift",
    "apple/Plugins/KafkaDriverPlugin/KafkaPlugin.swift",
    "apple/Packages/TableProCore/Sources/Core.swift",
    "apple/CHANGELOG.md",
    "README.md",
]


class DetectChangedPathsTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.repo = Path(self.temp.name)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.git("-c", "init.defaultBranch=main", "init", "-q")
        (self.repo / "scripts/ci").mkdir(parents=True)
        shutil.copy(SCRIPT, self.repo / "scripts/ci/detect-changed-paths.sh")
        self.seed = self.commit(SEED)

    def tearDown(self):
        self.temp.cleanup()

    def git(self, *args):
        result = subprocess.run(
            ["git", "-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", *args],
            cwd=self.repo, env=self.env, check=True, capture_output=True, text=True,
        )
        return result.stdout.strip()

    def commit(self, paths):
        for path in paths:
            file = self.repo / path
            file.parent.mkdir(parents=True, exist_ok=True)
            with open(file, "a", encoding="utf-8") as handle:
                handle.write("change\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def detect(self, suite, base=None, head=None):
        args = ["bash", "scripts/ci/detect-changed-paths.sh"]
        if base is not None:
            args += ["--base", base]
        if head is not None:
            args += ["--head", head]
        result = subprocess.run(args + [suite], cwd=self.repo, env=self.env, capture_output=True, text=True)
        return result.returncode, result.stdout.strip()

    def verdict_after(self, suite, path):
        self.git("checkout", "-q", "-B", "case", self.seed)
        self.commit([path])
        code, out = self.detect(suite, self.seed)
        self.assertEqual(code, 0)
        return out

    def test_unknown_suite_exits_2(self):
        self.assertEqual(self.detect("solaris")[0], 2)

    def test_linux_runs_on_the_linux_tree_and_what_its_jobs_read(self):
        for path in [
            "linux/crates/app/src/main.rs",
            "linux/meson.build",
            ".github/workflows/build-linux.yml",
            ".github/actions/setup-ghostty-vt/action.yml",
            "scripts/ghostty-vt/fetch.sh",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "true")
        for path in [".github/workflows/linux-packages.yml", ".github/workflows/release-linux.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "false")

    def test_packages_run_on_dependency_build_and_packaging_declarations(self):
        for path in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "core/crates/drivers/duckdb/Cargo.toml",
            "linux/crates/app/Cargo.toml",
            "linux/build-aux/debian/control",
            "linux/build-aux/rpm/tablepro.spec",
            "linux/build-aux/packaging/build-deb.sh",
            "linux/build-aux/flatpak/app.tablepro.TablePro.json",
            "linux/build-aux/about/THIRD-PARTY-NOTICE.md.hbs",
            "linux/build-aux/cargo-build.sh",
            "linux/build-aux/update-third-party-licenses.sh",
            "linux/about.toml",
            "linux/meson.build",
            "linux/meson.options",
            "linux/crates/app/meson.build",
            "linux/data/meson.build",
            "linux/po/meson.build",
            "linux/po/LINGUAS",
            ".github/workflows/linux-packages.yml",
            ".github/actions/linux-package-disk/action.yml",
            "core/crates/ghostty-vt-sys/ghostty-vt.lock",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("packages", path), "true")

    def test_packages_skip_source_tests_and_docs(self):
        for path in [
            "core/crates/core/src/lib.rs",
            "core/crates/drivers/postgres/tests/integration.rs",
            "linux/crates/app/src/main.rs",
            "linux/data/resources/window.ui",
            "linux/po/vi.po",
            "linux/build-aux/tests/test_check_packaging.py",
            "linux/docs/releasing.md",
            "linux/build-aux/debian/README.md",
            ".github/workflows/build-linux.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("packages", path), "false")

    def test_zig_packages_run_on_the_zig_packaging_and_what_builds_with_it(self):
        for path in [
            "linux/build-aux/zig/zig0.17.spec",
            "linux/build-aux/zig/debian/rules",
            "linux/build-aux/zig/zig.lock",
            "linux/build-aux/packaging/build-deb.sh",
            "linux/build-aux/packaging/build-rpm.sh",
            "linux/build-aux/packaging/smoke-test.sh",
            "linux/build-aux/packaging/release-matrix.json",
            "linux/build-aux/packaging/make-sources.sh",
            "linux/build-aux/packaging/make-dist.sh",
            "linux/build-aux/packaging/build-source.sh",
            ".github/actions/linux-package-disk/action.yml",
            "linux/build-aux/debian/control",
            "linux/build-aux/debian/rules",
            "linux/build-aux/rpm/tablepro.spec",
            "linux/crates/app/meson.build",
            "linux/crates/app/Cargo.toml",
            "linux/meson.options",
            ".github/workflows/linux-zig-packages.yml",
            ".github/workflows/linux-packages.yml",
            "core/crates/ghostty-vt-sys/ghostty-vt.lock",
            "core/crates/ghostty-vt-sys/build.rs",
            "core/crates/ghostty-vt-sys/Cargo.toml",
            "core/crates/terminal/Cargo.toml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("zig-packages", path), "true")
        for path in [
            "linux/build-aux/flatpak/app.tablepro.TablePro.json",
            "linux/build-aux/about/bundled/ghostty-vt-sys/manifest.json",
            "linux/build-aux/zig/README.md",
            "core/crates/terminal/src/lib.rs",
            "Cargo.lock",
            "Cargo.toml",
            ".github/workflows/build-linux.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("zig-packages", path), "false")

    def test_linux_deps_run_on_toolchain_dependency_and_manifest_changes(self):
        for path in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "deny.toml",
            "core/crates/net/Cargo.toml",
            "linux/crates/platform/Cargo.toml",
            "linux/build-aux/flatpak/app.tablepro.TablePro.Devel.json",
            "linux/build-aux/debian/control",
            "linux/build-aux/packaging/add-ppa.sh",
            "linux/build-aux/packaging/add-rust-toolchain-ppa.sh",
            ".github/workflows/build-linux.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux-deps", path), "true")
        for path in ["core/crates/core/src/lib.rs", "linux/crates/app/src/main.rs", "linux/meson.build",
                     "linux/build-aux/debian/rules", ".github/workflows/linux-packages.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux-deps", path), "false")

    def test_core_runs_on_the_core_its_workspace_and_its_swift_bindings(self):
        for path in [
            "core/crates/core/src/lib.rs",
            "core/crates/drivers/mssql/tests/windows/sql-server.ps1",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "apple/Packages/TableProFFI/Package.swift",
            "apple/scripts/build-core.sh",
            "apple/scripts/lib/deployment-target.sh",
            "apple/scripts/lib/system-sqlite.sh",
            "apple/scripts/update-core-licenses.sh",
            "apple/scripts/about/core-crates.txt.hbs",
            "apple/TablePro/Resources/ThirdPartyLicenses/texts/tablepro-core-crates.txt",
            "linux/about.toml",
            "linux/build-aux/about/fallbacks.hbs",
            "linux/build-aux/packaging/crate_notices.py",
            "apple/project.yml",
            "scripts/ci/start-windows-sshd.ps1",
            ".github/workflows/core.yml",
            ".github/actions/setup-ghostty-vt/action.yml",
            "scripts/ghostty-vt/fetch.sh",
            "scripts/ghostty-vt/fetch.ps1",
            "scripts/ghostty-vt/build-prefix.sh",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("core", path), "true")

    def test_core_skips_the_apps_and_the_linux_only_settings(self):
        for path in [
            "linux/crates/app/src/main.rs",
            "linux/meson.build",
            "windows/src/TablePro.Interop/QueryRun.cs",
            "apple/TablePro/App.swift",
            "core/AGENTS.md",
            "core/docs/decisions/0001-shared-core.md",
            "rustfmt.toml",
            "clippy.toml",
            "deny.toml",
            ".config/nextest.toml",
            ".github/workflows/build-linux.yml",
            ".github/workflows/windows.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("core", path), "false")

    def test_linux_skips_what_only_the_other_platforms_build(self):
        for path in ["apple/Packages/TableProFFI/Package.swift", "apple/scripts/build-core.sh",
                     "apple/scripts/lib/deployment-target.sh", "apple/project.yml", "scripts/ci/start-windows-sshd.ps1",
                     ".github/workflows/core.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "false")

    def test_linux_skips_the_apple_apps(self):
        for path in ["apple/TablePro/App.swift", "apple/TableProMobile/App.swift", "apple/Plugins/Shared/Timeout.swift",
                     "apple/CHANGELOG.md", ".github/workflows/macos-tests.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "false")

    def test_linux_docs_runs_only_the_docs_job(self):
        for path in [
            "linux/README.md",
            "linux/docs/testing.md",
            "linux/docs/decisions/0018-ppa-copr-and-flathub-later.md",
            "linux/changelog.d/3500.fixed.md",
            "linux/po/README.md",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "false")
                self.assertEqual(self.verdict_after("linux-docs", path), "true")

    def test_linux_runs_on_the_markdown_its_jobs_read(self):
        for path in [
            "linux/CHANGELOG.md",
            "linux/docs/regression-tests.md",
            "linux/data/licenses/THIRD-PARTY-NOTICE.md",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "true")

    def test_linux_runs_on_markdown_beside_code(self):
        self.git("checkout", "-q", "-B", "case", self.seed)
        self.commit(["linux/docs/testing.md", "linux/crates/app/src/main.rs"])
        self.assertEqual(self.detect("linux", self.seed), (0, "true"))

    def test_linux_runs_on_the_shared_core(self):
        for path in [
            "core/crates/core/src/lib.rs",
            "core/crates/drivers/postgres/Cargo.toml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "true")
                self.assertEqual(self.verdict_after("linux-docs", path), "true")
        self.assertEqual(self.verdict_after("linux", "core/AGENTS.md"), "false")
        self.assertEqual(self.verdict_after("linux-docs", "core/docs/decisions/0001-shared-core.md"), "true")

    def test_linux_runs_on_the_workspace_files_at_the_top(self):
        for path in [
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "rustfmt.toml",
            "clippy.toml",
            "deny.toml",
            ".config/nextest.toml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux", path), "true")
        self.assertEqual(self.verdict_after("linux", "apple/Packages/TableProCore/Package.toml"), "false")

    def test_linux_docs_runs_on_every_linux_path(self):
        for path in ["linux/crates/app/src/main.rs", ".github/workflows/build-linux.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("linux-docs", path), "true")
        self.assertEqual(self.verdict_after("linux-docs", "apple/TablePro/App.swift"), "false")

    def test_windows_runs_on_the_interop_library_and_the_ffi_crate(self):
        for path in [
            "windows/TablePro.slnx",
            "windows/src/TablePro.Interop/QueryRun.cs",
            "windows/src/TablePro.Interop/Generated/tablepro_ffi.cs",
            "windows/tests/TablePro.Interop.Tests/VerticalPathTests.cs",
            "windows/global.json",
            "core/crates/ffi/src/lib.rs",
            "core/crates/ffi/uniffi.toml",
            ".github/workflows/windows.yml",
            "windows/ci/winget-manifest.py",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("windows", path), "true")

    def test_windows_runs_on_the_terminal_library_s_build(self):
        for path in [
            ".github/actions/setup-ghostty-vt/action.yml",
            "scripts/ghostty-vt/fetch.sh",
            "scripts/ghostty-vt/fetch.ps1",
            "scripts/ghostty-vt/build-prefix.sh",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("windows", path), "true")

    def test_windows_runs_on_every_core_crate_and_the_workspace_files(self):
        for path in [
            "core/crates/session/src/lib.rs",
            "core/crates/drivers/sqlite/src/driver.rs",
            "core/crates/core/Cargo.toml",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("windows", path), "true")

    def test_windows_skips_the_other_apps_markdown_and_other_tool_settings(self):
        for path in [
            "linux/crates/app/src/main.rs",
            "linux/Cargo.toml",
            "apple/TablePro/App.swift",
            "windows/AGENTS.md",
            "windows/RELEASING.md",
            "core/AGENTS.md",
            "core/docs/decisions/0001-shared-core.md",
            "rustfmt.toml",
            "deny.toml",
            ".github/workflows/core.yml",
            ".github/workflows/release-windows.yml",
            ".github/workflows/windows-grid-gate.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("windows", path), "false")

    def test_android_runs_on_its_app_and_the_core_it_links(self):
        for path in [
            "android/settings.gradle.kts",
            "android/gradle/libs.versions.toml",
            "android/app/src/main/kotlin/app/tablepro/MainActivity.kt",
            "android/ci/junit-cases.py",
            "core/crates/ffi/src/android.rs",
            "core/crates/ffi/uniffi.toml",
            "core/crates/bindgen/Cargo.toml",
            "core/crates/drivers/postgres/src/lib.rs",
            "core/crates/drivers/sqlite/src/lib.rs",
            "core/crates/sqlcipher-sys/build.rs",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".editorconfig",
            ".github/workflows/android.yml",
            ".github/actions/setup-android/action.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("android", path), "true")

    def test_android_skips_the_other_apps_the_engines_it_leaves_out_and_markdown(self):
        for path in [
            "android/AGENTS.md",
            "android/changelog.d/5800.added.md",
            "android/docs/decisions/0001-toolchain.md",
            "apple/TablePro/App.swift",
            "linux/crates/app/src/main.rs",
            "windows/TablePro.slnx",
            "core/AGENTS.md",
            "core/crates/drivers/duckdb/src/lib.rs",
            "core/crates/drivers/oracle/Cargo.toml",
            "core/crates/drivers/postgres/tests/integration/main.rs",
            "core/crates/ffi/tests/api/encrypted_file.rs",
            "core/crates/terminal/src/lib.rs",
            "core/crates/keys/vectors/encoding.json",
            "deny.toml",
            ".github/workflows/core.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("android", path), "false")

    def test_the_ffi_crate_also_runs_the_linux_suite(self):
        self.assertEqual(self.verdict_after("linux", "core/crates/ffi/src/lib.rs"), "true")
        self.assertEqual(self.verdict_after("linux", "windows/src/TablePro.Interop/QueryRun.cs"), "false")

    def test_swiftlint_runs_on_swift_and_its_configs(self):
        for path in [
            "apple/TablePro/App.swift",
            "apple/Packages/TableProCore/Sources/Core.swift",
            "apple/.swiftlint.yml",
            "apple/TableProTests/.swiftlint.yml",
            ".github/workflows/ci-lint.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("swiftlint", path), "true")
        for path in ["linux/crates/app/src/main.rs", "apple/CHANGELOG.md", "apple/project.yml", "README.md"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("swiftlint", path), "false")

    def test_the_ci_workflow_runs_every_suite(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for suite in [
            "macos", "macos-ui", "plugins", "ios", "hana", "release", "swiftlint", "linux", "linux-docs", "linux-deps",
            "packages", "zig-packages", "core", "windows", "android",
        ]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, ".github/workflows/ci.yml"), "true")
        self.assertEqual(self.verdict_after("shipped", ".github/workflows/ci.yml"), "false")

    def test_unknown_flag_exits_2(self):
        self.assertEqual(self.detect("--since")[0], 2)

    def test_no_base_runs_the_suite(self):
        self.assertEqual(self.detect("release"), (0, "true"))

    def test_release_runs_on_what_the_release_build_reads(self):
        for path in [
            "apple/TablePro/App.swift",
            "apple/TableProDockTile/TableProDockTile.swift",
            "apple/Plugins/KafkaDriverPlugin/KafkaPlugin.swift",
            "apple/Plugins/TableProPluginKit/PluginKit.swift",
            "apple/Packages/TableProCore/Sources/Core.swift",
            "apple/Packages/TableProCore/Package.swift",
            "apple/Native/HanaBridge/main.go",
            "apple/Configs/Base.xcconfig",
            "apple/Libs/checksums.sha256",
            "apple/project.yml",
            "apple/TablePro.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved",
            ".github/plugin-registry.json",
            "apple/scripts/release/build.sh",
            "apple/scripts/release/package.sh",
            "apple/scripts/release/dmg.sh",
            "apple/scripts/release/dmg.DS_Store",
            "apple/scripts/release/registry.py",
            "apple/scripts/release/notes.py",
            "apple/scripts/release/version.py",
            "apple/scripts/build-hana.sh",
            "apple/scripts/lib/common.sh",
            "apple/scripts/ci/verify-plugin-loads.sh",
            ".github/actions/setup-xcode/action.yml",
            ".github/actions/prepare-build/action.yml",
            ".github/workflows/nightly.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("release", path), "true")

    def test_release_skips_tests_docs_and_other_workflows(self):
        for path in [
            "apple/TableProTests/AppTests.swift",
            "apple/TableProUITests/AppUITests.swift",
            "apple/TestPlans/Unit.xctestplan",
            "apple/Packages/TableProCore/Tests/CoreTests.swift",
            "apple/Plugins/MySQLDriverTests/MySQLTests.swift",
            "apple/TableProMobile/App.swift",
            "apple/CHANGELOG.md",
            "README.md",
            "apple/scripts/ci/summarize-xcresult.sh",
            ".github/workflows/macos-tests.yml",
            "apple/scripts/release/feed.py",
            "apple/scripts/release/notarize.sh",
            "apple/scripts/release/ExportOptions.plist",
            "apple/scripts/release/test_feed.py",
            "scripts/release/requirements.txt",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("release", path), "false")

    def test_macos_keeps_its_test_folders_and_ignores_the_release_workflow(self):
        self.assertEqual(self.verdict_after("macos", "apple/TableProTests/AppTests.swift"), "true")
        self.assertEqual(self.verdict_after("macos", "apple/Plugins/MySQLDriverTests/MySQLTests.swift"), "true")
        self.assertEqual(self.verdict_after("macos", "apple/TableProDockTile/TableProDockTile.swift"), "true")
        self.assertEqual(self.verdict_after("macos-ui", "apple/TableProDockTile/TableProDockTile.swift"), "true")
        self.assertEqual(self.verdict_after("macos", ".github/workflows/nightly.yml"), "false")
        self.assertEqual(self.verdict_after("macos", "apple/scripts/release/build.sh"), "false")

    def test_macos_and_ios_run_on_the_catalog_check_their_builds_run(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for suite in ["macos", "ios"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, "apple/scripts/localization.py"), "true")
                self.assertEqual(self.verdict_after(suite, "apple/scripts/test_localization.py"), "false")

    def test_ios_runs_on_the_simulator_script_its_job_calls(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        self.assertEqual(self.verdict_after("ios", "apple/scripts/ci/boot-ios-simulator.py"), "true")
        self.assertEqual(self.verdict_after("ios", "apple/scripts/ci/test_boot_ios_simulator.py"), "false")
        self.assertEqual(self.verdict_after("macos", "apple/scripts/ci/boot-ios-simulator.py"), "false")

    def test_ios_and_linux_run_on_the_function_names_both_apps_share(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for name in ["state_changing_functions", "outside_reach"]:
            shared = f"core/crates/core/tests/fixtures/{name}.json"
            for suite in ["ios", "linux"]:
                with self.subTest(name=name, suite=suite):
                    self.assertEqual(self.verdict_after(suite, shared), "true")
            self.assertEqual(self.verdict_after("macos", shared), "false")
        self.assertEqual(self.verdict_after("ios", "core/crates/core/tests/fixtures/other.json"), "false")

    def test_both_apple_suites_and_linux_run_on_the_script_corpus_the_core_shares(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        corpus = "core/crates/core/tests/fixtures/sql_script_corpus.json"
        for suite in ["macos", "ios", "linux", "core"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, corpus), "true")
        self.assertEqual(self.verdict_after("plugins", corpus), "false")

    def test_the_mac_app_runs_on_the_client_catalog_it_bundles(self):
        catalog = "core/crates/mcp/clients.json"
        for suite in ["macos", "release", "shipped", "linux", "core"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, catalog), "true")
        self.assertEqual(self.verdict_after("plugins", catalog), "false")

    def test_the_apple_apps_run_on_the_core_they_link(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for path in [
            "core/crates/ffi/src/lib.rs",
            "core/crates/ffi/uniffi.toml",
            "core/crates/account/src/lib.rs",
            "core/crates/storage/Cargo.toml",
            "core/crates/bindgen/src/main.rs",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "apple/scripts/build-core.sh",
            "apple/scripts/lib/system-sqlite.sh",
        ]:
            for suite in ["macos", "ios", "release", "shipped"]:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "true")

    def test_the_ui_plan_skips_a_change_to_the_core_alone(self):
        for path in [
            "core/crates/ffi/src/lib.rs",
            "core/crates/core/tests/fixtures/sql_script_corpus.json",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("macos", path), "true")
                self.assertEqual(self.verdict_after("macos-ui", path), "false")

    def test_the_ui_plan_runs_on_the_app_and_its_build(self):
        for path in [
            "apple/TablePro/App.swift",
            "apple/TableProUITests/LaunchTests.swift",
            "apple/Plugins/MySQLDriverPlugin/MySQL.swift",
            "apple/scripts/build-core.sh",
            ".github/workflows/macos-tests.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("macos-ui", path), "true")

    def test_the_ui_plan_runs_when_a_core_change_also_touches_the_app(self):
        self.git("checkout", "-q", "-B", "case", self.seed)
        self.commit(["core/crates/ffi/src/lib.rs", "apple/TablePro/App.swift"])
        self.assertEqual(self.detect("macos-ui", self.seed), (0, "true"))

    def test_the_apple_apps_skip_the_core_they_do_not_link(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for path in [
            "core/crates/drivers/sqlite/src/driver.rs",
            "core/crates/drivers/postgres/Cargo.toml",
            "core/crates/account/tests/account.rs",
            "core/crates/core/tests/fixtures/state_changing_functions.json",
            "core/crates/core/tests/fixtures/outside_reach.json",
            "core/AGENTS.md",
            "core/docs/decisions/0010-macos-on-the-core.md",
            "rustfmt.toml",
            "clippy.toml",
            "deny.toml",
            ".config/nextest.toml",
        ]:
            # The iOS tests read the function names (test_ios_and_linux_run_on_the_function_names_both_apps_share).
            suites = ["macos", "release", "shipped"]
            if not path.endswith(("state_changing_functions.json", "outside_reach.json")):
                suites.append("ios")
            for suite in suites:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "false")

    def test_every_app_runs_on_the_sync_crates_the_core_builds(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for path in [
            "core/crates/sync/src/api/transport.rs",
            "core/crates/sync/Cargo.toml",
            "core/crates/keys/src/lib.rs",
            "core/crates/records/src/lib.rs",
            "core/crates/cloud-api/src/lib.rs",
        ]:
            for suite in ["macos", "ios", "release", "shipped", "linux", "core", "windows", "android"]:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "true")

    def test_the_apple_apps_skip_the_sync_fakes_and_the_key_vectors(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for path in [
            "core/crates/sync/testing/src/lib.rs",
            "core/crates/sync/testing/Cargo.toml",
            "core/crates/keys/vectors/encoding.json",
            "core/crates/keys/fuzz/fuzz_targets/bodies.rs",
            "core/crates/live-text/fuzz/fuzz_targets/session.rs",
            "core/crates/keys/scripts/update-vectors.sh",
            "core/crates/records/fixtures/merge.json",
        ]:
            for suite in ["macos", "ios", "release", "shipped"]:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "false")
            for suite in ["linux", "core", "windows"]:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "true")

    def test_the_package_builds_skip_the_fuzz_projects(self):
        for path in [
            "core/crates/keys/fuzz/Cargo.toml",
            "core/crates/keys/fuzz/Cargo.lock",
            "core/crates/live-text/fuzz/Cargo.lock",
        ]:
            for suite in ["linux-deps", "packages"]:
                with self.subTest(path=path, suite=suite):
                    self.assertEqual(self.verdict_after(suite, path), "false")
        for suite in ["linux-deps", "packages"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, "core/crates/sync/Cargo.toml"), "true")

    def test_the_sync_swift_folders_run_their_apps(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        transport = "apple/Packages/TableProCore/Sources/TableProSyncTransport/CloudKitTransport.swift"
        for suite in ["macos", "ios", "release"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, transport), "true")
        self.assertEqual(self.verdict_after("macos", "apple/TablePro/Views/Sync/Keys/AccountKeysView.swift"), "true")
        self.assertEqual(self.verdict_after("ios", "apple/TableProMobile/TableProMobile/Sync/Keys/KeysView.swift"), "true")
        self.assertEqual(self.verdict_after("core", "apple/Packages/TableProFFI/Tests/SyncTransportTests.swift"), "true")

    def test_the_mac_app_runs_on_the_ai_model_catalog_it_bundles(self):
        catalog = "core/crates/ai/ai-models.json"
        for suite in ["macos", "release", "shipped", "linux", "core", "windows"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, catalog), "true")
        self.assertEqual(self.verdict_after("plugins", catalog), "false")

    def test_the_mac_tests_run_on_the_model_merge_cases_they_share(self):
        self.assertEqual(self.verdict_after("macos", "core/crates/ai/tests/model-merge-cases.json"), "true")

    def test_the_apple_apps_run_on_the_shortcut_presets_the_core_they_link_bundles(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        presets = "core/crates/core/keymaps.json"
        for suite in ["macos", "ios", "release", "shipped", "linux", "core", "windows"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, presets), "true")
        self.assertEqual(self.verdict_after("plugins", presets), "false")

    def test_both_apple_apps_run_on_the_sample_database_the_core_holds(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text(
            "sources:\n  - path: ../Packages/TableProCore\n  - path: ../../core/resources/Chinook.sqlite\n",
            encoding="utf-8",
        )
        self.seed = self.commit([])
        sample = "core/resources/Chinook.sqlite"
        for suite in ["macos", "ios", "release", "shipped", "linux", "windows"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, sample), "true")
        self.assertEqual(self.verdict_after("plugins", sample), "false")

    def test_the_mac_tests_run_on_the_import_cases_the_core_shares(self):
        fixtures = "core/crates/foreign-import/tests/fixtures/"
        for shared in ["source_list.json", "mysql_workbench/connections.xml", "mysql_workbench/shell.sql"]:
            for suite in ["macos", "linux", "core", "windows"]:
                with self.subTest(suite=suite, shared=shared):
                    self.assertEqual(self.verdict_after(suite, fixtures + shared), "true")
            self.assertEqual(self.verdict_after("release", fixtures + shared), "false")
        self.assertEqual(self.verdict_after("macos", "core/crates/foreign-import/tests/fixtures/other.json"), "false")

    def test_the_apple_builds_that_link_the_mac_core_run_on_the_terminal_library_s_build(self):
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        self.seed = self.commit([])
        for suite in ["macos", "plugins", "release", "shipped"]:
            for path in ["scripts/ghostty-vt/build-prefix.sh", "scripts/ghostty-vt/fetch.sh"]:
                with self.subTest(suite=suite, path=path):
                    self.assertEqual(self.verdict_after(suite, path), "true")
        for suite in ["macos", "plugins", "release"]:
            with self.subTest(suite=suite):
                self.assertEqual(self.verdict_after(suite, ".github/actions/setup-ghostty-vt/action.yml"), "true")
        self.assertEqual(self.verdict_after("shipped", ".github/actions/setup-ghostty-vt/action.yml"), "false")
        for path in ["scripts/ghostty-vt/build-prefix.sh", ".github/actions/setup-ghostty-vt/action.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("ios", path), "false")
                self.assertEqual(self.verdict_after("linux", path), "true")

    def test_macos_runs_on_the_build_setup_action(self):
        self.assertEqual(self.verdict_after("macos", ".github/actions/prepare-build/action.yml"), "true")

    def test_macos_runs_on_the_pluginkit_abi_checker(self):
        self.assertEqual(self.verdict_after("macos", "apple/scripts/check-pluginkit-abi.sh"), "true")

    def test_macos_runs_on_the_notes_script_its_build_phase_reads(self):
        self.assertEqual(self.verdict_after("macos", "apple/scripts/release/notes.py"), "true")
        self.assertEqual(self.verdict_after("macos", "apple/scripts/release/feed.py"), "false")

    def test_plugins_runs_on_what_the_plugin_build_reads(self):
        for path in [
            "apple/Plugins/KafkaDriverPlugin/KafkaPlugin.swift",
            "apple/Plugins/TableProPluginKit/PluginKit.swift",
            "apple/Packages/TableProCore/Sources/Core.swift",
            "apple/Native/HanaBridge/go.mod",
            "apple/Native/DamengBridge/src/lib.rs",
            "apple/Libs/checksums.sha256",
            "apple/Configs/Base.xcconfig",
            "apple/project.yml",
            "apple/TablePro.xcodeproj/project.xcworkspace/xcshareddata/swiftpm/Package.resolved",
            "apple/scripts/generate-project.sh",
            "apple/scripts/download-libs.sh",
            "apple/scripts/create-openssl-dylibs.sh",
            "apple/scripts/build-dameng.sh",
            "apple/scripts/build-hana.sh",
            "apple/scripts/lib/deployment-target.sh",
            "apple/scripts/ci/verify-plugin-loads.sh",
            "apple/scripts/check-pluginkit-abi.sh",
            ".github/actions/setup-xcode/action.yml",
            ".github/actions/setup-xcodegen/action.yml",
            ".github/actions/prepare-build/action.yml",
            ".github/workflows/macos-tests.yml",
            "apple/TablePro/Core/Plugins/PluginMetadataRegistry+Neo4jDefaults.swift",
            "apple/TableProTests/Core/Plugins/PluginMetadataCuratedParityTests.swift",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("plugins", path), "true")

    def test_plugins_skips_the_app_its_tests_and_other_workflows(self):
        for path in [
            "apple/TablePro/App.swift",
            "apple/TableProTests/AppTests.swift",
            "apple/TableProUITests/AppUITests.swift",
            "apple/TestPlans/Unit.xctestplan",
            "apple/Packages/TableProMacCore/Sources/MacCore.swift",
            "apple/Packages/TableProEditor/Sources/Editor.swift",
            "apple/TableProMobile/App.swift",
            "apple/scripts/ci/summarize-xcresult.sh",
            "apple/scripts/release/build.sh",
            ".github/workflows/ios-tests.yml",
            ".github/workflows/nightly.yml",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("plugins", path), "false")

    def test_shipped_is_the_release_build_without_its_ci(self):
        for path in [
            "apple/TablePro/App.swift",
            "apple/TableProDockTile/TableProDockTile.swift",
            "apple/Plugins/KafkaDriverPlugin/KafkaPlugin.swift",
            "apple/Packages/TableProCore/Sources/Core.swift",
            "apple/project.yml",
            ".github/plugin-registry.json",
            "apple/scripts/release/build.sh",
            "apple/scripts/release/version.py",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("shipped", path), "true")
        for path in [
            ".github/workflows/nightly.yml",
            ".github/workflows/release.yml",
            ".github/actions/setup-xcode/action.yml",
            ".github/actions/prepare-build/action.yml",
            "apple/Plugins/MySQLDriverTests/MySQLTests.swift",
            "apple/Packages/TableProCore/Tests/CoreTests.swift",
            "apple/TableProTests/AppTests.swift",
        ]:
            with self.subTest(path=path):
                self.assertEqual(self.verdict_after("shipped", path), "false")

    def test_a_release_pull_request_runs_no_suite(self):
        # The ios suite reads its shared paths out of the iOS project spec.
        spec = self.repo / "apple/TableProMobile/project.yml"
        spec.parent.mkdir(parents=True)
        spec.write_text("sources:\n  - path: ../Packages/TableProCore\n", encoding="utf-8")
        base = self.commit(["apple/changelog.d/3500.fixed.md"])
        self.git("rm", "-q", "apple/changelog.d/3500.fixed.md")
        self.commit(["apple/CHANGELOG.md"])
        for suite in [
            "macos", "macos-ui", "plugins", "ios", "hana", "release", "shipped", "swiftlint", "linux",
            "linux-docs", "linux-deps", "packages", "core", "windows", "android",
        ]:
            with self.subTest(suite=suite):
                self.assertEqual(self.detect(suite, base), (0, "false"))

    def test_head_ends_the_diff(self):
        change = self.commit(["apple/TablePro/App.swift"])
        self.git("checkout", "-q", "--detach", self.seed)
        self.assertEqual(self.detect("macos", self.seed), (0, "false"))
        self.assertEqual(self.detect("macos", self.seed, head=change), (0, "true"))

    def test_changelog_files_run_no_suite(self):
        for suite in ["macos", "plugins", "hana", "release", "shipped"]:
            for path in ["apple/CHANGELOG.md", "apple/changelog.d/3500.added.md", "apple/towncrier.toml", "appcast.xml"]:
                with self.subTest(suite=suite, path=path):
                    self.assertEqual(self.verdict_after(suite, path), "false")

    def test_a_change_beside_the_changelog_still_runs(self):
        self.git("checkout", "-q", "-B", "case", self.seed)
        self.commit(["apple/CHANGELOG.md", "apple/TablePro/App.swift"])
        self.assertEqual(self.detect("macos", self.seed), (0, "true"))

    def test_new_branch_at_main_skips(self):
        self.git("update-ref", "refs/remotes/origin/main", self.seed)
        self.assertEqual(self.detect("release", ZERO), (0, "false"))
        self.assertEqual(self.detect("macos", ZERO), (0, "false"))

    def test_new_branch_compares_with_where_it_left_main(self):
        self.git("update-ref", "refs/remotes/origin/main", self.seed)
        self.commit(["apple/TablePro/App.swift"])
        self.assertEqual(self.detect("release", ZERO), (0, "true"))

    def test_new_branch_ignores_commits_main_gained_since(self):
        self.git("checkout", "-q", "-b", "upstream")
        self.git("update-ref", "refs/remotes/origin/main", self.commit(["apple/TablePro/App.swift"]))
        self.git("checkout", "-q", "-B", "release/0.82", self.seed)
        self.commit(["apple/CHANGELOG.md"])
        self.assertEqual(self.detect("release", ZERO), (0, "false"))

    def test_new_branch_without_main_runs(self):
        self.assertEqual(self.detect("release", ZERO), (0, "true"))


if __name__ == "__main__":
    unittest.main()
