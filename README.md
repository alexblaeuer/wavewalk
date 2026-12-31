# Wavewalk

A Wi-Fi scanner for the GNOME desktop on Linux, written in Rust.

![Networks in range, and the signal of one of them over time](data/screenshots/signal.png)

The networks in the pictures are invented.

## What it does

- Lists the Wi-Fi networks in range: name, BSSID, vendor, signal, channel, width, security, Wi-Fi generation and more
- Shows signal over time, and the channels in 2.4, 5 and 6 GHz
- Groups by name, access point or vendor; filters, coloring rules and column layouts
- Points out weak security, busy or overlapping channels and outdated settings
- Suggests the quietest channel at this place, with reasons
- Checks your own network and says in plain words what to change
- Shows every information element, decoded and as raw bytes
- Opens capture files (PCAP and PCAPNG), and exports as CSV

## Installation

Wavewalk is made for Ubuntu 24.04. Other systems need GTK 4.14 and libadwaita 1.5 or newer, and are not tested.

Download the `.deb` package from the [latest release](https://github.com/alexblaeuer/wavewalk/releases/latest), and
install it in the folder where you saved it:

```bash
sudo apt install ./wavewalk_0.1.0_amd64.deb
```

To remove it: `sudo apt remove wavewalk`. Your settings stay in `~/.config/wavewalk/`; delete that folder to remove
them too.

From source, with Rust 1.92 or newer ([rustup](https://rustup.rs), or the package `rustc-1.97`):

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev dpkg-dev
cargo run --release -p wavewalk     # run it
tools/build-deb.sh                  # or build the package in target/deb/
```

To look around without a Wi-Fi adapter: `wavewalk --mock 40` shows invented networks.

## Permissions

Wavewalk runs as a normal user. Do not start it with `sudo`.

- It reads scan results from the kernel (nl80211), which every user may do.
- Starting a scan needs administrator rights, so it asks NetworkManager to do it. NetworkManager decides how often: on
  the test system about every 8 seconds while connected.
- Without NetworkManager, it shows what the kernel already knows and says why it cannot refresh.

It never disconnects the Wi-Fi and never changes its settings.

## Known limits

- **Noise, SNR and measured channel use** depend on the driver. Many, such as Intel's `iwlwifi` on the test system,
  report none of them. Wavewalk then says "Not reported".
- **6 GHz** depends on adapter, driver and country.
- **Signal values** of different adapters cannot be compared.
- **Theoretical rate** is the highest rate that an access point advertises, not a speed to expect.
- **Grouping by access point** is a guess, based on similar addresses and on what the networks advertise.
  One router can appear as two access points.
- **Vendor names** come from the first half of the BSSID. Many access points use made-up addresses, and then the vendor
  is unknown.
- **AP names** are not standardized. The decoders for the nine supported vendors were tested with invented data only.
- **Only networks are shown**, not the devices in them. That would need monitor mode.
- Tested on one computer: a ThinkPad with an Intel adapter. No network in 6 GHz was in range there.

## Privacy

Wavewalk collects nothing, sends nothing and makes no network connections. The vendor list is built in. Links in the
About window open in your browser, and only when you click them.

Exports and capture files contain names and addresses of networks around you, which can reveal where you were. Think
before you share them.

## Security

Found a security problem? Please report it privately, as described in [SECURITY.md](SECURITY.md).

## Keyboard

| Key | Action |
|---|---|
| Ctrl+Space | Start or pause scanning |
| Ctrl+F | Search |
| Ctrl+N | New filter |
| Ctrl+O | Open a capture file |
| Ctrl+E | Export the visible columns as CSV |
| F9 | Show or hide the sidebar |
| F10 | Main menu |
| Ctrl+? | All shortcuts |

The table can be sorted with the keyboard through **Columns** → **Sort by**.

## Development

`SPEC.md` says what to build, `PLAN.md` what is done and what was found out. Before each commit:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Never commit scan output or captures with real networks.

`tools/smoke.sh` starts the built app on a virtual display with invented networks. It needs `xvfb`, `x11-utils` and
`dbus`. GitHub Actions runs all of this, and `cargo audit`, on pull requests and on `main`.

**Release:** set the version in `Cargo.toml`, run `cargo build` to update `Cargo.lock`, add the version to
`data/io.github.alexblaeuer.Wavewalk.metainfo.xml`, and push a tag such as `v0.1.0`. GitHub Actions then runs the
checks, builds the package and drafts a release for you to publish. A tag with a hyphen, such as `v0.2.0-rc1`, becomes a
pre-release.

## Made with AI

The code, tests and documentation of Wavewalk were written by Claude, an AI model from Anthropic, in Claude Code. The
maintainer decided the scope and features, and tries the app out. Commits written this way have a
`Co-Authored-By: Claude` line, and [CLAUDE.md](CLAUDE.md) has the instructions the AI works with.

## License

Copyright © 2026 Alex Bläuer. GPL-3.0-or-later, see [LICENSE](LICENSE).

The program contains Rust libraries under the MIT, Apache-2.0 and similar licenses; the package lists them in
`/usr/share/doc/wavewalk/`. Vendor names come from the public list of the IEEE Registration Authority, which claims no
copyright in it and does not restrict its distribution.
