//! What a file in a terminal's output is, from its first bytes only — never its name (`terminal.resolvePath`'s
//! `image`, `terminal.openPath`'s `image`, `terminal.readImage`). The images the page shows are those Chrome decodes
//! with `createImageBitmap` (PNG, JPEG, GIF, WebP, AVIF, BMP, ICO); HEIC and TIFF are told apart to say Chrome cannot
//! show them; anything else — SVG too, which is markup and opens as text — is another file. The patterns are WHATWG's
//! "image type pattern matching", stricter where a text could pass for an image (BMP needs a known header size, ICO a
//! count that is not zero), plus AVIF by the brands of `ftyp`: the same rules as the page's own `sniffImage`.

/// The bytes the type is read from.
pub const HEAD_BYTES: usize = 64;

/// An image the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Avif,
    Bmp,
    Ico,
}

impl ImageKind {
    /// The media type the page is told.
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Avif => "image/avif",
            Self::Bmp => "image/bmp",
            Self::Ico => "image/x-icon",
        }
    }
}

/// What the first bytes of a file say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    Image(ImageKind),
    /// An image Chrome does not decode: `heic` or `tiff`.
    Unsupported(&'static str),
    /// Anything else.
    Other,
}

/// The header sizes a BMP may have (`BITMAPCOREHEADER` to `BITMAPV5HEADER`).
const BMP_HEADER_SIZES: [u32; 7] = [12, 40, 52, 56, 64, 108, 124];
const AVIF_BRANDS: [&[u8; 4]; 2] = [b"avif", b"avis"];
const HEIF_BRANDS: [&[u8; 4]; 8] = [
    b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1",
];

fn u16le(b: &[u8], at: usize) -> u32 {
    let byte = |i: usize| u32::from(b.get(i).copied().unwrap_or(0));
    byte(at) | (byte(at + 1) << 8)
}

fn u32le(b: &[u8], at: usize) -> u32 {
    u16le(b, at) | (u16le(b, at + 2) << 16)
}

fn u32be(b: &[u8], at: usize) -> u32 {
    let byte = |i: usize| u32::from(b.get(i).copied().unwrap_or(0));
    (byte(at) << 24) | (byte(at + 1) << 16) | (byte(at + 2) << 8) | byte(at + 3)
}

/// The brands of an ISO-BMFF `ftyp` box at the start: the major one first, then the compatible ones within the box
/// (and within `b`); `None` when there is no such box or it is shorter than 16 bytes.
fn ftyp_brands(b: &[u8]) -> Option<Vec<&[u8]>> {
    if b.get(4..8) != Some(b"ftyp".as_slice()) {
        return None;
    }
    let size = usize::try_from(u32be(b, 0))
        .unwrap_or(usize::MAX)
        .min(b.len());
    if size < 16 {
        return None;
    }
    let mut brands = vec![&b[8..12]];
    let mut at = 16;
    while at + 4 <= size {
        brands.push(&b[at..at + 4]);
        at += 4;
    }
    Some(brands)
}

