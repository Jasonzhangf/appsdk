fn count_table_rows_in_array(bytes: &[u8], open_bracket: usize, is_rust: bool) -> usize {
    let n = bytes.len();
    let mut i = open_bracket + 1;
    let (mut depth_bracket, mut depth_brace, mut depth_paren) = (1usize, 0usize, 0usize);
    let (mut count, mut has_token) = (0usize, false);

    while i < n && depth_bracket > 0 {
        let b = bytes[i];
        let at_top = depth_bracket == 1 && depth_brace == 0 && depth_paren == 0;
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        if is_rust
            && b == b'r'
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && i + 1 < n
            && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#')
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < n && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < n && bytes[j] == b'"' {
                has_token |= at_top;
                j += 1;
                while j < n {
                    if bytes[j] == b'"' && (0..hashes).all(|k| bytes.get(j + 1 + k) == Some(&b'#'))
                    {
                        j += 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        if b == b'"' || (!is_rust && (b == b'\'' || b == b'`')) {
            has_token |= at_top;
            let q = b;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if is_rust && b == b'\'' && i + 2 < n && bytes[i + 2] == b'\'' {
            has_token |= at_top;
            i += 3;
            continue;
        }
        match b {
            b'[' => {
                has_token |= at_top;
                depth_bracket += 1;
            }
            b']' => {
                depth_bracket -= 1;
                if depth_bracket == 0 {
                    count += usize::from(has_token);
                    break;
                }
            }
            b'{' => {
                has_token |= at_top;
                depth_brace += 1;
            }
            b'}' => depth_brace = depth_brace.saturating_sub(1),
            b'(' => {
                has_token |= at_top;
                depth_paren += 1;
            }
            b')' => depth_paren = depth_paren.saturating_sub(1),
            b',' if at_top => {
                count += usize::from(has_token);
                has_token = false;
            }
            c if at_top && !c.is_ascii_whitespace() => has_token = true,
            _ => {}
        }
        i += 1;
    }
    count
}

pub(super) fn scan_table_row_counts(
    rel: &str,
    text: &str,
    is_rust: bool,
) -> Vec<(usize, String, usize)> {
    let mut results = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let bytes = text.as_bytes();
    let mut offsets = Vec::with_capacity(lines.len());
    let mut pos = 0usize;
    for line in text.split_inclusive('\n') {
        offsets.push(pos);
        pos += line.len();
    }
    if offsets.len() < lines.len() {
        offsets.push(pos);
    }
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let is_comment =
            trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*');
        if !is_comment || !trimmed.contains("@table:") {
            continue;
        }
        let table_tag = trimmed
            .split("@table:")
            .nth(1)
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("table");
        let start = offsets.get(idx + 1).copied().unwrap_or(bytes.len());
        let search_end = (start + 4096).min(bytes.len());
        let window = &text[start..search_end];
        let mut cursor = 0usize;
        let mut found_bracket = None;
        while let Some(eq) = window[cursor..].find('=') {
            let eq_pos = cursor + eq;
            let after_eq = window[eq_pos + 1..].trim_start();
            let ws_len = window[eq_pos + 1..].len() - after_eq.len();
            let val_pos = eq_pos + 1 + ws_len;
            if after_eq.starts_with("&[") {
                found_bracket = Some(start + val_pos + 1);
                break;
            } else if after_eq.starts_with("checked(&[") {
                found_bracket = Some(start + val_pos + "checked(&".len());
                break;
            } else if after_eq.starts_with('[') {
                found_bracket = Some(start + val_pos);
                break;
            } else if after_eq.starts_with("=[") || after_eq.starts_with('=') {
                cursor = eq_pos + 2;
                continue;
            }
            if window[eq_pos..].contains(';') && !window[eq_pos..].contains('[') {
                break;
            }
            cursor = eq_pos + 1;
        }
        if let Some(open) = found_bracket {
            let rows = count_table_rows_in_array(bytes, open, is_rust);
            results.push((
                idx + 1,
                format!("{rel}:{}:@table:{table_tag}", idx + 1),
                rows,
            ));
        }
    }
    results
}
