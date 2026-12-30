// SPDX-License-Identifier: GPL-3.0-or-later

//! Prints decoded values under the names that Wireshark uses, so that
//! `tools/compare-wireshark.py` can compare both. Reads samples from stdin.

use std::{
    collections::BTreeMap,
    io::{self, Read},
};

use wavewalk_ie::{
    AkmSuite, ApVendor, CipherSuite, Data, McsMap, MultiLinkKind, Rate, SecondaryChannel, Ssid,
    decode,
};

#[path = "../tests/samples/mod.rs"]
mod samples;

/// Field name to values, in the order of appearance.
struct Fields(BTreeMap<String, Vec<String>>);

impl Fields {
    fn add(&mut self, name: &str, value: impl ToString) {
        self.0
            .entry(name.to_owned())
            .or_default()
            .push(value.to_string());
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.add(name, u8::from(value));
    }

    fn mac(&mut self, name: &str, value: [u8; 6]) {
        self.add(name, value.map(|b| format!("{b:02x}")).join(":"));
    }

    /// Two bits per number of streams, 3 for "not supported".
    fn mcs(&mut self, name: impl Fn(usize) -> String, map: &McsMap, highest: [u8; 3]) {
        for (index, mcs) in map.0.iter().enumerate() {
            let bits = highest.iter().position(|h| Some(*h) == *mcs).unwrap_or(3);
            self.add(&name(index + 1), bits);
        }
    }
}

fn main() -> io::Result<()> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    for (index, sample) in samples::read(&text).iter().enumerate() {
        println!("= {index} {}", sample.name);
        println!(
            "frequency {}\ncapability {}",
            sample.frequency_mhz, sample.capability
        );
        println!(
            "elements {}",
            sample
                .elements
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        for (name, values) in fields(&sample.elements).0 {
            println!("{name}\t{}", values.join("|"));
        }
    }
    Ok(())
}

