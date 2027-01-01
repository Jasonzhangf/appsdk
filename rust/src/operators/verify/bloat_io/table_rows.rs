struct DelimState {
    bracket: usize,
    brace: usize,
    paren: usize,
    count: usize,
    has_token: bool,
}

impl DelimState {
    fn at_top(&self) -> bool {
        self.bracket == 1 && self.brace == 0 && self.paren == 0
    }

    fn step(&mut self, b: u8) -> bool {
        let at_top = self.at_top();
        match b {
            b'[' => {
                self.has_token |= at_top;
                self.bracket += 1;
            }
            b']' => {
                self.bracket -= 1;
                if self.bracket == 0 {
                    self.count += usize::from(self.has_token);
                    return true;
                }
            }
            b'{' => {
                self.has_token |= at_top;
                self.brace += 1;
            }
            b'}' => self.brace = self.brace.saturating_sub(1),
            b'(' => {
                self.has_token |= at_top;
                self.paren += 1;
            }
            b')' => self.paren = self.paren.saturating_sub(1),
            b',' if at_top => {
                self.count += usize::from(self.has_token);
                self.has_token = false;
            }
            c if at_top && !c.is_ascii_whitespace() => self.has_token = true,
            _ => {}
        }
        false
    }
}

fn skip_comment(bytes: &[u8], i: usize) -> Option<usize> {
    if bytes.get(i) != Some(&b'/') || i + 1 >= bytes.len() {
        return None;
    }
    match bytes[i + 1] {
        b'/' => {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != b'\n' {
                j += 1;
            }
            Some(j)
        }
        b'*' => {
            let mut j = i + 2;
            while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            Some((j + 2).min(bytes.len()))
        }
        _ => None,
    }
}

fn skip_rust_raw_string(bytes: &[u8], i: usize) -> Option<usize> {
    let prev_ident = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
    let next_ok = bytes.get(i + 1).is_some_and(|c| *c == b'"' || *c == b'#');
    if bytes[i] != b'r' || prev_ident || !next_ok {
        return None;
    }
    let mut j = i + 1;
    let mut hashes = 0usize;
    while j < bytes.len() && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"' && (0..hashes).all(|k| bytes.get(j + 1 + k) == Some(&b'#')) {
            return Some(j + 1 + hashes);
        }
        j += 1;
    }
    Some(j)
}

fn skip_quoted_string(bytes: &[u8], i: usize, is_rust: bool) -> Option<usize> {
    let b = bytes[i];
    if !(b == b'"' || (!is_rust && (b == b'\'' || b == b'`'))) {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == b'\\' {
            j += 2;
            continue;
        }
        if bytes[j] == b {
            return Some(j + 1);
        }
        j += 1;
    }
    Some(j)
}

fn try_skip_trivia(bytes: &[u8], i: usize, is_rust: bool) -> Option<(usize, bool)> {
    if let Some(next) = skip_comment(bytes, i) {
        return Some((next, false));
    }
    if is_rust {
        if let Some(next) = skip_rust_raw_string(bytes, i) {
            return Some((next, true));
        }
    }
    if let Some(next) = skip_quoted_string(bytes, i, is_rust) {
        return Some((next, true));
    }
    if is_rust && bytes[i] == b'\'' && bytes.get(i + 2) == Some(&b'\'') {
        return Some((i + 3, true));
    }
    None
}

fn count_table_rows_in_array(bytes: &[u8], open_bracket: usize, is_rust: bool) -> usize {
    let mut i = open_bracket + 1;
    let mut state = DelimState {
        bracket: 1,
        brace: 0,
        paren: 0,
        count: 0,
        has_token: false,
    };
    while i < bytes.len() && state.bracket > 0 {
        if let Some((next, tok)) = try_skip_trivia(bytes, i, is_rust) {
            state.has_token |= tok && state.at_top();
            i = next;
            continue;
        }
        if state.step(bytes[i]) {
            break;
        }
        i += 1;
    }
    state.count
}

fn line_byte_offsets(text: &str, line_count: usize) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(line_count);
    let mut pos = 0usize;
    for line in text.split_inclusive('\n') {
        offsets.push(pos);
        pos += line.len();
    }
    if offsets.len() < line_count {
        offsets.push(pos);
    }
    offsets
}

fn match_array_prefix(after_eq: &str, base_pos: usize) -> Option<usize> {
    if after_eq.starts_with("&[") {
        Some(base_pos + 1)
    } else if after_eq.starts_with("checked(&[") {
        Some(base_pos + "checked(&".len())
    } else if after_eq.starts_with('[') {
        Some(base_pos)
    } else {
        None
    }
}

fn find_array_open_bracket(text: &str, start: usize) -> Option<usize> {
    let search_end = (start + 4096).min(text.len());
    let window = &text[start..search_end];
    let mut cursor = 0usize;
    while let Some(eq) = window[cursor..].find('=') {
        let eq_pos = cursor + eq;
        let after_eq = window[eq_pos + 1..].trim_start();
        let ws_len = window[eq_pos + 1..].len() - after_eq.len();
        let val_pos = eq_pos + 1 + ws_len;
        if let Some(off) = match_array_prefix(after_eq, start + val_pos) {
            return Some(off);
        }
        if after_eq.starts_with("=[") || after_eq.starts_with('=') {
            cursor = eq_pos + 2;
            continue;
        }
        if window[eq_pos..].contains(';') && !window[eq_pos..].contains('[') {
            return None;
        }
        cursor = eq_pos + 1;
    }
    None
}

fn parse_table_comment_tag(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let is_comment =
        trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*');
    (is_comment && trimmed.contains("@table:")).then(|| {
        trimmed
            .split("@table:")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("table")
    })
}

pub(super) fn scan_table_row_counts(
    rel: &str,
    text: &str,
    is_rust: bool,
) -> Vec<(usize, String, usize)> {
    let mut results = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let offsets = line_byte_offsets(text, lines.len());
    for (idx, line) in lines.iter().enumerate() {
        let Some(table_tag) = parse_table_comment_tag(line) else {
            continue;
        };
        let start = offsets.get(idx + 1).copied().unwrap_or(text.len());
        if let Some(open) = find_array_open_bracket(text, start) {
            let rows = count_table_rows_in_array(text.as_bytes(), open, is_rust);
            results.push((
                idx + 1,
                format!("{rel}:{}:@table:{table_tag}", idx + 1),
                rows,
            ));
        }
    }
    results
}
