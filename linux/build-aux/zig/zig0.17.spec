# Fedora rawhide's zig.spec in its bootstrap mode, since Fedora 44 and 45 have no Zig 0.17 to build it with,
# installed beside the system Zig with the name and layout of Ubuntu's zigX.Y packages.
%global zig_prefix %{_prefix}/lib/zig0.17
# Zig 0.17 builds only against LLVM 22, which Fedora 45 keeps as a compat package beside its LLVM 23.
%if 0%{?fedora} >= 45
%global llvm_compat 22
%endif
# zig1 and zig2 are compiled from C that zig1.wasm generates, and only build the real compiler: LTO and debug info
# on that C cost time and gigabytes for nothing, and with -g gcc ran a 16 GB builder out of memory on zig2.c.
%global _lto_cflags %{nil}
%undefine _annotated_build
# The key https://ziglang.org/download/ publishes.
%global public_key RWSGOq2NVecA2UPNdBUZykf1CCb147pkmdtYxgb3Ti+JO/wCYvhbAb/U

Name:           zig0.17
Version:        0.17.1
Release:        1%{?dist}
Summary:        Zig 0.17 compiler and build system
# Fedora's zig.spec for 0.17.1, Zig's own code and the C libraries, headers and LLVM runtimes it carries, plus the
# Darwin headers' APSL-2.0, whose text Zig's tree does not hold.
License:        MIT AND Apache-2.0 WITH LLVM-exception AND NCSA AND LGPL-2.1-or-later AND LGPL-2.1-or-later WITH GCC-exception-2.0 AND GPL-2.0-or-later AND GPL-2.0-or-later WITH GCC-exception-2.0 AND BSD-3-Clause AND BSD-2-Clause AND CC0-1.0 AND Inner-Net-2.0 AND ISC AND LicenseRef-Fedora-Public-Domain AND GFDL-1.1-or-later AND ZPL-2.1 AND APSL-2.0
URL:            https://ziglang.org
Source0:        https://ziglang.org/download/%{version}/zig-%{version}.tar.xz
Source1:        https://ziglang.org/download/%{version}/zig-%{version}.tar.xz.minisig
Source2:        APSL-2.0.txt

ExclusiveArch:  x86_64 aarch64

BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  cmake >= 3.15
BuildRequires:  llvm%{?llvm_compat}-devel
BuildRequires:  clang%{?llvm_compat}-devel
BuildRequires:  lld%{?llvm_compat}-devel
BuildRequires:  zlib-devel
BuildRequires:  libxml2-devel
BuildRequires:  minisign
BuildRequires:  help2man
BuildRequires:  chrpath

%description
Zig is a general-purpose programming language with its own build system, and a
C and C++ compiler.

This package installs Zig 0.17 as zig0.17, beside any other Zig. The TablePro
packages build their terminal's library with it.

%prep
minisign -V -m %{SOURCE0} -x %{SOURCE1} -P %{public_key} -Q | grep -F "file:zig-%{version}.tar.xz"
%autosetup -n zig-%{version}
cp -p %{SOURCE2} .

%build
# Zig's generated C does not behave well under ccache.
export CCACHE_DISABLE=1
# %%cmake keeps CFLAGS that are already set; the C++ the compiler links keeps its debug info.
CFLAGS="$(printf '%s\n' '%{build_cflags}' | sed -e 's/ -g / /' -e 's/ -grecord-gcc-switches / /')"
export CFLAGS
export ZIG_GLOBAL_CACHE_DIR="$PWD/zig-global-cache"
%cmake \
    -DCMAKE_BUILD_TYPE:STRING=RelWithDebInfo \
    -DCMAKE_C_FLAGS_RELWITHDEBINFO:STRING="-DNDEBUG -Wno-unused" \
    -DCMAKE_CXX_FLAGS_RELWITHDEBINFO:STRING="-DNDEBUG -Wno-unused" \
    -DCMAKE_INSTALL_PREFIX:PATH=%{zig_prefix} \
    -DZIG_EXTRA_BUILD_ARGS:STRING="--verbose;--build-id=sha1" \
    -DZIG_SHARED_LLVM:BOOL=true \
    -DZIG_PIE:BOOL=true \
    -DZIG_TARGET_MCPU:STRING=baseline \
    -DZIG_TARGET_TRIPLE:STRING=native \
    -DZIG_VERSION:STRING=%{version}
%cmake_build --target stage3

%install
export ZIG_GLOBAL_CACHE_DIR="$PWD/zig-global-cache"
%cmake_install
rm -rf %{buildroot}%{zig_prefix}/doc
# The build writes LLVM's folder into the binary's RPATH; the loader finds the same libraries without it.
chrpath -d %{buildroot}%{zig_prefix}/bin/zig
install -d %{buildroot}%{_bindir}
ln -s ../lib/zig0.17/bin/zig %{buildroot}%{_bindir}/zig0.17
# Through a link named zig0.17, so the page carries the name of the command it describes.
install -d help2man
ln -s %{buildroot}%{zig_prefix}/bin/zig help2man/zig0.17
help2man --section=1 --no-info --version-option=version \
    --name="Zig 0.17 compiler and build tool" --output=zig0.17.1 help2man/zig0.17
install -D -p -m 0644 zig0.17.1 %{buildroot}%{_mandir}/man1/zig0.17.1

%check
export ZIG_GLOBAL_CACHE_DIR="$PWD/zig-global-cache"
test "$(%{buildroot}%{zig_prefix}/bin/zig version)" = %{version}
%{buildroot}%{zig_prefix}/bin/zig test test/behavior.zig -Itest

%files
%license LICENSE APSL-2.0.txt
%doc README.md
%{_bindir}/zig0.17
%{zig_prefix}/
%{_mandir}/man1/zig0.17.1*

%changelog
* Mon Dec 14 2026 TablePro Authors <hello@tablepro.app> - 0.17.1-1
- Zig 0.17.1, for the TablePro packages' terminal
