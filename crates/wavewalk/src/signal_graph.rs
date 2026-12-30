// SPDX-License-Identifier: GPL-3.0-or-later

//! Signal over time.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime},
};

use adw::prelude::*;
use gtk::cairo;

use crate::{
    draw, palette,
    plot::{Axis, dbm_range, segments, spread, thin_out},
    row,
};

/// Lines of one color differ by their dashes: one color stands for one name.
const DASHES: [&[f64]; 5] = [
    &[],
    &[7.0, 4.0],
    &[2.0, 3.0],
    &[9.0, 3.0, 2.0, 3.0],
    &[14.0, 4.0],
];
const LABEL_WIDTH: f64 = 170.0;

pub struct Line {
    pub label: String,
    pub color: usize,
    pub is_bold: bool,
    /// Oldest first, in dBm as reported.
    pub samples: Vec<(SystemTime, Option<f64>)>,
}

pub struct Data {
    pub lines: Vec<Line>,
    /// The right edge.
    pub end: SystemTime,
    pub end_label: String,
    /// The right edge is the present.
    pub is_live: bool,
    /// `None` shows everything.
    pub span: Option<Duration>,
    /// Nothing heard for longer than this breaks a line.
    pub gap: Duration,
    pub offset_db: f64,
}

pub struct SignalGraph {
    area: gtk::DrawingArea,
    data: Rc<RefCell<Data>>,
}

