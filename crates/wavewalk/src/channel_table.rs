// SPDX-License-Identifier: GPL-3.0-or-later

//! The view with one row per channel, and the quietest one.

use std::fmt::Write;

use gtk::{pango, prelude::*};
use wavewalk_core::{ChannelUse, NoSuggestion, Suggestion};
use wavewalk_ie::Band;

use crate::{
    cards::{Items, children, set_text, text},
    row::NOT_REPORTED,
};

/// Fewer names than this fit into a cell. The tooltip lists more.
const MAX_NAMES: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Channel,
    OnIt,
    Overlapping,
    Strongest,
    Reported,
    Stations,
    Measured,
    Beacons,
    Networks,
}

impl Column {
    const ALL: [Self; 9] = [
        Self::Channel,
        Self::OnIt,
        Self::Overlapping,
        Self::Strongest,
        Self::Reported,
        Self::Stations,
        Self::Measured,
        Self::Beacons,
        Self::Networks,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Channel => "Channel",
            Self::OnIt => "Networks",
            Self::Overlapping => "Overlapping",
            Self::Strongest => "Strongest (dBm)",
            Self::Reported => "Reported by AP",
            Self::Stations => "Stations",
            Self::Measured => "Measured by Adapter",
            Self::Beacons => "Beacons (Estimate)",
            Self::Networks => "Networks on or over It",
        }
    }

    fn is_numeric(self) -> bool {
        matches!(
            self,
            Self::OnIt | Self::Overlapping | Self::Strongest | Self::Stations
        )
    }
}

/// The texts of one channel.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    number: u32,
    band: Band,
    is_quietest: bool,
    notes: Vec<&'static str>,
    on_it: usize,
    overlapping: usize,
    /// Includes the antenna offset.
    strongest: Option<String>,
    /// From 0 to 1.
    reported: Option<f64>,
    reported_by: String,
    stations: Option<u16>,
    measured: Option<f64>,
    beacons: Option<f64>,
    beacons_missing: usize,
    networks: String,
    all_networks: String,
}

impl Line {
    fn new(channel: &ChannelUse, quietest: Option<u32>, offset_db: f64) -> Self {
        let mut notes = Vec::new();
        if channel.is_allowed() == Some(false) {
            notes.push("not allowed here");
        }
        if channel.has_radar() {
            notes.push("radar");
        }
        if channel.is_preferred_scanning() {
            notes.push("PSC");
        }
        let dbm = |dbm: f64| format!("{:.0}", dbm + offset_db).replace('-', "−");
        let mut names: Vec<&str> = Vec::new();
        for occupant in &channel.occupants {
            if !names.contains(&occupant.name.as_str()) {
                names.push(&occupant.name);
            }
        }
        let mut all_networks = String::new();
        for occupant in channel.occupants.iter().take(MAX_NAMES) {
            let how = if occupant.is_primary {
                "on it"
            } else {
                "overlaps"
            };
            let signal = occupant
                .dbm
                .map_or("signal not in dBm".into(), |d| format!("{} dBm", dbm(d)));
            // Writing to a string cannot fail.
            let _ = writeln!(all_networks, "{}, {signal}, {how}", occupant.name);
        }
        let more = channel.occupants.len().saturating_sub(MAX_NAMES);
        if more > 0 {
            let _ = write!(all_networks, "and {more} more");
        }
        let reported = channel.reported();
        let beacons = channel.beacons();
        Self {
            number: channel.number,
            band: channel.band,
            is_quietest: quietest == Some(channel.frequency_mhz),
            notes,
            on_it: channel.on_it(),
            overlapping: channel.overlapping(),
            strongest: channel.strongest().and_then(|o| o.dbm).map(dbm),
            reported: reported.as_ref().map(|r| r.share),
            stations: reported.as_ref().and_then(|r| r.stations),
            reported_by: reported.map(|r| r.by).unwrap_or_default(),
            measured: channel.measured.map(|m| m.share),
            beacons: beacons.map(|b| b.share),
            beacons_missing: beacons.map_or(0, |b| b.missing),
            networks: names.join(", "),
            all_networks: all_networks.trim_end().to_owned(),
        }
    }

    fn channel(&self) -> String {
        match self.notes.as_slice() {
            [] => self.number.to_string(),
            notes => format!("{} ({})", self.number, notes.join(", ")),
        }
    }

