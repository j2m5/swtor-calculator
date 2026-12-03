use super::*;
use slint::{Rgba8Pixel, SharedPixelBuffer};

fn image(width: u32, height: u32, data: &[u8]) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        data, width, height,
    ))
}

#[test]
fn downsampling_mixes_detail_and_respects_transparent_edges() {
    let source = image(2, 1, &[255, 0, 0, 255, 0, 0, 255, 0]);
    let mut cache = Samples::default();
    let scaled = cache.sample(source, ArtworkRegion::default(), 1, 1, 1.0);
    let pixels = scaled.to_rgba8_premultiplied().unwrap();
    let rgba = pixels.as_bytes();
    assert!((126..=129).contains(&rgba[0]), "{rgba:?}");
    assert_eq!(rgba[0], rgba[3]);
    assert_eq!(&rgba[1..3], &[0, 0]);
}

#[test]
fn frame_slices_are_filtered_separately_and_reused_at_the_current_scale() {
    let source = image(3, 1, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
    let region = ArtworkRegion {
        x: 1,
        y: 0,
        width: 2,
        height: 1,
    };
    let mut cache = Samples::default();
    let small = cache.sample(source.clone(), region.clone(), 1, 1, 1.0);
    let pixels = small.to_rgba8_premultiplied().unwrap();
    assert_eq!(pixels.as_bytes()[0], 0);
    assert!((126..=129).contains(&pixels.as_bytes()[1]));
    assert_eq!(
        small,
        cache.sample(source.clone(), region.clone(), 1, 1, 1.0)
    );
    let large = cache.sample(source, region, 2, 1, 2.0);
    assert_eq!(large.size().width, 2);
    assert_eq!(cache.entries.len(), 1);
}
