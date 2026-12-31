# Wavewalk

Native GNOME Wi-Fi scanner for Linux, written in Rust. Reference system: Ubuntu 24.04 on a ThinkPad.

- `SPEC.md`: what to build. Requirements are numbered R1 to R14. It wins if files disagree.
- `design/`: app icons and prototype screenshots. The visual design is described in `SPEC.md`, "Visual design".
- `PLAN.md`: tasks and progress. Read it at the start of every session.

## How to work

1. Find the current milestone in `PLAN.md`. Work only on that one.
2. Read the parts of `SPEC.md` that it names before writing code.
3. Work task by task, with tests. Tick a task only when it works and the checks below pass.
4. Commit locally after each finished task. Never push unless asked.
5. At the end of a milestone, stop. Tell the owner how to test it, and wait for their approval.

- Do not build anything under "Future releases" or "Hardware support" stages after release 1.
- If a requirement is unclear or proves impossible, ask. Do not change the scope or `SPEC.md` on your own.
- Record technical decisions and surprises under "Decisions and findings" in `PLAN.md`.
- Never claim something works on real Wi-Fi hardware unless it was run there.

## Commands

```bash
cargo build --workspace
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p wavewalk
tools/build-deb.sh                                            # package in target/deb/
cargo run -p wavewalk-source --example scan -- <interface>   # milestone 1
```

`fmt`, `clippy` and `test` must pass before every commit.

Setup on Ubuntu 24.04 (the default `rustc` 1.75 is too old, at least 1.92 is needed):

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev iw
# Rust: install with rustup, or: sudo apt install rustc-1.97 cargo-1.97
```

Ask the owner before running anything with `sudo`, loading kernel modules, or changing network settings.
Never disconnect the Wi-Fi or switch it to monitor mode: this session may depend on it.

## Architecture

| Crate | Contains | Must not contain |
|---|---|---|
| `wavewalk-ie` | Information element decoder | I/O, `unsafe` |
| `wavewalk-core` | Model, merging, history, filters, insights, utilization | GTK, I/O, `unsafe` |
| `wavewalk-source` | `ScanSource` trait; nl80211, capture file and mock sources | GTK |
| `wavewalk-scan-helper` | Privileged scan trigger, as small as possible | Any other logic |
| `wavewalk` | GTK 4 / libadwaita interface | Wi-Fi logic |

- All data enters through `ScanSource`.
- Keep raw element bytes next to decoded values.

## Rules

**Data from the air or from files is hostile**
- No `unwrap`, `expect` or unchecked indexing on it. Malformed input gives an error or raw hex, never a panic.
- Never interpret network names as markup: use `set_text`, not `set_markup`. Neutralize formulas in CSV export.

**Be honest about missing data**
- Use `Option` for noise, SNR, utilization and similar values. Show "not reported", never 0 or a guess.
- Keep reported, measured and estimated utilization separate, each labeled with its source.

**Interface**
- Only GTK 4.14 and libadwaita 1.5 are available. Keep the features at `gnome_46` and `v1_5`.
  Do not use `AdwSpinner`, `AdwToggleGroup` or other newer widgets.
- GTK calls only on the main thread. Scanning, decoding and file reading run elsewhere and report over a channel.
- Update rows in place. Do not rebuild the list on each scan.
- Follow the GNOME Human Interface Guidelines. Check light and dark style.

**Permissions**
- The app runs as a normal user, never as root. Only `wavewalk-scan-helper` may hold `cap_net_admin`.

**Privacy**
- No telemetry, and no network connections at runtime.
- Never commit scan output or captures with real network names or BSSIDs. Use generated or anonymized data.

**Naming**
- The app is called Wavewalk, the command and package `wavewalk`, and the crates `wavewalk-*`.
- The application ID is `io.github.alexblaeuer.Wavewalk`: `APP_ID` in `crates/wavewalk/src/main.rs`, and the names of the files in `data/`.

**Originality**
- Do not copy names, icons, wording or artwork from the products that inspired this app.

**License: GPL-3.0-or-later**
- The full text is in `LICENSE`. Do not change that file.
- Start every source file with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Add only dependencies, code and data with a GPL-3.0-compatible license. Ask if unsure.

**Dependencies**
- Use the libraries listed in `SPEC.md`. Ask before adding a large one or an unmaintained one.
