use crate::error::ModelError;
use crate::types::ChatMessage;
use serde_json::{json, Value};

/// Token sayımı yaklaşıktır. Gerçek tokenizer yoktur; tahmin llama.cpp sayısından sapabilir.
pub const TOKEN_ESTIMATE_KIND: &str = "approximate";
pub const TOKEN_SERVER_KIND: &str = "server_tokenizer";
pub const CONTEXT_SAFETY_MARGIN: usize = 256;
pub const TOOL_CONTEXT_CHAR_LIMIT: usize = 4200;
const CLIP_MARKER: &str = "\n[orta kısım bağlam için çıkarıldı]\n";

pub fn clip_tool_context(text: &str) -> String {
    clip_tool_context_limited(text, TOOL_CONTEXT_CHAR_LIMIT)
}

pub fn clip_tool_context_limited(text: &str, limit: usize) -> String {
    let limit = limit.max(256);
    if text.chars().count() <= limit {
        return text.to_string();
    }
    if let Some(value) = parse_tool_json(text) {
        let clipped = shrink_json_value(value.clone(), limit);
        let encoded = clipped.to_string();
        if serde_json::from_str::<Value>(&encoded).is_ok() {
            return encoded;
        }
        return fallback_clipped_json(&value, text, limit);
    }
    fallback_clipped_json(&Value::Null, text, limit)
}

fn parse_tool_json(text: &str) -> Option<Value> {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return Some(value);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str::<Value>(&text[start..=end]).ok()
}

fn shrink_json_value(mut value: Value, limit: usize) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.insert("context_clipped".into(), json!(true));
        object.insert(
            "context_clip_note".into(),
            json!("Dosya bağlam için özetlendi. Aynı path yeniden okunursa özet değişmez; eldeki içerikten karar ver."),
        );
    }
    for _ in 0..16 {
        let encoded = value.to_string();
        if encoded.chars().count() <= limit {
            return value;
        }
        if !shrink_longest_string(&mut value, limit) {
            break;
        }
    }
    let encoded = value.to_string();
    if encoded.chars().count() <= limit {
        value
    } else {
        serde_json::from_str(&fallback_clipped_json(&value, &encoded, limit)).unwrap_or(value)
    }
}

fn fallback_clipped_json(original: &Value, text: &str, limit: usize) -> String {
    let path = original
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| {
            original
                .get("output")
                .and_then(|output| output.get("path"))
                .and_then(Value::as_str)
        })
        .map(ToString::to_string);
    let compact_output = compact_model_visible_output(original);
    let mut clipped = json!({
        "clipped": true,
        "original_chars": text.chars().count(),
        "note": "araç çıktısı bağlam bütçesi için kısaltıldı; JSON bütünlüğü korundu",
        "tool_id": original.get("tool_id").cloned().unwrap_or(Value::Null),
        "status": original.get("status").cloned().unwrap_or(Value::Null),
        "path": path,
        "output": compact_output,
    });
    if clipped.to_string().chars().count() > limit {
        if let Some(object) = clipped.as_object_mut() {
            object.insert(
                "output".into(),
                compact_model_visible_output_limited(original, 8),
            );
        }
    }
    if clipped.to_string().chars().count() <= limit {
        return clipped.to_string();
    }
    let mut last = json!({
        "clipped": true,
        "original_chars": text.chars().count(),
        "note": "araç çıktısı bağlam bütçesi için kısaltıldı; JSON bütünlüğü korundu",
        "tool_id": original.get("tool_id").cloned().unwrap_or(Value::Null),
        "status": original.get("status").cloned().unwrap_or(Value::Null),
        "path": path,
        "output": compact_model_visible_output_limited(original, 4),
    });
    if last.to_string().chars().count() > limit {
        if let Some(object) = last.as_object_mut() {
            object.insert(
                "output".into(),
                compact_model_visible_output_limited(original, 1),
            );
        }
    }
    last.to_string()
}

fn compact_model_visible_output(original: &Value) -> Value {
    compact_model_visible_output_limited(original, 12)
}

