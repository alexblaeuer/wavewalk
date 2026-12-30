# Wavewalk: specification

**Wavewalk** is a desktop Wi-Fi scanner for Linux, written in Rust, inspired by WiFi Explorer Pro 3.
It is an original program: do not copy that product's name, icons, wording or artwork.

This file is the brief for Claude Code. Build only what is in "Release 1". Items under "Future releases" must not be
built yet, but the design should not block them.

## Decisions

| Topic | Decision | Set by |
|---|---|---|
| Name | Wavewalk. Command and package name: `wavewalk` | Owner |
| Language | Rust | Owner |
| Platform | Linux only. Reference system: Ubuntu 24.04 LTS on a ThinkPad with its built-in Wi-Fi adapter | Owner |
| Release 1 features | See below | Owner |
| Interface | Native GNOME app: GTK 4 and libadwaita | Owner |
| License | GPL-3.0-or-later | Owner |
| Interface language | English | Default, open to change |
| Hardware, release 1 | Built-in adapter, or any external one with a kernel (nl80211) driver. Monitor mode not needed | Follows from the features |
| Hardware, later | Networked sensors and survey devices, see "Hardware support" | Owner asked; staged |

## Release 1

### Core

**R1. Live scan**
- List Wi-Fi interfaces and let the user pick one. Start, pause, and set the scan interval.
- Merge results by BSSID across scans. Mark a network as stale when it is no longer seen, and drop it after a set time.
- A failed or refused scan shows a clear message. It never empties the table.

**R2. Network table**
- Default columns: name (SSID), BSSID, vendor, signal (dBm), channel, width, band, security, Wi-Fi generation,
  maximum data rate, last seen.
- Maximum data rate is the highest rate the access point advertises (width, streams, modulation). Label it as
  theoretical, not as expected speed.
- Sort by any column. Free-text search over name, BSSID, vendor and AP name (R8).
- Hidden networks are shown as hidden, not as an empty name.
- Selecting a row drives the graphs and the details panel.

**R3. Graphs**
- Signal over time for the selected networks.
- Channel graph per band (2.4, 5 and 6 GHz) showing each network's occupied width and signal.
- One color per network, the same in every view.

### Organizing

**R4. Grouping** by name, access point or vendor.
- Groups collapse, and show network count, strongest signal, and bands and channels used.
- Grouping by access point is a guess based on related BSSIDs and advertised data. Label it as such in the interface.

**R5. Filters and coloring**
- Build filters from field, operator and value, combined with AND/OR. Save them by name.
- Quick filters in a sidebar: band, security, generation, vendor.
- Coloring rules reuse the filter engine. Rules are ordered, and the first match wins.
- Example rule: channel utilization above 30 %.

**R6. Column layouts**
- Show, hide, reorder and resize columns. Save and switch between named layouts.
- Decoded fields from R8 can be added as columns.

### Analysis

**R7. Insights**
Each insight has a severity, the evidence behind it, and a recommendation. Rules for release 1:

| Rule | Condition |
|---|---|
| Open or legacy security | Open, WEP, WPA or TKIP. Enhanced Open (OWE) does not count as open |
| Low SNR | Below 20 dB (configurable). Skipped when the driver gives no noise value |
| Overlapping channels in 2.4 GHz | Network not on channel 1, 6 or 11 (list configurable by region) |
| Wide channel in 2.4 GHz | 40 MHz or more |
| High channel utilization | Access point reports 50 % or more (configurable) |
| Legacy data rates | 802.11b rates enabled |

**R8. Advanced details**
- Show every information element (IE) the access point advertises as a tree: name, decoded fields and raw hex.
- Decode in release 1: SSID, supported rates, DS parameter, TIM, country, BSS load, RSN, WPA, HT, VHT, HE, HE 6 GHz,
  EHT including basic Multi-Link data, RSN extension, mobility domain (802.11r), RM capabilities (802.11k),
  extended capabilities (including the 802.11v BSS transition bit), reduced neighbor report, multiple BSSID and WPS.
