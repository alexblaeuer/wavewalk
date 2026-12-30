// SPDX-License-Identifier: GPL-3.0-or-later

//! Prints what is known about the Wi-Fi adapters.

fn main() {
    match wavewalk_source::list_adapters() {
        Ok(adapters) => println!("{adapters:#?}"),
        Err(error) => eprintln!("{error}"),
    }
}