fn compact_model_visible_output_limited(original: &Value, record_limit: usize) -> Value {
    let source = original.get("output").unwrap_or(original);
    let mut output = serde_json::Map::new();
    if let Some(path) = source
        .get("path")
        .cloned()
        .or_else(|| original.get("path").cloned())
    {
        output.insert("path".into(), path);
    }
    for key in [
        "dry_run",
        "write_performed",
        "imported",
        "conflicts",
        "rejected",
        "message",
        "categories",
        "schema_version",
    ] {
        if let Some(value) = source.get(key) {
            output.insert(key.into(), value.clone());
        }
    }
    if let Some(manifest) = source.get("manifest") {
        output.insert(
            "manifest".into(),
            json!({
                "record_count": manifest.get("record_count").cloned().unwrap_or(Value::Null),
                "sha256": manifest.get("sha256").cloned().unwrap_or(Value::Null),
            }),
        );
    }
    if let Some(records) = source.get("records").and_then(Value::as_array) {
        output.insert("record_count".into(), json!(records.len()));
        let mut ranked = records.clone();
        ranked.sort_by_key(|item| match item.get("category").and_then(Value::as_str) {
            Some("experience") => 1,
            _ => 0,
        });
        let compact: Vec<Value> = ranked
            .into_iter()
            .take(record_limit)
            .map(|item| {
                json!({
                    "memory_id": item.get("memory_id").cloned().unwrap_or(Value::Null),
                    "category": item.get("category").cloned().unwrap_or(Value::Null),
                    "title": item.get("title").cloned().unwrap_or(Value::Null),
                    "content": item
                        .get("content")
                        .and_then(Value::as_str)
                        .map(|text| take_chars(text, 80))
                        .unwrap_or_default(),
                    "status": item.get("status").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        output.insert("records".into(), Value::Array(compact));
    }
    if output.is_empty() {
        json!({ "path": original.get("path").cloned().unwrap_or(Value::Null) })
    } else {
        Value::Object(output)
    }
}

fn shrink_longest_string(value: &mut Value, limit: usize) -> bool {
    let Some(path) = longest_string_path(value) else {
        return false;
    };
    let Some(current) = string_at_path_mut(value, &path) else {
        return false;
    };
    let current_len = current.chars().count();
    if current_len <= 64 {
        return false;
    }
    let stepped = current_len
        .saturating_mul(2)
        .saturating_div(3)
        .max(96)
        .min(limit.saturating_sub(128).max(96));
    let target = if looks_like_document(current) {
        current_len
            .saturating_sub(1)
            .min(limit.saturating_sub(700).max(96))
    } else {
        stepped
    };
    if target >= current_len {
        return false;
    }
    *current = compact_long_text(current, target);
    true
}

fn compact_long_text(text: &str, budget: usize) -> String {
    if looks_like_document(text) {
        let digest = structure_preserving_digest(text, budget);
        if digest.chars().count() <= budget {
            return digest;
        }
    }
    head_tail_text(text, budget)
}

fn file_read_path(content: &str) -> Option<String> {
    let parsed = serde_json::from_str::<Value>(content).ok().or_else(|| {
        let start = content.find('{')?;
        let end = content.rfind('}')?;
        serde_json::from_str::<Value>(&content[start..=end]).ok()
    })?;
    let tool_id = parsed
        .get("tool_id")
        .and_then(Value::as_str)
        .or_else(|| parsed.get("name").and_then(Value::as_str))?;
    if tool_id != "fs.read_file" {
        return None;
    }
    parsed
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| {
            parsed
                .get("output")
                .and_then(|output| output.get("path"))
                .and_then(Value::as_str)
        })
        .map(ToString::to_string)
}

fn looks_like_document(text: &str) -> bool {
    if !text.contains('\n') {
        return false;
    }
    let mut headings = 0usize;
    let mut tables = 0usize;
    for line in text.lines() {
        if is_document_heading(line) {
            headings += 1;
        }
        if is_table_line(line) {
            tables += 1;
        }
    }
    headings >= 2 || tables >= 3
}

fn is_numbered_step(line: &str) -> bool {
    let trimmed = line.trim();
    let mut digits = 0usize;
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() {
            digits += 1;
            continue;
        }
        return digits > 0 && trimmed[digits..].starts_with(". ");
    }
    false
}

fn is_document_heading(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('#')
        || trimmed.starts_with("Faz ")
        || trimmed.starts_with("BÖLÜM ")
        || trimmed.starts_with("Nihai faz")
}

fn is_table_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with('|') || trimmed.matches('\t').count() >= 2
}

fn structure_preserving_digest(text: &str, budget: usize) -> String {
    let mut closer_clip = 140usize;
    let mut table_row_limit = 110usize;
    loop {
        let digest = build_ordered_digest(text, budget, closer_clip, table_row_limit);
        if digest.chars().count() <= budget {
            return digest;
        }
        if closer_clip > 80 {
            closer_clip = closer_clip.saturating_sub(20);
            continue;
        }
        if table_row_limit > 60 {
            table_row_limit = table_row_limit.saturating_sub(20);
            continue;
        }
        return digest_without_mid_cut(&digest, budget);
    }
}

fn build_ordered_digest(
    text: &str,
    budget: usize,
    closer_clip: usize,
    table_row_limit: usize,
) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut sections: Vec<(Vec<String>, Vec<String>)> = vec![(Vec::new(), Vec::new())];
    let mut index = 0usize;
    let mut section_lines: Vec<&str> = Vec::new();
    let flush_section = |section_lines: &mut Vec<&str>,
                         sections: &mut Vec<(Vec<String>, Vec<String>)>| {
        let section = section_lines.join("\n");
        if let Some((_, optional)) = sections.last_mut() {
            for table in document_tables(&section) {
                push_unique_line(optional, compact_table_limited(&table, table_row_limit));
            }
            let paragraphs = section_closing_paragraphs(&section);
            if let Some(first) = paragraphs.first() {
                push_unique_line(optional, clip_paragraph_head(first, closer_clip.max(180)));
            }
            if let Some(closer) = paragraphs.last() {
                push_unique_line(optional, clip_paragraph_head(closer, closer_clip.max(180)));
            }
            for line in section.lines() {
                let trimmed = line.trim();
                if is_numbered_step(trimmed) {
                    push_unique_line(optional, trimmed.to_string());
                }
                if trimmed.contains("Policy Engine")
                    || trimmed.contains("Tool Gateway")
                    || trimmed.contains("Memory Engine")
                    || trimmed.contains("ModelClient")
                    || trimmed.contains("Verification Engine")
                    || trimmed.contains("Gateway")
                    || trimmed.contains("Cloud ve fallback yasaktır")
                    || trimmed.contains("Independent Verification")
                {
                    push_unique_line(optional, clip_paragraph_head(trimmed, closer_clip.max(180)));
                }
            }
        }
        section_lines.clear();
    };
    while index < lines.len() {
        let line = lines[index];
        if is_document_heading(line) {
            flush_section(&mut section_lines, &mut sections);
            let mut required = vec![line.trim().to_string()];
            if let Some(next) = lines.get(index + 1) {
                let follow = next.trim();
                if follow.starts_with("Durum:") {
                    required.push(follow.to_string());
                }
            }
            let mut look = index + 1;
            while look < lines.len() && !is_document_heading(lines[look]) && look <= index + 8 {
                let follow = lines[look].trim();
                if follow.starts_with("HEAD durumu:")
                    || follow.starts_with("Durum:")
                    || follow.starts_with("Kabul:")
                    || follow.starts_with("Sorumluluk:")
                    || follow.starts_with("Önkoşul:")
                    || follow.contains("not_implemented")
                    || (follow.starts_with("`python -m maraton`")
                        && follow.contains("karar vermez"))
                    || (follow.starts_with("- ")
                        && (follow.contains("Faz 12 başlatılmadı")
                            || follow.contains("Host kontrolü")
                            || follow.contains("API sunucusu")))
                {
                    required.push(follow.to_string());
                }
                look += 1;
            }
            if line.trim() == "## Veri akışı" {
                let mut flow = index + 1;
                while flow < lines.len() && !is_document_heading(lines[flow]) {
                    let follow = lines[flow].trim();
                    if is_numbered_step(follow) {
                        required.push(follow.to_string());
                    }
                    flow += 1;
                }
            }
            if line.trim() == "## ModelClient" {
                let mut client = index + 1;
                while client < lines.len() && !is_document_heading(lines[client]) {
                    let follow = lines[client].trim();
                    if follow.contains("Cloud ve fallback yasaktır") {
                        required.push(follow.to_string());
                        break;
                    }
                    client += 1;
                }
            }
            sections.push((required, Vec::new()));
        } else {
            section_lines.push(line);
        }
        index += 1;
    }
    flush_section(&mut section_lines, &mut sections);

    let required_len = sections
        .iter()
        .flat_map(|(required, _)| required.iter())
        .map(|item| item.chars().count() + 1)
        .sum::<usize>()
        + CLIP_MARKER.chars().count();
    let mut remaining = budget.saturating_sub(required_len);
    let mut chunks = Vec::new();
    for (required, optional) in sections {
        for item in required {
            push_unique_line(&mut chunks, item);
        }
        for item in optional {
            let extra = item.chars().count() + 1;
            if extra <= remaining {
                push_unique_line(&mut chunks, item);
                remaining = remaining.saturating_sub(extra);
            }
        }
    }
    let mut digest = chunks.join("\n");
    digest.push_str(CLIP_MARKER);
    digest
}

