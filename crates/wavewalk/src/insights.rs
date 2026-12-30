// SPDX-License-Identifier: GPL-3.0-or-later

//! The view with everything that could be better, as cards.

use gtk::prelude::*;
use wavewalk_core::{Insight, Severity};

use crate::cards::{Items, children, labels, set_text, text, title_line};

pub struct Insights {
    widget: gtk::Box,
    note: gtk::Label,
    scroller: gtk::ScrolledWindow,
    cards: Items<Insight>,
}

impl Insights {
    pub fn new() -> Self {
        let title = text(&["heading"]);
        title.set_text("Insights");
        let note = text(&["dim-label"]);
        let cards = Items::<Insight>::new();
        let grid = gtk::GridView::builder()
            .model(&gtk::NoSelection::new(Some(cards.store.clone())))
            .factory(&cards.factory(create, render))
            .min_columns(1)
            .max_columns(4)
            .css_classes(["cards"])
            .build();
        grid.update_property(&[gtk::accessible::Property::Label("Insights")]);
        let scroller = gtk::ScrolledWindow::builder()
            .child(&grid)
            .vexpand(true)
            .min_content_height(120)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 6);
        widget.append(&title_line(&title, &note));
        widget.append(&scroller);
        Self {
            widget,
            note,
            scroller,
            cards,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    /// `is_filtered` tells that the table shows only some networks.
    pub fn show(&self, insights: Vec<Insight>, networks: usize, is_filtered: bool) {
        let mut note = summary(&insights, networks);
        if is_filtered {
            note.push_str(" Filters do not apply here.");
        }
        set_text(&self.note, &note);
        self.scroller.set_visible(!insights.is_empty());
        self.cards.set(insights, |i| (i.rule, i.bssid));
    }
}

fn summary(insights: &[Insight], networks: usize) -> String {
    if networks == 0 {
        return "There are no networks to look at.".into();
    }
    if insights.is_empty() {
        // Values that are missing cannot raise an insight.
        return "Nothing to improve was found in what the networks report.".into();
    }
    let counts = [Severity::High, Severity::Medium, Severity::Low].map(|severity| {
        let count = insights.iter().filter(|i| i.severity == severity).count();
        (count > 0).then(|| format!("{count} {}", severity.name().to_lowercase()))
    });
    let counts: Vec<_> = counts.into_iter().flatten().collect();
    format!("By severity: {}.", counts.join(", "))
}

fn create() -> gtk::Widget {
    let title = text(&["heading"]);
    title.set_hexpand(true);
    let severity = gtk::Label::builder()
        .valign(gtk::Align::Start)
        .css_classes(["caption-heading"])
        .build();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    line.append(&title);
    line.append(&severity);
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .valign(gtk::Align::Fill)
        .css_classes(["card", "insight"])
        .build();
    card.append(&line);
    for class in ["dim-label", "body"] {
        let label = text(&[class]);
        // The grid gives all columns the same width, from this on.
        label.set_width_chars(30);
        label.set_max_width_chars(30);
        card.append(&label);
    }
    card.upcast()
}

fn render(card: &gtk::Widget, insight: &Insight) {
    if let Some(line) = children(card).next()
        && let [title, severity] = labels(&line).as_slice()
    {
        set_text(title, &insight.title);
        set_text(severity, insight.severity.name());
        for (class, of) in [
            ("error", Severity::High),
            ("warning", Severity::Medium),
            ("dim-label", Severity::Low),
        ] {
            if insight.severity == of {
                severity.add_css_class(class);
            } else {
                severity.remove_css_class(class);
            }
        }
    }
    if let [evidence, advice] = labels(card).as_slice() {
        set_text(evidence, &insight.evidence);
        set_text(advice, &insight.advice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavewalk_core::{Bssid, InsightRule};

    #[test]
    fn summaries() {
        let insight = |rule: InsightRule| Insight {
            rule,
            severity: rule.severity(),
            bssid: Bssid([0; 6]),
            title: String::new(),
            evidence: String::new(),
            advice: String::new(),
        };
        let some = [InsightRule::Security, InsightRule::OldRates].map(insight);
        assert_eq!(summary(&some, 4), "By severity: 1 high, 1 low.");
        assert!(summary(&[], 4).starts_with("Nothing to improve"));
        assert!(summary(&[], 0).starts_with("There are no networks"));
    }
}
