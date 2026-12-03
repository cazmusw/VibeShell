use gtk::{gdk, glib, prelude::*};
use std::collections::HashMap;

const MAX_SOURCE_EDGE: usize = 1024;
const MAX_SOURCE_BYTES: usize = MAX_SOURCE_EDGE * MAX_SOURCE_EDGE * 4;
const MAX_WIDTH: usize = 192;
const MAX_HEIGHT: usize = 112;

struct Preview {
    width: usize,
    height: usize,
    channels: usize,
    bytes: Vec<u8>,
}

pub(super) fn texture(hints: &HashMap<String, glib::Variant>) -> Option<gdk::Texture> {
    let preview = ["image-data", "image_data", "icon_data"]
        .into_iter()
        .filter_map(|key| hints.get(key))
        .find_map(Preview::parse)?;
    let format = if preview.channels == 4 {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    Some(
        gdk::MemoryTexture::new(
            preview.width as i32,
            preview.height as i32,
            format,
            &glib::Bytes::from_owned(preview.bytes),
            preview.width * preview.channels,
        )
        .upcast(),
    )
}

impl Preview {
    fn parse(value: &glib::Variant) -> Option<Self> {
        if value.type_().as_str() != "(iiibiiay)" {
            return None;
        }
        let width = usize::try_from(value.child_get::<i32>(0)).ok()?;
        let height = usize::try_from(value.child_get::<i32>(1)).ok()?;
        let stride = usize::try_from(value.child_get::<i32>(2)).ok()?;
        let channels = if value.child_get::<bool>(3) { 4 } else { 3 };
        if !(1..=MAX_SOURCE_EDGE).contains(&width)
            || !(1..=MAX_SOURCE_EDGE).contains(&height)
            || value.child_get::<i32>(4) != 8
            || value.child_get::<i32>(5) != channels as i32
            || !(width * channels..=MAX_SOURCE_BYTES).contains(&stride)
        {
            return None;
        }
        let data = value.child_value(6);
        let data = data.fixed_array::<u8>().ok()?;
        let minimum = (height - 1)
            .checked_mul(stride)?
            .checked_add(width * channels)?;
        let maximum = height.checked_mul(stride)?.min(MAX_SOURCE_BYTES);
        if !(minimum..=maximum).contains(&data.len()) {
            return None;
        }

        let out_width = width
            .min(MAX_WIDTH)
            .min((width * MAX_HEIGHT / height).max(1));
        let out_height = height
            .min(MAX_HEIGHT)
            .min((height * MAX_WIDTH / width).max(1));
        let mut bytes = Vec::with_capacity(out_width * out_height * channels);
        // Sample only the pixels that fit the preview. Do not copy padding or the full image.
        for y in 0..out_height {
            let row = y * height / out_height * stride;
            for x in 0..out_width {
                let offset = row + x * width / out_width * channels;
                bytes.extend_from_slice(&data[offset..offset + channels]);
            }
        }
        Some(Self {
            width: out_width,
            height: out_height,
            channels,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_padding_between_rows_and_preserves_rgba() {
        let bytes = vec![1u8, 2, 3, 4, 99, 99, 5, 6, 7, 8];
        let image = (1, 2, 6, true, 8, 4, bytes).to_variant();
        let preview = Preview::parse(&image).unwrap();
        assert_eq!((preview.width, preview.height, preview.channels), (1, 2, 4));
        assert_eq!(preview.bytes, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn rejects_invalid_layout_and_oversized_input() {
        for descriptor in [
            (2, 2, 5, false, 8, 3),
            (2, 2, 6, true, 8, 3),
            (2, 2, 6, false, 16, 3),
            (0, 2, 6, false, 8, 3),
            (1025, 2, 6, false, 8, 3),
            (2, 2, i32::MAX, false, 8, 3),
        ] {
            let (w, h, stride, alpha, bits, channels) = descriptor;
            let variant = (w, h, stride, alpha, bits, channels, vec![0u8; 12]).to_variant();
            assert!(Preview::parse(&variant).is_none());
        }
        assert!(Preview::parse(&(2, 2, 6, false, 8, 3, vec![0u8; 11]).to_variant()).is_none());
        assert!(Preview::parse(&"not pixels".to_variant()).is_none());
    }

    #[test]
    fn bounds_the_retained_pixels_and_keeps_aspect_ratio() {
        let preview =
            Preview::parse(&(400, 200, 1200, false, 8, 3, vec![123u8; 240_000]).to_variant())
                .unwrap();
        assert_eq!((preview.width, preview.height), (192, 96));
        assert_eq!(preview.bytes.len(), 192 * 96 * 3);
        assert!(preview.bytes.iter().all(|&component| component == 123));
    }
}