fn compact_table_limited(table: &str, row_limit: usize) -> String {
    table
        .lines()
        .take(16)
        .map(|line| {
            if line.chars().count() > row_limit {
                take_chars(line, row_limit)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn push_unique_line(chunks: &mut Vec<String>, value: String) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    if chunks.iter().any(|item| item.trim() == trimmed) {
        return;
    }
    chunks.push(trimmed.to_string());
}

fn document_tables(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut tables = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        if is_table_line(lines[index]) {
            let start = index;
            while index < lines.len() && is_table_line(lines[index]) {
                index += 1;
            }
            tables.push(lines[start..index].join("\n"));
        } else {
            index += 1;
        }
    }
    tables
}

fn section_closing_paragraphs(text: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut current_lines: Vec<&str> = Vec::new();
    let flush_section = |lines: &mut Vec<&str>, out: &mut Vec<String>| {
        let mut paras: Vec<String> = Vec::new();
        let mut buf: Vec<&str> = Vec::new();
        for line in lines.iter().copied() {
            if line.trim().is_empty() {
                if !buf.is_empty() {
                    paras.push(buf.join("\n"));
                    buf.clear();
                }
            } else if !is_table_line(line) {
                buf.push(line);
            } else if !buf.is_empty() {
                paras.push(buf.join("\n"));
                buf.clear();
            }
        }
        if !buf.is_empty() {
            paras.push(buf.join("\n"));
        }
        if let Some(last) = paras.into_iter().rev().find(|item| !item.trim().is_empty()) {
            out.push(last);
        }
        lines.clear();
    };
    for line in text.lines() {
        if is_document_heading(line) {
            flush_section(&mut current_lines, &mut paragraphs);
        } else {
            current_lines.push(line);
        }
    }
    flush_section(&mut current_lines, &mut paragraphs);
    paragraphs
}

fn clip_paragraph_head(paragraph: &str, limit: usize) -> String {
    let collapsed = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= limit {
        return collapsed;
    }
    take_chars(&collapsed, limit)
}

fn digest_without_mid_cut(digest: &str, budget: usize) -> String {
    if digest.chars().count() <= budget {
        return digest.to_string();
    }
    let mut kept = Vec::new();
    for line in digest.lines() {
        if line.starts_with('#')
            || line.starts_with("Faz ")
            || line.starts_with("HEAD durumu:")
            || line.starts_with("Durum:")
            || line.contains("başlatılmadı")
            || line.contains("not_started")
            || line.contains("not_implemented")
            || (line.contains("`python -m maraton`") && line.contains("karar vermez"))
            || line.contains("API sunucusu")
            || line.contains("Host kontrolü")
            || line.contains("Policy")
            || line.contains("Gateway")
            || line.contains("Verification")
            || line.contains("ModelClient")
            || line.contains("Cloud ve fallback yasaktır")
            || line.contains("Independent Verification")
            || is_numbered_step(line)
            || line.contains(CLIP_MARKER.trim())
        {
            kept.push(line);
        }
    }
    let mut compact = kept.join("\n");
    if !compact.contains(CLIP_MARKER.trim()) {
        compact.push_str(CLIP_MARKER);
    }
    if compact.chars().count() <= budget {
        compact
    } else {
        let lines: Vec<&str> = compact.lines().collect();
        let marker = CLIP_MARKER.trim();
        let content_budget = budget.saturating_sub(CLIP_MARKER.chars().count());
        let head_budget = content_budget / 2;
        let mut head = Vec::new();
        let mut used = 0usize;
        for line in &lines {
            let extra = line.chars().count() + usize::from(!head.is_empty());
            if used + extra > head_budget {
                break;
            }
            head.push(*line);
            used += extra;
        }
        let mut pinned = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if line.contains("Faz 12") {
                pinned.push(*line);
                if let Some(next) = lines.get(index + 1) {
                    if next.starts_with("HEAD durumu:") || next.starts_with("Durum:") {
                        pinned.push(*next);
                    }
                }
            }
            if is_numbered_step(line)
                || line.contains("Cloud ve fallback yasaktır")
                || line.contains("Independent Verification")
                || line.contains("not_implemented")
                || (line.contains("`python -m maraton`") && line.contains("karar vermez"))
                || line.contains("API sunucusu")
                || line.contains("Host kontrolü")
                || (line.starts_with("- ") && line.contains("Faz 12 başlatılmadı"))
            {
                pinned.push(*line);
            }
        }
        let pinned_cost = pinned
            .iter()
            .map(|line| line.chars().count() + 1)
            .sum::<usize>();
        let mut tail = Vec::new();
        used = 0;
        let tail_budget = content_budget
            .saturating_sub(
                head.iter()
                    .map(|line| line.chars().count() + 1)
                    .sum::<usize>(),
            )
            .saturating_sub(pinned_cost);
        for line in lines.iter().rev() {
            if head.iter().any(|kept| kept == line) {
                continue;
            }
            let extra = line.chars().count() + usize::from(!tail.is_empty());
            if used + extra > tail_budget {
                break;
            }
            tail.push(*line);
            used += extra;
        }
        tail.reverse();
        let mut trimmed = head.join("\n");
        for line in &pinned {
            if !trimmed.contains(line) && !tail.iter().any(|kept| kept == line) {
                if !trimmed.is_empty() {
                    trimmed.push('\n');
                }
                trimmed.push_str(line);
            }
        }
        if !tail.is_empty() {
            if !trimmed.is_empty() {
                trimmed.push('\n');
            }
            trimmed.push_str(marker);
            trimmed.push('\n');
            trimmed.push_str(&tail.join("\n"));
        }
        if !trimmed.contains(CLIP_MARKER.trim()) {
            trimmed.push_str(CLIP_MARKER);
        }
        trimmed
    }
}

fn longest_string_path(value: &Value) -> Option<Vec<PathSeg>> {
    let mut best: Option<(usize, Vec<PathSeg>)> = None;
    collect_string_paths(value, &mut Vec::new(), &mut best);
    best.map(|(_, path)| path)
}

#[derive(Clone)]
enum PathSeg {
    Key(String),
    Index(usize),
}

fn collect_string_paths(
    value: &Value,
    path: &mut Vec<PathSeg>,
    best: &mut Option<(usize, Vec<PathSeg>)>,
) {
    match value {
        Value::String(text) => {
            let len = text.chars().count();
            if best.as_ref().is_none_or(|(best_len, _)| len > *best_len) {
                *best = Some((len, path.clone()));
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(PathSeg::Index(index));
                collect_string_paths(item, path, best);
                path.pop();
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if key == "context_clip_note" {
                    continue;
                }
                path.push(PathSeg::Key(key.clone()));
                collect_string_paths(item, path, best);
                path.pop();
            }
        }
        _ => {}
    }
}

fn string_at_path_mut<'a>(value: &'a mut Value, path: &[PathSeg]) -> Option<&'a mut String> {
    let mut current = value;
    for seg in path {
        current = match (seg, current) {
            (PathSeg::Key(key), Value::Object(map)) => map.get_mut(key)?,
            (PathSeg::Index(index), Value::Array(items)) => items.get_mut(*index)?,
            _ => return None,
        };
    }
    current.as_str()?;
    match current {
        Value::String(text) => Some(text),
        _ => None,
    }
}