fn fields(bytes: &[u8]) -> Fields {
    let mut f = Fields(BTreeMap::new());
    let elements = decode(bytes);
    let he = elements.iter().find_map(|e| match &e.data {
        Data::HeCapabilities(he) => Some(he.clone()),
        _ => None,
    });
    for element in &elements {
        match &element.data {
            Data::Ssid(ssid) => add_ssid(&mut f, ssid, element.raw.len() - 2),
            Data::Rates(rates) => add_rates(&mut f, "wlan.supported_rates", rates),
            Data::ExtendedRates(rates) => add_rates(&mut f, "wlan.extended_supported_rates", rates),
            Data::DsParameter { channel } => f.add("wlan.ds.current_channel", channel),
            Data::Tim(tim) => {
                f.add("wlan.tim.dtim_count", tim.dtim_count);
                f.add("wlan.tim.dtim_period", tim.dtim_period);
                f.flag("wlan.tim.bmapctl.multicast", tim.multicast);
            }
            Data::Country(country) => {
                f.add(
                    "wlan.country_info.code",
                    String::from_utf8_lossy(&country.code),
                );
            }
            Data::BssLoad(load) => {
                f.add("wlan.qbss.scount", load.stations);
                f.add("wlan.qbss.cu", load.utilization);
                f.add("wlan.qbss.adc", load.admission_capacity);
            }
            Data::Rsn(rsn) => {
                f.add("wlan.rsn.version", rsn.version);
                if let Some(CipherSuite(s)) = &rsn.group_cipher {
                    f.add("wlan.rsn.gcs.type", s.kind);
                }
                for CipherSuite(s) in &rsn.pairwise_ciphers {
                    f.add("wlan.rsn.pcs.type", s.kind);
                }
                for AkmSuite(s) in &rsn.akms {
                    f.add("wlan.rsn.akms.type", s.kind);
                }
                if let Some(value) = rsn.capabilities {
                    f.add("wlan.rsn.capabilities", value);
                }
                if let Some(CipherSuite(s)) = &rsn.group_management_cipher {
                    f.add("wlan.rsn.gmcs.type", s.kind);
                }
            }
            Data::RsnExtension(x) => {
                f.flag("wlan.rsnx.sae_hash_to_element", x.sae_hash_to_element());
                f.flag(
                    "wlan.rsnx.protected_twt_operations_support",
                    x.protected_twt(),
                );
            }
            Data::Wpa(wpa) => {
                for AkmSuite(s) in &wpa.akms {
                    f.add(
                        "wlan.wfa.ie.wpa.akms",
                        u32::from_be_bytes([s.oui[0], s.oui[1], s.oui[2], s.kind]),
                    );
                }
            }
            Data::Wps(wps) => {
                if let Some(value) = &wps.manufacturer {
                    f.add("wps.manufacturer", value);
                }
                if let Some(value) = &wps.model_name {
                    f.add("wps.model_name", value);
                }
                if let Some(value) = wps.state {
                    f.add("wps.wifi_protected_setup_state", value);
                }
                if let Some(value) = wps.version2 {
                    f.add("wps.ext.version2", value);
                }
            }
            Data::ApName(ap) => {
                let field = match ap.vendor {
                    ApVendor::Aerohive => "wlan.vs.aerohive.hostname",
                    ApVendor::Alcatel => "wlan.vs.alcatel.apname",
                    ApVendor::Arista => "wlan.vs.arista.ap_name",
                    ApVendor::Aruba => "wlan.vs.aruba.ap_name",
                    ApVendor::Cisco => "wlan.cisco.ccx1.name",
                    ApVendor::Extreme => "wlan.vs.extreme.ap_name",
                    ApVendor::Fortinet => "wlan.vs.fortinet.system.ap_name",
                    ApVendor::Mist => "wlan.vs.mist.apname",
                    ApVendor::Ruckus => "wlan.vs.ruckus.apname",
                };
                f.add(field, String::from_utf8_lossy(&ap.name));
                if let Some(clients) = ap.clients {
                    f.add("wlan.cisco.ccx1.clients", clients);
                }
            }
            Data::OweTransition(owe) => f.mac("wlan.wfa.ie.owe.bssid", owe.bssid),
            Data::HtCapabilities(ht) => {
                f.add("wlan.ht.capabilities", ht.info);
                let names = ["0to7", "8to15", "16to23", "24to31"];
                for (name, mask) in names.iter().zip(ht.rx_mcs.to_le_bytes()) {
                    f.add(&format!("wlan.ht.mcsset.rxbitmask.{name}"), mask);
                }
            }
            Data::HtOperation(ht) => {
                f.add("wlan.ht.info.primarychannel", ht.primary_channel);
                f.add(
                    "wlan.ht.info.secchanoffset",
                    match ht.secondary {
                        SecondaryChannel::None => 0,
                        SecondaryChannel::Above => 1,
                        SecondaryChannel::Below => 3,
                    },
                );
                f.flag("wlan.ht.info.chanwidth", ht.any_width);
                f.add("wlan.ht.info.chan_center_freq_seg_2", ht.center_segment_2);
            }
            Data::VhtCapabilities(vht) => {
                f.add("wlan.vht.capabilities", vht.info);
                f.mcs(
                    |n| format!("wlan.vht.mcsset.rxmcsmap.ss{n}"),
                    &vht.rx,
                    [7, 8, 9],
                );
                f.mcs(
                    |n| format!("wlan.vht.mcsset.txmcsmap.ss{n}"),
                    &vht.tx,
                    [7, 8, 9],
                );
            }
            Data::VhtOperation(vht) => {
                f.add("wlan.vht.op.channelwidth", vht.channel.width);
                f.add("wlan.vht.op.channelcenter0", vht.channel.center_segment_0);
                f.add("wlan.vht.op.channelcenter1", vht.channel.center_segment_1);
            }
            Data::HeCapabilities(he) => {
                let prefix = "wlan.ext_tag.he_phy_cap.chan_width_set";
                f.flag(
                    &format!("{prefix}.40mhz_in_2_4ghz"),
                    he.supports_40mhz_in_2ghz(),
                );
                f.flag(&format!("{prefix}.40_80_in_5ghz"), he.supports_80mhz());
                f.flag(&format!("{prefix}.160_in_5ghz"), he.supports_160mhz());
                let mut maps = vec![("80", he.rx_80, he.tx_80)];
                maps.extend(he.mcs_160.map(|(rx, tx)| ("160", rx, tx)));
                maps.extend(he.mcs_80_80.map(|(rx, tx)| ("80p80", rx, tx)));
                for (width, rx, tx) in maps {
                    let name = |way: &'static str| {
                        move |n| format!("wlan.ext_tag.he_mcs_map.max_he_mcs_{width}_{way}_{n}_ss")
                    };
                    f.mcs(name("rx"), &rx, [7, 9, 11]);
                    f.mcs(name("tx"), &tx, [7, 9, 11]);
                }
            }
            Data::HeOperation(he) => {
                f.flag(
                    "wlan.ext_tag.bss_color_information.bss_color_disabled",
                    he.bss_color.is_none(),
                );
                if let Some(six) = &he.six_ghz {
                    let prefix = "wlan.ext_tag.he_operation.6ghz";
                    f.add(&format!("{prefix}.primary_channel"), six.primary_channel);
                    f.add(
                        &format!("{prefix}.control.channel_width"),
                        six.channel.width,
                    );
                    f.add(&format!("{prefix}.control.regulatory_info"), six.regulatory);
                    f.add(
                        &format!("{prefix}.chan_center_freq_seg_0"),
                        six.channel.center_segment_0,
                    );
                    f.add(
                        &format!("{prefix}.chan_center_freq_seg_1"),
                        six.channel.center_segment_1,
                    );
                    f.add(&format!("{prefix}.minimum_rate"), six.minimum_rate_mbps);
                }
            }
            Data::EhtOperation(eht) => {
                let prefix = "wlan.eht.eht_operation_information";
                if let Some(channel) = eht.channel {
                    f.add(&format!("{prefix}.control.channel_width"), channel.width);
                    f.add(&format!("{prefix}.ccfs0"), channel.center_segment_0);
                    f.add(&format!("{prefix}.ccfs1"), channel.center_segment_1);
                }
                if let Some(value) = eht.disabled_subchannels {
                    f.add(&format!("{prefix}.disabled_subchannel_bitmap"), value);
                }
            }
            Data::EhtCapabilities(eht) => {
                let Some(he) = &he else { continue };
                for (name, width) in [("le_80", 80), ("160", 160), ("320", 320)] {
                    let Some((rx, tx)) = eht.mcs(he, width) else {
                        continue;
                    };
                    for (way, map) in [("rx", rx), ("tx", tx)] {
                        for (range, lowest) in [("0_9", 9), ("10_11", 11), ("12_13", 13)] {
                            let streams = map.0.iter().filter(|m| m.is_some_and(|m| m >= lowest));
                            f.add(
                                &format!("wlan.eht.supported_eht_mcs_bss_set.{name}.{way}_max_nss_supports_eht_mcs_{range}"),
                                streams.count(),
                            );
                        }
                    }
                }
            }
            Data::MultiLink(link) if link.kind == MultiLinkKind::Basic => {
                let prefix = "wlan.eht.multi_link.common_info";
                if let Some(value) = link.mld_address {
                    f.mac(&format!("{prefix}.mld_mac_address"), value);
                }
                if let Some(value) = link.link_id {
                    f.add(&format!("{prefix}.link_id_subfield.link_id"), value);
                }
                if let Some(value) = link.emlsr {
                    f.flag(&format!("{prefix}.eml_capabilities.emlsr_support"), value);
                }
                if let Some(value) = link.max_simultaneous_links {
                    f.add(
                        &format!("{prefix}.mld_capabilities.max_simultaneous_links"),
                        value - 1,
                    );
                }
                let prefix = "wlan.eht.multi_link.sta_profile.sta_control";
                for profile in &link.links {
                    f.add(&format!("{prefix}.link_id"), profile.link_id);
                    f.flag(&format!("{prefix}.complete_profile"), profile.complete);
                    if let Some(value) = profile.address {
                        f.mac(&format!("{prefix}.sta_info.sta_mac_addr"), value);
                    }
                }
            }
            Data::MobilityDomain(domain) => {
                f.add("wlan.mobility_domain.mdid", domain.id);
                f.flag("wlan.mobility_domain.ft_capab.ft_over_ds", domain.over_ds);
            }
            Data::RmCapabilities(rm) => f.flag("wlan.rmcap.b1", rm.neighbor_report()),
            Data::ExtendedCapabilities(ext) => {
                f.flag("wlan.extcap.b19", ext.bss_transition());
            }
            Data::ReducedNeighborReport(report) => {
                for channel in &report.0 {
                    f.add(
                        "wlan.rnr.tbtt_info.operating_class",
                        channel.operating_class,
                    );
                    f.add("wlan.rnr.tbtt_info.channel_num", channel.channel);
                    for neighbor in &channel.neighbors {
                        if let Some(value) = neighbor.bssid {
                            f.mac("wlan.rnr.tbtt_info.bssid", value);
                        }
                        if let Some(value) = neighbor.short_ssid {
                            f.add("wlan.rnr.tbtt_info.sh_ssid", value);
                        }
                        if let Some(value) = neighbor.link_id {
                            f.add("wlan.rnr.tbtt_info.mld_parameters.link_id", value);
                        }
                    }
                }
            }
            Data::MultipleBssid(group) => {
                f.add("wlan.multiple_bssid", group.max_indicator);
                for network in &group.networks {
                    if let Some(value) = network.index {
                        f.add("wlan.multiple_bssid_index.bssid_index", value);
                    }
                    if let Some(ssid) = &network.ssid {
                        add_ssid(&mut f, ssid, 0);
                    }
                }
            }
            _ => {}
        }
    }
    f
}

fn add_rates(f: &mut Fields, name: &str, rates: &[Rate]) {
    for rate in rates {
        f.add(
            name,
            match *rate {
                Rate::Legacy { half_mbps, basic } => half_mbps | u8::from(basic) << 7,
                Rate::Requires(selector) => selector | 0x80,
            },
        );
    }
}

fn add_ssid(f: &mut Fields, ssid: &Ssid, hidden_len: usize) {
    let bytes = match ssid {
        Ssid::Name(name) => name.clone(),
        Ssid::Hidden => vec![0; hidden_len],
    };
    f.add(
        "wlan.ssid",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(),
    );
}
