// SPDX-License-Identifier: GPL-3.0-or-later

#![no_main]

use std::{io::Cursor, time::Duration};

use libfuzzer_sys::fuzz_target;
use wavewalk_core::{Limits, NetworkList};
use wavewalk_source::{CaptureSource, Refresh, ScanSource};

fuzz_target!(|data: &[u8]| {
    let Ok(mut source) = CaptureSource::new(Cursor::new(data.to_vec())) else {
        return;
    };
    let mut list = NetworkList::new(Limits::file());
    while let Ok(refresh) = source.refresh(Duration::MAX) {
        if refresh == Refresh::EndOfData {
            break;
        }
        if let Ok(snapshot) = source.snapshot() {
            list.update(snapshot);
        }
    }
});
