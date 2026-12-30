// SPDX-License-Identifier: GPL-3.0-or-later

//! The math behind the graphs. No drawing here, so that it can be tested.

use std::time::{Duration, SystemTime};

/// Maps values to pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub from: f64,
    pub to: f64,
    pub from_px: f64,
    pub to_px: f64,
}

impl Axis {
    pub fn px(&self, value: f64) -> f64 {
        let range = self.to - self.from;
        if range == 0.0 {
            return self.from_px;
        }
        self.from_px + (value - self.from) / range * (self.to_px - self.from_px)
    }

    /// Like [`Self::px`], but values outside end at the edge.
    pub fn px_clamped(&self, value: f64) -> f64 {
        let (low, high) = (self.from_px.min(self.to_px), self.from_px.max(self.to_px));
        self.px(value).clamp(low, high)
    }
}

/// The dBm range to show: steps of 10 that hold all values, and at least the
/// usual range, so that the axis rarely moves.
pub fn dbm_range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values
        .filter(|v| v.is_finite())
        .fold((-100.0, -40.0), |(low, high), value| {
            (
                low.min((value / 10.0).floor() * 10.0),
                high.max((value / 10.0).ceil() * 10.0),
            )
        })
}

/// One value of a line: seconds before the end of the graph (so never
/// positive) and dBm.
pub type Point = (f64, f64);

/// Splits a line where nothing was heard for longer than `gap`, so that it
/// does not claim values that nobody measured.
pub fn segments(
    samples: impl Iterator<Item = (SystemTime, Option<f64>)>,
    end: SystemTime,
    gap: Duration,
) -> Vec<Vec<Point>> {
    let mut segments: Vec<Vec<Point>> = Vec::new();
    let mut last: Option<SystemTime> = None;
    for (at, dbm) in samples {
        let Some(dbm) = dbm else {
            last = None;
            continue;
        };
        let point = (-seconds_between(at, end), dbm);
        let continues = last.is_some_and(|last| at.duration_since(last).unwrap_or_default() <= gap);
        match segments.last_mut() {
            Some(segment) if continues => segment.push(point),
            _ => segments.push(vec![point]),
        }
        last = Some(at);
    }
    segments
}

