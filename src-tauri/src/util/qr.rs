//! QR codes for share URLs (open the site on a phone).

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};

/// `text` as a QR code SVG, black on white with a quiet zone, scaling to its container.
pub fn svg(text: &str) -> Result<String, String> {
    if text.len() > 1000 {
        return Err("too long for a QR code".into());
    }
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M)
        .map_err(|e| e.to_string())?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(160, 160)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build())
}

#[cfg(test)]
mod tests {
    #[test]
    fn makes_an_svg() {
        let s = super::svg("https://ending-quiet-ridge-plates.trycloudflare.com").unwrap();
        assert!(s.starts_with("<?xml") && s.contains("<svg") && s.contains("#000000"));
        assert!(super::svg(&"x".repeat(2000)).is_err());
    }
}