fn head_tail_text(text: &str, budget: usize) -> String {
    let count = text.chars().count();
    if count <= budget {
        return text.to_string();
    }
    let marker_len = CLIP_MARKER.chars().count();
    let keep = budget.saturating_sub(marker_len).max(32);
    let head = keep / 2;
    let tail = keep.saturating_sub(head);
    format!(
        "{}{}{}",
        take_chars(text, head),
        CLIP_MARKER,
        take_tail_chars(text, tail)
    )
}

fn take_chars(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

fn take_tail_chars(text: &str, count: usize) -> String {
    let total = text.chars().count();
    text.chars().skip(total.saturating_sub(count)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCountKind {
    Approximate,
}

pub fn estimate_tokens_approximate(text: &str) -> usize {
    // Gerçek tokenizer yoktur. Kelime sayısı ile karakter/3 muhafazakâr üst sınır birlikte kullanılır.
    let mut words = 0usize;
    let mut in_word = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            if !in_word {
                words += 1;
                in_word = true;
            }
        } else {
            in_word = false;
            if !ch.is_whitespace() {
                words += 1;
            }
        }
    }
    let packed = text.chars().count().div_ceil(3);
    words.max(packed)
}

pub fn estimate_tool_catalog_tokens(tools: &[Value]) -> usize {
    if tools.is_empty() {
        return 0;
    }
    let encoded = serde_json::to_string(tools).unwrap_or_default();
    estimate_tokens_approximate(&encoded)
}

pub fn estimate_messages_tokens(messages: &[ChatMessage]) -> usize {
    messages
        .iter()
        .map(|item| {
            let mut total = estimate_tokens_approximate(&item.role)
                + estimate_tokens_approximate(&item.content);
            if let Some(call_id) = &item.tool_call_id {
                total += estimate_tokens_approximate(call_id);
            }
            if let Some(name) = &item.name {
                total += estimate_tokens_approximate(name);
            }
            for call in &item.tool_calls {
                total += estimate_tokens_approximate(&call.call_id);
                total += estimate_tokens_approximate(&call.tool_id);
                total += estimate_tokens_approximate(&call.arguments.to_string());
            }
            total
        })
        .sum()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestBudget {
    pub kind: TokenCountKind,
    pub message_tokens: usize,
    pub tool_tokens: usize,
    pub output_reserve: usize,
    pub safety_margin: usize,
    pub total: usize,
    pub limit: usize,
}

impl RequestBudget {
    pub fn fits(&self) -> bool {
        self.total <= self.limit
    }
}

pub fn measure_request_budget(
    messages: &[ChatMessage],
    tools: &[Value],
    output_reserve: usize,
    limit: usize,
) -> RequestBudget {
    let message_tokens = estimate_messages_tokens(messages);
    let tool_tokens = estimate_tool_catalog_tokens(tools);
    let total = message_tokens
        .saturating_add(tool_tokens)
        .saturating_add(output_reserve)
        .saturating_add(CONTEXT_SAFETY_MARGIN);
    RequestBudget {
        kind: TokenCountKind::Approximate,
        message_tokens,
        tool_tokens,
        output_reserve,
        safety_margin: CONTEXT_SAFETY_MARGIN,
        total,
        limit,
    }
}

pub trait HistoryCompactor {
    fn compact(&self, context: &ConversationContext) -> Result<ConversationContext, ModelError>;
}

#[derive(Debug, Clone, Default)]
pub struct DefaultHistoryCompactor;

impl HistoryCompactor for DefaultHistoryCompactor {
    fn compact(&self, context: &ConversationContext) -> Result<ConversationContext, ModelError> {
        compact_history_keep(context, 6)
    }
}

pub fn compact_history_keep(
    context: &ConversationContext,
    keep_last: usize,
) -> Result<ConversationContext, ModelError> {
    let mut next = ConversationContext::new(context.budget());
    if let Some(system) = context.system() {
        next.set_system(system);
    }
    let messages = context.messages();
    let first_user = messages.iter().position(|item| item.role == "user");
    if let Some(index) = first_user {
        next.push_message(messages[index].clone());
    }
    let mut keep_from = messages.len().saturating_sub(keep_last.max(1));
    if keep_from < messages.len() && messages[keep_from].role == "tool" && keep_from > 0 {
        keep_from -= 1;
    }
    for (index, message) in messages.iter().enumerate() {
        if message.role == "system" {
            continue;
        }
        if Some(index) == first_user {
            continue;
        }
        if index >= keep_from {
            let mut kept = message.clone();
            if kept.role == "tool" {
                kept.content = clip_tool_context(&kept.content);
            }
            next.push_message(kept);
        }
    }
    if next.messages().len() <= 1 {
        return Err(ModelError::ContextOverflow);
    }
    Ok(next)
}

#[derive(Debug, Clone)]
pub struct ConversationContext {
    budget: usize,
    system: Option<String>,
    messages: Vec<ChatMessage>,
}

impl ConversationContext {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            system: None,
            messages: Vec::new(),
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn token_count_kind(&self) -> TokenCountKind {
        TokenCountKind::Approximate
    }

    pub fn set_system(&mut self, content: impl Into<String>) {
        let content = content.into();
        self.system = Some(content.clone());
        self.messages.retain(|item| item.role != "system");
        self.messages.insert(0, ChatMessage::system(content));
    }

    pub fn system(&self) -> Option<&str> {
        self.system.as_deref()
    }

    pub fn push_user(&mut self, content: impl Into<String>) {
        self.messages.push(ChatMessage::user(content));
    }

    pub fn push_assistant(&mut self, content: impl Into<String>) {
        self.messages.push(ChatMessage::assistant(content));
    }

    pub fn push_assistant_tool_calls(
        &mut self,
        content: impl Into<String>,
        tool_calls: Vec<crate::types::ToolCallRequest>,
    ) {
        self.messages
            .push(ChatMessage::assistant_tool_calls(content, tool_calls));
    }

    pub fn push_tool(&mut self, call_id: &str, name: &str, content: &str) {
        self.messages
            .push(ChatMessage::tool(call_id, name, content));
    }

    pub fn push_message(&mut self, message: ChatMessage) {
        if message.role == "system" {
            self.set_system(message.content);
        } else {
            self.messages.push(message);
        }
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn clip_tool_outputs(&mut self) {
        self.clip_tool_outputs_limited(TOOL_CONTEXT_CHAR_LIMIT);
    }

    pub fn clip_tool_outputs_limited(&mut self, limit: usize) {
        for message in &mut self.messages {
            if message.role == "tool" {
                message.content = clip_tool_context_limited(&message.content, limit);
            }
        }
        self.collapse_repeated_file_reads();
    }

    pub fn collapse_repeated_file_reads(&mut self) {
        let mut last_index: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for (index, message) in self.messages.iter().enumerate() {
            if message.role != "tool" {
                continue;
            }
            if let Some(path) = file_read_path(&message.content) {
                last_index.insert(path, index);
            }
        }
        for (index, message) in self.messages.iter_mut().enumerate() {
            if message.role != "tool" {
                continue;
            }
            let Some(path) = file_read_path(&message.content) else {
                continue;
            };
            if last_index.get(&path).copied() != Some(index) {
                message.content = json!({
                    "context_clipped": true,
                    "repeated_path_read": true,
                    "path": path,
                    "note": "Aynı dosyanın daha yeni okuması bağlamda duruyor. Önceki özet değişmedi; eldeki son içerikten karar ver.",
                    "tool_id": "fs.read_file",
                    "status": "succeeded"
                })
                .to_string();
            }
        }
    }

    pub fn tool_payload_chars(&self) -> usize {
        self.messages
            .iter()
            .filter(|message| message.role == "tool")
            .map(|message| message.content.chars().count())
            .sum()
    }

    pub fn estimated_tokens(&self) -> usize {
        estimate_messages_tokens(&self.messages)
    }

    pub fn ensure_budget(
        &self,
        compactor: Option<&dyn HistoryCompactor>,
    ) -> Result<ConversationContext, ModelError> {
        self.ensure_request_budget(&[], 0, compactor)
    }

    pub fn ensure_request_budget(
        &self,
        tools: &[Value],
        output_reserve: usize,
        compactor: Option<&dyn HistoryCompactor>,
    ) -> Result<ConversationContext, ModelError> {
        let measured = measure_request_budget(&self.messages, tools, output_reserve, self.budget);
        if measured.fits() {
            return Ok(self.clone());
        }
        let Some(compactor) = compactor else {
            return Err(ModelError::ContextOverflow);
        };
        let compacted = compactor.compact(self)?;
        let after = measure_request_budget(
            compacted.messages(),
            tools,
            output_reserve,
            compacted.budget,
        );
        if !after.fits() {
            return Err(ModelError::ContextOverflow);
        }
        Ok(compacted)
    }
}
