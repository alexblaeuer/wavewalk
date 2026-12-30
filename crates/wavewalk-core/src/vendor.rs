// SPDX-License-Identifier: GPL-3.0-or-later

use std::{collections::HashMap, sync::LazyLock};

use crate::Bssid;

/// From the IEEE registry, see `tools/update-vendors.py`.
static VENDORS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!("../data/vendors.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect()
});

/// The company that the address block belongs to. `None` if it is not
/// registered, or if the address was made up locally, as access points do for
/// additional networks: those say nothing about the vendor.
pub fn vendor(bssid: Bssid) -> Option<&'static str> {
    if bssid.is_locally_administered() {
        return None;
    }
    let digits = bssid.0.map(|b| format!("{b:02X}")).concat();
    // Small blocks lie within larger ones, so the longest match counts.
    [9, 7, 6]
        .iter()
        .find_map(|len| VENDORS.get(digits.get(..*len)?).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_complete_and_well_formed() {
        assert!(VENDORS.len() > 40_000);
        for (block, name) in VENDORS.iter() {
            assert!(matches!(block.len(), 6 | 7 | 9), "{block}");
            assert!(!name.is_empty(), "{block}");
        }
    }

    #[test]
    fn lookup() {
        let of = |bytes| vendor(Bssid(bytes));
        assert_eq!(of([0, 0, 0x01, 1, 2, 3]), Some("XEROX CORPORATION"));
        assert_eq!(of([0x02, 0, 0x01, 1, 2, 3]), None, "locally administered");
    }

    #[test]
    fn small_blocks_are_found() {
        for len in [7, 9] {
            let (block, name) = VENDORS
                .iter()
                .find(|(b, _)| b.len() == len && !Bssid(address(b)).is_locally_administered())
                .unwrap();
            assert_eq!(vendor(Bssid(address(block))), Some(*name));
        }
    }

    fn address(block: &str) -> [u8; 6] {
        let digits = format!("{block:0<12}");
        std::array::from_fn(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).unwrap())
    }
}
