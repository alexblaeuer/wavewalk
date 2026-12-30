// SPDX-License-Identifier: GPL-3.0-or-later

//! The view with the check of the user's own networks.

use std::cell::RefCell;

use adw::prelude::*;
use wavewalk_core::{Finding, Outcome, Report};

use crate::cards::{labels, set_text, text, title_line};

pub struct MyNetwork {
    widget: gtk::Stack,
    title: gtk::Label,
    note: gtk::Label,
    columns: Vec<Column>,
    status: adw::StatusPage,
    /// Marks the connected network with one click.
    offer: gtk::Button,
}

struct Column {
    outcome: Outcome,
    count: gtk::Label,
    list: gtk::Box,
    findings: RefCell<Vec<gtk::Box>>,
    nothing: gtk::Label,
}

/// Why there is no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Empty {
    /// Nothing is marked. The name is that of the connected network.
    NotMarked { connected: Option<String> },
    /// The marked networks are not here.
    NotFound,
}

impl MyNetwork {
    pub fn new() -> Self {
        let title = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .width_chars(12)
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        let note = text(&["dim-label"]);
        note.set_hexpand(true);
        let line = title_line(&title, &note);
        line.append(
            &gtk::Button::builder()
                .label("Choose Networks…")
                .action_name("win.own-networks")
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build(),
        );
        let flow = gtk::FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(4)
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(12)
            .row_spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(12)
            .valign(gtk::Align::Start)
            .build();
        let columns: Vec<_> = Outcome::ALL.into_iter().map(Column::new).collect();
        for column in &columns {
            let child = gtk::FlowBoxChild::builder()
                .child(&column.card())
                .focusable(false)
                .build();
            flow.append(&child);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .child(&flow)
            .vexpand(true)
            .min_content_height(120)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let report = gtk::Box::new(gtk::Orientation::Vertical, 6);
        report.append(&line);
        report.append(&scroller);

        let offer = gtk::Button::builder()
            .action_name("win.mark-connected")
            .css_classes(["pill", "suggested-action"])
            .build();
        let choose = gtk::Button::builder()
            .label("Choose Networks…")
            .action_name("win.own-networks")
            .css_classes(["pill"])
            .build();
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .build();
        buttons.append(&offer);
        buttons.append(&choose);
        let status = adw::StatusPage::builder()
            .child(&buttons)
            .css_classes(["compact"])
            .build();
        let widget = gtk::Stack::new();
        widget.add_named(&report, Some("report"));
        widget.add_named(&status, Some("status"));
        Self {
            widget,
            title,
            note,
            columns,
            status,
            offer,
        }
    }

    pub fn widget(&self) -> &gtk::Stack {
        &self.widget
    }

    /// `names` are the marked networks.
    pub fn show(&self, names: &[String], report: &Report) {
        set_text(&self.title, &names.join(", "));
        set_text(&self.note, &summary(report));
        for column in &self.columns {
            let findings = report.findings.iter();
            column.fill(
                &findings
                    .filter(|f| f.outcome == column.outcome)
                    .collect::<Vec<_>>(),
            );
        }
        self.widget.set_visible_child_name("report");
    }

    pub fn show_empty(&self, why: &Empty) {
        let connected = match why {
            Empty::NotMarked { connected } => connected.as_deref(),
            Empty::NotFound => None,
        };
        let (title, description) = match why {
            Empty::NotMarked { .. } => (
                "Check Your Own Network",
                "Mark your network to see what works well, what could be faster and what needs \
                 fixing.",
            ),
            Empty::NotFound => (
                "Your Network Is Not Here",
                "None of the networks that you marked was found.",
            ),
        };
        self.status.set_title(title);
        self.status.set_description(Some(description));
        self.offer.set_visible(connected.is_some());
        if let Some(name) = connected {
            // A button takes the underscore as it is unless told otherwise.
            self.offer.set_label(&format!("Mark “{name}”"));
        }
        self.widget.set_visible_child_name("status");
    }
}

fn summary(report: &Report) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    format!(
        "{}, {}. Which radios belong together is a guess.",
        count(report.access_points, "access point", "access points"),
        count(report.radios, "radio network", "radio networks"),
    )
}

impl Column {
    fn new(outcome: Outcome) -> Self {
        let nothing = text(&["dim-label"]);
        nothing.set_text("Nothing");
        Self {
            outcome,
            count: gtk::Label::builder()
                .css_classes(["dim-label", "numeric"])
                .build(),
            list: gtk::Box::new(gtk::Orientation::Vertical, 12),
            findings: RefCell::default(),
            nothing,
        }
    }

    fn card(&self) -> gtk::Box {
        let (icon, class) = match self.outcome {
            Outcome::NeedsFixing => ("dialog-warning-symbolic", "error"),
            Outcome::CouldBeFaster => ("go-up-symbolic", "warning"),
            Outcome::WorksWell => ("emblem-ok-symbolic", "success"),
            Outcome::CouldNotCheck => ("list-remove-symbolic", "dim-label"),
        };
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.append(
            &gtk::Image::builder()
                .icon_name(icon)
                .css_classes([class])
                .build(),
        );
        header.append(
            &gtk::Label::builder()
                .label(self.outcome.name())
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["heading", class])
                .build(),
        );
        header.append(&self.count);
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .valign(gtk::Align::Start)
            .css_classes(["card", "insight"])
            .build();
        card.append(&header);
        card.append(&self.nothing);
        card.append(&self.list);
        card
    }

    /// Uses the widgets again, so that nothing jumps while somebody reads.
    fn fill(&self, findings: &[&Finding]) {
        let mut widgets = self.findings.borrow_mut();
        while widgets.len() > findings.len() {
            if let Some(widget) = widgets.pop() {
                self.list.remove(&widget);
            }
        }
        while widgets.len() < findings.len() {
            let widget = gtk::Box::new(gtk::Orientation::Vertical, 3);
            for class in ["heading", "caption", "dim-label", "body"] {
                let label = text(&[class]);
                // Room for four columns in the usual window.
                label.set_width_chars(22);
                label.set_max_width_chars(24);
                widget.append(&label);
            }
            self.list.append(&widget);
            widgets.push(widget);
        }
        for (widget, finding) in widgets.iter().zip(findings) {
            if let [title, places, evidence, advice] = labels(widget.upcast_ref()).as_slice() {
                set_text(title, &finding.title);
                set_text(places, &finding.access_points.join("\n"));
                set_text(evidence, &finding.evidence);
                set_text(advice, &finding.advice);
            }
        }
        self.nothing.set_visible(findings.is_empty());
        set_text(&self.count, &findings.len().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries() {
        let report = Report {
            access_points: 1,
            radios: 3,
            findings: Vec::new(),
        };
        assert_eq!(
            summary(&report),
            "1 access point, 3 radio networks. Which radios belong together is a guess."
        );
    }
}