- Decode the access point name (AP name) that some business access points broadcast in vendor-specific elements:
  Aruba, Extreme, Aerohive, Mist, Ruckus, Alcatel, Fortinet, Arista and Cisco. Offer it as an optional column "AP Name"
  that search, filters and CSV export can use. Show "not reported" when there is none. Keep it separate from the WPS
  device name.
- Unknown or malformed elements are shown as raw hex, never dropped, and never cause a crash.

**R9. Channel utilization**
Keep these three values separate, each labeled with its source:
1. **Reported by the access point:** BSS Load element, utilization value / 255. Also show its station count.
2. **Measured by the adapter:** survey data, busy time / active time. Use the change between two readings.
3. **Beacon overhead:** estimated airtime from beacon size, basic rate and beacon interval.

Per channel, also list the networks that use or overlap it. Show missing values as "not reported", never as 0 %.

**R13. Channel table and quietest channel**
- One row per channel and band: number of networks on it, number overlapping it, strongest signal, and the utilization
  values from R9 with their source.
- Suggest the quietest channel per band and show the reasons. Rank by measured or reported utilization where available,
  then by the number and strength of overlapping networks.
- 2.4 GHz: suggest only channels from the list in R7. 5 GHz: mark DFS (radar) channels. 6 GHz: prefer the preferred
  scanning channels (PSC). Never suggest a channel that the adapter's regulatory data disallows.
- Leave the user's own networks (R14) out of the ranking, so that they do not count against their own channel.
- Say that the result applies to this place and time. If too little data exists, give no suggestion.

**R14. My network check**
- The user marks one or more network names as their own. Offer the currently connected network as the first choice.
- Show results in three groups: works well, could be faster, needs fixing. Each names the access point concerned, the
  evidence and what to change, in plain words.
- Reuse the R7 rules, and add: different security settings between access points of the same network, own access points
  sharing or overlapping a channel, a quieter channel available (R13), and narrow width in 5 or 6 GHz.
- A check that lacks data is listed as "could not check", never as "works well".

### Files

**R10. Open capture files**
- Open PCAP and PCAPNG with link types 802.11 (105) and 802.11 with radiotap (127).
- Read beacons and probe responses into the same model, so that every view works on a file as it does on a live scan.
- Mark clearly whether the data is live or from a file. Encrypted payloads are ignored.
- Skip damaged packets and report how many were skipped.

**R11. CSV export**
- Export the network table as currently filtered, with the visible columns or all columns.
- Export signal history for the selected networks, with timestamps.
- UTF-8, header row, raw numbers with units in the header. Unreported values are empty, never 0.
- Network names come from strangers: neutralize names that a spreadsheet would run as a formula (`=`, `+`, `-`, `@`).

**R12. Adapters and antennas**
- List every nl80211 adapter, react to plugging and unplugging, and switch without a restart.
- Show per adapter: driver, bands, widest channel, monitor mode support, and whether noise and survey data are reported.
- Antenna profile per adapter: name, type, notes, and a signal offset in dB (default 0). Software cannot detect which
  antenna is attached, so the user picks the profile.
- An offset is always visible in the interface and in exports. Store the raw value; apply the offset for display only.

### General requirements
- The main window runs as a normal user, never as root.
- The interface stays responsive with 300 networks.
- Follow the GNOME Human Interface Guidelines: header bar, light and dark style, keyboard access, screen reader labels.
- Settings are stored as TOML under `$XDG_CONFIG_HOME/wavewalk/`.
- No telemetry, and no network connections at runtime.

## Technical design

### Permissions
Checked in the Linux kernel source (`net/wireless/nl80211.c`):
- Starting a scan (`NL80211_CMD_TRIGGER_SCAN`) needs admin permission (`CAP_NET_ADMIN`).
- Reading scan results (`GET_SCAN`) and survey data (`GET_SURVEY`) carries no such flag.

