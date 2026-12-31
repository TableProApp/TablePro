# Line tables, as the .deb keeps, are enough to symbolize a backtrace.
# Full debuginfo adds to what each rustc of the app and the final link
# need, and an 8 GB builder ran out of memory with it.
%global rustflags_debuginfo 1
# Native objects and their archive coexist; full DuckDB DWARF can fill the builder before linking.
%global _pkg_extra_cflags -g1
%global _pkg_extra_cxxflags -g1
# Fedora's one codegen unit puts the whole app crate through LLVM as one
# module, and its unit test build passed 7 GB that way. Cargo's release
# default of 16 splits the work, and thin LTO still optimizes across it.
%global rustflags_codegen_units 16
# Fedora compiles C and C++ into fat LTO objects, which double what
# DuckDB's C++ build writes and the memory each of its translation units
# takes; rustc links without -flto, so their GIMPLE half goes unused.
%global _lto_cflags %{nil}
# The tarball holds the repository's layout: the Meson project is linux/,
# and the Cargo workspace is at the top.
%global _vpath_srcdir linux

%bcond check 1
# The terminal links libghostty-vt, which builds only with Zig 0.17: Zig
# comes from the zig0.17 package in the COPR project @tablepro/zig and
# libghostty-vt's tarballs from vendor/ghostty-vt (core ADR 0132, Linux ADR
# 0056).
%bcond terminal 1
%if %{with terminal}
%global terminal_env export ZIG=%{_bindir}/zig0.17 GHOSTTY_VT_SOURCES="$PWD/vendor/ghostty-vt"
%endif

Name:           tablepro
Version:        0.2.0
Release:        1%{?dist}
Summary:        Work with your databases
# build-aux/update-third-party-licenses.sh writes this tag from the
# license expression of each crate the binaries link, every choice kept.
License:        %{shrink:
    AGPL-3.0-or-later AND
    CC0-1.0 AND
    (0BSD OR Apache-2.0 OR MIT) AND
    Apache-2.0 AND
    (Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT) AND
    (Apache-2.0 OR BSD-2-Clause OR MIT) AND
    (Apache-2.0 OR BSD-3-Clause) AND
    (Apache-2.0 OR BSL-1.0) AND
    (Apache-2.0 OR BSL-1.0 OR MIT) AND
    (Apache-2.0 OR GPL-2.0-or-later) AND
    (Apache-2.0 OR ISC) AND
    (Apache-2.0 OR ISC OR MIT) AND
    (Apache-2.0 OR ISC OR MIT-0) AND
    (Apache-2.0 OR MIT) AND
    (Apache-2.0 OR MIT OR Zlib) AND
    (Apache-2.0 OR UPL-1.0) AND
    blessing AND
    BSD-2-Clause AND
    (BSD-2-Clause OR BSL-1.0) AND
    BSD-3-Clause AND
    BSL-1.0 AND
    CDLA-Permissive-2.0 AND
    ISC AND
    (LGPL-2.1-or-later OR MPL-2.0) AND
    MIT AND
    (MIT OR Unlicense) AND
    MPL-2.0 AND
    Unicode-3.0 AND
    Unicode-DFS-2015 AND
    Zlib
}
URL:            https://tablepro.app
# A beta packages as 0.2.0~beta.1 and is tagged linux-v0.2.0-beta.1.
Source0:        https://github.com/TableProApp/TablePro/releases/download/linux-v%{version_no_tilde}/%{name}-%{version_no_tilde}.tar.xz
Source1:        https://github.com/TableProApp/TablePro/releases/download/linux-v%{version_no_tilde}/%{name}-%{version_no_tilde}-vendor.tar.xz

BuildRequires:  cargo >= 1.97
BuildRequires:  rust >= 1.97
BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  meson >= 1.7
BuildRequires:  gcc
# DuckDB is C++, compiled from the duckdb crate's own sources.
BuildRequires:  gcc-c++
BuildRequires:  clang-devel
BuildRequires:  gettext
BuildRequires:  desktop-file-utils
BuildRequires:  /usr/bin/appstreamcli
BuildRequires:  /usr/bin/glib-compile-schemas
BuildRequires:  /usr/bin/xmllint
BuildRequires:  pkgconfig(glib-2.0) >= 2.88
BuildRequires:  pkgconfig(gio-2.0) >= 2.88
BuildRequires:  pkgconfig(gtk4) >= 4.22
BuildRequires:  pkgconfig(libadwaita-1) >= 1.9
BuildRequires:  pkgconfig(gtksourceview-5) >= 5.18
BuildRequires:  pkgconfig(mit-krb5-gssapi)
# glycin, which decodes a value's picture in a sandbox.
BuildRequires:  pkgconfig(libseccomp)
BuildRequires:  pkgconfig(lcms2)
%if %{with terminal}
BuildRequires:  zig0.17
%endif
%if %{with check}
# The gtk suite opens windows on a display and owns D-Bus names, and the
# catalogue test needs a real locale.
BuildRequires:  /usr/bin/xvfb-run
BuildRequires:  /usr/bin/xauth
BuildRequires:  /usr/bin/dbus-run-session
BuildRequires:  adwaita-icon-theme
BuildRequires:  glibc-langpack-en
BuildRequires:  openssh-clients >= 8.7
BuildRequires:  glycin-loaders
%endif