    /// `None` if it is not reported.
    fn text(&self, column: Column) -> Option<String> {
        match column {
            Column::Channel => Some(self.channel()),
            Column::OnIt => Some(self.on_it.to_string()),
            Column::Overlapping => Some(self.overlapping.to_string()),
            // Without networks, there is nothing to report.
            Column::Strongest if self.on_it + self.overlapping == 0 => Some("None".into()),
            Column::Strongest => self.strongest.clone(),
            Column::Reported => self.reported.map(percent),
            Column::Stations => self.stations.map(|n| n.to_string()),
            Column::Measured => self.measured.map(percent),
            Column::Beacons if self.on_it == 0 => Some("None".into()),
            Column::Beacons => self.beacons.map(|share| match self.beacons_missing {
                0 => format!("{:.1} %", share * 100.0),
                // The others need time, too.
                _ => format!("over {:.1} %", share * 100.0),
            }),
            Column::Networks => Some(self.networks.clone()),
        }
    }

    fn tooltip(&self, column: Column) -> Option<String> {
        match column {
            Column::Channel if self.number > 0 => Some(format!("Channel {} in {}", self.number, self.band)),
            Column::Reported => self.reported.map(|_| {
                format!(
                    "The highest value that an access point on this channel reports. It comes from {}.",
                    self.reported_by
                )
            }),
            Column::Stations => self
                .stations
                .map(|_| format!("Devices connected to {}, as it reports.", self.reported_by)),
            Column::Measured => self.measured.map(|_| {
                "The adapter was listening here and found the channel busy for this part of the time."
                    .into()
            }),
            Column::Beacons => self.beacons.map(|_| match self.beacons_missing {
                0 => "Estimated from size, rate and interval of the beacons.".into(),
                n => format!(
                    "Estimated from size, rate and interval of the beacons. {n} of {} networks \
                     do not tell enough.",
                    self.on_it
                ),
            }),
            Column::Networks => Some(self.all_networks.clone()).filter(|t| !t.is_empty()),
            _ => None,
        }
    }
}

fn percent(share: f64) -> String {
    format!("{:.0} %", share * 100.0)
}

pub struct ChannelTable {
    widget: gtk::Box,
    suggestion: gtk::Label,
    reasons: gtk::Label,
    lines: Items<Line>,
}

impl ChannelTable {
    /// `bands` chooses the band.
    pub fn new(bands: &gtk::Box) -> Self {
        let title = text(&["heading"]);
        title.set_text("Channel Use");
        let suggestion = text(&["heading"]);
        let reasons = text(&["dim-label"]);
        let line = gtk::Box::builder().spacing(12).build();
        line.append(&title);
        line.append(bands);
        suggestion.set_hexpand(true);
        line.append(&suggestion);

        let lines = Items::<Line>::new();
        let view = gtk::ColumnView::builder()
            .model(&gtk::NoSelection::new(Some(lines.store.clone())))
            .show_row_separators(true)
            .css_classes(["data-table"])
            .build();
        for column in Column::ALL {
            let factory = lines.factory(
                move || create(column),
                move |cell, line| render(column, cell, line),
            );
            let widget = gtk::ColumnViewColumn::builder()
                .title(column.title())
                .factory(&factory)
                .resizable(true)
                .expand(column == Column::Networks)
                .build();
            view.append_column(&widget);
        }
        // Otherwise, Tab would stop at every single row.
        view.set_tab_behavior(gtk::ListTabBehavior::Item);
        view.update_property(&[gtk::accessible::Property::Label("Channels")]);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .min_content_height(120)
            .build();
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .build();
        widget.append(&line);
        widget.append(&reasons);
        widget.append(&scroller);
        Self {
            widget,
            suggestion,
            reasons,
            lines,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    pub fn show(
        &self,
        band: Band,
        table: &[ChannelUse],
        quietest: &Result<Suggestion, NoSuggestion>,
        offset_db: f64,
    ) {
        let (title, reasons) = describe(band, quietest, offset_db);
        set_text(&self.suggestion, &title);
        set_text(&self.reasons, &reasons);
        let best = quietest.as_ref().ok().map(|s| s.frequency_mhz);
        let lines: Vec<_> = table
            .iter()
            .map(|channel| Line::new(channel, best, offset_db))
            .collect();
        self.lines.set(lines, |line| (line.band, line.number));
    }
}

/// The suggestion and why.
fn describe(
    band: Band,
    quietest: &Result<Suggestion, NoSuggestion>,
    offset_db: f64,
) -> (String, String) {
    match quietest {
        Ok(best) => {
            let title = format!("Quietest: channel {}", best.number);
            let mut reasons = vec![format!("{}.", best.quietness.describe(offset_db))];
            reasons.extend(best.reasons.iter().cloned());
            reasons.push("This applies to this place and time only.".into());
            (title, reasons.join(" "))
        }
        Err(why) => ("No suggestion".into(), why.reason(band)),
    }
}

/// The short form for the channel graph.
pub fn summary(band: Band, quietest: &Result<Suggestion, NoSuggestion>) -> String {
    match quietest {
        Ok(best) => format!("Quietest here and now: channel {} in {band}", best.number),
        Err(_) => String::new(),
    }
}

fn create(column: Column) -> gtk::Widget {
    let label = gtk::Label::builder()
        .xalign(if column.is_numeric() { 1.0 } else { 0.0 })
        .single_line_mode(true)
        .css_classes(["numeric"])
        .build();
    let widget: gtk::Widget = match column {
        Column::Channel => {
            let tag = gtk::Label::builder()
                .label("Quietest")
                .css_classes(["success", "caption-heading"])
                .build();
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&label);
            content.append(&tag);
            content.upcast()
        }
        Column::Reported | Column::Measured => {
            let bar = gtk::LevelBar::builder()
                .width_request(48)
                .valign(gtk::Align::Center)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            for offset in ["low", "high", "full"] {
                bar.remove_offset_value(Some(offset));
            }
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&bar);
            content.append(&label);
            content.upcast()
        }
        Column::Networks => {
            label.set_ellipsize(pango::EllipsizeMode::End);
            label.upcast()
        }
        _ => label.upcast(),
    };
    widget
}

