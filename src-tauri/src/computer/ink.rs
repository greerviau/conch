//! The shapes of what Conch draws on the screen, and where the notes beside them go. All places
//! count from the top left of the main display, in points.

use super::safety::Frame;

pub type Point = (f64, f64);

/// One line that is drawn without lifting the pen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stroke {
    pub points: Vec<Point>,
    /// Whether it ends where it began.
    pub closed: bool,
    /// Whether it ends in an arrow head.
    pub arrow: bool,
}

/// The room between a note and what it is about.
const GAP: f64 = 10.0;
/// From this turn on, a point of a line is a corner.
const CORNER: f64 = 75.0;

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}
/// A loop around `frame` as a hand draws it: it leaves room, and its end crosses its start.
pub fn ring(frame: &Frame) -> Stroke {
    const POINTS: usize = 52;
    let middle = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    let room = 10.0 + (frame.width.min(frame.height) * 0.04).min(5.0);
    let (across, down) = (
        (frame.width / 2.0 + room).max(22.0),
        (frame.height / 2.0 + room).max(18.0),
    );
    // An oval would cut the corners of a long thing. The higher this is, the less it does.
    let cuts = |power: f64| {
        let part = |half: f64, loose: f64| (half / loose).powf(power);
        part(frame.width / 2.0, across) + part(frame.height / 2.0, down) > 0.9
    };
    let mut power = 2.4;
    while cuts(power) && power < 24.0 {
        power += 0.4;
    }
    let points = (0..=POINTS).map(|step| {
        #[allow(clippy::cast_precision_loss)]
        let part = step as f64 / POINTS as f64;
        let angle = (-130.0 + 382.0 * part).to_radians();
        let at = |turn: f64, half: f64| {
            turn.signum() * turn.abs().powf(2.0 / power) * (half + 5.0 * part)
        };
        (
            middle.0 + at(angle.cos(), across),
            middle.1 + at(angle.sin(), down),
        )
    });
    Stroke {
        points: points.collect(),
        ..Stroke::default()
    }
}
/// The lines to draw for `stroke`: a smooth one through its points, then the two of an arrow head.
pub fn lines(stroke: &Stroke) -> Vec<Vec<Point>> {
    let mut points = stroke.points.clone();
    points.dedup_by(|a, b| distance(*a, *b) < 0.5);
    if stroke.closed && points.len() > 2 {
        if distance(points[0], points[points.len() - 1]) < 0.5 {
            points.pop();
        }
        points.push(points[0]);
    }
    if points.len() < 2 {
        return vec![];
    }
    let line = smooth(&points, stroke.closed);
    let head = stroke.arrow.then(|| head(&line));
    std::iter::once(line).chain(head).collect()
}
/// A line through `points` that turns only at them when they are corners.
fn smooth(points: &[Point], closed: bool) -> Vec<Point> {
    let last = points.len() - 1;
    let before = |i: usize| match i {
        0 if closed && last > 1 => Some(points[last - 1]),
        0 => None,
        _ => Some(points[i - 1]),
    };
    let after = |i: usize| match i {
        _ if i < last => Some(points[i + 1]),
        _ if closed && last > 1 => Some(points[1]),
        _ => None,
    };
    // The way the line goes at a point, or nothing at an end and at a corner.
    let way = |i: usize| -> Option<Point> {
        let (here, from, to) = (points[i], before(i)?, after(i)?);
        let (a, b) = (
            (here.1 - from.1).atan2(here.0 - from.0),
            (to.1 - here.1).atan2(to.0 - here.0),
        );
        let turn = (b - a).sin().atan2((b - a).cos()).abs().to_degrees();
        // Weighing by the root of the distances keeps a line from looping at close points.
        let (near, far) = (distance(from, here).sqrt(), distance(here, to).sqrt());
        let along = |from: f64, here: f64, to: f64| {
            (here - from) / near - (to - from) / (near + far) + (to - here) / far
        };
        let speed = (along(from.0, here.0, to.0), along(from.1, here.1, to.1));
        (turn < CORNER).then_some(speed)
    };
    let mut line = vec![points[0]];
    for i in 0..last {
        let (from, to) = (points[i], points[i + 1]);
        let root = distance(from, to).sqrt();
        let straight = (to.0 - from.0, to.1 - from.1);
        let start = way(i).map_or(straight, |(x, y)| (x * root, y * root));
        let end = way(i + 1).map_or(straight, |(x, y)| (x * root, y * root));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let parts = (distance(from, to) / 5.0).ceil().clamp(1.0, 60.0) as u32;
        for part in 1..=parts {
            let t = f64::from(part) / f64::from(parts);
            let (square, cube) = (t * t, t * t * t);
            let at = |from: f64, start: f64, to: f64, end: f64| {
                (2.0 * cube - 3.0 * square + 1.0) * from
                    + (cube - 2.0 * square + t) * start
                    + (3.0 * square - 2.0 * cube) * to
                    + (cube - square) * end
            };
            line.push((
                at(from.0, start.0, to.0, end.0),
                at(from.1, start.1, to.1, end.1),
            ));
        }
    }
    line
}
/// The head of an arrow at the end of `line`.
fn head(line: &[Point]) -> Vec<Point> {
    let tip = line[line.len() - 1];
    let whole: f64 = line.windows(2).map(|p| distance(p[0], p[1])).sum();
    let size = (whole * 0.4).clamp(6.0, 18.0);
    // The last bit of a line can turn away from where the line goes.
    let from = line.iter().rev().find(|p| distance(**p, tip) >= size);
    let from = from.copied().unwrap_or(line[0]);
    let back = (from.1 - tip.1).atan2(from.0 - tip.0);
    let side = |turn: f64| {
        let angle = back + turn.to_radians();
        (tip.0 + size * angle.cos(), tip.1 + size * angle.sin())
    };
    vec![side(32.0), tip, side(-32.0)]
}
/// The smallest rectangle around `points`.
pub fn extent(points: &[Point]) -> Frame {
    let Some(first) = points.first() else {
        return Frame::default();
    };
    let (mut low, mut high) = (*first, *first);
    for point in points {
        low = (low.0.min(point.0), low.1.min(point.1));
        high = (high.0.max(point.0), high.1.max(point.1));
    }
    Frame {
        x: low.0,
        y: low.1,
        width: high.0 - low.0,
        height: high.1 - low.1,
    }
}
/// How much of `a` lies on `b`.
pub fn shared(a: &Frame, b: &Frame) -> f64 {
    let span = |a: f64, wide: f64, b: f64, other: f64| (a + wide).min(b + other) - a.max(b);
    let across = span(a.x, a.width, b.x, b.width).max(0.0);
    across * span(a.y, a.height, b.y, b.height).max(0.0)
}
/// Where a note of `size` goes beside `about` inside of `area`. It never covers `about` or
/// anything in `kept`, and as little as possible of `rather`. A thing that fills the area gets
/// the note inside of it. Returns nothing when there is no room.
pub fn beside(
    size: (f64, f64),
    about: &Frame,
    area: &Frame,
    kept: &[Frame],
    rather: &[Frame],
) -> Option<Frame> {
    let (width, height) = size;
    if width > area.width || height > area.height {
        return None;
    }
    let (right, bottom) = (about.x + about.width, about.y + about.height);
    let mut places = vec![];
    for (far, gap) in [GAP, 4.0 * GAP, 9.0 * GAP].into_iter().enumerate() {
        for slide in [0.5, 0.0, 1.0, 0.25, 0.75, -0.3, 1.3] {
            let x = about.x + (about.width - width) * slide;
            let y = about.y + (about.height - height) * slide;
            let sides = [
                (x, bottom + gap),
                (x, about.y - gap - height),
                (right + gap, y),
                (about.x - gap - width, y),
            ];
            places.extend(sides.map(|place| (far, slide, place)));
        }
    }
    let fits = |note: &Frame| {
        let inside = note.x >= area.x
            && note.y >= area.y
            && note.x + width <= area.x + area.width
            && note.y + height <= area.y + area.height;
        inside && kept.iter().all(|other| shared(note, other) <= 0.0)
    };
    let note = |(x, y): Point| Frame {
        x,
        y,
        width,
        height,
    };
    // Along the side of the thing, a note can move back onto the screen.
    let back = |(x, y): Point| {
        let most = (area.x + area.width - width, area.y + area.height - height);
        note((x.clamp(area.x, most.0), y.clamp(area.y, most.1)))
    };
    let cost = |found: &Frame, far: usize, slide: f64| {
        let covered: f64 = rather.iter().map(|other| shared(found, other)).sum();
        #[allow(clippy::cast_precision_loss)]
        let away = far as f64 * 0.3 + (slide - 0.5).abs() * 0.1;
        covered / (width * height) + away
    };
    let best = places
        .into_iter()
        .map(|(far, slide, place)| (far, slide, back(place)))
        .filter(|(.., found)| fits(found) && shared(found, about) <= 0.0)
        .map(|(far, slide, found)| (cost(&found, far, slide), found))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, found)| found);
    let inside = || {
        let x = about.x + (about.width - width) / 2.0;
        [bottom - 2.0 * GAP - height, about.y + 2.0 * GAP]
            .map(|y| back((x, y)))
            .into_iter()
            .find(fits)
            .filter(|_| about.width * about.height > 3.0 * width * height)
    };
    best.or_else(inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn frame(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            x,
            y,
            width,
            height,
        }
    }
    const AREA: Frame = frame(0.0, 25.0, 1440.0, 875.0);
    const NOTE: (f64, f64) = (200.0, 40.0);
    fn apart(a: &Frame, b: &Frame) -> bool {
        a.x + a.width <= b.x
            || b.x + b.width <= a.x
            || a.y + a.height <= b.y
            || b.y + b.height <= a.y
    }
    fn inside(a: &Frame, b: &Frame) -> bool {
        a.x >= b.x
            && a.y >= b.y
            && a.x + a.width <= b.x + b.width
            && a.y + a.height <= b.y + b.height
    }
    fn near(a: Point, b: Point) -> f64 {
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    #[test]
    fn a_loop_goes_around_the_whole_thing_without_touching_it() {
        for thing in [
            frame(100.0, 100.0, 80.0, 24.0),
            frame(100.0, 100.0, 6.0, 6.0),
            frame(100.0, 100.0, 900.0, 30.0),
            frame(100.0, 100.0, 300.0, 400.0),
        ] {
            let line = lines(&ring(&thing)).concat();
            let touches = |p: &Point| {
                p.0 > thing.x
                    && p.0 < thing.x + thing.width
                    && p.1 > thing.y
                    && p.1 < thing.y + thing.height
            };
            assert!(!line.iter().any(touches), "{thing:?}");
            let around = extent(&line);
            assert!(inside(&thing, &around), "{thing:?}");
            assert!(around.width >= 40.0 && around.height >= 32.0);
            // It stays close to the thing.
            assert!(around.width <= thing.width.max(44.0) + 40.0, "{thing:?}");
            assert!(around.height <= thing.height.max(36.0) + 40.0, "{thing:?}");
            // The end passes the start and lies beside it, as by hand.
            let (first, last) = (line[0], *line.last().unwrap());
            assert!(first != last && near(first, last) > 4.0);
        }
    }
    #[test]
    fn a_line_goes_through_its_points_smoothly() {
        let points = vec![(0.0, 0.0), (50.0, 30.0), (100.0, 0.0), (150.0, 30.0)];
        let stroke = Stroke {
            points: points.clone(),
            ..Stroke::default()
        };
        let drawn = lines(&stroke);
        assert_eq!(drawn.len(), 1);
        for point in &points {
            assert!(drawn[0].iter().any(|p| near(*p, *point) < 0.01));
        }
        assert!(drawn[0].len() > 20);
        // No sharp turn between two of its parts.
        for part in drawn[0].windows(3) {
            let a = (part[1].1 - part[0].1).atan2(part[1].0 - part[0].0);
            let b = (part[2].1 - part[1].1).atan2(part[2].0 - part[1].0);
            assert!((a - b).abs() < 0.6, "{part:?}");
        }
    }
    #[test]
    fn a_closed_line_ends_where_it_began_and_keeps_its_corners() {
        let corners = vec![(0.0, 0.0), (200.0, 0.0), (200.0, 100.0), (0.0, 100.0)];
        let square = Stroke {
            points: corners,
            closed: true,
            arrow: false,
        };
        let drawn = lines(&square).concat();
        assert!(near(drawn[0], *drawn.last().unwrap()) < 0.01);
        let around = extent(&drawn);
        assert!(near((around.width, around.height), (200.0, 100.0)) < 1.0);
    }
    #[test]
    fn an_arrow_head_opens_back_along_the_line() {
        let arrow = Stroke {
            points: vec![(0.0, 0.0), (100.0, 0.0)],
            arrow: true,
            ..Stroke::default()
        };
        let drawn = lines(&arrow);
        assert_eq!(drawn.len(), 2);
        // The head is one line: from one side over the tip to the other.
        let head = &drawn[1];
        assert_eq!(head.len(), 3);
        assert!(near(head[1], (100.0, 0.0)) < 0.01);
        assert!(head[0].0 < 95.0 && head[2].0 < 95.0);
        assert!((head[0].1 + head[2].1).abs() < 0.01 && head[0].1.abs() > 4.0);
    }
    #[test]
    fn a_line_without_two_different_points_is_nothing() {
        for points in [vec![], vec![(1.0, 1.0)], vec![(1.0, 1.0), (1.0, 1.0)]] {
            let stroke = Stroke {
                points,
                closed: true,
                arrow: true,
            };
            assert_eq!(lines(&stroke), Vec::<Vec<Point>>::new());
        }
    }

    #[test]
    fn a_note_goes_beside_the_thing_and_stays_on_the_screen() {
        for about in [
            frame(600.0, 400.0, 80.0, 30.0),
            frame(0.0, 25.0, 40.0, 20.0),
            frame(1400.0, 880.0, 40.0, 20.0),
            frame(0.0, 400.0, 1440.0, 40.0),
            frame(700.0, 25.0, 40.0, 875.0),
        ] {
            let note = beside(NOTE, &about, &AREA, &[], &[]).unwrap();
            assert_eq!((note.width, note.height), NOTE);
            assert!(inside(&note, &AREA), "{about:?} {note:?}");
            assert!(apart(&note, &about), "{about:?} {note:?}");
        }
    }
    #[test]
    fn a_note_leaves_other_notes_alone_and_covers_text_only_when_it_must() {
        let about = frame(600.0, 400.0, 80.0, 30.0);
        let first = beside(NOTE, &about, &AREA, &[], &[]).unwrap();
        let second = beside(NOTE, &about, &AREA, &[first], &[]).unwrap();
        assert!(apart(&first, &second));
        let free = beside(NOTE, &about, &AREA, &[], &[first]).unwrap();
        assert!(apart(&first, &free));
        // With text everywhere, it still shows.
        assert!(beside(NOTE, &about, &AREA, &[], &[AREA]).is_some());
    }
    #[test]
    fn a_thing_that_fills_the_screen_gets_its_note_inside() {
        let note = beside(NOTE, &AREA, &AREA, &[], &[]).unwrap();
        assert!(inside(&note, &AREA));
        // A small screen has no room for a note at all.
        let small = frame(0.0, 0.0, 180.0, 60.0);
        assert_eq!(beside(NOTE, &small, &small, &[], &[]), None);
    }
}
