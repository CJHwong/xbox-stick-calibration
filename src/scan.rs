use crate::profile::{Profile, RIM_KNOTS};
use std::collections::VecDeque;
use std::f64::consts::TAU;

pub const SECTORS: usize = 24;
type Point = [f64; 2];

fn distance(first: Point, second: Point) -> f64 {
    (first[0] - second[0]).hypot(first[1] - second[1])
}

pub fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    (values[middle] + values[(values.len() - 1) / 2]) / 2.0
}

fn normalized(point: Point, center: Point, spans: [f64; 4]) -> Point {
    let horizontal = point[0] - center[0];
    let vertical = point[1] - center[1];
    [
        horizontal / spans[usize::from(horizontal < 0.0)],
        vertical / spans[2 + usize::from(vertical < 0.0)],
    ]
}

fn limits(points: &VecDeque<Point>) -> [[f64; 2]; 2] {
    let trim = points.len() / 100;
    std::array::from_fn(|axis| {
        let mut values: Vec<_> = points.iter().map(|point| point[axis]).collect();
        values.sort_by(f64::total_cmp);
        [values[trim], values[values.len() - 1 - trim]]
    })
}

struct SectorRadius {
    observed: Option<f64>,
    confirmed: Option<f64>,
}

fn sector_radii(
    points: &VecDeque<Point>,
    center: Point,
    spans: [f64; 4],
) -> [SectorRadius; SECTORS] {
    let mut visits: [Vec<f64>; SECTORS] = Default::default();
    let mut seen = [-1isize; SECTORS];
    for (index, point) in points.iter().enumerate() {
        let [horizontal, vertical] = normalized(*point, center, spans);
        let radius = horizontal.hypot(vertical);
        if radius < 0.65 {
            continue;
        }
        let angle = vertical.atan2(horizontal) * SECTORS as f64 / TAU;
        let sector = (angle.round_ties_even() as isize).rem_euclid(SECTORS as isize) as usize;
        let opposite = (sector + SECTORS / 2) % SECTORS;
        // A sample on the far side marks a separate visit to this sector.
        let crossed = [SECTORS - 1, 0, 1].map(|offset| seen[(opposite + offset) % SECTORS]);
        if seen[sector] < *crossed.iter().max().unwrap() || visits[sector].is_empty() {
            visits[sector].push(radius);
        } else if let Some(peak) = visits[sector].last_mut() {
            *peak = peak.max(radius);
        }
        seen[sector] = index as isize;
    }
    visits.map(|mut peaks| {
        peaks.sort_by(|first, second| second.total_cmp(first));
        let confirmed = peaks
            .windows(2)
            .find(|pair| pair[1] >= 0.87 * pair[0])
            .map(|pair| (pair[0] + pair[1]) / 2.0);
        SectorRadius {
            observed: confirmed.or_else(|| peaks.first().copied()),
            confirmed,
        }
    })
}

#[derive(Clone, Copy)]
struct Crossing {
    angle: f64,
    radius: f64,
}

fn on_rim(point: Point, profile: &Profile) -> Option<Crossing> {
    let [horizontal, vertical] = normalized(point, profile.center, profile.spans);
    let radius = horizontal.hypot(vertical);
    (radius >= 0.65).then(|| Crossing {
        angle: vertical.atan2(horizontal) * RIM_KNOTS as f64 / TAU,
        radius,
    })
}

fn lower_repeatable_reach(samples: &mut [f64]) -> Option<f64> {
    if samples.len() < 2 {
        return None;
    }
    samples.sort_by(f64::total_cmp);
    let clusters = samples.chunk_by(|lower, higher| *lower >= 0.87 * *higher);
    let samples = clusters.max_by_key(|cluster| cluster.len())?;
    if samples.len() < 2 {
        return None;
    }
    let last = samples.len() - 1;
    let middle = samples[last / 2];
    let percentile = |fraction: f64| {
        let index = fraction * last as f64;
        let lower = index.floor() as usize;
        samples[lower] + index.fract() * (samples[(lower + 1).min(last)] - samples[lower])
    };
    let spread = percentile(0.75) - percentile(0.25);
    // A worn gate repeats less precisely in some directions. Reserve only the
    // outer travel supported by the local spread and normal polling variation.
    let lower = (percentile(0.20) - 0.75 * spread).max(middle * 0.80);
    Some((lower * 0.98).clamp(0.6, 4.0))
}