impl SignalGraph {
    pub fn new() -> Self {
        let data = Rc::new(RefCell::new(Data {
            lines: Vec::new(),
            end: SystemTime::UNIX_EPOCH,
            end_label: String::new(),
            is_live: false,
            span: None,
            gap: Duration::MAX,
            offset_db: 0.0,
        }));
        let area = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .content_height(140)
            .accessible_role(gtk::AccessibleRole::Img)
            .build();
        area.set_draw_func({
            let data = data.clone();
            move |area, cr, width, height| {
                // Cairo keeps an error in the context. There is nobody to tell.
                let _ = draw(area, cr, (width.into(), height.into()), &data.borrow());
            }
        });
        Self { area, data }
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    pub fn set(&self, data: Data) {
        let texts: Vec<_> = data
            .lines
            .iter()
            .map(|line| {
                let last = line.samples.last().and_then(|(_, dbm)| *dbm);
                let value = last.map_or(row::NOT_REPORTED.into(), |v| {
                    format!("{} dBm", row::number(v + data.offset_db))
                });
                format!("{}: {value}", line.label)
            })
            .collect();
        let description = format!("Signal over time. Latest values: {}", texts.join("; "));
        self.area
            .update_property(&[gtk::accessible::Property::Label(&description)]);
        self.data.replace(data);
        self.area.queue_draw();
    }

    /// Moves the right edge without new data.
    pub fn set_end(&self, end: SystemTime) {
        self.data.borrow_mut().end = end;
        self.area.queue_draw();
    }
}

fn draw(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    (width, height): (f64, f64),
    data: &Data,
) -> Result<(), cairo::Error> {
    let foreground = area.color();
    let dark = adw::StyleManager::for_display(&area.display()).is_dark();
    let offset = data.offset_db;

    let lines: Vec<_> = data
        .lines
        .iter()
        .map(|line| {
            let samples = line
                .samples
                .iter()
                .map(|(at, v)| (*at, v.map(|v| v + offset)));
            segments(samples, data.end, data.gap)
        })
        .collect();
    let first = lines
        .iter()
        .filter_map(|l| Some(l.first()?.first()?.0))
        .fold(0.0, f64::min);
    let span = data.span.map_or(-first, |s| s.as_secs_f64()).max(1.0);
    let is_shown = |x: &f64| *x >= -span;
    let shown = lines.iter().flatten().flatten().filter(|p| is_shown(&p.0));
    let (low, high) = dbm_range(shown.map(|p| p.1));

    let label_width = LABEL_WIDTH.min(width / 4.0);
    let x = Axis {
        from: -span,
        to: 0.0,
        from_px: 44.0,
        to_px: (width - label_width - 12.0).max(45.0),
    };
    let y = Axis {
        from: low,
        to: high,
        from_px: (height - 24.0).max(11.0),
        to_px: 10.0,
    };
    draw::dbm_grid(area, cr, &y, (x.from_px, x.to_px))?;

    draw::set_color(cr, foreground, 0.7);
    let start_label = format!(
        "{} {}",
        duration(Duration::from_secs_f64(span)),
        if data.is_live { "ago" } else { "earlier" }
    );
    draw::show(
        cr,
        &draw::text(area, &start_label, false),
        x.from_px,
        y.from_px + 5.0,
    );
    let end_label = draw::text(area, &data.end_label, false);
    let end_x = x.to_px - draw::size(&end_label).0;
    draw::show(cr, &end_label, end_x, y.from_px + 5.0);

    cr.save()?;
    cr.rectangle(x.from_px, 0.0, x.to_px - x.from_px + 3.0, height);
    cr.clip();
    let mut used = [0usize; 16];
    for (line, segments) in data.lines.iter().zip(&lines) {
        let dash = used.get_mut(line.color).map_or(0, |count| {
            *count += 1;
            *count - 1
        });
        let dash = DASHES.get(dash % DASHES.len()).copied().unwrap_or_default();
        draw::set_color(cr, palette::color(line.color, dark), 1.0);
        let thickness = if line.is_bold { 3.0 } else { 1.5 };
        cr.set_line_width(thickness);
        for segment in segments {
            // One point before the edge, so that the line enters from there.
            let from = segment
                .partition_point(|p| !is_shown(&p.0))
                .saturating_sub(1);
            let points: Vec<_> = segment
                .iter()
                .skip(from)
                .map(|(at, dbm)| (x.px(*at), y.px_clamped(*dbm)))
                .collect();
            if let [(px, py)] = points.as_slice() {
                cr.arc(*px, *py, thickness, 0.0, std::f64::consts::TAU);
                cr.fill()?;
                continue;
            }
            cr.set_dash(dash, 0.0);
            for (px, py) in thin_out(&points) {
                cr.line_to(px, py);
            }
            cr.stroke()?;
        }
        cr.set_dash(&[], 0.0);
    }
    cr.restore()?;

    // The labels stand next to the ends of the lines, bold ones first.
    let mut labels: Vec<_> = data
        .lines
        .iter()
        .zip(&lines)
        .filter_map(|(line, segments)| {
            let (at, dbm) = segments.last()?.last()?;
            is_shown(at).then(|| (line, y.px_clamped(*dbm)))
        })
        .collect();
    labels.sort_by_key(|(line, _)| !line.is_bold);
    let line_height = draw::size(&draw::text(area, "X", true)).1;
    let wanted: Vec<_> = labels.iter().map(|(_, y)| *y).collect();
    let places = spread(&wanted, line_height, 0.0, height);
    for ((line, _), place) in labels.iter().zip(places) {
        let Some(place) = place else { continue };
        let label = draw::text(area, &line.label, line.is_bold);
        draw::shorten(&label, label_width);
        draw::set_color(cr, palette::color(line.color, dark), 1.0);
        draw::show(cr, &label, x.to_px + 8.0, place - line_height / 2.0);
    }
    Ok(())
}

fn duration(d: Duration) -> String {
    let plural = |n: u64, unit: &str| match n {
        1 => format!("1 {unit}"),
        n => format!("{n} {unit}s"),
    };
    match d.as_secs() {
        s @ 0..120 if s % 60 != 0 || s == 0 => plural(s, "second"),
        s @ 0..5400 => plural(s / 60, "minute"),
        s => plural((s + 1800) / 3600, "hour"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let text = |s| duration(Duration::from_secs(s));
        assert_eq!(
            [
                text(1),
                text(60),
                text(90),
                text(600),
                text(3600),
                text(7200)
            ],
            [
                "1 second",
                "1 minute",
                "90 seconds",
                "10 minutes",
                "60 minutes",
                "2 hours"
            ]
        );
    }
}
