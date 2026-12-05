//! Small cached cover derivatives. Blur and fading run only when the source changes.
use gpui_kit::RenderImage;
use std::sync::Arc;

pub(super) struct MediaArtwork {
    pub cover: Arc<RenderImage>,
    pub backdrop: Arc<RenderImage>,
}

pub(super) fn decode(source: &str) -> Option<MediaArtwork> {
    let bytes = decode_data_url(source)?;
    let cover = read_bounded_image(&bytes, 128)?;
    let backdrop = make_backdrop(&cover);
    Some(MediaArtwork {
        cover: render_image(cover),
        backdrop: render_image(backdrop),
    })
}

/// Decodes the small app icon a phone attaches to a notification. Bounded the
/// same way as covers so a hostile peer cannot make the UI decode a huge image.
pub(super) fn decode_notification_icon(source: &str) -> Option<Arc<RenderImage>> {
    let bytes = decode_data_url(source)?;
    Some(render_image(read_bounded_image(&bytes, 64)?))
}

fn decode_data_url(source: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let (_, data) = source.split_once(',')?;
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

fn read_bounded_image(bytes: &[u8], box_size: u32) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    Some(
        reader
            .decode()
            .ok()?
            .thumbnail(box_size, box_size)
            .into_rgba8(),
    )
}

fn make_backdrop(cover: &image::RgbaImage) -> image::RgbaImage {
    // A wide, low-resolution blur is enough once stretched behind the native UI.
    let small = image::imageops::resize(cover, 256, 160, image::imageops::FilterType::Triangle);
    let mut backdrop = image::imageops::blur(&small, 8.);
    let last_row = backdrop.height().saturating_sub(1).max(1) as f32;
    for (_, y, pixel) in backdrop.enumerate_pixels_mut() {
        // Keep a visible cover wash behind the header/media before fading down.
        let t = ((y as f32 / last_row - 0.35) / 0.65).clamp(0., 1.);
        let fade = 1. - t * t * (3. - 2. * t);
        pixel[3] = (pixel[3] as f32 * fade).round() as u8;
    }
    backdrop
}

fn render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn backdrop_preserves_cover_color_and_fades_to_transparent() {
        let cover = image::RgbaImage::from_pixel(32, 32, image::Rgba([210, 80, 35, 255]));
        let backdrop = super::make_backdrop(&cover);
        assert_eq!(backdrop.dimensions(), (256, 160));
        assert_eq!(backdrop.get_pixel(96, 0).0, [210, 80, 35, 255]);
        assert_eq!(backdrop.get_pixel(96, 50)[3], 255);
        assert_eq!(backdrop.get_pixel(96, 159)[3], 0);
        for y in 1..160 {
            assert!(backdrop.get_pixel(96, y)[3] <= backdrop.get_pixel(96, y - 1)[3]);
        }
    }

    #[test]
    fn invalid_sources_do_not_create_a_backdrop() {
        for source in [
            "",
            "data:image/png;base64,???",
            "data:image/png;base64,aGVsbG8=",
        ] {
            assert!(super::decode(source).is_none());
        }
    }
}
