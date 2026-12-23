use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

const CODE_LONGEST: usize = 60_000;
const DATA_LONGEST: usize = 400_000;

pub fn pack(mark: &str, data: &[u8]) -> String {
    format!("{mark}{}", URL_SAFE_NO_PAD.encode(miniz_oxide::deflate::compress_to_vec(data, 10)))
}

pub fn unpack(mark: &str, text: &str) -> Option<Vec<u8>> {
    let code = text.trim().strip_prefix(mark).filter(|c| c.len() <= CODE_LONGEST)?;
    let packed = URL_SAFE_NO_PAD.decode(code).ok()?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, DATA_LONGEST).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_come_back_whole_and_bad_ones_are_refused() {
        let code = pack("X-1:", b"hello hello hello");
        assert_eq!(unpack("X-1:", &format!("  {code}\n")).as_deref(), Some(&b"hello hello hello"[..]));
        for bad in ["", "X-1:", "X-1:%%%", "Y-1:abcd", &code[..code.len() - 4], &format!("X-1:{}", "A".repeat(CODE_LONGEST + 1))] {
            assert_eq!(unpack("X-1:", bad).filter(|d| !d.is_empty()), None, "{bad:.20}");
        }
        assert_eq!(unpack("X-1:", &pack("X-1:", &vec![0; DATA_LONGEST + 1])), None, "a small code cannot grow without end");
    }
}
