use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;
#[cfg(windows)]
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_travel: Option<Vec<f64>>,
    pub center: [f64; 2],
    pub spans: [f64; 4],
    pub rim: [f64; 24],
    pub noise: f64,
    pub down_mid: Option<f64>,
}

#[cfg(windows)]
pub fn folder() -> Result<PathBuf, String> {
    std::env::var_os("LOCALAPPDATA")
        .map(|root| PathBuf::from(root).join("XboxStickCalibration"))
        .ok_or_else(|| "Windows did not supply LOCALAPPDATA.".into())
}

pub const RIM_KNOTS: usize = 72;

fn sample_rim(rim: &[f64], turns: f64) -> f64 {
    let sector = (turns * rim.len() as f64).rem_euclid(rim.len() as f64);
    let lower = sector.floor() as usize % rim.len();
    rim[lower] + sector.fract() * (rim[(lower + 1) % rim.len()] - rim[lower])
}

impl Profile {
    pub fn valid(&self) -> bool {
        self.center.iter().all(|v| (-32768.0..=32767.0).contains(v))
            && self.spans.iter().all(|v| (1.0..=65535.0).contains(v))
            && self.rim.iter().all(|v| (0.65..=4.0).contains(v))
            && self.full_travel.as_ref().is_none_or(|knots| {
                knots.len() == RIM_KNOTS && knots.iter().all(|value| (0.6..=4.0).contains(value))
            })
            && (0.0..=0.64).contains(&self.noise)
            && self.down_mid.is_none_or(|v| (0.05..=0.95).contains(&v))
    }

    pub fn map(&self, point: [i16; 2]) -> [i16; 2] {
        let horizontal = f64::from(point[0]) - self.center[0];
        let vertical = f64::from(point[1]) - self.center[1];
        let horizontal = horizontal / self.spans[usize::from(horizontal < 0.0)];
        let vertical = vertical / self.spans[2 + usize::from(vertical < 0.0)];
        let radius = horizontal.hypot(vertical);
        if radius <= self.noise {
            return [0; 2];
        }
        let turns = vertical.atan2(horizontal) / TAU;
        let outer = sample_rim(&self.rim, turns);
        let travel = if let Some(knots) = &self.full_travel {
            // Both limits saturated the previous curve. Keep its endpoint in every direction.
            let learned = sample_rim(knots, turns).min(outer);
            let end = if learned > self.noise { learned } else { outer };
            self.travel(radius, end, None)
        } else {
            let pivot = self
                .down_mid
                .filter(|_| vertical < 0.0)
                .map(|mid| 0.5 + (vertical / radius).powi(4) * (mid - 0.5));
            self.travel(radius, outer, pivot)
        };
        [horizontal, vertical].map(|axis| {
            let scale = if axis < 0.0 { 32768.0 } else { 32767.0 };
            (travel * axis / radius * scale).round_ties_even() as i16
        })
    }
    fn travel(&self, radius: f64, outer: f64, pivot: Option<f64>) -> f64 {
        let travel = ((radius - self.noise) / (outer - self.noise)).clamp(0.0, 1.0);
        match pivot {
            None => travel,
            Some(mid) if travel <= mid => 0.5 * travel / mid,
            Some(mid) => 0.5 + 0.5 * (travel - mid) / (1.0 - mid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outward_travel_is_linear_from_the_deadzone_to_the_learned_rim() {
        let profile = Profile {
            center: [1200.0, 9000.0],
            spans: [25000.0, 23000.0, 18000.0, 20000.0],
            rim: [1.0; 24],
            noise: 0.016,
            down_mid: Some(0.46),
            full_travel: Some(
                (0..RIM_KNOTS)
                    .map(|k| 0.80 + 0.10 * (k as f64 * TAU / RIM_KNOTS as f64).sin())
                    .collect(),
            ),
        };
        for degrees in [-60.0_f64, -45.0, -32.5, 15.0, 147.5] {
            let angle = degrees.to_radians();
            let rim = sample_rim(profile.full_travel.as_ref().unwrap(), angle / TAU);
            for step in 0..=11 {
                let fraction = f64::from(step) / 10.0;
                let radius = profile.noise + fraction * (rim - profile.noise);
                let point = [angle.cos(), angle.sin()].map(|axis| axis * radius);
                let raw = std::array::from_fn(|axis| {
                    (profile.center[axis]
                        + point[axis] * profile.spans[axis * 2 + usize::from(point[axis] < 0.0)])
                    .round() as i16
                });
                let output = profile.map(raw);
                let magnitude = f64::from(output[0]).hypot(f64::from(output[1])) / 32768.0;
                assert!(
                    (magnitude - fraction.min(1.0)).abs() < 0.0002,
                    "{degrees} degrees, step {step}, got {magnitude}"
                );
            }
        }
    }

    #[test]
    fn maps_offset_asymmetric_stick_and_preserves_halfway_anchor() {
        let profile = Profile {
            full_travel: None,
            center: [1200.0, 9000.0],
            spans: [25000.0, 30000.0, 18000.0, 20000.0],
            rim: [1.0; 24],
            noise: 0.02,
            down_mid: Some((0.4 - 0.02) / 0.98),
        };
        assert!(profile.valid());
        assert_eq!(profile.map([1200, 9000]), [0, 0]);
        assert_eq!(profile.map([1200, 1000]), [0, -16384]);
        assert_eq!(profile.map([1200, -11000]), [0, -32768]);
        assert_eq!(profile.map([1200, 27000]), [0, 32767]);
        assert_eq!(profile.map([-28800, 9000]), [-32768, 0]);
    }
}