So reading and triggering are separate:
1. The app reads results through nl80211 as a normal user.
2. By default it asks NetworkManager over D-Bus (`RequestScan`) to scan. Expect NetworkManager to limit how often.
3. Future release, not in release 1: a small helper program with `cap_net_admin` triggers scans directly, for faster updates or systems without
   NetworkManager. It accepts only "scan this interface" and holds no other logic.
4. If neither works, the app shows the results the kernel already has and explains why it cannot refresh.

Verify steps 2 and 3 on a real machine in milestone 1 before building on them.

### Workspace

| Crate | Purpose |
|---|---|
| `wavewalk-ie` | Decodes information elements from bytes. No I/O |
| `wavewalk-core` | Network model, merging, history, grouping, filters, insights, utilization |
| `wavewalk-source` | `ScanSource` trait, with nl80211, capture file and mock versions |
| `wavewalk-scan-helper` | The small privileged helper. Future release, not in release 1 |
| `wavewalk` | GTK 4 / libadwaita application |

All data enters through `ScanSource`. This is what later allows remote sensors and passive capture.
Always keep the raw element bytes next to the decoded values.

### Libraries
Versions seen on crates.io on 2026-12-29:

| Library | Version | Note |
|---|---|---|
| `gtk4` | 0.11.5 | Feature `gnome_46`. Needs Rust 1.92 |
| `libadwaita` | 0.9.2 | Feature `v1_5` |
| `wl-nl80211` | 0.9.0 | Exposes raw element bytes and survey data. 1.0.0 is still a release candidate |
| `pcap-file` | 3.0.0 | PCAP and PCAPNG |
| `zbus` | 6.11.0 | NetworkManager D-Bus calls |
| `csv` | current | R11 |
| `serde`, `toml`, `thiserror`, `tracing` | current | |

- Write the element decoder in `wavewalk-ie` rather than depend on a library: details, columns, filters and capture files all need it.
- The `radiotap` crate dates from 2018. Parse the few fields needed (frequency, signal, noise) in-house.
- Bundle the vendor list from the IEEE registry, with a script to refresh it. Locally administered BSSIDs often have no
  vendor match: show "unknown" unless the original address can be derived reliably.

### Interface design
Ubuntu 24.04 ships GTK 4.14 and libadwaita 1.5. Do not use newer widgets such as `AdwSpinner` or `AdwToggleGroup`.
A test window with the GTK, table, split view and drawing widgets below was built and opened on Ubuntu 24.04 (2026-12-29).

- `AdwApplicationWindow` with a header bar: adapter picker, start/pause, search, menu.
- `AdwOverlaySplitView`: sidebar with quick and saved filters, collapsing on narrow windows.
- Network table: `GtkColumnView`, with `GtkTreeListModel` for groups and the built-in sorting, resizing and reordering.
- Below the table: `AdwViewStack` with signal, channels, utilization, insights, my network and details.
- Graphs: own widgets on `GtkDrawingArea` with Cairo. Keep the plotting math in plain functions so it can be tested.
- Update existing rows in place. Do not rebuild the list on each scan, or selection and scroll position are lost.
- Scanning and decoding run off the main thread, and send results to the interface over a channel.