Requires:       hicolor-icon-theme
# GTK's renderer loads libGLESv2 at runtime through libepoxy, which aborts
# without it, and neither gtk4 nor libepoxy declares it: GNOME Shell pulls
# it in, but a minimal install, a toolbox or another desktop may not.
%if %{__isa_bits} == 64
Requires:       libGLESv2.so.2()(64bit)
%else
Requires:       libGLESv2.so.2
%endif
# SSH tunnels run through the system OpenSSH client, and every master
# passes ForkAfterAuthentication, which OpenSSH 8.7 added.
Requires:       openssh-clients >= 8.7
# Saved passwords live in the Secret Service. Without a provider every
# connect asks for the password and Remember is hidden.
Recommends:     (gnome-keyring or kf6-kwallet or keepassxc)
# Without them Row Details shows an image's bytes but not its picture.
Recommends:     glycin-loaders
# kinit, for SQL Server sign-in with Kerberos.
Suggests:       krb5-workstation

# Fedora asks for a bundled() Provides for each library built from a copy
# the package carries: DuckDB and AWS-LC have no Fedora package, and the
# duckdb and aws-lc-sys crates build only their own copies. SQLCipher
# is built on that AWS-LC, and Fedora's sqlcipher package is older than
# the version the app needs (core ADR 0150).
# build-aux/update-third-party-licenses.sh writes these from build-aux/about/bundled.
Provides:       bundled(aws-lc) = 5.7.0
Provides:       bundled(jitterentropy) = 3.6.3
Provides:       bundled(s2n-bignum)
Provides:       bundled(fiat-crypto)
Provides:       bundled(duckdb) = 2.0.1
Provides:       bundled(brotli) = 1.1.0
Provides:       bundled(moodycamel-concurrentqueue)
Provides:       bundled(fast_float)
Provides:       bundled(fastpfor)
Provides:       bundled(fmt) = 6.1.2
Provides:       bundled(fsst)
Provides:       bundled(cpp-httplib) = 0.53.1
Provides:       bundled(hyperloglog)
Provides:       bundled(jaro_winkler)
Provides:       bundled(lz4) = 1.9.4
Provides:       bundled(mbedtls) = 3.6.7
Provides:       bundled(miniz) = 10.0.3
Provides:       bundled(parquet-format)
Provides:       bundled(pcg-cpp)
Provides:       bundled(pdqsort)
Provides:       bundled(re2)
Provides:       bundled(ska_sort)
Provides:       bundled(skiplist)
Provides:       bundled(snappy)
Provides:       bundled(tdigest)
Provides:       bundled(thrift)
Provides:       bundled(utf8proc) = 2.9.0
Provides:       bundled(vergesort)
Provides:       bundled(yyjson) = 0.9.0
Provides:       bundled(zstd) = 1.5.6
Provides:       bundled(nanoarrow)
Provides:       bundled(sqlcipher) = 4.22.0
Provides:       bundled(sqlite) = 3.55.0
# build-aux/update-third-party-licenses.sh writes these from the workspace crates in build-aux/about/bundled.
%if %{with terminal}
Provides:       bundled(libghostty-vt) = 1.1.0
Provides:       bundled(highway) = 1.2.0
Provides:       bundled(simdutf)
Provides:       bundled(uucode) = 0.2.0
%endif

%description
TablePro connects to PostgreSQL, MySQL, SQLite, libSQL, DuckDB, SQL Server,
Oracle, ClickHouse, Cassandra, ScyllaDB, Redis, MongoDB, KingbaseES, StarRocks,
Cloudflare D1, Cloudflare R2 SQL, Trino, Snowflake, BigQuery, Bigtable,
Spanner, Firestore, etcd, Memcached, Apache Kafka, Qdrant, Weaviate, SurrealDB,
Neo4j, Elasticsearch, Typesense and InfluxDB. Browse tables, edit rows in
place, run SQL with syntax highlighting, and reach servers behind an SSH
bastion.