pub fn seconds_between(from: SystemTime, to: SystemTime) -> f64 {
    match to.duration_since(from) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// Thins out a line in pixels, sorted by x. For each column of pixels it keeps
/// the first, lowest, highest and last value, so no peak is lost.
pub fn thin_out(line: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for column in line.chunk_by(|a, b| a.0.floor() == b.0.floor()) {
        if column.len() <= 4 {
            out.extend(column);
            continue;
        }
        let y = |a: &&(f64, f64), b: &&(f64, f64)| a.1.total_cmp(&b.1);
        let kept = [
            column.first(),
            column.iter().min_by(y),
            column.iter().max_by(y),
            column.last(),
        ];
        out.extend(kept.into_iter().flatten());
    }
    out
}

/// Moves labels apart that would overlap. Takes their wanted centers, most
/// important first, and gives the final ones, or `None` where no room is left.
pub fn spread(wanted: &[f64], height: f64, from: f64, to: f64) -> Vec<Option<f64>> {
    let mut slots: Vec<(usize, f64)> = Vec::new();
    let mut room = to - from;
    for (index, y) in wanted.iter().enumerate() {
        if room < height {
            break;
        }
        room -= height;
        slots.push((index, *y));
    }
    slots.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut lowest = from + height / 2.0;
    for (_, y) in &mut slots {
        *y = y.max(lowest);
        lowest = *y + height;
    }
    let mut highest = to - height / 2.0;
    for (_, y) in slots.iter_mut().rev() {
        *y = y.min(highest);
        highest = *y - height;
    }
    let mut placed = vec![None; wanted.len()];
    for (index, y) in slots {
        if let Some(place) = placed.get_mut(index) {
            *place = Some(y);
        }
    }
    placed
}

/// Keeps labels that do not overlap an earlier one.
#[derive(Debug, Default)]
pub struct Occupied(Vec<[f64; 4]>);

impl Occupied {
    /// Takes the space if it is free.
    pub fn take(&mut self, x: f64, y: f64, width: f64, height: f64) -> bool {
        let is_free = self.0.iter().all(|[x2, y2, w2, h2]| {
            x >= x2 + w2 || *x2 >= x + width || y >= y2 + h2 || *y2 >= y + height
        });
        if is_free {
            self.0.push([x, y, width, height]);
        }
        is_free
    }
}

/// Every how many ticks a label fits.
pub fn tick_step(ticks_px: f64, label_px: f64) -> usize {
    [1, 2, 4, 8, 16]
        .into_iter()
        .find(|step| f64::from(*step) * ticks_px >= label_px)
        .map_or(32, |step| usize::try_from(step).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis() {
        // Upside down, as on the screen.
        let axis = Axis {
            from: -90.0,
            to: -40.0,
            from_px: 200.0,
            to_px: 0.0,
        };
        assert_eq!(axis.px(-90.0), 200.0);
        assert_eq!(axis.px(-65.0), 100.0);
        assert_eq!(axis.px_clamped(-20.0), 0.0);
        let empty = Axis { to: -90.0, ..axis };
        assert_eq!(empty.px(-10.0), 200.0);
    }

    #[test]
    fn range_grows_with_the_values() {
        assert_eq!(dbm_range([].into_iter()), (-100.0, -40.0));
        assert_eq!(dbm_range([-55.0, f64::NAN].into_iter()), (-100.0, -40.0));
        assert_eq!(dbm_range([-107.0, -31.0].into_iter()), (-110.0, -30.0));
    }

    #[test]
    fn lines_break_where_nothing_was_heard() {
        let at = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let samples = [
            (at(0), Some(-50.0)),
            (at(10), Some(-51.0)),
            (at(100), Some(-52.0)),
            (at(110), None),
            (at(115), Some(-53.0)),
        ];
        let result = segments(samples.into_iter(), at(120), Duration::from_secs(30));
        assert_eq!(
            result,
            [
                vec![(-120.0, -50.0), (-110.0, -51.0)],
                vec![(-20.0, -52.0)],
                vec![(-5.0, -53.0)],
            ]
        );
    }

    #[test]
    fn thinning_keeps_peaks() {
        let line: Vec<_> = (0..1000)
            .map(|i| (f64::from(i) / 100.0, if i == 555 { -20.0 } else { -60.0 }))
            .collect();
        let thin = thin_out(&line);
        assert!(thin.len() <= 40);
        assert!(thin.contains(&(5.55, -20.0)));
        assert_eq!(thin.first(), line.first());
        assert_eq!(thin.last(), line.last());
    }

    #[test]
    fn labels_do_not_overlap() {
        let placed = spread(&[50.0, 52.0, 51.0, 99.0], 10.0, 0.0, 100.0);
        assert_eq!(placed, [Some(50.0), Some(70.0), Some(60.0), Some(95.0)]);
        // No room for the last ones.
        assert_eq!(spread(&[5.0; 3], 10.0, 0.0, 25.0)[2], None);
        assert!(
            spread(&[5.0; 3], 10.0, 0.0, 25.0)[..2]
                .iter()
                .all(Option::is_some)
        );
        assert_eq!(spread(&[5.0], 10.0, 0.0, 5.0), [None]);
    }

    #[test]
    fn occupied_space() {
        let mut space = Occupied::default();
        assert!(space.take(0.0, 0.0, 10.0, 10.0));
        assert!(!space.take(5.0, 5.0, 10.0, 10.0));
        assert!(space.take(10.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn tick_labels() {
        assert_eq!(tick_step(40.0, 25.0), 1);
        assert_eq!(tick_step(10.0, 25.0), 4);
        assert_eq!(tick_step(0.0, 25.0), 32);
    }
}
