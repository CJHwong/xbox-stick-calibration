#[path = "src/icon.rs"]
mod icon;

use std::{env, fs, io, path::PathBuf};

fn bitmap(size: usize) -> Vec<u8> {
    let stride = size.div_ceil(32) * 4;
    let pixels = icon::rgba(size);
    let mut bytes = Vec::new();
    let header = [
        40_u32,
        size as u32,
        (size * 2) as u32,
        (32 << 16) | 1,
        0,
        (size * size * 4) as u32,
        0,
        0,
        0,
        0,
    ];
    for field in header {
        bytes.extend(field.to_le_bytes());
    }
    for row in pixels.chunks_exact(size * 4).rev() {
        for pixel in row.as_chunks::<4>().0 {
            bytes.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    for row in pixels.chunks_exact(size * 4).rev() {
        let mut mask = vec![0; stride];
        for (column, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] == 0 {
                mask[column / 8] |= 0x80 >> (column % 8);
            }
        }
        bytes.extend(mask);
    }
    bytes
}

fn icon_file() -> Vec<u8> {
    const SIZES: [usize; 7] = [16, 20, 24, 32, 48, 64, 256];
    let mut directory = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut images = Vec::new();
    for size in SIZES {
        let entry = bitmap(size);
        let offset = 6 + 16 * SIZES.len() + images.len();
        // ICO stores 256 pixels as zero in the width and height fields.
        directory.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        directory.extend((entry.len() as u32).to_le_bytes());
        directory.extend((offset as u32).to_le_bytes());
        images.extend(entry);
    }
    directory.extend(images);
    directory
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let folder = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
        let path = folder.join("xbox-stick.ico");
        fs::write(&path, icon_file())?;
        winresource::WindowsResource::new()
            .set_icon(&path.to_string_lossy())
            .compile()?;
    }
    Ok(())
}
