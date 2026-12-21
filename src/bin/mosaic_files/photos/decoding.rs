use super::*;

pub(super) enum DecodeError {
    Read,
    Format,
    Limit,
}

impl From<image::ImageError> for DecodeError {
    fn from(error: image::ImageError) -> Self {
        match error {
            image::ImageError::Limits(_) => Self::Limit,
            image::ImageError::IoError(_) => Self::Read,
            _ => Self::Format,
        }
    }
}

pub(super) fn decode(photo: &Photo) -> Result<image::RgbaImage, DecodeError> {
    // Avoid opening special files such as pipes. Check the open handle too in case it changed.
    let check = |metadata: std::fs::Metadata| {
        if !metadata.is_file() {
            return Err(DecodeError::Read);
        }
        if metadata.len() > MAX_FILE_BYTES {
            return Err(DecodeError::Limit);
        }
        Ok(())
    };
    check(std::fs::metadata(&photo.path).map_err(|_| DecodeError::Read)?)?;
    let file = File::open(&photo.path).map_err(|_| DecodeError::Read)?;
    check(file.metadata().map_err(|_| DecodeError::Read)?)?;

    let mut reader = ImageReader::with_format(BufReader::new(file), photo.format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(DecodeError::Limit);
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image.into_rgba8())
}