fn crossings(first: Crossing, second: Crossing) -> impl Iterator<Item = (usize, f64)> {
    let around = RIM_KNOTS as f64;
    let delta = (second.angle - first.angle + around / 2.0).rem_euclid(around) - around / 2.0;
    let end = first.angle + delta;
    let start = (first.angle.min(end) - 1e-8).ceil() as i32;
    let stop = (first.angle.max(end) + 1e-8).floor() as i32;
    // Interpolate between adjacent measurements. A long jump or a primarily
    // radial movement is not evidence that the stick followed the rim.
    (start..=stop).filter_map(move |knot| {
        if delta.abs() < 1e-7 || delta.abs() > around / 8.0 {
            return None;
        }
        let fraction = (f64::from(knot) - first.angle) / delta;
        if fraction < -1e-7 || (second.radius - first.radius).abs() > 0.04 + 0.12 * delta.abs() {
            return None;
        }
        Some((
            knot.rem_euclid(RIM_KNOTS as i32) as usize,
            first.radius + fraction * (second.radius - first.radius),
        ))
    })
}

fn learned_knots(profile: &Profile, points: &VecDeque<Point>) -> [Option<f64>; RIM_KNOTS] {
    let mut passes: [Vec<f64>; RIM_KNOTS] = std::array::from_fn(|_| Vec::new());
    let mut seen = [-1isize; RIM_KNOTS];
    let mut previous = None;
    for (sequence, point) in points.iter().enumerate() {
        let current = on_rim(*point, profile);
        if let (Some(first), Some(second)) = (&previous, &current) {
            for (knot, radius) in crossings(*first, *second) {
                let opposite = (knot + RIM_KNOTS / 2) % RIM_KNOTS;
                if passes[knot].is_empty() || seen[opposite] > seen[knot] {
                    passes[knot].push(radius);
                }
                seen[knot] = sequence as isize;
            }
        }
        previous = current;
    }
    passes.map(|mut samples| lower_repeatable_reach(&mut samples))
}

pub fn fit_full_travel(profile: &Profile, points: &VecDeque<Point>) -> Option<Vec<f64>> {
    learned_knots(profile, points).into_iter().collect()
}

pub struct MeasuredRange {
    pub center: [f64; 2],
    pub spans: [f64; 4],
    pub rim: [Option<f64>; SECTORS],
}

pub struct StickScan {
    pub measured: Option<MeasuredRange>,
    displacement: Option<f64>,
    points: VecDeque<Point>,
    rest: VecDeque<(f64, Point)>,
    next_fit: f64,
    pub coverage: [bool; SECTORS],
    pub profile: Option<Profile>,
}

impl StickScan {
    pub fn new(displacement: Option<f64>) -> Self {
        Self {
            displacement,
            measured: None,
            points: VecDeque::new(),
            rest: VecDeque::new(),
            next_fit: 0.0,
            coverage: [false; SECTORS],
            profile: None,
        }
    }

    pub fn feed(&mut self, point: [i16; 2], now: f64) {
        if self.profile.is_some() {
            return;
        }
        let point = point.map(f64::from);
        if self
            .points
            .back()
            .is_none_or(|last| distance(point, *last) >= 160.0)
        {
            if self.points.len() == 4096 {
                self.points.pop_front();
            }
            self.points.push_back(point);
        }
        self.rest.push_back((now, point));
        while self
            .rest
            .front()
            .is_some_and(|(stamp, _)| now - stamp > 0.65)
        {
            self.rest.pop_front();
        }
        if now >= self.next_fit && self.points.len() >= SECTORS {
            self.next_fit = now + 0.16;
            self.fit(now);
        }
    }

