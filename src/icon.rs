//! Shared artwork for the application, window, and notification area.

type Color = [u8; 4];

fn capsule(horizontal: f32, vertical: f32, start: [f32; 2], end: [f32; 2], radius: f32) -> bool {
    let along = [end[0] - start[0], end[1] - start[1]];
    let offset = [horizontal - start[0], vertical - start[1]];
    let fraction = ((offset[0] * along[0] + offset[1] * along[1])
        / (along[0] * along[0] + along[1] * along[1]))
        .clamp(0.0, 1.0);
    (offset[0] - fraction * along[0]).powi(2) + (offset[1] - fraction * along[1]).powi(2)
        <= radius * radius
}

fn ink(horizontal: f32, vertical: f32) -> Color {
    const SURFACE: Color = [6, 16, 9, 255];
    const EDGE: Color = [31, 59, 38, 255];
    const RING: Color = [100, 232, 113, 255];
    const STICK: Color = [154, 255, 158, 255];
    const CAP: Color = [211, 255, 215, 255];

    let across = horizontal - 16.0;
    let down = vertical - 16.0;
    let distance_squared = across * across + down * down;
    if distance_squared > 15.6_f32.powi(2) {
        return [0; 4];
    }

    let base = capsule(horizontal, vertical, [10.8, 22.0], [18.2, 22.0], 2.1);
    let shaft = capsule(horizontal, vertical, [14.2, 21.6], [18.6, 11.4], 1.95);
    let cap = capsule(horizontal, vertical, [16.5, 9.8], [21.3, 12.0], 2.45);
    if cap {
        return CAP;
    }
    if base || shaft {
        return STICK;
    }

    // Opposing breaks keep the outer dial readable at notification-area sizes.
    let diagonal_gap = (across + down).abs() < 3.0;
    if !diagonal_gap && (12.25_f32.powi(2)..=14.4_f32.powi(2)).contains(&distance_squared) {
        return RING;
    }
    if distance_squared > 14.7_f32.powi(2) {
        return EDGE;
    }
    SURFACE
}

pub fn rgba(size: usize) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(size * size * 4);
    let scale = 32.0 / size as f32;
    for row in 0..size {
        for column in 0..size {
            pixels.extend(sample_pixel(column, row, scale));
        }
    }
    pixels
}

fn sample_pixel(column: usize, row: usize, scale: f32) -> Color {
    const SAMPLES: u32 = 4;
    let mut sum = [0_u32; 4];
    for sample_y in 0..SAMPLES {
        for sample_x in 0..SAMPLES {
            let sample = ink(
                (column as f32 + (sample_x as f32 + 0.5) / SAMPLES as f32) * scale,
                (row as f32 + (sample_y as f32 + 0.5) / SAMPLES as f32) * scale,
            );
            for (total, color) in sum.iter_mut().zip(sample) {
                *total += u32::from(color);
            }
        }
    }
    // Windowing APIs expect straight alpha at the edge of transparent artwork.
    let covered = (sum[3] / 255).max(1);
    [
        (sum[0] / covered) as u8,
        (sum[1] / covered) as u8,
        (sum[2] / covered) as u8,
        (sum[3] / (SAMPLES * SAMPLES)) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_and_window_sizes_have_transparent_corners_and_visible_lever() {
        for size in [16, 20, 24, 32, 48, 64, 256] {
            let pixels = rgba(size);
            assert_eq!(pixels.len(), size * size * 4);
            assert_eq!(pixels[3], 0);
            for (column, row) in [(18, 11), (16, 16), (14, 22)] {
                let index = 4 * ((row * size / 32) * size + column * size / 32);
                let sample = &pixels[index..index + 4];
                assert!(
                    sample[1] > 165 && sample[1] > sample[2] && sample[3] == 255,
                    "missing green lever at {column},{row} at {size}px: {sample:?}"
                );
            }
        }
    }
}
