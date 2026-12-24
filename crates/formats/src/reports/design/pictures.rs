use anyhow::{Context, Result, ensure};
use image::{ImageFormat, ImageReader, Rgb, RgbImage, codecs::jpeg::JpegEncoder};
use jacaplan_core::report::{REPORT_PICTURE_EDGE, ReportPicture};
use std::{io::Cursor, path::Path};

pub fn open_report_picture(path: &Path) -> Result<ReportPicture> {
    let bytes = crate::read_file(path)?;
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)),
        "Choose a PNG or JPEG picture."
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().context("Reading the report picture")?;
    let edge = u32::from(REPORT_PICTURE_EDGE);
    let image = if image.width().max(image.height()) > edge {
        image.thumbnail(edge, edge)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    let rgb = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u16::from);
        let composite = |channel| ((channel * a + 255 * (255 - a) + 127) / 255) as u8;
        Rgb([composite(r), composite(g), composite(b)])
    });
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 91).encode_image(&rgb)?;
    Ok(ReportPicture {
        width: rgba.width() as u16,
        height: rgba.height() as u16,
        jpeg: bytes.into(),
    })
}

pub fn report_picture_pixels(picture: &ReportPicture) -> Result<RgbImage> {
    ensure!(picture.valid(), "The embedded report picture is invalid.");
    let mut reader = ImageReader::with_format(Cursor::new(&picture.jpeg), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(u32::from(REPORT_PICTURE_EDGE));
    limits.max_image_height = Some(u32::from(REPORT_PICTURE_EDGE));
    limits.max_alloc = Some(18 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .context("Reading the embedded report picture")?
        .into_rgb8();
    ensure!(
        image.dimensions() == (u32::from(picture.width), u32::from(picture.height)),
        "The report picture dimensions do not match its data."
    );
    Ok(image)
}
