# Plan for release 1

Requirements (R1 to R14) are defined in `SPEC.md`. Tick tasks as they are finished.

**Current milestone: 7** (waiting for the owner's test and approval)

| No. | Milestone | Requirements | Needs the ThinkPad | Status |
|---|---|---|---|---|
| 1 | Scan proof | R1 (part) | Yes | Done, approved 2026-12-30 |
| 2 | Decoder | R8 (decoding) | No | Done, approved 2026-12-30 |
| 3 | Model and capture files | R10 | No | Done, approved 2026-12-30 |
| 4 | Main window | R1, R2, R3, R12 | Final test | Done, approved 2026-12-30 |
| 5 | Organizing | R4, R5, R6, R11 | Final test | Done, approved 2026-12-30 |
| 6 | Analysis | R7, R8 (view), R9, R13, R14 | Final test | Done, approved 2026-12-31 |
| 7 | Packaging | General requirements | Final test | Built, waiting for the owner |

Each milestone ends with a stop for the owner's test and approval.

## Milestone 1: Scan proof

Goal: find out whether live scanning works as designed before anything is built on it.

- [x] Create the Cargo workspace with `license = "GPL-3.0-or-later"`, `.gitignore`, and the crates `wavewalk-source` and `wavewalk-scan-helper`
- [x] List Wi-Fi interfaces through nl80211
- [x] Read scan results as a normal user: BSSID, frequency, signal, age, raw elements
- [x] Decode only the network name for now, safely
- [x] Request a scan through NetworkManager over D-Bus, and detect when it has finished
- [x] Measure how often NetworkManager really scans when asked every 2, 5 and 10 seconds
- Moved to a future release by the owner: the helper that triggers a scan with `cap_net_admin`
- [x] Read survey data, and note whether this adapter reports noise, active time and busy time
- [x] Define the `ScanSource` trait from what was learned
- [x] Example program `scan` that prints a table of the results
- [x] Clear messages for: no adapter, Wi-Fi off, NetworkManager missing, permission denied

**Done when**
- The results match `iw dev <interface> scan dump` taken directly afterwards: same BSSIDs, frequencies and names.
- The findings below are filled in: adapter, kernel, scan rate, noise, survey data and 6 GHz.
- The owner has decided whether the helper is needed in release 1.

## Milestone 2: Decoder (`wavewalk-ie`)

- [x] Element iterator that survives truncated and oversized elements
- [x] Basic elements: SSID, rates, DS parameter, TIM, country, BSS load
- [x] Security: RSN, RSN extension, WPA, WPS. Derive one security label, including OWE and WPA3 transition modes
- [x] HT, VHT, HE, HE 6 GHz, and EHT with basic Multi-Link data
- [x] 802.11k, r and v capabilities, reduced neighbor report, multiple BSSID
- [x] Derived values: channel width, center frequency, generation, streams, maximum data rate
- [x] Unknown elements kept as raw bytes
- [x] Unit tests per element, with valid, truncated and malformed input
- [x] Fuzz target (`cargo-fuzz` needs a nightly toolchain, for this step only)

**Done when**
- Decoded values match Wireshark on the sample captures.
- The fuzz target runs for 10 minutes without a panic.

## Milestone 3: Model and capture files (`wavewalk-core`, `wavewalk-source`)

- [x] Network model with raw bytes, decoded values and `Option` for everything that may be missing
- [x] Merge by BSSID, signal history with a size limit, stale and removed states
- [x] Vendor lookup from bundled IEEE data, and a script to refresh it
- [x] PCAP and PCAPNG reader for link types 105 and 127
- [x] Radiotap parsing: frequency, signal, noise
- [x] Use frame timestamps, not the current time, for history from files
- [x] Skip damaged packets, and count them
- [x] Mock source with 300 changing networks
- [x] Generated or anonymized sample captures

**Done when**
- A sample capture gives the expected network list in an automated test.

## Milestone 4: Main window (`wavewalk`)

- [x] Application window with header bar, sidebar, table and lower panel, as in "Visual design" in `SPEC.md`
- [x] Worker thread and channel to the interface
- [x] Adapter picker, plug and unplug, start, pause, scan interval (R1, R12)
- [x] Network table with sorting and search; hidden networks labeled; in-place updates (R2)
- [x] Signal graph (R3)
- [x] Channel graph for 2.4, 5 and 6 GHz (R3)
- [x] One fixed color per network across all views, readable in light and dark style
- [x] Open capture files from the menu, with a clear "from file" marker (R10)
- [x] Adapter information and antenna profiles with visible offset (R12)
- [x] Error, empty and loading states

**Done when**
- A live scan runs for one hour with no crash and no steady memory growth.
- The window stays responsive with 300 mock networks.

## Milestone 5: Organizing

- [x] Settings file in TOML, with safe handling of damaged or older files
- [x] Filter engine in `wavewalk-core`: field, operator, value, AND/OR
- [x] Filter editor, saved filters and sidebar quick filters (R5)
- [x] Ordered coloring rules; color is never the only signal (R5)
- [x] Grouping by name, access point and vendor, with summaries (R4)
- [x] Column choice, order and width; named layouts; decoded fields as columns (R6)
- [x] CSV export of table and signal history (R11)

**Done when**
- Filters, rules and layouts survive a restart.
- Exported files open correctly in OnlyOffice, including names with commas, quotes, emoji and leading `=`.

## Milestone 6: Analysis

- [x] Details panel: element tree with decoded fields and raw hex (R8)
- [x] AP name from vendor elements: decoder with tests for valid, truncated and malformed input, column "AP Name", search, filters, CSV export (R8)
- [x] Utilization: reported, measured and beacon overhead, each with its source (R9)
- [x] Insight rules with severity, evidence and recommendation (R7)
- [x] Channel table and quietest-channel suggestion, with reasons (R13)
- [x] Mark own networks, offering the connected one first (R14)
- [x] "My network" check with its three groups and "could not check" (R14)
- [x] Settings for thresholds

**Done when**
- Every insight rule and every "My network" check has a test that triggers it, one that does not, and one with missing data.
- The channel suggestion never names a channel that the regulatory data disallows (tested).

## Milestone 7: Packaging

- [ ] Trademark check for "Wavewalk", before anything is published (owner; see findings)
- [x] Final application ID, based on an account or domain the owner controls (owner decides)
- [x] Install the icons from `design/` in the right sizes and places
- [x] License shown in the About window, README, AppStream metadata and `.deb`; licenses of all dependencies and of the IEEE vendor list checked
- [x] Desktop entry and AppStream metadata
- [x] `.deb` package
- [x] README: installation, permissions, known limits, privacy
- [x] Keyboard and screen reader check
- [ ] Go through R1 to R14 and confirm each one

**Done when**
- It installs, runs and uninstalls cleanly on a fresh Ubuntu 24.04.

**R1 to R14, gone through on 2026-12-31**

"Live" means the packaged program on the ThinkPad, in a virtual display. "Tests" are automated.

| No. | Confirmed by | Not confirmed |
|---|---|---|
| R1 | Live, tests | Wi-Fi switched off, scan denied by PolicyKit (tests only) |
| R2 | Live, tests | |
| R3 | Live, tests | 6 GHz with real networks |
| R4 | Invented networks, tests | See finding below: a router whose addresses cross a block of 16 becomes two access points |
| R5 | Tests; the editor was opened | |
| R6 | Tests; the dialog was opened | |
| R7 | Live, tests | Low SNR on real hardware: this adapter reports no noise |
| R8 | Live, tests, Wireshark comparison (milestones 2 and 6) | AP names of real business access points |
| R9 | Live, tests | Use measured by a real adapter: this one reports none |
| R10 | Invented capture in the container, tests | A real capture from monitor mode |
| R11 | Tests; exports in milestone 5 | |
| R12 | Live, tests | Plugging in and unplugging a real USB adapter |
| R13 | Live in 2.4 GHz, tests | |
| R14 | Live, tests | |

## Ideas for development

Possible later, not part of any milestone. Ask the owner before starting one.

- **Simulated access points:** the kernel module `mac80211_hwsim` creates virtual Wi-Fi adapters, and `hostapd` runs
  access points on them. This would test the path from the kernel through NetworkManager to the window without real
  hardware: hidden networks, WPA3, OWE, 802.1X, vendor elements such as AP names, adapters that appear and disappear,
  and possibly 6 GHz and Wi-Fi 7. Use a virtual machine, so that the Wi-Fi of the ThinkPad is not affected. Needs
  `sudo` and the package `hostapd`. It does not replace tests on real hardware.

## Decisions and findings

Already known:
- Reading scan results and survey data needs no admin rights. Starting a scan does (checked in the kernel source).
- `gtk4` 0.11.5 and `libadwaita` 0.9.2 build and open a window on Ubuntu 24.04 (tested in a virtual display).
- `wl-nl80211` 0.9.0 exposes raw element bytes and survey data.

To fill in during milestone 1:

| Question | Answer |
|---|---|
| Adapter and driver | Intel Alder Lake-P PCH CNVi WiFi (rev 01), `iwlwifi` |
| Kernel version | 7.0.0-56-generic, Ubuntu 24.04.5 |
| Bands, including 6 GHz | 2.4, 5 and 6 GHz supported and allowed. No 6 GHz network was in range, so receiving one is untested |
| Reports noise | No |
| Reports survey data | No. The survey reply is empty, also with `iw`, also after a scan |
| Real scan rate through NetworkManager | Connected: about every 8 s at best. Asked every 2 s: 5 scans in 40 s; every 5 s: 5; every 10 s: 4. A scan takes 2.4 to 5 s |
| Helper needed in release 1 | No, moved to a future release (owner) |

| Date | Decision or finding |
|---|---|
| 2026-12-31 | GitHub Actions, asked for by the owner outside the milestones (issue #1): `ci.yml` checks pull requests and `main`, `release.yml` builds the package and drafts a release for a tag. Modeled on Ropewalk. Added to it: a check with the oldest Rust version in `Cargo.toml`, and the release stops if the license notice of the Rust library is missing |
| 2026-12-31 | The GTK test skips itself without a display and then counts as passed. With the variable `CI` set, as on GitHub, it now fails instead. `tools/smoke.sh` starts the app with invented networks on a virtual display; it says nothing about real Wi-Fi hardware |
| 2026-12-31 | Application ID `io.github.alexblaeuer.Wavewalk` and the maintainer address in the package chosen by the owner. The code has the ID once; the files in `data/` are named after it, and a test checks that they agree |
| 2026-12-31 | The package is built by `tools/build-deb.sh` with `dpkg-deb` and `dpkg-shlibdeps`. No debhelper and no `cargo-deb` needed. The same source gives the same file |
| 2026-12-31 | Package tested in a clean Ubuntu 24.04 container, in a virtual display and as a normal user: installs, opens with invented networks, without an adapter and with a capture file, and is removed without leftovers. A container is not a full desktop: the entry in the app grid and the icon in the dock are still to be seen on a real one |
| 2026-12-31 | Symbolic icon: GTK recolors such icons by filling each path, which would close the arcs. `data/icons/` therefore has the lines of `design/wavewalk-symbolic.svg` as filled shapes. Rendered at 256 pixels, both look the same |
| 2026-12-31 | Licenses: all Rust libraries in the program are under MIT, Apache-2.0, BSD-2-Clause, BSL-1.0, Unicode-3.0 or Unlicense, all compatible with the GPL. `tools/third-party.py` collects their texts for the package and stops at an unknown license. IEEE claims no copyright in the vendor list and does not restrict its distribution, as quoted in Debian's package `ieee-data`; no statement on IEEE's own site was found |
| 2026-12-31 | The AppStream file itself is under CC0-1.0, because software centers want to merge such files freely. It names GPL-3.0-or-later as the license of the program. Its pictures load only after `data/screenshots/` is on GitHub |
| 2026-12-31 | Keyboard: Tab stopped at every row of the table, and columns could be sorted with the mouse only, because GTK 4.14 does not let the headers have the focus. Now Tab leaves the table after one row, and "Columns" has a menu "Sort by". New: a window with all shortcuts (Ctrl+?) |
| 2026-12-31 | Screen reader: names were read through AT-SPI in all views and in the dialogs for filters, rules, columns and analysis. Buttons, fields, rows and graphs have one. Menu items have none in GTK 4.14: GTK names them after a label that is itself without a name. Not listened to with Orca |
| 2026-12-31 | Open question for the owner: grouping by access point joins similar addresses only within a block of 16. The router at the owner's place has two consecutive addresses on both sides of such a border, so it counts as two access points, also in "My Network". Joining consecutive addresses across the border would fix it, but could join two neighboring devices. Not changed, because the rule was approved |
| 2026-12-31 | The views of milestone 6 were opened with a live scan on the ThinkPad for the first time (18 networks, two of them Wi-Fi 7) and showed plausible content. No network in 6 GHz was in range |
| 2026-12-30 | Milestone 6 was tested with invented networks in a virtual display, and with automated tests. On the ThinkPad only the channel rules were read: 109 of 110 channels match `iw phy`. The other one (5720 MHz) is disabled in both, and `iw` shows no further flags for it. The new views have not been used with a live scan yet |
| 2026-12-30 | Layout choices approved by the owner: one dialog "Analysis Settings" for limits, channels in 2.4 GHz and own networks; narrow means below 80 MHz (can be changed); no quietest channel for capture files, because a file does not tell which channels are allowed |
| 2026-12-30 | The ThinkPad's adapter reports neither noise nor survey data. Live, "SNR" and "Measured by Adapter" are therefore "Not reported", and "Signal quality" is under "Could Not Check" |
| 2026-12-30 | Quietest channel: only channels that the kernel does not mark as disabled. Its flag "no IR" (the adapter may not start sending) is ignored: it is about the adapter, and the ThinkPad's has it on 36 to 48 but not on 149 to 165. The rules are read again every 10 s, because the adapter can learn later in which country it is |
| 2026-12-30 | Ranking: channels known to be busy come last. If each candidate with networks tells its use, that decides, in steps of 5 %, then number and strength of the other networks. Otherwise only number and strength decide, and the view says so. Ties: the quieter 80 MHz block, then no radar. On channels with own networks the measured value is not used, because it includes the own traffic |
| 2026-12-30 | Measured use is the change between two readings, at least 10 ms apart in active time. Beacon time assumes the lowest basic rate. Networks that do not tell enough are counted and named in the tooltip |
| 2026-12-30 | "My Network": security, different security and an overlapping channel need fixing, all else could be faster. WPA3 only in 6 GHz next to WPA2/WPA3 is not a difference, because 6 GHz allows nothing else. Which radios are one access point is the same guess as in the grouping |
| 2026-12-30 | Insights are sorted by severity, then own networks, then name. Sorted by signal, the cards changed places on each scan |
| 2026-12-30 | With 300 invented networks (release build, virtual display), the analysis adds up to 50 ms per scan with Insights open, and up to 10 ms with Channel Use or My Network |
| 2026-12-30 | The mock source now has a home with two access points, measured use, noise in 2.4 GHz and one network in 6 GHz |
| 2026-12-30 | The owner added AP names to R8 and milestone 6. There is no standard element for them. Wireshark 4.2.2 has AP name fields for Aruba, Extreme, Aerohive, Mist, Ruckus, Alcatel, Fortinet and Arista, and `wlan.cisco.ccx1.name` for Cisco, so all nine can be compared with it. No such access point was seen in range, so expect tests with invented data only |
| 2026-12-30 | Milestone 5 was tested with invented networks in a virtual display. On the ThinkPad's adapter there was only one short live run with an export (10 networks). Antenna profiles after a restart are covered by automated tests only |
| 2026-12-30 | Layout choices approved by the owner: filters are one list with "all" or "any" (the file also allows groups of conditions); a coloring rule tints the cells it uses and adds its name beside the network name; column changes are stored in the current layout at once |
| 2026-12-30 | Settings are in `$XDG_CONFIG_HOME/wavewalk/settings.toml`. Each change reads the file again first, so that two windows do not undo each other. If something cannot be read, or the file is from a newer version, it is copied to `settings-damaged-N.toml`, the rest is used, and a dialog says so |
| 2026-12-30 | Stored: grouping, layouts, filters, rules, antenna profiles, scan interval. Which filters are switched on is not stored, so that no network is missing without a visible reason after a start |
| 2026-12-30 | Filters compare numbers as they are shown, including the antenna offset. A missing value fulfills only "is not", "does not contain" and "is not reported". The channel graph ignores filters, because hidden networks still use the channel |
| 2026-12-30 | Grouping by access point is a guess from Multi-Link data, neighbor reports, OWE pairs and similar addresses. The window says so |
| 2026-12-30 | CSV export: UTC times, and `'` before names that look like a formula. Three exports were converted with the converter of ONLYOFFICE 10.0.5: names with commas, quotes, emoji and leading `=` stayed intact and no formula was created. They were not opened in its window |
| 2026-12-30 | With 300 invented networks (release build, virtual display without graphics acceleration): a scan blocks the interface for 20 to 50 ms, at most 90 ms. A search takes about 0.2 to 0.4 s, showing all networks again 0.6 to 0.8 s, and changing the grouping 0.8 to 1 s, because GTK builds about 200 rows anew. Tooltips are made only when needed, since changing them took most of the time |
| 2026-12-30 | GTK returns the focus to a closed menu after a dialog that was opened from it, and shortcuts then do nothing. The window moves the focus to the table |
| 2026-12-30 | New dependencies: `csv`, `serde` and `toml`, and `tempfile` for tests, all with a permissive license |
| 2026-12-30 | One-hour live test on the ThinkPad passed (61 minutes, virtual display, 18 networks at the end): no crash. Memory went from 144 to 149 MB in one step after 16 minutes and then stayed exactly the same. About 1 % of one processor core. The owner had approved milestone 4 before the test ended |
| 2026-12-30 | Antenna layout approved by the owner: one dialog "Adapter and Antenna" with adapter facts and profiles. Profiles are kept in memory only until the settings file of milestone 5 |
| 2026-12-30 | Until their milestones, the lower panel has only Signal and Channels, and the sidebar only counts per band. The remaining views, grouping and quick filters are not shown as empty places |
| 2026-12-30 | After a failed scan, networks become stale but none is removed, so that a long failure cannot empty the table |
| 2026-12-30 | Radios with the same name share a color and differ by dashes. A hidden network keeps its color when its name becomes known. With one network selected, the signal graph also shows the other radios of that name, 8 lines at most |
| 2026-12-30 | `wl-nl80211` 0.9.0 loses the Wi-Fi 6 and 7 abilities of adapters: it reads list positions as attribute types. `wavewalk-source` decodes these attributes itself. Result compared with `iw phy` on the ThinkPad: same bands and widths |
| 2026-12-30 | New small dependencies: `pangocairo` (text in the graphs, part of gtk-rs) and `async-channel` (worker to interface), both with a permissive license |
| 2026-12-30 | Adapters are looked for every 2 s. Unplugging was only simulated, by blocking netlink for the program. Test it with a real USB adapter |
| 2026-12-30 | `wavewalk --mock 300` shows invented networks. With them, in a virtual display without graphics acceleration, each scan blocks the interface for 20 to 30 ms and drawing for about 40 ms. The first filling takes about 0.5 s. At 20 scans per second and a short history, memory did not grow |
| 2026-12-30 | A 96 MB capture file opened within 3 s, with no pause above 0.13 s |
| 2026-12-30 | Milestones 1 to 6 are merged into `main` and pushed. The ThinkPad has GTK 4.14.5 and libadwaita 1.5.0 with their development files |
| 2026-12-30 | Capture reader: tested with generated files only, not with a real monitor mode capture. `tools/make-captures.py` writes the samples. Fuzzing for 75 s found no panic. A 99 MB file took 3.8 s and 34 MB of memory |
| 2026-12-30 | Files are delivered in parts, one per `refresh`, until `EndOfData`. Data from the mock source has its own kind, so that it can be marked |
| 2026-12-30 | Beacons and probe responses that a capture cut short count as damaged, because their elements would be incomplete. Pcap files cannot be read past a broken record; the interface should then say that the file is incomplete |
| 2026-12-30 | The channel that an access point states is preferred to the one the radio was tuned to, because radios also hear neighboring channels |
| 2026-12-30 | A hidden network whose name was told in a probe response shows that name and stays marked as hidden |
| 2026-12-30 | Defaults: stale after 30 s, removed after 5 min, 4096 signal values per network live and 36,000 from files. The oldest are dropped |
| 2026-12-30 | Vendor list: 54,275 address blocks from IEEE (`tools/update-vendors.py`), 1.7 MB in the program. Blocks registered as "Private" are left out. The terms for redistributing the list should be checked in milestone 7 |
| 2026-12-30 | The shared types moved to `wavewalk-core`, so that it does not depend on `wavewalk-source` |
| 2026-12-30 | Fuzzing the decoder for 10 minutes (4 processes, 5.0 million inputs) found no panic, hang or lost byte |
| 2026-12-30 | Decoder check: `tools/compare-wireshark.py` compares with Wireshark 4.2.2. No difference in 12 invented networks (523 fields) and in three live scans (10 to 15 networks). Live data covered Wi-Fi 4 to 6 only; Wi-Fi 6E, Wi-Fi 7, 802.1X, OWE, WEP and hidden names were checked with invented data only |
| 2026-12-30 | Test networks are kept as commented hex in `crates/wavewalk-ie/samples/beacons.txt`, not as a capture |
| 2026-12-30 | Security label: WPA3-Enterprise means 802.1X with SHA-256 and protected management frames. WPA3 offered only in a Wi-Fi Alliance "RSN override" element counts as WPA2/WPA3 |
| 2026-12-30 | Channel width comes from the newest element that agrees with the frequency on which the network was heard. On 6 GHz it stays unknown without such an element |
| 2026-12-30 | Maximum data rate uses the current channel width and the better direction. It ignores left-out channel parts (puncturing) |
| 2026-12-30 | `wavewalk-source` delivers raw elements only. `wavewalk-ie` decodes them, so capture files can use the same path |
| 2026-12-30 | The owner moved the scan helper to a future release. A draft is in commit `c9a30ee` (`crates/wavewalk-scan-helper`) and was removed after it. It was refused without `cap_net_admin`, as expected; a scan with it was never tested |
| 2026-12-30 | Scan results matched `iw dev <interface> scan dump` in 4 of 4 comparisons (7 to 11 networks: BSSID, frequency, name). No hidden network was in range |
| 2026-12-30 | NetworkManager 1.46 accepts early requests and queues them; it does not refuse them. Its source sets the gap between scan starts to 8 s when connected and 1.5 s when not. Only the connected case was measured |
| 2026-12-30 | The end of a scan is taken from the kernel's `scan` multicast group. A normal user can listen to it, and it also works for scans that NetworkManager did not start |
| 2026-12-30 | On this adapter, SNR and measured utilization (R7, R9, R13) will be "not reported" |
| 2026-12-30 | `ScanSource` separates `refresh` from `snapshot`, so a refused scan cannot empty the results. Calls block and belong on a worker thread |
| 2026-12-30 | `wl-nl80211` 0.9.0 swaps survey receive and transmit time when decoding. Neither is used. Check again before using them |
| 2026-12-30 | `zbus` reports standard D-Bus errors as `Error::FDO`, others as `Error::MethodError`. Both must be handled |
| 2026-12-30 | Messages tested for real: NetworkManager missing, unknown interface, helper without permission. By unit test only: no adapter, Wi-Fi off, scan denied by PolicyKit |
| 2026-12-30 | Name: Wavewalk, chosen by the owner. `wavewalk` was free on crates.io on this day |
| 2026-12-30 | Quick US trademark search: the WAVEWALK entries checked are dead (WaveWalk, Inc., kayaks). That company may still use the name. Swiss and EU registers not checked |
| 2026-12-29 | License: GPL-3.0-or-later, chosen by the owner |
| 2026-12-29 | Release 1 scope fixed by the owner: R1 to R14 |
