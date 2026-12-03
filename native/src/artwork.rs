use crate::{ArtworkRegion, ArtworkSampler, CalculatorWindow};
use image::{imageops, GenericImageView, ImageBuffer, Rgba};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;

struct Sample {
    original: Image,
    region: ArtworkRegion,
    image: Image,
}

#[derive(Default)]
struct Samples {
    scale: f32,
    entries: Vec<Sample>,
}

fn crop_axis(offset: i32, length: i32, source_length: u32) -> (u32, u32) {
    let start = (offset.max(0) as u32).min(source_length);
    let available = source_length - start;
    let length = if length > 0 {
        available.min(length as u32)
    } else {
        available
    };
    (start, length)
}

impl Samples {
    fn sample(
        &mut self,
        source: Image,
        region: ArtworkRegion,
        width: i32,
        height: i32,
        scale: f32,
    ) -> Image {
        let size = source.size();
        if width <= 0 || height <= 0 || size.width == 0 || size.height == 0 {
            return Image::default();
        }
        // The fixed layout has a bounded set of sizes at one DPI. Release the
        // previous monitor's samples when the window changes scale.
        if self.scale != scale {
            self.entries.clear();
            self.scale = scale;
        }
        let (x, crop_width) = crop_axis(region.x, region.width, size.width);
        let (y, crop_height) = crop_axis(region.y, region.height, size.height);
        if crop_width == 0 || crop_height == 0 {
            return Image::default();
        }
        // A uniform row or column can still be stretched by the renderer.
        // In particular, the full-window background is only one pixel wide.
        let width = if crop_width == 1 { 1 } else { width as u32 };
        let height = if crop_height == 1 { 1 } else { height as u32 };
        if (width, height) == (size.width, size.height)
            && (crop_width, crop_height) == (width, height)
        {
            return source;
        }
        if let Some(hit) = self.entries.iter().find(|entry| {
            entry.original == source
                && entry.region == region
                && (entry.image.size().width, entry.image.size().height) == (width, height)
        }) {
            return hit.image.clone();
        }

        let Some(pixels) = source.to_rgba8_premultiplied() else {
            return source;
        };
        let input =
            ImageBuffer::<Rgba<u8>, _>::from_raw(size.width, size.height, pixels.as_bytes())
                .expect("Slint image dimensions match its pixel buffer");
        let crop = input.view(x, y, crop_width, crop_height);
        // The separable triangle filter averages source pixels on minification.
        // Filtering premultiplied channels keeps transparent icon edges clean.
        let resized = imageops::resize(&*crop, width, height, imageops::FilterType::Triangle);
        let buffer =
            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(resized.as_raw(), width, height);
        let image = Image::from_rgba8_premultiplied(buffer);
        self.entries.push(Sample {
            original: source,
            region,
            image: image.clone(),
        });
        image
    }
}

pub fn attach(window: &CalculatorWindow) {
    let cache = RefCell::new(Samples::default());
    window
        .global::<ArtworkSampler>()
        .on_sample(move |source, region, width, height, scale| {
            cache
                .borrow_mut()
                .sample(source, region, width, height, scale)
        });
}

#[cfg(test)]
mod tests;
