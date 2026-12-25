use crate::domain::{THUMB_MAX_EDGE, mime_thumbable, normalize_mime};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat};
use std::io::Cursor;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;
use uuid::Uuid;

pub async fn make_thumb(mime: &str, src: &Path, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if !mime_thumbable(mime) {
        return Err("mime без превью".into());
    }
    let mime = normalize_mime(mime);
    let jpeg = if mime.starts_with("video/") {
        video_frame_jpeg(src).await?
    } else {
        bytes.to_vec()
    };
    tokio::task::spawn_blocking(move || encode_jpeg_thumb(&jpeg))
        .await
        .map_err(|e| e.to_string())?
}

fn encode_jpeg_thumb(raw: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(raw).map_err(|e| e.to_string())?;
    let fitted = fit(img, THUMB_MAX_EDGE);
    let mut out = Cursor::new(Vec::new());
    fitted
        .write_to(&mut out, ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn fit(img: DynamicImage, max_edge: u32) -> DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w <= max_edge && h <= max_edge {
        return img;
    }
    img.resize(max_edge, max_edge, FilterType::Triangle)
}

async fn video_frame_jpeg(src: &Path) -> Result<Vec<u8>, String> {
    let tmp = std::env::temp_dir().join(format!("voosu-thumb-{}.jpg", Uuid::new_v4().simple()));
    let status = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                "0.4",
                "-i",
            ])
            .arg(src)
            .args(["-frames:v", "1", "-q:v", "4"])
            .arg(&tmp)
            .status(),
    )
    .await
    .map_err(|_| "ffmpeg timeout".to_string())?
    .map_err(|e| format!("ffmpeg: {e}"))?;
    let bytes = tokio::fs::read(&tmp).await;
    let _ = tokio::fs::remove_file(&tmp).await;
    if !status.success() {
        return Err("ffmpeg frame".into());
    }
    bytes.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};

    #[test]
    fn jpeg_thumb_fits_max_edge() {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_fn(800, 400, |_, _| Rgb([20, 40, 80]));
        let mut raw = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut raw, ImageFormat::Png)
            .unwrap();
        let thumb = encode_jpeg_thumb(&raw.into_inner()).unwrap();
        let decoded = image::load_from_memory(&thumb).unwrap();
        assert!(decoded.width() <= THUMB_MAX_EDGE);
        assert!(decoded.height() <= THUMB_MAX_EDGE);
        assert!(decoded.width() > 0);
    }
}
