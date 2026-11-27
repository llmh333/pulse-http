use std::fmt::Write as _;
use std::io::{self, Write};
use std::ops::Range;

use eframe::egui::{self, Color32, TextFormat, TextStyle, Ui};
use pulse_http::http::Response;

const LONG_ROW_BYTES: usize = 768;

pub struct ViewerLimits {
    pub budget: usize,
    pub preview: usize,
    pub pretty: usize,
}

#[derive(Default)]
pub struct Viewer {
    pub raw: Text,
    pub pretty: Option<Text>,
    pub clipped: bool,
    pub is_binary: bool,
    pub is_encoded: bool,
}

impl Viewer {
    pub fn new(response: &Response, limits: ViewerLimits) -> Self {
        let budget = limits.budget;
        let body = &response.body;
        let content_type = response
            .headers
            .iter()
            .find(|(name, _)| name == "content-type")
            .map_or("", |(_, value)| value.as_str());
        let is_encoded = response.headers.iter().any(|(name, value)| {
            name == "content-encoding" && !value.trim().eq_ignore_ascii_case("identity")
        });
        let is_binary = is_encoded
            || content_type.starts_with("application/octet-stream")
            || content_type.starts_with("image/")
            || content_type.starts_with("audio/")
            || content_type.starts_with("video/")
            || body.iter().take(256).any(|byte| *byte == 0);
        let raw_limit = limits.preview.min(budget / 2);
        let mut clipped = response.truncated() || body.len() > raw_limit;
        let (raw, pretty) = if is_binary {
            let count = body.len().min(4096).min(raw_limit / 4);
            clipped |= count < body.len();
            (Text::new(hex(&body[..count]), false, budget), None)
        } else {
            let count = body.len().min(raw_limit);
            let mut text = decode_prefix(&body[..count], count < body.len());
            if text.len() > raw_limit {
                text.truncate(text.floor_char_boundary(raw_limit));
                clipped = true;
            }
            text.shrink_to_fit();
            let json = content_type.contains("/json")
                || content_type.contains("+json")
                || matches!(text.trim_start().as_bytes().first(), Some(b'{' | b'['));
            let raw = Text::new(text, json, budget * 2 / 3);
            let pretty_budget = budget.saturating_sub(raw.bytes());
            let pretty = (json
                && body.len() <= limits.pretty
                && response.interruption.is_none()
                && !response.truncated())
            .then(|| format_json(body, limits.pretty.min(pretty_budget / 2)))
            .flatten()
            .map(|content| Text::new(content, true, pretty_budget));
            (raw, pretty)
        };
        Self {
            raw,
            pretty,
            clipped,
            is_binary,
            is_encoded,
        }
    }

    pub fn bytes(&self) -> usize {
        self.raw.bytes() + self.pretty.as_ref().map_or(0, Text::bytes)
    }
}

#[derive(Default)]
pub struct Text {
    pub content: String,
    rows: Box<[(u32, u32)]>,
    tokens: Box<[Token]>,
    hidden_rows: bool,
}

impl Text {
    fn new(content: String, highlight: bool, budget: usize) -> Self {
        let metadata = budget.saturating_sub(content.capacity());
        let max_rows = (metadata / 16).min(65_536);
        let rows = row_ranges(&content, max_rows).into_boxed_slice();
        let hidden_rows =
            rows.last().map_or(0, |&(_, end)| end as usize) < content.trim_end_matches('\n').len();
        let available = metadata.saturating_sub(std::mem::size_of_val(rows.as_ref()));
        let tokens = if highlight {
            json_tokens(&content, available / std::mem::size_of::<Token>()).into_boxed_slice()
        } else {
            Box::default()
        };
        Self {
            content,
            rows,
            tokens,
            hidden_rows,
        }
    }

    fn bytes(&self) -> usize {
        self.content.capacity()
            + std::mem::size_of_val(self.rows.as_ref())
            + std::mem::size_of_val(self.tokens.as_ref())
    }

    pub fn row_at(&self, byte: usize) -> Option<usize> {
        let index = self.rows.partition_point(|&(_, end)| (end as usize) < byte);
        (index < self.rows.len()).then_some(index)
    }

    pub fn show(&self, ui: &mut Ui, dark: bool, jump: Option<usize>) {
        let font = TextStyle::Monospace.resolve(ui.style());
        let row_height = ui.text_style_height(&TextStyle::Monospace);
        let default_color = ui.visuals().text_color();
        let mut scroll = egui::ScrollArea::both();
        if let Some(row) = jump {
            scroll = scroll
                .vertical_scroll_offset(row as f32 * (row_height + ui.spacing().item_spacing.y));
        }
        scroll.show_rows(ui, row_height, self.rows.len(), |ui, range| {
            for index in range {
                let (start, end) = self.rows[index];
                let (start, end) = (start as usize, end as usize);
                if start == end {
                    ui.allocate_space(egui::vec2(0.0, row_height));
                    continue;
                }
                let mut layout = egui::text::LayoutJob::default();
                let mut append = |range: Range<usize>, color| {
                    layout.append(
                        &self.content[range],
                        0.0,
                        TextFormat::simple(font.clone(), color),
                    );
                };
                let mut offset = start;
                let token_start = self
                    .tokens
                    .partition_point(|token| token.end as usize <= start);
                for token in &self.tokens[token_start..] {
                    let position = (token.start as usize).max(start);
                    if position >= end {
                        break;
                    }
                    let token_end = (token.end as usize).min(end);
                    append(offset..position, default_color);
                    append(position..token_end, token.kind.color(dark, default_color));
                    offset = token_end;
                }
                append(offset..end, default_color);
                ui.add(egui::Label::new(layout).halign(egui::Align::LEFT).extend());
            }
        });
    }

