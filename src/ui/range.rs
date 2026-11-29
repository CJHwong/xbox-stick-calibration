use crate::profile::Profile;
use crate::scan::{MeasuredRange, StickScan, SECTORS};
use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Shape};
use std::f64::consts::TAU;

pub const AMBER: Color32 = Color32::from_rgb(253, 177, 83);
pub const GREEN: Color32 = Color32::from_rgb(129, 255, 139);
const GUIDE: Color32 = Color32::from_rgb(79, 122, 83);
const GRID: Color32 = Color32::from_rgb(33, 64, 38);
const EDGE_STEPS: usize = 6;

fn saved_range(profile: &Profile) -> MeasuredRange {
    MeasuredRange {
        center: profile.center,
        spans: profile.spans,
        rim: profile.rim.map(Some),
    }
}

/// Invert the directional normalization used by Profile::map. Each axis still
/// has its own hardware limit, including at diagonal stick positions.
fn raw_at(range: &MeasuredRange, angle: f64, radius: f64) -> [f64; 2] {
    let direction = [angle.cos(), angle.sin()];
    std::array::from_fn(|axis| {
        let span = range.spans[axis * 2 + usize::from(direction[axis] < 0.0)];
        (range.center[axis] + direction[axis] * radius * span).clamp(-32768.0, 32767.0)
    })
}

fn wedge(range: &MeasuredRange, sector: usize) -> Option<[[f64; 2]; EDGE_STEPS + 1]> {
    let radius = range.rim[sector]?;
    Some(std::array::from_fn(|step| {
        let offset = step as f64 / EDGE_STEPS as f64 - 0.5;
        let adjacent = if offset < 0.0 { SECTORS - 1 } else { 1 };
        let neighbor = range.rim[(sector + adjacent) % SECTORS].unwrap_or(radius);
        let reach = radius + (neighbor - radius) * offset.abs();
        raw_at(
            range,
            (sector as f64 + offset) * TAU / SECTORS as f64,
            reach,
        )
    }))
}

struct Plot {
    center: Pos2,
    radius: f32,
}

impl Plot {
    fn position(&self, point: [f64; 2]) -> Pos2 {
        let shift = egui::vec2(point[0] as f32, -(point[1] as f32));
        self.center + shift * (self.radius / 32768.0)
    }

    fn ring_point(&self, angle: f64) -> Pos2 {
        self.position([angle.cos() * 32768.0, angle.sin() * 32768.0])
    }

    fn fill_range(&self, painter: &Painter, range: &MeasuredRange) {
        let mut mesh = Mesh::default();
        let mut edges = Vec::new();
        mesh.colored_vertex(
            self.position(range.center),
            Color32::from_rgba_unmultiplied(249, 155, 49, 25),
        );
        for sector in 0..SECTORS {
            let Some(wedge) = wedge(range, sector) else {
                continue;
            };
            let boundary = wedge.map(|point| self.position(point));
            let first = mesh.vertices.len() as u32;
            for &position in &boundary {
                mesh.colored_vertex(position, Color32::from_rgba_unmultiplied(255, 170, 60, 68));
            }
            for index in first..first + EDGE_STEPS as u32 {
                mesh.add_triangle(0, index, index + 1);
            }
            edges.push(Shape::line(boundary.to_vec(), (1.6, AMBER)));
        }
        painter.add(Shape::mesh(mesh));
        painter.extend(edges);
    }

    fn guides(&self, painter: &Painter) {
        let center = self.center;
        let radius = self.radius;
        painter.circle_stroke(center, radius * 0.5, (0.8, GRID));
        painter.hline(center.x - radius..=center.x + radius, center.y, (0.8, GRID));
        painter.vline(center.x, center.y - radius..=center.y + radius, (0.8, GRID));
        painter.circle_stroke(center, radius, (1.15, GUIDE));
        for tick in 0..SECTORS {
            let angle = tick as f32 * std::f32::consts::TAU / SECTORS as f32;
            let direction = egui::vec2(angle.cos(), angle.sin());
            let length = if tick % 6 == 0 { 6.0 } else { 2.0 };
            let start = center + direction * (radius + 2.0);
            painter.line_segment([start, start + direction * length], (1.0, GUIDE));
        }
    }
}

fn side_progress(coverage: &[bool; SECTORS], cardinal: usize) -> usize {
    (0..6)
        .filter(|part| coverage[(cardinal + SECTORS - 3 + part) % SECTORS])
        .count()
}

fn direction_ring(plot: &Plot, painter: &Painter, coverage: &[bool; SECTORS]) {
    for (sector, confirmed) in coverage.iter().enumerate() {
        let arc = (0..=5)
            .map(|step| {
                let angle = (sector as f64 - 0.43 + step as f64 * 0.172) * TAU / SECTORS as f64;
                plot.ring_point(angle)
            })
            .collect();
        let stroke = if *confirmed {
            (2.8, GREEN)
        } else {
            (1.2, GUIDE)
        };
        painter.add(Shape::line(arc, stroke));
    }
}