%prep
%autosetup -n %{name}-%{version_no_tilde} -a1
# Writes .cargo/config.toml with the vendored crates as the only source.
# Cargo reads it from the parent of the Meson build directory it runs in.
%cargo_prep -v vendor
# %%cargo_prep replaces only crates.io. The vendored crates that come from
# a git repository need the source replacement cargo vendor wrote for them.
sed -n '/^\[source\."git+/,/^$/p' vendor/cargo-config.toml >> .cargo/config.toml
# Some crates ship executable .rs files, whose leading #![...] attribute
# brp-mangle-shebangs then rejects as a shebang in the debugsource package.
find vendor -type f -name '*.rs' -perm /111 -exec chmod a-x {} +

%build
# Cargo starts a rustc per CPU, and one rustc of the app takes several
# GB, so the jobs are also capped at one per 4 GB. %%check builds the
# tests the same.
%constrain_build -m 4096
export CARGO_BUILD_JOBS=%{_smp_build_ncpus}
# Fedora's rustc runs out of 8 GB in the release profile's fat LTO link of
# this binary; thin LTO fits a builder.
export CARGO_PROFILE_RELEASE_LTO=thin
%{?terminal_env}
# A release's vendor tarball carries the PostHog key; without it the app
# sends no usage data.
%meson -Dprofile=default -Dkerberos=true -Dterminal=%{?with_terminal:true}%{!?with_terminal:false} -Dposthog_key="$(cat vendor/posthog-key 2>/dev/null)"
%meson_build
# cargo2rpm's own call behind %%cargo_license, on the two packages Meson
# builds for this architecture. The macro covers every workspace member on
# every target: the 28.5 macros take no -p, and cargo2rpm 0.4 drops the
# package it is given ("--package={package}" lacks its f prefix).
%{__cargo} tree --offline -p tablepro -p tablepro-ssh --edges=no-build,no-dev,no-proc-macro \
    --prefix=none --format '{l}: {p}' |
    sed -E '/ \(\*\)$/d; s/ \([^)]*\)$//; s# / #/#g; s#/# OR #g' |
    LC_ALL=C sort -u > LICENSE.dependencies
cut -d: -f1 LICENSE.dependencies | LC_ALL=C sort -u
%{cargo_vendor_manifest}

%install
%meson_install
%find_lang %{name}

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/app.tablepro.TablePro.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/app.tablepro.TablePro.metainfo.xml
%if %{with check}
# The tests build with the compiler flags of %%build. Since Meson 1.7,
# meson test builds only what the tests depend on, not the binary.
%set_build_flags
export CARGO_BUILD_JOBS=%{_smp_build_ncpus}
%{?terminal_env}
# %%meson_test expands to lines of its own; shrink joins them to this one.
# Fedora's xvfb-run screen is 640x480, which the app-scale-2 test halves
# below the smallest screen the app supports; this is Debian's default.
%{shrink:xvfb-run -a -s "-screen 0 1280x1024x24" dbus-run-session -- %meson_test}
%endif

%files -f %{name}.lang
%license linux/LICENSE linux/data/licenses/THIRD-PARTY-NOTICE.md linux/data/licenses/NOTICE
%license LICENSE.dependencies cargo-vendor.txt
%doc linux/CHANGELOG.md
%{_bindir}/tablepro
%{_libexecdir}/tablepro-askpass
%{_datadir}/bash-completion/completions/tablepro
%{_datadir}/fish/vendor_completions.d/tablepro.fish
%{_datadir}/zsh/site-functions/_tablepro
%{_datadir}/applications/app.tablepro.TablePro.desktop
%{_datadir}/dbus-1/services/app.tablepro.TablePro.service
%{_datadir}/glib-2.0/schemas/app.tablepro.TablePro.gschema.xml
%{_datadir}/icons/hicolor/scalable/apps/app.tablepro.TablePro.svg
%{_datadir}/icons/hicolor/symbolic/apps/app.tablepro.TablePro-symbolic.svg
%{_mandir}/man1/tablepro.1*
%{_metainfodir}/app.tablepro.TablePro.metainfo.xml

%changelog
* Mon Dec 21 2026 TablePro Authors <hello@tablepro.app> - 0.2.0-1
- Terminal tabs in the package, SSH shells and security fixes

* Tue Dec 15 2026 TablePro Authors <hello@tablepro.app> - 0.1.0-1
- First release

* Wed Nov 18 2026 TablePro Authors <hello@tablepro.app> - 0.1.0~beta.5-1
- Fifth beta

* Mon Nov 16 2026 TablePro Authors <hello@tablepro.app> - 0.1.0~beta.4-1
- Fourth beta

* Sat Nov 07 2026 TablePro Authors <hello@tablepro.app> - 0.1.0~beta.3-1
- Third beta

* Sat Nov 07 2026 TablePro Authors <hello@tablepro.app> - 0.1.0~beta.2-1
- Second beta

* Sat Nov 07 2026 TablePro Authors <hello@tablepro.app> - 0.1.0~beta.1-1
- First beta
