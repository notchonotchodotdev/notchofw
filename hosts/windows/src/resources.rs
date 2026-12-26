//! The app's icon resource (NOT-517): the build script writes the app icon's PNGs as a compiled
//! resource file (`.res`) that `link.exe` takes as an input, so no resource compiler is needed.
//! Shared with `build.rs` through `#[path]`, and tested here on every OS.

/// `RT_ICON` and `RT_GROUP_ICON`, the resource types of an icon's images and of its group.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// The group's id: the first icon group is the executable's icon (`notcho.exe,0`).
pub const ICON_ID: u16 = 1;
/// `MOVEABLE | DISCARDABLE` (and `PURE` for the group), as `rc.exe` writes icons.
const ICON_FLAGS: u16 = 0x1010;
const GROUP_FLAGS: u16 = 0x1030;
/// English (United States), the language `rc.exe` gives a resource by default.
const LANGUAGE: u16 = 0x0409;

/// A `.res` file holding one icon group, id `ICON_ID`, of `pngs` (PNG images, which icons may
/// hold since Windows Vista), each image its own `RT_ICON` numbered from 1.
///
/// # Panics
/// When an image isn't a PNG, or is larger than an icon's 256 px.
pub fn icon_res(pngs: &[&[u8]]) -> Vec<u8> {
    // A `.res` file starts with an empty entry.
    let mut res = entry(0, 0, 0, &[]);
    let mut group = [
        0u16.to_le_bytes(),
        1u16.to_le_bytes(),
        count(pngs.len()).to_le_bytes(),
    ]
    .concat();
    for (index, png) in pngs.iter().enumerate() {
        let id = count(index + 1);
        let (width, height) = png_size(png);
        group.extend([side(width), side(height), 0, 0]);
        group.extend(1u16.to_le_bytes()); // planes
        group.extend(32u16.to_le_bytes()); // bits per pixel
        group.extend(
            u32::try_from(png.len())
                .expect("an icon image under 4 GB")
                .to_le_bytes(),
        );
        group.extend(id.to_le_bytes());
        res.extend(entry(RT_ICON, id, ICON_FLAGS, png));
    }
    res.extend(entry(RT_GROUP_ICON, ICON_ID, GROUP_FLAGS, &group));
    res
}

/// One resource: its header (with the type and name as numbers), then its data, padded to 4 bytes.
fn entry(kind: u16, name: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(32 + data.len() + 3);
    entry.extend(
        u32::try_from(data.len())
            .expect("a resource under 4 GB")
            .to_le_bytes(),
    );
    entry.extend(32u32.to_le_bytes()); // the header's size
    for number in [0xFFFF, kind, 0xFFFF, name] {
        entry.extend(u16::to_le_bytes(number));
    }
    entry.extend(0u32.to_le_bytes()); // data version
    entry.extend(flags.to_le_bytes());
    entry.extend(if kind == 0 { 0 } else { LANGUAGE }.to_le_bytes());
    entry.extend([0; 8]); // version and characteristics
    entry.extend(data);
    entry.resize(entry.len().next_multiple_of(4), 0);
    entry
}

/// A PNG's width and height, from its `IHDR` chunk.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert!(
        png.len() >= 24 && png.starts_with(b"\x89PNG\r\n\x1a\n") && &png[12..16] == b"IHDR",
        "an icon image must be a PNG"
    );
    let number = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    (number(16), number(20))
}

/// A side as an icon directory writes it: 0 means 256.
fn side(pixels: u32) -> u8 {
    assert!(
        pixels > 0 && pixels <= 256,
        "an icon image is at most 256 px"
    );
    u8::try_from(pixels % 256).expect("under 256")
}

