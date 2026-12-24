//! The chip an ESP-IDF image was built for, from the image's own header. ESP-IDF v5.5.5,
//! `components/bootloader_support/include/esp_app_format.h`: `esp_image_header_t` starts with
//! the magic byte and holds `chip_id` at byte 12, and `esp_chip_id_t` lists the IDs.

/// An image's first byte, `ESP_IMAGE_HEADER_MAGIC`.
pub(crate) const MAGIC: u8 = 0xe9;
/// The size of `esp_image_header_t`.
pub(crate) const HEADER: usize = 24;

/// The name of the chip an app or a bootloader was built for, or `None` when `bytes` are no image,
/// or one for a chip this list does not name.
pub fn built_for(bytes: &[u8]) -> Option<&'static str> {
    let header = bytes.get(..HEADER)?;
    if header[0] != MAGIC {
        return None;
    }
    Some(match u16::from_le_bytes([header[12], header[13]]) {
        0x00 => "ESP32",
        0x02 => "ESP32-S2",
        0x05 => "ESP32-C3",
        0x09 => "ESP32-S3",
        0x0c => "ESP32-C2",
        0x0d => "ESP32-C6",
        0x10 => "ESP32-H2",
        0x12 => "ESP32-P4",
        0x14 => "ESP32-C61",
        0x17 => "ESP32-C5",
        0x19 => "ESP32-H21",
        0x1c => "ESP32-H4",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_names_its_chip_and_other_bytes_name_none() {
        let mut image = [0; HEADER];
        assert_eq!(built_for(&image), None, "no magic byte");
        image[0] = MAGIC;
        assert_eq!(built_for(&image), Some("ESP32"));
        assert_eq!(built_for(&image[..HEADER - 1]), None, "cut short");
        image[12] = 0x09;
        assert_eq!(built_for(&image), Some("ESP32-S3"));
        image[13] = 0xff;
        assert_eq!(built_for(&image), None, "an ID no chip has");
    }
}
