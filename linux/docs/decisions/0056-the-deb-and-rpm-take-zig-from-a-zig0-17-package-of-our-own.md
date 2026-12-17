# 0056: The .deb and .rpm take Zig from a zig0.17 package of our own

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Core ADR 0132 builds libghostty-vt from source with Zig 0.17.x, and gives the PPA and COPR a helper `zig0.17` package before the .deb and .rpm link the terminal; until then they build with `-Dterminal=false`. Launchpad and COPR build offline, from the archive and the declared build dependencies.

Zig 0.17.1 builds only against LLVM 22. Checked 2026-12-14: Ubuntu 26.04 and 26.10 carry LLVM 22, and Zig up to 0.16 as `zig0.16`, installed as `/usr/bin/zig0.16`. Fedora 44 carries LLVM 22, Fedora 45 LLVM 23 with an `llvm22` compat package, both Zig 0.16. Fedora rawhide packages Zig 0.17.1.

## Decision

- **One package, `zig0.17`**, from `build-aux/zig`. It builds Zig's release source tarball with CMake against the archive's LLVM 22, shared, for the baseline CPU. The tarball is checked against `zig.lock` for the .deb and against Zig's minisign signature for the .rpm. It installs `/usr/lib/zig0.17/bin/zig`, its library under `/usr/lib/zig0.17/lib`, and `/usr/bin/zig0.17`, beside any system Zig, with the name and layout of Ubuntu's `zigX.Y` packages.
- **Bootstrapped from `zig1.wasm`**, upstream's WebAssembly build of its own compiler, as Ubuntu's Zig packages and Fedora's bootstrap build are: no archive has a Zig 0.17 to build it with. The spec is Fedora rawhide's `zig.spec` in its bootstrap mode.
- **A switch per channel, off by default.** The .deb build-depends on `zig0.17` under the `pkg.tablepro.terminal` build profile, and `debian/rules` builds the terminal with it. The spec's `%bcond terminal` does the same, with `zig0.17` as a BuildRequires. Both point `ZIG` at `/usr/bin/zig0.17` and `GHOSTTY_VT_SOURCES` at `vendor/ghostty-vt`.
- **libghostty-vt's tarballs ship in the vendor tarball**, under `vendor/ghostty-vt`: `make-sources.sh` fetches them and checks them against `ghostty-vt.lock`. `debian/copyright` gains their paragraph, and the spec their `bundled()` Provides under the bcond.
- **CI builds and tests, and never publishes.** `linux-zig-packages.yml` builds the .deb offline with lintian and the .rpm in Mock with rpmlint, for every series and release of `release-matrix.json`. It installs each in a fresh container, where it must build and run C, Zig and a `zig build` project, then builds TablePro's .deb and .rpm with the terminal against them through `linux-packages.yml`. `smoke-test.sh --terminal` then requires the terminal in the binary, and without the flag its absence.
- **The maintainer publishes and turns it on** ([releasing.md](../releasing.md#the-zig-packages)). Launchpad sets no build profile, so the PPA's switch is the control line and the rules test turned around, to `<!pkg.tablepro.noterminal>`; COPR's is the bcond's default.

## Rationale

- Named and laid out as the archive's own Zig packages, an archive `zig0.17` can replace ours later with no change to the TablePro packages.
- A build from the source tarball keeps [0018](0018-ppa-copr-and-flathub-later.md) and [0025](0025-bundled-duckdb.md): a binary comes from source. `zig1.wasm` is the one exception, as in the distributions' Zig packages, and its source is `src/`.
- A build profile is Debian's way to declare an optional build dependency, and a bcond is RPM's. Off by default, the PPA and COPR keep building until they carry `zig0.17`, since a build dependency neither can install fails the build.
- In the vendor tarball, the tarballs keep the build offline without another upload component, and one vendor tarball serves the .deb, the .rpm and the Flatpak.

## Consequences

- The vendor tarball grows by about 10.5 MB, while the terminal stays off.
- The `zig0.17` copyright file describes Zig's tree by folder; a file whose header names another holder or license is under that header.
- A Zig release that libghostty-vt needs changes `zig.lock`, `ghostty-vt.lock`, the spec and the package name together; `test_zig_packages.py` fails while they disagree.
- The TablePro packages' tests run the terminal's crates once the switch is on, PTY sessions among them, inside Launchpad's and COPR's builders.

## Alternatives considered

- **Zig's prebuilt binaries**: core 0132 turned them down, prebuilt and about 110 MB per release.
- **The terminal when `zig0.17` happens to be installed**: the package would change with the builder's state, against Debian's rule that a build declares what it needs.
- **`zig0.17 | <anything>` in Build-Depends**: whether Launchpad resolves the alternative would decide the terminal per build and per architecture.
- **Fedora rawhide's `zig` package rebuilt as is**: it replaces Fedora's own Zig 0.16 and needs a Zig 0.17 to build.
