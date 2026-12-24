//! Pointer rules on the bar: presses, clicks, and where a sensor dropped or added goes.
//! The Lock rules for clicks are the config's (`Settings::clicks_allowed`).

use crate::config::model::Zone;
use crate::platform::PointF;

/// Moving farther than this (logical px) from the press starts a drag instead of a click.
const DRAG_THRESHOLD: f32 = 4.0;

/// Where a sensor dropped or added on the bar goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropTarget {
    pub zone: Zone,
    /// The insertion point in `zone`, counted with a dragged sensor still in place.
    pub insertion: usize,
    /// The center of the placer line, logical px.
    pub placer_x: f32,
}

/// The place nearest to the pointer at `x`, of all a sensor can go to: before, between and after
/// each zone's sensors, given as `(x, width)` in visual order, and where an empty zone starts. So
/// a sensor is split in its middle and the space between two zones in its middle, wherever
/// that is. Where zones overlap, the sensor under the pointer counts, the center one first, as
/// it is drawn on top.
pub fn drop_target(
    x: f32,
    zones: &[Vec<(f32, f32)>; 3],
    bar_width: f32,
    pad: f32,
    gap: f32,
) -> DropTarget {
    const ORDER: [Zone; 3] = [Zone::Center, Zone::Left, Zone::Right];
    let place = |zone: Zone, insertion: usize| {
        let sensors = &zones[zone as usize];
        let before = insertion.checked_sub(1).and_then(|i| sensors.get(i));
        let placer_x = match (before, sensors.first()) {
            (Some(&(left, width)), _) => left + width + gap / 2.0,
            (None, Some(&(left, _))) => left - gap / 2.0,
            (None, None) => match zone {
                Zone::Left => pad,
                Zone::Center => bar_width / 2.0,
                Zone::Right => bar_width - pad,
            },
        };
        DropTarget {
            zone,
            insertion,
            placer_x,
        }
    };
    for zone in ORDER {
        let sensors = &zones[zone as usize];
        let over = |&(left, width): &(f32, f32)| x >= left && x < left + width;
        if let Some(i) = sensors.iter().position(over) {
            let (left, width) = sensors[i];
            return place(zone, if x < left + width / 2.0 { i } else { i + 1 });
        }
    }
    let away = |target: &DropTarget| (target.placer_x - x).abs();
    ORDER
        .into_iter()
        .flat_map(|zone| (0..=zones[zone as usize].len()).map(move |i| (zone, i)))
        .map(|(zone, i)| place(zone, i))
        .fold(place(Zone::Center, 0), |nearest, target| {
            if away(&target) < away(&nearest) {
                target
            } else {
                nearest
            }
        })
}

/// Whether dropping at `target` leaves the sensor at `source` where it is.
pub fn is_no_move(source: (Zone, usize), target: &DropTarget) -> bool {
    source.0 == target.zone && (target.insertion == source.1 || target.insertion == source.1 + 1)
}

/// A left press on a sensor, until the button is released.
#[derive(Debug, Clone, PartialEq)]
pub struct Press {
    pub id: String,
    pub at: PointF,
    /// The pointer moved past [`DRAG_THRESHOLD`]: releasing is no click.
    pub moved: bool,
    /// It closed this sensor's popup, so releasing it does not open the popup again, however
    /// long it was held.
    pub closed_popup: bool,
}

impl Press {
    pub fn new(id: String, at: PointF) -> Self {
        Self {
            id,
            at,
            moved: false,
            closed_popup: false,
        }
    }

