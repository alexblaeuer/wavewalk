// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing that both graphs share.

use gtk::{cairo, gdk::RGBA, pango, prelude::*};

use crate::{
    plot::{Axis, tick_step},
    row,
};

const FONT_SCALE: f64 = 0.85;

pub fn set_color(cr: &cairo::Context, color: RGBA, alpha: f64) {
    cr.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        alpha,
    );
}

/// A small text. Never markup: names are chosen by strangers.
pub fn text(area: &gtk::DrawingArea, text: &str, bold: bool) -> pango::Layout {
    let layout = area.create_pango_layout(Some(text));
    let attributes = pango::AttrList::new();
    attributes.insert(pango::AttrFloat::new_scale(FONT_SCALE));
    if bold {
        attributes.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
    }
    layout.set_attributes(Some(&attributes));
    layout
}

/// Cuts a text off at this width.
pub fn shorten(layout: &pango::Layout, width: f64) {
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_width(pango::units_from_double(width));
}

/// Width and height in pixels.
pub fn size(layout: &pango::Layout) -> (f64, f64) {
    let (width, height) = layout.pixel_size();
    (width.into(), height.into())
}

pub fn show(cr: &cairo::Context, layout: &pango::Layout, x: f64, y: f64) {
    cr.move_to(x, y);
    pangocairo::functions::show_layout(cr, layout);
}

/// Horizontal lines every 10 dB with their values at the left.
pub fn dbm_grid(
    area: &gtk::DrawingArea,
    cr: &cairo::Context,
    y: &Axis,
    (left, right): (f64, f64),
) -> Result<(), cairo::Error> {
    let foreground = area.color();
    cr.set_line_width(1.0);
    let label_height = size(&text(area, "0", false)).1;
    let step = tick_step((y.px(0.0) - y.px(10.0)).abs(), label_height);
    let mut dbm = y.from;
    let mut position = 0;
    while dbm <= y.to {
        // Half pixels give sharp lines.
        let line = y.px(dbm).round() + 0.5;
        set_color(cr, foreground, 0.12);
        cr.move_to(left, line);
        cr.line_to(right, line);
        cr.stroke()?;
        if position % step == 0 {
            let label = text(area, &row::number(dbm), false);
            let (width, height) = size(&label);
            set_color(cr, foreground, 0.7);
            show(cr, &label, left - width - 8.0, line - height / 2.0);
        }
        dbm += 10.0;
        position += 1;
    }
    Ok(())
}