fn sides(ui: &mut egui::Ui, coverage: &[bool; SECTORS]) {
    ui.columns(4, |columns| {
        for (column, (name, cardinal)) in
            columns
                .iter_mut()
                .zip([("Up", 6), ("Right", 0), ("Down", 18), ("Left", 12)])
        {
            let count = side_progress(coverage, cardinal);
            column.vertical_centered(|ui| {
                ui.small(name);
                if count == 6 {
                    let (area, _) =
                        ui.allocate_exact_size(egui::vec2(17.0, 14.0), egui::Sense::hover());
                    let center = area.center();
                    let tick = [(-6.0, 0.0), (-2.0, 4.0), (6.0, -4.0)]
                        .map(|(dx, dy)| center + egui::vec2(dx, dy));
                    ui.painter().add(Shape::line(tick.to_vec(), (2.0, GREEN)));
                } else {
                    ui.label(
                        egui::RichText::new(format!("{count}/6"))
                            .monospace()
                            .small(),
                    );
                }
            });
        }
    });
}

pub fn paint(
    ui: &mut egui::Ui,
    diameter: f32,
    scan: &StickScan,
    saved: Option<&Profile>,
    markers: Option<([i16; 2], [i16; 2])>,
) {
    let (area, _) = ui.allocate_exact_size(egui::vec2(diameter, diameter), egui::Sense::hover());
    let painter = ui.painter_at(area);
    let plot = Plot {
        center: area.center(),
        radius: (diameter * 0.5 - 13.0).max(1.0),
    };
    plot.guides(&painter);
    let completed = scan.profile.as_ref().or(saved).map(saved_range);
    if let Some(range) = completed.as_ref().or(scan.measured.as_ref()) {
        plot.fill_range(&painter, range);
    }
    let coverage = if completed.is_some() {
        [true; SECTORS]
    } else {
        scan.coverage
    };
    direction_ring(&plot, &painter, &coverage);
    if let Some((raw, calibrated)) = markers {
        let raw = plot.position(raw.map(f64::from));
        let calibrated = plot.position(calibrated.map(f64::from));
        painter.circle_stroke(raw, 6.8, (2.0, AMBER));
        painter.circle_filled(calibrated, 4.3, GREEN);
    }
    sides(ui, &coverage);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_output_lands_on_the_confirmed_direction_ring() {
        let plot = Plot {
            center: egui::pos2(20.0, 30.0),
            radius: 100.0,
        };
        for sector in 0..SECTORS {
            let angle = sector as f64 * TAU / SECTORS as f64;
            let axes = [angle.cos(), angle.sin()]
                .map(|axis| (axis * if axis < 0.0 { 32768.0 } else { 32767.0 }).round());
            assert!(plot.position(axes).distance(plot.ring_point(angle)) < 0.01);
        }
    }

    #[test]
    fn right_side_wraps_and_each_direction_counts_only_its_six_sectors() {
        let mut coverage = [false; SECTORS];
        for sector in [21, 22, 23, 0, 1, 2] {
            coverage[sector] = true;
        }
        assert_eq!(side_progress(&coverage, 0), 6);
        assert_eq!(side_progress(&coverage, 6), 0);
        coverage[21] = false;
        assert_eq!(side_progress(&coverage, 0), 5);
        for sector in 0..SECTORS {
            let mut single = [false; SECTORS];
            single[sector] = true;
            assert_eq!(
                [0, 6, 12, 18]
                    .map(|side| side_progress(&single, side))
                    .iter()
                    .sum::<usize>(),
                1
            );
        }
    }

    #[test]
    fn missing_sectors_never_get_a_wedge() {
        let mut rim = [None; SECTORS];
        rim[0] = Some(1.0);
        rim[SECTORS - 1] = Some(0.8);
        let range = MeasuredRange {
            center: [0.0; 2],
            spans: [20000.0; 4],
            rim,
        };
        assert!(wedge(&range, 1).is_none());
        assert!(wedge(&range, SECTORS - 2).is_none());
        let first = wedge(&range, 0).unwrap();
        let last = wedge(&range, SECTORS - 1).unwrap();
        assert!((first[0][0] - last[EDGE_STEPS][0]).abs() < 1e-8);
        assert!((first[0][1] - last[EDGE_STEPS][1]).abs() < 1e-8);
    }

    #[test]
    fn raw_outline_keeps_offset_and_directional_reach() {
        let range = MeasuredRange {
            center: [1800.0, 9000.0],
            spans: [26000.0, 30000.0, 18000.0, 20500.0],
            rim: [Some(1.0); SECTORS],
        };
        let bottom = wedge(&range, SECTORS * 3 / 4).unwrap()[EDGE_STEPS / 2];
        assert!((bottom[0] - 1800.0).abs() < 1e-8);
        assert!((bottom[1] - (-11500.0)).abs() < 1e-8);
    }
}