fn render(column: Column, cell: &gtk::Widget, line: &Line) {
    let label = match cell.downcast_ref::<gtk::Label>() {
        Some(label) => Some(label.clone()),
        None => children(cell).find_map(|child| child.downcast().ok()),
    };
    let Some(label) = label else { return };
    match column {
        Column::Channel => {
            if let Some(tag) = cell.last_child() {
                tag.set_visible(line.is_quietest);
            }
            if line.is_quietest {
                label.add_css_class("heading");
            } else {
                label.remove_css_class("heading");
            }
        }
        Column::Reported | Column::Measured => {
            let share = match column {
                Column::Reported => line.reported,
                _ => line.measured,
            };
            if let Some(bar) = cell.first_child().and_downcast::<gtk::LevelBar>() {
                // Not visible: an empty bar looks like 0 %.
                bar.set_visible(share.is_some());
                bar.set_value(share.unwrap_or(0.0));
            }
        }
        _ => {}
    }
    let text = line.text(column);
    if text.is_some() {
        label.remove_css_class("dim-label");
    } else {
        label.add_css_class("dim-label");
    }
    let text = text.unwrap_or_else(|| NOT_REPORTED.into());
    if label.text() != text {
        // Never markup: names are chosen by strangers.
        label.set_text(&text);
    }
    let tooltip = line.tooltip(column);
    if cell.tooltip_text().map(String::from) != tooltip {
        // Plain text, too.
        cell.set_tooltip_text(tooltip.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::row::tests::row;
    use std::collections::BTreeMap;
    use wavewalk_core::{Situation, Thresholds};

    #[test]
    fn missing_values_are_not_zero() {
        let mut quiet = row(1, "Quiet", -50);
        quiet.utilization = Some(0);
        quiet.stations = Some(0);
        quiet.beacon_airtime = Some(0.0042);
        let silent = row(2, "<b>Silent</b>", -60);
        let rows = [quiet, silent];
        let thresholds = Thresholds::default();
        let measured = BTreeMap::new();
        let situation = Situation {
            rows: &rows,
            measured: &measured,
            rules: None,
            is_scanned: true,
            thresholds: &thresholds,
            offset_db: 3.0,
        };
        let table = situation.channel_table(Band::Ghz5);
        let texts = |number: u32| {
            let channel = table.iter().find(|c| c.number == number).unwrap();
            let line = Line::new(channel, None, 3.0);
            Column::ALL.map(|c| line.text(c).unwrap_or_else(|| NOT_REPORTED.into()))
        };
        let used = rows[0].channel_number().unwrap();
        let expected = [
            &used.to_string(),
            "2",
            "0",
            "−47",
            "0 %",
            "0",
            NOT_REPORTED,
            "over 0.4 %",
            "Quiet, <b>Silent</b>",
        ];
        assert_eq!(texts(used), expected);
        let none = [
            "165",
            "0",
            "0",
            "None",
            NOT_REPORTED,
            NOT_REPORTED,
            NOT_REPORTED,
            "None",
            "",
        ];
        assert_eq!(texts(165), none);

        let quietest = situation.quietest(Band::Ghz5);
        let (title, reason) = describe(Band::Ghz5, &quietest, 0.0);
        assert_eq!(title, "No suggestion");
        assert!(reason.contains("without a live adapter"));
        assert_eq!(summary(Band::Ghz5, &quietest), "");
    }
}