### Visual design
Reference: the clickable prototype (https://claude.ai/artifact/XeYz1ea8pBdgrpy3ZKZRmD, private to the owner).
Screenshots: `design/prototype-views-1.png` and `design/prototype-views-2.png`.

- Order from top to bottom: header bar, network table, analysis views. Filters are in the sidebar on the left.
- Views, in this order: Signal, Channels, Channel use, Insights (with count), My network, Details.
- "My network" groups: Needs fixing, Could be faster, Works well, Could not check.
- The prototype sets layout, order and wording. Use standard GTK and libadwaita widgets, colors and spacing: do not
  imitate the prototype's HTML styling. Where prototype and this file disagree, this file wins.
- Its networks and vendors are invented. Use them only as mock data. Its adapter list and values are examples too.
- Not drawn yet: filter editor, column layouts, antenna profiles, settings. Propose a layout before building them.

Icon: a Wi-Fi symbol rising from a wave. The single-color version is a simplified form with two arcs.
Files: `design/wavewalk.svg` and `design/wavewalk-symbolic.svg`. Colors: water `#0c5480`, `#2b93c0`, `#8bdcec`,
edge `#072f4a`, signal from the inside out `#ffd54a`, `#ffe48a`, `#fff0b3`.

Network colors (light / dark style), assigned in this order and then repeated:
`#1c71d8`/`#78aeed`, `#a83a00`/`#ffa06b`, `#0b6f6a`/`#5fd0c8`, `#7a3696`/`#d49aee`, `#5e5c64`/`#c0bfbc`,
`#a82d6b`/`#ff9ac6`, `#77551f`/`#dcb67c`, `#3f6b12`/`#a9d86e`, `#4b4fc4`/`#a5a8ff`.

### Toolchain on Ubuntu 24.04
- Default `rustc` is 1.75, which is too old. Use `rustup`, or the `rustc-1.97` and `cargo-1.97` packages.
- Build packages: `build-essential pkg-config libgtk-4-dev libadwaita-1-dev`.

### Known limits to show in the interface
- Many drivers report no noise or no survey data. SNR and measured utilization are then unavailable.
- 6 GHz results depend on the adapter, driver and regulatory domain.
- Signal values are not comparable between different adapters.

## Milestones

Finish each one, with tests passing, before starting the next.

1. **Scan proof:** command-line output of live results from nl80211. Permission paths verified. *Done when* the networks
   match `iw dev <if> scan dump` on the same machine.
2. **Decoder:** `wavewalk-ie` with unit tests and a fuzz target. *Done when* decoded values match Wireshark on the sample captures.
3. **Model and capture files:** `wavewalk-core` and R10. *Done when* a sample capture gives the expected network list in a test.
4. **Main window:** R1 to R3 and R12. *Done when* a live scan runs for one hour with no crash and no steady memory growth.
5. **Organizing:** R4 to R6 and R11. *Done when* filters, rules and layouts survive a restart.
6. **Analysis:** R7 to R9, R13 and R14. *Done when* every insight rule has one test that triggers it and one that does not.
7. **Packaging:** README, `.deb` with desktop entry and icon. *Done when* it installs and runs on a
   clean Ubuntu 24.04.

### Testing without Wi-Fi hardware
- Use the mock source and capture files for automated tests.
- The kernel module `mac80211_hwsim` can simulate radios for nl80211 tests.
- Do not commit captures containing other people's networks. Use generated or anonymized ones.

### Code rules
- `cargo fmt` and `cargo clippy -- -D warnings` must pass.
- No `unwrap`, `expect` or unchecked indexing on data from the air or from files.
- No `unsafe` in `wavewalk-ie` and `wavewalk-core`.

## Hardware support

Every device becomes another `ScanSource`, so table, graphs, details and insights work unchanged. Never bypass a
device's authentication, licensing or encryption.

| Device | Outlook | Stage | Reason |
|---|---|---|---|
| Built-in adapter | Yes | Release 1 | nl80211 |
| USB or M.2 adapter with a kernel driver, including ones with external antennas | Yes | Release 1 | Same interface |
| Several adapters at once | Yes | 1.1 | One source per adapter. Keep readings per adapter, never average them |
| Linux machine or Raspberry Pi as sensor | Yes | 1.2 | Capture in monitor mode, streamed as PCAP over SSH |
| WLAN Pi (Go, Pro) | Likely | 1.2 | Runs Linux, with shell and API access |
| Oscium Nomad | Possible | After a hardware test | Works with several vendors' apps over USB-C. Linux access not confirmed |
| Hamina Clip | Possible over USB-C, uncertain over Bluetooth | After a hardware test | Used by several apps. No public protocol documentation found |
| Older Wi-Spy spectrum analyzers | Possible | Later | Open source `spectools` drives them on Linux (check its license) |
| Wi-Spy Lucid, WiPry Clarity, NXT-2000 | Uncertain | Later | Not in the `spectools` device list; needs vendor documentation |
| Ekahau Sidekick, Sidekick 2 | Unlikely | Only with vendor support | Listed for Android, Windows, iOS and macOS, not Linux. No public interface found |

The owner has none of the vendor devices and plans no purchase (2026-12-29). Treat every row after release 1 as optional,
and put software features first when planning 1.1.

For each vendor device: ask the vendor for documentation, test on real hardware, and only then commit to a release.
Do not advertise a device as supported before it has been tested.

## Future releases

Offered for release 1 and left out by the owner:

| Feature | Seen in | Depends on |
|---|---|---|
| Compare two networks | WiFi Explorer | R8 |
| AP finder with audio tone | Hamina Onsite | Fast scans on one channel |
| Passive scan and connected clients | WiFi Explorer | Monitor mode adapter, helper |
| Survey heatmaps on a floor plan | NetSpot, Hamina Onsite | Floor plan editor, position input |
| Scan helper: faster updates, and scanning without NetworkManager | – | Privileged helper with `cap_net_admin`, see "Permissions" |

Worth considering later:

| Feature | Seen in |
|---|---|
| Names and notes for networks | WiFi Explorer, NetSpot |
| Directed scan for one network name | WiFi Explorer |
| PCAP/PCAPNG export | WiFi Explorer |
| Remote sensors and survey devices, see "Hardware support" | WiFi Explorer, Hamina Onsite |
| Live feeds from access points | WiFi Explorer |
| Import from mobile scanner apps | WiFi Explorer |
| Spectrum analyzer support, Zigbee overlay | WiFi Explorer, Hamina Onsite |
| Bluetooth LE beacon detection | WiFi Explorer |
| Wi-Fi 8 decoding (standard still a draft) | WiFi Explorer |
| Speed, latency, jitter and packet loss tests | Hamina Onsite, NetSpot |
| Roaming visibility | Hamina Onsite |
| PDF or interactive reports | NetSpot, Hamina |
| macOS and Windows versions | WiFi Explorer, NetSpot |

From the Oscium products, left out of release 1:

| Feature | Seen in | Depends on |
|---|---|---|
| Snapshots to compare before and after | inSSIDer (paid add-on) | Saved sessions |
| Record a session and play it back | Chanalyzer | Saved sessions |
| PDF report with graphs, tables and notes | Chanalyzer | Nothing |
| List of devices on the own network | inSSIDer | Changing the "no network connections" rule |
| Packet analysis of capture files: event timeline, frame decoding | MetaGeek App | R10 |
| Live packet capture that follows a client | MetaGeek App | Monitor mode, helper |
| Capture on several channels at once | MetaGeek App | Several adapters or a Nomad |
| Spectrum view, non-Wi-Fi interference | Chanalyzer, MetaGeek App | Spectrum analyzer |
| Finding interference with a directional antenna | Chanalyzer | Spectrum analyzer |

Likely separate products:
- **Network planning** (Hamina Planner, NetSpot): simulated coverage, wall materials, 3D buildings, AP libraries, cabling.
- **Live monitoring through vendor clouds** (Hamina Live): Meraki, Catalyst Center, Mist, Aruba, Extreme, Ruckus, Arista.

## Sources
- https://www.intuitibits.com/products/wifiexplorerpro3/
- https://www.hamina.com/planner
- https://www.hamina.com/onsite
- https://www.hamina.com/live
- https://www.netspotapp.com/de/features.html
- https://www.oscium.com/products/wlan-pi-go/
- https://www.oscium.com/products/nomad/
- https://www.hamina.com/clip
- https://www.oscium.com/products/inssider/
- https://www.oscium.com/products/metageek-app/
- https://www.oscium.com/products/chanalyzer/
- https://www.netcor.de/download.php?file=2579 (Sidekick 2 data sheet)
- https://github.com/torvalds/linux/blob/master/net/wireless/nl80211.c