    fn fit(&mut self, now: f64) {
        let bounds = limits(&self.points);
        if bounds.iter().any(|[low, high]| high - low < 6000.0) {
            return;
        }
        let estimate = bounds.map(|[low, high]| (low + high) / 2.0);
        let rest_center = std::array::from_fn(|axis| {
            median(
                &mut self
                    .rest
                    .iter()
                    .map(|(_, point)| point[axis])
                    .collect::<Vec<_>>(),
            )
        });
        let resting = now - self.rest[0].0 >= 0.5
            && self
                .rest
                .iter()
                .all(|(_, point)| distance(*point, rest_center) <= 650.0)
            && (0..2).all(|axis| {
                (rest_center[axis] - estimate[axis]).abs()
                    < (bounds[axis][1] - bounds[axis][0]) * 0.32
            });
        let center = if resting { rest_center } else { estimate };
        let spans = [
            bounds[0][1] - center[0],
            center[0] - bounds[0][0],
            bounds[1][1] - center[1],
            center[1] - bounds[1][0],
        ];
        let peaks = sector_radii(&self.points, center, spans);
        self.measured = Some(MeasuredRange {
            center,
            spans,
            rim: peaks.each_ref().map(|peak| peak.observed),
        });
        self.coverage = peaks.each_ref().map(|peak| peak.confirmed.is_some());
        if !resting || !self.coverage.iter().all(|&covered| covered) {
            return;
        }
        let rim = peaks.map(|peak| peak.confirmed.unwrap());
        let noise = self
            .rest
            .iter()
            .map(|(_, point)| {
                let [horizontal, vertical] = normalized(*point, center, spans);
                horizontal.hypot(vertical) + 0.003
            })
            .fold(0.008, f64::max);
        let down_mid = self
            .displacement
            .map(|offset| (offset / spans[3] - noise) / (rim[3 * SECTORS / 4] - noise))
            .filter(|&ratio| ratio > 0.05 && ratio < 0.95);
        let mut profile = Profile {
            full_travel: None,
            center,
            spans,
            rim,
            noise,
            down_mid,
        };
        profile.full_travel = fit_full_travel(&profile, &self.points);
        if profile.full_travel.is_none() {
            // Only incomplete sweeps need individual sectors for the progress display.
            let knots = learned_knots(&profile, &self.points);
            self.coverage = std::array::from_fn(|sector| {
                [RIM_KNOTS - 1, 0, 1]
                    .iter()
                    .all(|offset| knots[(3 * sector + offset) % RIM_KNOTS].is_some())
            });
            return;
        }
        if profile.valid() {
            self.profile = Some(profile);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(laps: usize, fraction: f64) -> StickScan {
        let mut scan = StickScan::new(Some(9550.0));
        for sample in 0..120 * laps {
            let angle = (sample % 120) as f64 * TAU / 120.0 * fraction;
            let reach = if angle.sin() < 0.0 { 21500.0 } else { 18500.0 };
            scan.feed(
                [
                    (1800.0 + 23000.0 * angle.cos()) as i16,
                    (8698.0 + reach * angle.sin()) as i16,
                ],
                sample as f64 / 60.0,
            );
        }
        assert!(scan.profile.is_none());
        for sample in 0..70 {
            scan.feed([1800, 8698], (120 * laps + sample) as f64 / 60.0);
        }
        scan
    }

    #[test]
    fn repeated_circles_and_release_map_center_and_full_downward_travel() {
        let profile = record(3, 1.0).profile.unwrap();
        assert_eq!(profile.map([1800, 8698]), [0, 0]);
        assert_eq!(profile.map([1800, -12802]), [0, -32768]);
    }

    #[test]
    fn one_pass_draws_the_range_before_calibration_completes() {
        let scan = record(1, 1.0);
        assert!(scan.profile.is_none());
        assert!(scan.coverage.iter().any(|covered| !covered));
        let live = scan.measured.unwrap();
        assert!(live.rim.iter().all(Option::is_some));
    }

    #[test]
    fn incomplete_coverage_cannot_finish() {
        assert!(record(1, 1.0).profile.is_none());
        assert!(record(4, 0.8).profile.is_none());
    }
}

#[cfg(test)]
mod full_travel_tests {
    use super::*;

    fn profile() -> Profile {
        Profile {
            center: [0.0; 2],
            spans: [24000.0; 4],
            rim: [1.05; 24],
            noise: 0.01,
            down_mid: Some(0.43),
            full_travel: None,
        }
    }

    #[test]
    fn one_short_pass_does_not_lower_full_travel() {
        let threshold = lower_repeatable_reach(&mut [0.70, 1.0, 1.0]).unwrap();
        assert!((threshold - 0.98).abs() < 1e-9);
    }

    #[test]
    fn fits_repeated_angles_and_rejects_incomplete_coverage() {
        let mut model = profile();
        let mut points = VecDeque::new();
        let point = |step: usize, pressure: f64| {
            let angle = TAU * step as f64 / 180.0;
            let reach = (0.89 + 0.07 * (3.0 * angle).cos()) * pressure * 24000.0;
            [angle.cos() * reach, angle.sin() * reach]
        };
        for step in 0..181 {
            points.push_back(point(step, 1.0));
        }
        assert!(fit_full_travel(&model, &points).is_none());
        for step in 1..=180 {
            points.push_back(point(step, 0.99));
        }
        model.full_travel = Some(fit_full_travel(&model, &points).unwrap());
        for step in 0..180 {
            let output = model.map(point(step, 0.99).map(|v| v.round() as i16));
            let magnitude = f64::from(output[0]).hypot(f64::from(output[1]));
            assert!(magnitude > 32765.0, "direction {step}: {magnitude}");
        }
    }
}