    /// Notes a pointer move; returns whether it crossed the threshold just now.
    pub fn moved_to(&mut self, at: PointF) -> bool {
        if self.moved {
            return false;
        }
        let (dx, dy) = (at.x - self.at.x, at.y - self.at.y);
        self.moved = dx * dx + dy * dy > DRAG_THRESHOLD * DRAG_THRESHOLD;
        self.moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_becomes_a_drag_beyond_four_px() {
        let mut press = Press::new("s_a".into(), PointF::new(10.0, 10.0));
        assert!(!press.moved_to(PointF::new(13.0, 12.0)), "3.6 px");
        assert!(!press.moved);
        assert!(press.moved_to(PointF::new(14.5, 10.0)));
        assert!(!press.moved_to(PointF::new(30.0, 10.0)), "only once");
        assert!(press.moved);
    }

    fn zones() -> [Vec<(f32, f32)>; 3] {
        [
            vec![(12.0, 50.0), (72.0, 30.0)],
            vec![(487.0, 27.0)],
            vec![(918.0, 40.0), (968.0, 20.0)],
        ]
    }

    fn target(x: f32) -> DropTarget {
        drop_target(x, &zones(), 1000.0, 12.0, 10.0)
    }

    #[test]
    fn over_a_sensor_by_halves() {
        assert_eq!(
            target(20.0),
            DropTarget {
                zone: Zone::Left,
                insertion: 0,
                placer_x: 7.0
            }
        );
        assert_eq!(
            target(40.0),
            DropTarget {
                zone: Zone::Left,
                insertion: 1,
                placer_x: 67.0
            }
        );
        assert_eq!(target(980.0).insertion, 2);
        assert_eq!(target(500.0).zone, Zone::Center);
    }

    #[test]
    fn beside_the_sensors_the_nearest_place() {
        let at = |x: f32| {
            let t = target(x);
            (t.zone, t.insertion, t.placer_x)
        };
        // The left zone ends at 102, the center one is from 487 to 514: the space between is
        // split at 294.5.
        assert_eq!(at(294.0), (Zone::Left, 2, 107.0));
        assert_eq!(at(295.0), (Zone::Center, 0, 482.0));
        // The right zone starts at 918: split at 716.
        assert_eq!(at(715.0), (Zone::Center, 1, 519.0));
        assert_eq!(at(717.0), (Zone::Right, 0, 913.0));
        // Between two sensors of a zone, and at the bar's ends.
        assert_eq!(at(66.0), (Zone::Left, 1, 67.0));
        assert_eq!(at(0.0), (Zone::Left, 0, 7.0));
        assert_eq!(at(999.0), (Zone::Right, 2, 993.0));
    }

    #[test]
    fn an_empty_zone_takes_what_is_nearest_to_where_it_starts() {
        let empty = [vec![], vec![], vec![]];
        let at = |x: f32| {
            let t = drop_target(x, &empty, 900.0, 12.0, 10.0);
            assert_eq!(t.insertion, 0);
            (t.zone, t.placer_x)
        };
        assert_eq!(at(10.0), (Zone::Left, 12.0));
        // Halfway between the padding and the center.
        assert_eq!(at(230.0), (Zone::Left, 12.0));
        assert_eq!(at(232.0), (Zone::Center, 450.0));
        assert_eq!(at(668.0), (Zone::Center, 450.0));
        assert_eq!(at(670.0), (Zone::Right, 888.0));
        // A left zone past the bar's middle leaves the center zone no place of its own.
        let left = [vec![(12.0, 500.0)], vec![], vec![]];
        assert_eq!(
            drop_target(600.0, &left, 900.0, 12.0, 10.0).zone,
            Zone::Left
        );
        assert_eq!(
            drop_target(750.0, &left, 900.0, 12.0, 10.0).zone,
            Zone::Right
        );
    }

    #[test]
    fn where_zones_overlap_the_sensor_under_the_pointer_counts() {
        // The center zone lies on the end of the left one's only sensor.
        let zones = [vec![(12.0, 500.0)], vec![(400.0, 100.0)], vec![]];
        let at = |x: f32| {
            let t = drop_target(x, &zones, 900.0, 12.0, 10.0);
            (t.zone, t.insertion)
        };
        assert_eq!(at(390.0), (Zone::Left, 1));
        assert_eq!(at(410.0), (Zone::Center, 0));
        assert_eq!(at(490.0), (Zone::Center, 1));
        assert_eq!(at(505.0), (Zone::Left, 1));
    }

    #[test]
    fn dropping_next_to_itself_moves_nothing() {
        let source = (Zone::Left, 0);
        assert!(is_no_move(source, &target(20.0)));
        assert!(is_no_move(source, &target(40.0)));
        // Left of the second sensor is where it already is; right of it is a move.
        assert!(is_no_move(source, &target(80.0)));
        assert!(!is_no_move(source, &target(90.0)));
        assert!(!is_no_move(source, &target(500.0)));
    }
}
