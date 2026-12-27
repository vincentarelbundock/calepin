//! What `calepin.notebook` cannot do in Typst itself: decode and encode base64,
//! and clean up text written for a terminal. Typst code reads the notebook.
// Shared with the CLI, which cleans engine output before saving it.
#[path = "../../calepin/src/engines/terminal.rs"]
mod terminal;
pub use terminal::plain_text;

use base64::{engine::general_purpose::STANDARD, Engine};

/// Jupyter may wrap base64 text or end it with a newline.
pub fn decode(payload: &[u8]) -> Result<Vec<u8>, String> {
    let invalid = || String::from("Invalid base64 image");
    if let Some(image) = decode_plain(payload) {
        return Ok(image);
    }
    let mut clean = payload.to_vec();
    clean.retain(|byte| !byte.is_ascii_whitespace());
    decode_plain(&clean).ok_or_else(invalid)
}

/// Typst interprets WebAssembly, so the number of instructions per character is
/// what counts. Tables hold each character already shifted into place, and one
/// check at the end finds any character that does not belong.
fn decode_plain(payload: &[u8]) -> Option<Vec<u8>> {
    let place = |group: &[u8]| {
        TABLES[0][group[0] as usize]
            | TABLES[1][group[1] as usize]
            | TABLES[2][group[2] as usize]
            | TABLES[3][group[3] as usize]
    };
    // The last group may be padded, and says whether the length is right.
    let (body, tail) = payload.split_at(payload.len().saturating_sub(1) / 8 * 8);
    let tail = STANDARD.decode(tail).ok()?;
    let length = body.len() / 4 * 3;
    // Each step writes eight bytes, of which the next one replaces two.
    let mut image = vec![0; length + 8];
    let (mut seen, mut end) = (0, 0);
    for group in body.as_chunks::<8>().0 {
        let (first, second) = (place(&group[..4]), place(&group[4..]));
        seen |= first | second;
        let bytes = u64::from(first) | u64::from(second) << 24;
        image[end..end + 8].copy_from_slice(&bytes.to_le_bytes());
        end += 6;
    }
    image.truncate(length);
    image.extend(tail);
    (seen & INVALID == 0 && !image.is_empty()).then_some(image)
}

const INVALID: u32 = 1 << 31;
static TABLES: [[u32; 256]; 4] = tables();

const fn tables() -> [[u32; 256]; 4] {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut tables = [[INVALID; 256]; 4];
    let mut value = 0;
    while value < 64 {
        let mut place = 0;
        while place < 4 {
            // Three bytes, first byte lowest, so that they can be stored at once.
            let bits = (value as u32) << (18 - 6 * place);
            tables[place][alphabet[value] as usize] = bits.swap_bytes() >> 8;
            place += 1;
        }
        value += 1;
    }
    tables
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use wasm_minimal_protocol::{initiate_protocol, wasm_func};

    initiate_protocol!();

    #[wasm_func]
    fn plain(bytes: &[u8]) -> Result<Vec<u8>, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        Ok(plain_text(text).into_owned().into_bytes())
    }

    #[wasm_func]
    fn decode64(bytes: &[u8]) -> Result<Vec<u8>, String> {
        decode(bytes)
    }

    #[wasm_func]
    fn encode64(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok(STANDARD.encode(bytes).into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding_agrees_with_the_standard_decoder() {
        let image: Vec<u8> = (0..=255)
            .cycle()
            .map(|n: u8| n.wrapping_mul(181))
            .take(600)
            .collect();
        for length in 1..60 {
            let mut text = STANDARD.encode(&image[length..length * 2]).into_bytes();
            assert_eq!(decode(&text).unwrap(), image[length..length * 2]);
            let place = length * 7 % text.len();
            for byte in (0..=255).filter(|byte: &u8| !byte.is_ascii_whitespace()) {
                text[place] = byte;
                assert_eq!(
                    decode(&text).ok(),
                    STANDARD.decode(&text).ok(),
                    "{byte} at {place}"
                );
            }
        }
    }

    #[test]
    fn images_decode_with_line_breaks_and_fail_when_invalid() {
        assert_eq!(decode(b"aGVs\nbG8=\n").unwrap(), b"hello");
        for payload in ["", "\n", "invalid!", "aGVsbG8"] {
            assert!(decode(payload.as_bytes()).is_err(), "{payload:?}");
        }
    }
}