/// The type of a file from its first bytes only (at most [`HEAD_BYTES`] of `head` are looked at), never its name.
pub fn sniff(head: &[u8]) -> Sniffed {
    let b = &head[..head.len().min(HEAD_BYTES)];
    if (b.starts_with(&[0, 0, 1, 0]) || b.starts_with(&[0, 0, 2, 0])) && u16le(b, 4) > 0 {
        return Sniffed::Image(ImageKind::Ico);
    }
    if b.starts_with(b"BM") && BMP_HEADER_SIZES.contains(&u32le(b, 14)) {
        return Sniffed::Image(ImageKind::Bmp);
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Sniffed::Image(ImageKind::Gif);
    }
    if b.starts_with(b"RIFF") && b.get(8..14) == Some(b"WEBPVP".as_slice()) {
        return Sniffed::Image(ImageKind::Webp);
    }
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Sniffed::Image(ImageKind::Png);
    }
    if b.starts_with(&[0xff, 0xd8, 0xff]) {
        return Sniffed::Image(ImageKind::Jpeg);
    }
    if let Some(brands) = ftyp_brands(b) {
        let is = |brand: &[u8], list: &[&[u8; 4]]| list.iter().any(|l| l.as_slice() == brand);
        let major = brands[0];
        if is(major, &AVIF_BRANDS) {
            return Sniffed::Image(ImageKind::Avif);
        }
        if (major == b"mif1" || major == b"msf1") && brands.iter().any(|b| is(b, &AVIF_BRANDS)) {
            return Sniffed::Image(ImageKind::Avif);
        }
        if is(major, &HEIF_BRANDS) {
            return Sniffed::Unsupported("heic");
        }
    }
    if b.starts_with(&[0x49, 0x49, 0x2a, 0x00]) || b.starts_with(&[0x4d, 0x4d, 0x00, 0x2a]) {
        return Sniffed::Unsupported("tiff");
    }
    Sniffed::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ISO-BMFF start: a `ftyp` box with `major` and the `compatible` brands.
    fn ftyp(major: [u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
        let size = u32::try_from(16 + 4 * compatible.len()).unwrap();
        let mut b = size.to_be_bytes().to_vec();
        b.extend_from_slice(b"ftyp");
        b.extend_from_slice(&major);
        b.extend_from_slice(&[0, 0, 0, 0]);
        for c in compatible {
            b.extend_from_slice(*c);
        }
        b
    }

    /// `BM`, a file size, reserved bytes, an offset, then the header size `size`.
    fn bmp(size: u32) -> Vec<u8> {
        let mut b = b"BM".to_vec();
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(&size.to_le_bytes());
        b.extend_from_slice(&[0; 16]);
        b
    }

    #[test]
    fn sniff_kinds() {
        use ImageKind::{Avif, Bmp, Gif, Ico, Jpeg, Png, Webp};
        let mut cases: Vec<(Vec<u8>, ImageKind)> = vec![
            (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec(), Png),
            (vec![0xff, 0xd8, 0xff, 0xe0, 0, 0x10], Jpeg),
            (b"GIF87a\x08\0\x08\0".to_vec(), Gif),
            (b"GIF89a\x08\0\x08\0".to_vec(), Gif),
            (b"RIFF\x4a\0\0\0WEBPVP8 ".to_vec(), Webp),
            (b"RIFF\x28\0\0\0WEBPVP8L".to_vec(), Webp),
            (ftyp(*b"avif", &[b"mif1"]), Avif),
            (ftyp(*b"avis", &[]), Avif),
            (ftyp(*b"mif1", &[b"avif"]), Avif),
            (ftyp(*b"msf1", &[b"miaf", b"avis"]), Avif),
            (vec![0, 0, 1, 0, 1, 0, 8, 8], Ico),
            (vec![0, 0, 2, 0, 1, 0, 8, 8], Ico),
        ];
        for size in BMP_HEADER_SIZES {
            cases.push((bmp(size), Bmp));
        }
        assert_eq!(cases.len(), 19);
        for (head, kind) in cases {
            assert_eq!(sniff(&head), Sniffed::Image(kind), "{head:?}");
        }
        assert_eq!(Png.mime(), "image/png");
        assert_eq!(Ico.mime(), "image/x-icon");
    }

    #[test]
    fn sniff_refusals() {
        for brand in [b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis"] {
            assert_eq!(
                sniff(&ftyp(*brand, &[b"mif1"])),
                Sniffed::Unsupported("heic")
            );
        }
        assert_eq!(
            sniff(&ftyp(*b"mif1", &[b"heic"])),
            Sniffed::Unsupported("heic")
        );
        assert_eq!(sniff(&ftyp(*b"msf1", &[])), Sniffed::Unsupported("heic"));
        assert_eq!(
            sniff(&[0x49, 0x49, 0x2a, 0x00, 8, 0, 0, 0]),
            Sniffed::Unsupported("tiff")
        );
        assert_eq!(
            sniff(&[0x4d, 0x4d, 0x00, 0x2a, 0, 0, 0, 8]),
            Sniffed::Unsupported("tiff")
        );
        for other in [
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"></svg>".to_vec(),
            bmp(13),
            vec![0, 0, 1, 0, 0, 0, 8, 8],
            b"GIF8".to_vec(),
            b"GIF88a".to_vec(),
            b"RIFF\0\0\0\0WAVEfmt ".to_vec(),
            ftyp(*b"isom", &[b"avif"]),
            ftyp(*b"mp42", &[b"isom"]),
            b"\0\0\0\x0cftypavif".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(sniff(&other), Sniffed::Other, "{other:?}");
        }
        // Only the first 64 bytes count: a brand past them is not seen.
        let mut late = ftyp(*b"mif1", &[b"miaf"; 12]);
        late.extend_from_slice(b"avif");
        let size = u32::try_from(late.len()).unwrap();
        late[..4].copy_from_slice(&size.to_be_bytes());
        assert!(late.len() > HEAD_BYTES);
        assert_eq!(sniff(&late), Sniffed::Unsupported("heic"));
    }

    /// The page's `sniffImage` tests (`packages/tools/logic/image-convert/src/logic.test.ts`, "types from the first
    /// bytes"), their fixtures written here as they are there: the same answers, but an SVG is another file here (it
    /// opens as text) where the tool reads it as SVG.
    #[test]
    fn sniff_vectors_match_tools() {
        use ImageKind::{Avif, Bmp, Gif, Ico, Jpeg, Png, Webp};
        let bytes = |b64: &str| devtab_companion_api::base64::decode(b64).expect("base64");
        for (b64, kind) in [
            (PNG_8X8, Png),
            (GIF_8X8, Gif),
            (BMP_8X8, Bmp),
            (ICO_8X8, Ico),
            (AVIF_8X8, Avif),
            (WEBP_LOSSY_8X8, Webp),
            (JPEG_8X8, Jpeg),
            (JPEG_CMYK_8X8, Jpeg),
        ] {
            let file = bytes(b64);
            assert_eq!(sniff(&file), Sniffed::Image(kind), "{kind:?}");
            assert_eq!(
                sniff(&file[..HEAD_BYTES.min(file.len())]),
                Sniffed::Image(kind)
            );
        }
        assert_eq!(sniff(&bytes(TIFF_8X8)), Sniffed::Unsupported("tiff"));
        assert_eq!(sniff(&bytes(HEIC_8X8)), Sniffed::Unsupported("heic"));
        for text in [
            "%PDF-1.7",
            "hello",
            "",
            "BM not a bitmap header",
            "<svg width=\"1\" height=\"1\"></svg>",
        ] {
            assert_eq!(sniff(text.as_bytes()), Sniffed::Other, "{text}");
        }
    }

    // The fixtures of the page's image tools (`packages/tools/logic/image-convert/src/testing/fixtures.ts`): an 8 × 8
    // gradient of their own, in each format.
    const PNG_8X8: &str = concat!(
        "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAYAAADED76LAAAAgUlEQVR4nBXOQREAQAjDQKQgBSlIqRSkIAUnvdxz",
        "Z/JIRMgZcoXcIQsPXnw4IuVMuVLulIUHL778QclZcpXcJQsPXnz1g5az5Wq5WxYevPj6B+JBPIgH8YAHLz79YHgY",
        "HoaH4QEPXnzzg+VheVgelgc8ePHtD46H4+F4OB7w4MWHH/qRl8FweERHAAAAAElFTkSuQmCC",
    );
    const GIF_8X8: &str = concat!(
        "R0lGODlhCAAIAPUAAAAAgCAAgAAggCAggEAAgGAAgEAggGAggABAgCBAgABggCBggEBAgGBAgEBggGBggIAAgKAA",
        "gIAggKAggMAAgOAAgMAggOAggIBAgKBAgIBggKBggMBAgOBAgMBggOBggACAgCCAgACggCCggECAgGCAgECggGCg",
        "gADAgCDAgADggCDggEDAgGDAgEDggGDggICAgKCAgICggKCggMCAgOCAgMCggOCggIDAgKDAgIDggKDggMDAgODA",
        "gMDggODggCH5BAAAAAAALAAAAAAIAAgAAAY6QECAUIBEKBXBwHCQTCwXRILRwGQ4HcXC8dBsPB9QiFSCxWg10ch0",
        "ks1sN1SK1cLleD3VyvXS7Xw/QQA7",
    );
    const BMP_8X8: &str = concat!(
        "Qk2KAQAAAAAAAIoAAAB8AAAACAAAAAgAAAABACAAAwAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAD/AAD/AAD/AAAA",
        "AAAA/0JHUnOPwvUoUbgeFR6F6wEzMzMTZmZmJmZmZgaZmZkJPQrXAyhcjzIAAAAAAAAAAAAAAAAEAAAAAAAAAAAA",
        "AAAAAAAAgOAA/4DgIP+A4ED/gOBg/4DggP+A4KD/gODA/4Dg4P+AwAD/gMAg/4DAQP+AwGD/gMCA/4DAoP+AwMD/",
        "gMDg/4CgAP+AoCD/gKBA/4CgYP+AoID/gKCg/4CgwP+AoOD/gIAA/4CAIP+AgED/gIBg/4CAgP+AgKD/gIDA/4CA",
        "4P+AYAD/gGAg/4BgQP+AYGD/gGCA/4BgoP+AYMD/gGDg/4BAAP+AQCD/gEBA/4BAYP+AQID/gECg/4BAwP+AQOD/",
        "gCAA/4AgIP+AIED/gCBg/4AggP+AIKD/gCDA/4Ag4P+AAAD/gAAg/4AAQP+AAGD/gACA/4AAoP+AAMD/gADg/w==",
    );
    const ICO_8X8: &str = concat!(
        "AAABAAEACAgAAAEAIABIAQAAFgAAACgAAAAIAAAAEAAAAAEAIAAAAAAAAAEAAAAAAAAAAAAAAAAAAAAAAACA4AD/",
        "gOAg/4DgQP+A4GD/gOCA/4DgoP+A4MD/gODg/4DAAP+AwCD/gMBA/4DAYP+AwID/gMCg/4DAwP+AwOD/gKAA/4Cg",
        "IP+AoED/gKBg/4CggP+AoKD/gKDA/4Cg4P+AgAD/gIAg/4CAQP+AgGD/gICA/4CAoP+AgMD/gIDg/4BgAP+AYCD/",
        "gGBA/4BgYP+AYID/gGCg/4BgwP+AYOD/gEAA/4BAIP+AQED/gEBg/4BAgP+AQKD/gEDA/4BA4P+AIAD/gCAg/4Ag",
        "QP+AIGD/gCCA/4AgoP+AIMD/gCDg/4AAAP+AACD/gABA/4AAYP+AAID/gACg/4AAwP+AAOD/AAAAAAAAAAAAAAAA",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    );
    const AVIF_8X8: &str = concat!(
        "AAAAHGZ0eXBhdmlmAAAAAG1pZjFhdmlmbWlhZgAAAXBtZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAA",
        "AAAAAAAAAAAAADRpbG9jAAAAAERAAAIAAQAAAAABlAABAAAAAAAAAC4AAgAAAAABwgABAAAAAAAAABUAAAA4aWlu",
        "ZgAAAAAAAgAAABVpbmZlAgAAAAABAABhdjAxAAAAABVpbmZlAgAAAAACAABhdjAxAAAAAA5waXRtAAAAAAABAAAA",
        "r2lwcnAAAACKaXBjbwAAAAxhdjFDgQAMAAAAABRpc3BlAAAAAAAAAAgAAAAIAAAAEHBpeGkAAAAAAwgICAAAAAxh",
        "djFDgQAcAAAAAA5waXhpAAAAAAEIAAAAOGF1eEMAAAAAdXJuOm1wZWc6bXBlZ0I6Y2ljcDpzeXN0ZW1zOmF1eGls",
        "aWFyeTphbHBoYQAAAAAdaXBtYQAAAAAAAAACAAEDgQIDAAIEhAIFhgAAABppcmVmAAAAAAAAAA5hdXhsAAIAAQAB",
        "AAAAS21kYXQSAAoIGAi/aICGg0IyIBlHh4Yhh5555oAAAJBBB/Sk0ogfE//XizCjLTEgH/sUEgAKBRgIv2FQMgoY",
        "ACihAAIhG6Ng",
    );
    const WEBP_LOSSY_8X8: &str = concat!(
        "UklGRkoAAABXRUJQVlA4ID4AAADQAQCdASoIAAgAAgA0JbACdAD0Me9oQAD++V+m2bBfPb6KQ16mahz8ivOjvdK/",
        "/6uaO/2DPkz/bP/jsnIgAA==",
    );
    const JPEG_8X8: &str = concat!(
        "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsO",
        "CwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ",
        "EBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAAIAAgDAREAAhEBAxEB/8QAFAABAAAAAAAAAAAAAAAAAAAA",
        "Bv/EABoQAAAHAAAAAAAAAAAAAAAAAAAHCCUzQlH/xAAVAQEBAAAAAAAAAAAAAAAAAAACBf/EABoRAAICAwAAAAAA",
        "AAAAAAAAAAAHBiIxM1H/2gAMAwEAAhEDEQA/ADJUJUhbcoKshYGbgTzR134f/9k=",
    );
    const JPEG_CMYK_8X8: &str = concat!(
        "/9j/7gAOQWRvYmUAZAAAAAAC/9sAQwADAgICAgIDAgICAwMDAwQGBAQEBAQIBgYFBgkICgoJCAkJCgwPDAoLDgsJ",
        "CQ0RDQ4PEBAREAoMEhMSEBMPEBAQ/9sAQwEDAwMEAwQIBAQIEAsJCxAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ",
        "EBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ/8AAFAgACAAIBAERAAIRAQMRAQQRAP/EABQAAQAAAAAAAAAAAAAAAAAA",
        "AAf/xAAgEAACAAUFAQAAAAAAAAAAAAABAgMFBhEhAAQHEjEI/8QAFQEBAQAAAAAAAAAAAAAAAAAABAb/xAAeEQAB",
        "AwQDAAAAAAAAAAAAAAACAAQRAQMFBwYIQf/aAA4EAQACEQMRBAAAPwASrv6w5Ng11D38+LCXEsjukUt1JIsSLDGP",
        "dRXA9L2cbB0GkpPYrR7A8gbtmExPibeK+K62pitthNptKXTbI3V3W563IyceY1//2Q==",
    );
    const TIFF_8X8: &str = concat!(
        "SUkqAAgBAAAAAID/IACA/0AAgP9gAID/gACA/6AAgP/AAID/4ACA/wAggP8gIID/QCCA/2AggP+AIID/oCCA/8Ag",
        "gP/gIID/AECA/yBAgP9AQID/YECA/4BAgP+gQID/wECA/+BAgP8AYID/IGCA/0BggP9gYID/gGCA/6BggP/AYID/",
        "4GCA/wCAgP8ggID/QICA/2CAgP+AgID/oICA/8CAgP/ggID/AKCA/yCggP9AoID/YKCA/4CggP+goID/wKCA/+Cg",
        "gP8AwID/IMCA/0DAgP9gwID/gMCA/6DAgP/AwID/4MCA/wDggP8g4ID/QOCA/2DggP+A4ID/oOCA/8DggP/g4ID/",
        "EAAAAQMAAQAAAAgAAAABAQMAAQAAAAgAAAACAQMABAAAAM4BAAADAQMAAQAAAAEAAAAGAQMAAQAAAAIAAAAKAQMA",
        "AQAAAAEAAAARAQQAAQAAAAgAAAASAQMAAQAAAAEAAAAVAQMAAQAAAAQAAAAWAQMAAQAAAAgAAAAXAQQAAQAAAAAB",
        "AAAcAQMAAQAAAAEAAAApAQMAAgAAAAAAAQA+AQUAAgAAAAYCAAA/AQUABgAAANYBAABSAQMAAQAAAAIAAAAAAAAA",
        "CAAIAAgACACF61EAAACAAMP1qAAAAAACzcxMAAAAAAHNzEwAAACAAM3MTAAAAAACj8L1AAAAABA3GqAAAAAAAiuH",
        "CgAAACAA",
    );
    const HEIC_8X8: &str = concat!(
        "AAAAHGZ0eXBoZWljAAAAAG1pZjFoZWljbWlhZgAAAldtZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAA",
        "AAAAAAAAAAAAADRpbG9jAAAAAERAAAIAAQAAAAACewABAAAAAAAAAEAAAgAAAAACuwABAAAAAAAAACMAAAA4aWlu",
        "ZgAAAAAAAgAAABVpbmZlAgAAAAABAABodmMxAAAAABVpbmZlAgAAAAACAABodmMxAAAAAA5waXRtAAAAAAABAAAB",
        "lmlwcnAAAAFvaXBjbwAAAHVodmNDAQNwAAAAAAAAAAAAHvAA/P34+AAADwNgAAEAGEABDAH//wNwAAADAJAAAAMA",
        "AAMAHroCQGEAAQApQgEBA3AAAAMAkAAAAwAAAwAeoCCBBZbqrprm4CGgwIAAAAyAAAADAIRiAAEABkQBwXPBiQAA",
        "ABRpc3BlAAAAAAAAAEAAAABAAAAAKGNsYXAAAAAIAAAAAQAAAAgAAAAB////yAAAAAL////IAAAAAgAAABBwaXhp",
        "AAAAAAMICAgAAABxaHZjQwEECAAAAAAAAAAAAB7wAPz8+PgAAA8DYAABABdAAQwB//8ECAAAAwCf+AAAAwAAHroC",
        "QGEAAQAmQgEBBAgAAAMAn/gAAAMAAB7AggQWW6q6a5sCAAADADIAAAMAAhBiAAEABkQBwXPBiQAAAA5waXhpAAAA",
        "AAEIAAAAJ2F1eEMAAAAAdXJuOm1wZWc6aGV2YzoyMDE1OmF1eGlkOjEAAAAAH2lwbWEAAAAAAAAAAgABBIECBIMA",
        "AgWFAgaHgwAAABppcmVmAAAAAAAAAA5hdXhsAAIAAQABAAAAa21kYXQAAAA8KAGvEyF2o0DlMgzEua4SHVkeB3Jk",
        "F5BaP/17Sp2BCOtGg//Z8rU7LFiwzctvEejkfxEURKnApWskdrE4AAAAHygBriZCSiTn1w2z/hvHF2FVc1OybCBi",
        "RCkSgGP19K4=",
    );
}