fn count(value: usize) -> u16 {
    u16::try_from(value).expect("fewer than 65,536 icon images")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of a PNG `size` px square: its signature and `IHDR` chunk, then `tail`.
    fn png(size: u32, tail: &[u8]) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend(size.to_be_bytes());
        png.extend(size.to_be_bytes());
        png.extend(tail);
        png
    }

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// The entries of a `.res` file: (type, name, flags, language, data).
    fn entries(res: &[u8]) -> Vec<(u16, u16, u16, u16, &[u8])> {
        let mut entries = Vec::new();
        let mut at = 0;
        while at < res.len() {
            let size = u32_at(res, at) as usize;
            assert_eq!(u32_at(res, at + 4), 32, "the header's size");
            assert_eq!(
                (u16_at(res, at + 8), u16_at(res, at + 12)),
                (0xFFFF, 0xFFFF)
            );
            entries.push((
                u16_at(res, at + 10),
                u16_at(res, at + 14),
                u16_at(res, at + 20),
                u16_at(res, at + 22),
                &res[at + 32..at + 32 + size],
            ));
            at += (32 + size).next_multiple_of(4);
        }
        assert_eq!(at, res.len(), "each entry is padded to 4 bytes");
        entries
    }

    #[test]
    fn writes_each_image_and_a_group_naming_them() {
        let small = png(16, b"a");
        let large = png(256, b"bcde");
        let res = icon_res(&[&small, &large]);
        let entries = entries(&res);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0], (0, 0, 0, 0, &[][..]), "the empty first entry");
        assert_eq!(entries[1], (RT_ICON, 1, 0x1010, 0x0409, &small[..]));
        assert_eq!(entries[2], (RT_ICON, 2, 0x1010, 0x0409, &large[..]));
        let (kind, name, flags, language, group) = entries[3];
        assert_eq!(
            (kind, name, flags, language),
            (RT_GROUP_ICON, 1, 0x1030, 0x0409)
        );
        let mut expected = vec![0, 0, 1, 0, 2, 0];
        expected.extend([16, 16, 0, 0, 1, 0, 32, 0]);
        expected.extend(u32::try_from(small.len()).unwrap().to_le_bytes());
        expected.extend([1, 0]);
        // 256 px is written as 0.
        expected.extend([0, 0, 0, 0, 1, 0, 32, 0]);
        expected.extend(u32::try_from(large.len()).unwrap().to_le_bytes());
        expected.extend([2, 0]);
        assert_eq!(group, &expected[..]);
    }

    #[test]
    fn leaves_an_aligned_image_unpadded() {
        let aligned = png(32, &[]);
        assert_eq!(aligned.len() % 4, 0);
        let res = icon_res(&[&aligned]);
        assert_eq!(entries(&res)[1].4, &aligned[..]);
        assert_eq!(res.len(), 32 + 32 + aligned.len() + 32 + 20);
    }

    #[test]
    #[should_panic(expected = "an icon image must be a PNG")]
    fn refuses_an_image_that_isnt_a_png() {
        icon_res(&[b"GIF89a, not a PNG at all"]);
    }

    #[test]
    #[should_panic(expected = "an icon image must be a PNG")]
    fn refuses_a_truncated_png() {
        icon_res(&[&png(16, &[])[..20]]);
    }

    #[test]
    #[should_panic(expected = "an icon image must be a PNG")]
    fn refuses_a_png_without_its_header_chunk() {
        let mut image = png(16, &[]);
        image[12] = b'X';
        icon_res(&[&image]);
    }

    #[test]
    #[should_panic(expected = "at most 256 px")]
    fn refuses_an_image_larger_than_an_icon() {
        icon_res(&[&png(512, &[])]);
    }

    #[test]
    #[should_panic(expected = "at most 256 px")]
    fn reads_each_byte_of_a_side() {
        // 65,552 px, whose low byte alone would be 16.
        icon_res(&[&png(0x0001_0010, &[])]);
    }

    #[test]
    #[should_panic(expected = "at most 256 px")]
    fn refuses_an_empty_image() {
        icon_res(&[&png(0, &[])]);
    }
}
