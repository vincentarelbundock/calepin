//! What `calepin.notebook` cannot do in Typst itself: decode and encode base64,
//! and clean up text written for a terminal. Typst code reads the notebook.
// Shared with the CLI, which cleans engine output before saving it.
#[path = "../../calepin/src/engines/terminal.rs"]
mod terminal;
pub use terminal::plain_text;

use base64::{engine::general_purpose::STANDARD, Engine};

/// Jupyter may wrap base64 text or end it with a newline.
pub fn decode(payload: &[u8]) -> Result<Vec<u8>, String> {
    let decoded = if payload.iter().any(u8::is_ascii_whitespace) {
        let mut clean = payload.to_vec();
        clean.retain(|byte| !byte.is_ascii_whitespace());
        STANDARD.decode(clean)
    } else {
        STANDARD.decode(payload)
    };
    match decoded {
        Ok(image) if !image.is_empty() => Ok(image),
        _ => Err("Invalid base64 image".into()),
    }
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
    use super::decode;

    #[test]
    fn images_decode_with_line_breaks_and_fail_when_invalid() {
        assert_eq!(decode(b"aGVs\nbG8=\n").unwrap(), b"hello");
        for payload in ["", "\n", "invalid!", "aGVsbG8"] {
            assert!(decode(payload.as_bytes()).is_err(), "{payload:?}");
        }
    }
}
