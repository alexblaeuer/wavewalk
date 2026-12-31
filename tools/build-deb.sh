#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds target/deb/wavewalk_VERSION_ARCHITECTURE.deb. Needs dpkg-dev, no root.
# Build on the oldest system that should run it: Ubuntu 24.04.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."

id=$(sed -n 's/^const APP_ID: &str = "\(.*\)";$/\1/p' crates/wavewalk/src/main.rs)
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
architecture=$(dpkg --print-architecture)
maintainer='Alex Bläuer <alex.blaeuer@bluewin.ch>'
homepage=https://github.com/alexblaeuer/wavewalk
# The same source gives the same package.
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
export SOURCE_DATE_EPOCH

cargo build --release --locked -p wavewalk

out=target/deb
root=$out/root
rm -rf "$out"
doc=$root/usr/share/doc/wavewalk
icons=$root/usr/share/icons/hicolor
install -D -s -m 755 target/release/wavewalk "$root/usr/bin/wavewalk"
install -D -m 644 "data/$id.desktop" -t "$root/usr/share/applications"
install -D -m 644 "data/$id.metainfo.xml" -t "$root/usr/share/metainfo"
install -D -m 644 "data/icons/$id.svg" -t "$icons/scalable/apps"
install -D -m 644 "data/icons/$id-symbolic.svg" -t "$icons/symbolic/apps"
install -D -m 644 data/wavewalk.1 -t "$root/usr/share/man/man1"
install -D -m 644 README.md -t "$doc"

tools/third-party.py > "$doc/third-party.txt"
rust_notice="$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html"
if [[ -f $rust_notice ]]; then
    install -m 644 "$rust_notice" "$doc/rust-library-copyright.html"
else
    echo "Warning: no license notice of the Rust library found. Do not publish this package." >&2
fi
cat > "$doc/changelog" <<END
wavewalk ($version) noble; urgency=medium

  * See $homepage

 -- $maintainer  $(date -R -u -d "@$SOURCE_DATE_EPOCH")
END
gzip -9 -n "$doc/third-party.txt" "$doc/changelog" "$root/usr/share/man/man1/wavewalk.1"
[[ ! -f $doc/rust-library-copyright.html ]] || gzip -9 -n "$doc/rust-library-copyright.html"
cat > "$doc/copyright" <<END
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Wavewalk
Upstream-Contact: $homepage/issues
Source: $homepage
Comment:
 The program contains Rust libraries under the MIT, Apache-2.0 and similar
 licenses, and the Rust standard library. Their notices are in
 third-party.txt.gz and rust-library-copyright.html.gz beside this file.

Files: *
Copyright: 2026 Alex Bläuer
License: GPL-3.0-or-later
 This program is free software: you can redistribute it and/or modify it under
 the terms of the GNU General Public License as published by the Free Software
 Foundation, either version 3 of the License, or (at your option) any later
 version.
 .
 This program is distributed in the hope that it will be useful, but WITHOUT
 ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
 FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
 .
 On Debian systems, the full text is in /usr/share/common-licenses/GPL-3.

Files: crates/wavewalk-core/data/vendors.tsv
Copyright: IEEE
License: public-domain
 From the public list of the IEEE Registration Authority, as part of the
 program. "IEEE does not assert any copyright in the OUI Public Listing or
 attempt to restrict distribution of the listing in any way." (quoted from the
 Debian package ieee-data)

Files: usr/share/metainfo/*
Copyright: 2026 Alex Bläuer
License: CC0-1.0
 On Debian systems, the full text is in /usr/share/common-licenses/CC0-1.0.
END

# dpkg-shlibdeps insists on this file.
mkdir -p "$out/debian" "$root/DEBIAN"
printf 'Source: wavewalk\n\nPackage: wavewalk\nArchitecture: any\n' > "$out/debian/control"
libraries=$(cd "$out" && dpkg-shlibdeps -O root/usr/bin/wavewalk | sed -n 's/^shlibs:Depends=//p')
[[ -n $libraries ]]
cat > "$root/DEBIAN/control" <<END
Package: wavewalk
Version: $version
Architecture: $architecture
Maintainer: $maintainer
Installed-Size: $(du -k -s --apparent-size "$root/usr" | cut -f 1)
Depends: $libraries, librsvg2-common
Recommends: network-manager
Section: net
Priority: optional
Homepage: $homepage
Description: Wi-Fi scanner for GNOME
 Wavewalk lists the Wi-Fi networks in range and shows signal, channels,
 security and every information element that they send. It gives hints about
 weak security and busy channels, checks your own network, and opens capture
 files.
 .
 It runs without administrator rights and asks NetworkManager to scan.
END
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
dpkg-deb --root-owner-group --build "$root" "$out" >/dev/null
ls -l "$out"/*.deb
