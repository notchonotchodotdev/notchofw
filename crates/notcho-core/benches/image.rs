//! Remote image decoding (spec §10.5, §20): the work `Images` hands its decoder thread for each
//! fetched image, off the actor. A 1024 px square stands in for a large album cover or avatar.

use std::hint::black_box;
use std::io::Cursor;

use criterion::{Criterion, criterion_group, criterion_main};
use image::{ImageFormat, RgbaImage};
use notcho_core::network::decode_image;

const SIDE: u32 = 1024;

/// A gradient, so the encoders have something to compress.
fn encoded(format: ImageFormat) -> Vec<u8> {
    let pixels = RgbaImage::from_fn(SIDE, SIDE, |x, y| {
        let (x, y) = (
            u8::try_from(x % 256).expect("byte"),
            u8::try_from(y % 256).expect("byte"),
        );
        image::Rgba([x, y, x ^ y, 255])
    });
    let mut bytes = Cursor::new(Vec::new());
    match format {
        // JPEG has no alpha channel.
        ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(pixels)
            .into_rgb8()
            .write_to(&mut bytes, format),
        _ => pixels.write_to(&mut bytes, format),
    }
    .expect("encodes");
    bytes.into_inner()
}

fn decode(c: &mut Criterion) {
    let mut group = c.benchmark_group("image_decode_1024");
    group.sample_size(20);
    for (name, format) in [("png", ImageFormat::Png), ("jpeg", ImageFormat::Jpeg)] {
        let bytes = encoded(format);
        assert_eq!(decode_image(&bytes, 1280).expect("decodes").width, SIDE);
        group.bench_function(name, |b| b.iter(|| decode_image(black_box(&bytes), 1280)));
    }
    group.finish();
}

criterion_group!(benches, decode);
criterion_main!(benches);