    pub fn has_hidden_rows(&self) -> bool {
        self.hidden_rows
    }
}

fn decode_prefix(bytes: &[u8], clipped: bool) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(error) if clipped && error.error_len().is_none() => {
            String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned()
        }
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn row_ranges(text: &str, max_rows: usize) -> Vec<(u32, u32)> {
    let mut result = Vec::new();
    let mut position = 0;
    while position < text.len() && result.len() < max_rows {
        let limit = text.floor_char_boundary((position + LONG_ROW_BYTES).min(text.len()));
        if let Some(newline) = text[position..limit].find('\n') {
            let end = position + newline;
            result.push((position as u32, end as u32));
            position = end + 1;
        } else {
            result.push((position as u32, limit as u32));
            position = limit;
        }
    }
    result
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::new();
    for (line, chunk) in bytes.chunks(16).enumerate() {
        let _ = write!(text, "{:08x}  ", line * 16);
        for byte in chunk {
            let _ = write!(text, "{byte:02x} ");
        }
        text.push('\n');
    }
    text.shrink_to_fit();
    text
}

struct LimitedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for LimitedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn format_json(bytes: &[u8], limit: usize) -> Option<String> {
    let document = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
    let mut buffer = LimitedBuffer {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer_pretty(&mut buffer, &document).ok()?;
    buffer.bytes.shrink_to_fit();
    String::from_utf8(buffer.bytes).ok()
}

#[derive(Clone, Copy)]
enum Kind {
    Key,
    String,
    Primitive,
    Punctuation,
}

impl Kind {
    fn color(self, dark: bool, plain: Color32) -> Color32 {
        match (self, dark) {
            (Self::Key, true) => Color32::from_rgb(133, 198, 252),
            (Self::String, true) => Color32::from_rgb(158, 220, 164),
            (Self::Primitive, true) => Color32::from_rgb(238, 188, 152),
            (Self::Key, false) => Color32::from_rgb(23, 87, 151),
            (Self::String, false) => Color32::from_rgb(33, 119, 61),
            (Self::Primitive, false) => Color32::from_rgb(150, 71, 35),
            (Self::Punctuation, _) => plain,
        }
    }
}

struct Token {
    start: u32,
    end: u32,
    kind: Kind,
}

fn json_tokens(text: &str, max_tokens: usize) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < bytes.len() && tokens.len() < max_tokens {
        let start = index;
        let kind = match bytes[index] {
            b'"' => {
                index += 1;
                while index < bytes.len() {
                    let byte = bytes[index];
                    index += 1;
                    if byte == b'\\' {
                        index = (index + 1).min(bytes.len());
                    } else if byte == b'"' {
                        break;
                    }
                }
                if bytes[index..]
                    .iter()
                    .find(|byte| !byte.is_ascii_whitespace())
                    == Some(&b':')
                {
                    Kind::Key
                } else {
                    Kind::String
                }
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                index += 1;
                Kind::Punctuation
            }
            b'0'..=b'9' | b'-' | b't' | b'f' | b'n' => {
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || b".-+".contains(&bytes[index]))
                {
                    index += 1;
                }
                Kind::Primitive
            }
            _ => {
                index += 1;
                continue;
            }
        };
        tokens.push(Token {
            start: start as u32,
            end: index as u32,
            kind,
        });
    }
    tokens
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Response, Viewer, ViewerLimits};

    fn response(content_type: &str, body: Vec<u8>) -> Response {
        Response {
            status: 200,
            headers: vec![("content-type".into(), content_type.into())],
            received_bytes: body.len() as u64,
            body,
            elapsed: Duration::ZERO,
            interruption: None,
            redirect_stopped: None,
            downloaded: None,
        }
    }

    fn viewer(response: &Response) -> Viewer {
        Viewer::new(
            response,
            ViewerLimits {
                budget: 3_000_000,
                preview: 1_048_576,
                pretty: 1_048_576,
            },
        )
    }

    #[test]
    fn malformed_json_preserves_raw_text_and_binary_has_a_hex_view() {
        let invalid = response("application/json", b"{\"x\": false,]".to_vec());
        let view = viewer(&invalid);
        assert!(view.pretty.is_none());
        assert_eq!(view.raw.content.as_bytes(), invalid.body);

        let binary = response("application/octet-stream", vec![0, 0xff, 0x1b, 0]);
        let view = viewer(&binary);
        assert!(view.is_binary);
        assert!(view.raw.content.contains("00 ff 1b 00"));
        assert!(!view.clipped);
    }

    #[test]
    fn long_unicode_lines_are_split_without_cutting_a_character_or_using_the_whole_budget() {
        let json = format!("{{\"key\":\"{}\"}}", "ổ".repeat(60_000));
        let view = viewer(&response("application/json", json.into_bytes()));
        assert!(view.pretty.is_some());
        assert!(view.raw.rows.len() > 100);
        assert!(view.raw.rows.iter().all(|&(start, end)| {
            let text = &view.raw.content;
            text.is_char_boundary(start as usize) && text.is_char_boundary(end as usize)
        }));
        assert!(view.bytes() <= 3_000_000);
    }

    #[test]
    fn invalid_utf8_in_a_text_response_does_not_change_the_retained_bytes() {
        let text = response("text/plain", vec![b'a', 0xff, b'b']);
        let view = viewer(&text);
        assert_eq!(view.raw.content, "a�b");
        assert_eq!(text.body, [b'a', 0xff, b'b']);
    }
}
