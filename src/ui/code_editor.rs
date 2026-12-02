use eframe::egui::{self, Color32, FontId, TextFormat, text::LayoutJob};
use std::{collections::BTreeSet, sync::LazyLock};

static TOKENS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
    r#"(?m)//[^\r\n]*|/\*[\s\S]*?\*/|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`[^`]*`|[\p{L}_][\p{L}\p{N}_]*|[0-9]+(?:\.[0-9]+)?"#,
).expect("fixed Rhai highlighting pattern")
});
static DECLARATIONS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\b(?:let|const|fn)\s+([\p{L}_][\p{L}\p{N}_]*)")
        .expect("fixed Rhai declaration pattern")
});

fn highlighted(source: &str, width: f32, dark: bool) -> LayoutJob {
    let plain = if dark {
        Color32::from_rgb(220, 230, 236)
    } else {
        Color32::from_rgb(23, 43, 49)
    };
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut end = 0;
    for token in TOKENS.find_iter(source) {
        job.append(
            &source[end..token.start()],
            0.,
            TextFormat {
                font_id: FontId::monospace(14.),
                color: plain,
                ..Default::default()
            },
        );
        let text = token.as_str();
        let color = if text.starts_with("//") || text.starts_with("/*") {
            if dark {
                Color32::from_rgb(144, 166, 159)
            } else {
                Color32::from_rgb(78, 106, 98)
            }
        } else if text.starts_with(['"', '\'', '`']) {
            if dark {
                Color32::from_rgb(151, 217, 175)
            } else {
                Color32::from_rgb(22, 112, 62)
            }
        } else if matches!(
            text,
            "let"
                | "const"
                | "fn"
                | "if"
                | "else"
                | "for"
                | "in"
                | "while"
                | "loop"
                | "break"
                | "continue"
                | "return"
                | "throw"
                | "try"
                | "catch"
                | "true"
                | "false"
        ) {
            if dark {
                Color32::from_rgb(215, 176, 242)
            } else {
                Color32::from_rgb(121, 52, 145)
            }
        } else if text.as_bytes()[0].is_ascii_digit() {
            if dark {
                Color32::from_rgb(140, 199, 245)
            } else {
                Color32::from_rgb(29, 86, 150)
            }
        } else {
            plain
        };
        job.append(
            text,
            0.,
            TextFormat {
                font_id: FontId::monospace(14.),
                color,
                ..Default::default()
            },
        );
        end = token.end();
    }
    job.append(
        &source[end..],
        0.,
        TextFormat {
            font_id: FontId::monospace(14.),
            color: plain,
            ..Default::default()
        },
    );
    job
}
fn completion_span(source: &str, cursor: usize) -> (usize, usize, usize) {
    let caret = source
        .char_indices()
        .nth(cursor)
        .map_or(source.len(), |(i, _)| i);
    let word = |c: char| c == '_' || c.is_alphanumeric();
    let start = source[..caret]
        .char_indices()
        .rev()
        .find(|(_, c)| !word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = source[caret..]
        .char_indices()
        .find(|(_, c)| !word(*c))
        .map_or(source.len(), |(i, _)| caret + i);
    (start, end, caret)
}
fn apply_completion(source: &mut String, cursor: usize, symbol: &str) -> Option<usize> {
    let (start, end, _) = completion_span(source, cursor);
    if source
        .len()
        .saturating_sub(end - start)
        .saturating_add(symbol.len())
        > 32_768
    {
        return None;
    }
    let next = source[..start].chars().count() + symbol.chars().count();
    source.replace_range(start..end, symbol);
    Some(next)
}
fn completions(source: &str, prefix: &str) -> Vec<String> {
    let mut symbols: BTreeSet<String> = [
        "emit",
        "variables",
        "regex_matches",
        "parse_json",
        "to_json",
        "let",
        "const",
        "fn",
        "if",
        "else",
        "for",
        "in",
        "while",
        "break",
        "return",
        "try",
        "catch",
        "throw",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for declaration in DECLARATIONS.captures_iter(source).take(128) {
        symbols.insert(declaration[1].to_owned());
    }
    symbols
        .into_iter()
        .filter(|symbol| symbol.starts_with(prefix) && symbol != prefix)
        .take(24)
        .collect()
}
pub(super) fn show(ui: &mut egui::Ui, source: &mut String, rows: usize) {
    let id = ui.next_auto_id();
    let completion_id = id.with("completion-open");
    let shortcut = ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Space));
    let dark = ui.visuals().dark_mode;
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
        ui.fonts_mut(|fonts| fonts.layout_job(highlighted(text.as_str(), width, dark)))
    };
    let mut output = egui::TextEdit::multiline(source)
        .id(id)
        .code_editor()
        .hint_text("Rhai source")
        .char_limit(32_768)
        .desired_rows(rows)
        .desired_width(ui.available_width())
        .layouter(&mut layouter)
        .show(ui);
    let cursor = output
        .cursor_range
        .map_or(source.chars().count(), |c| c.primary.index);
    let mut open = ui.data(|d| d.get_temp::<bool>(completion_id).unwrap_or(false));
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("Autocomplete • Ctrl+Space").clicked() || shortcut {
            open = true;
        }
        ui.small("JSON: parse_json(text) · map.to_json() · regex_matches(pattern, text)");
    });
    if open {
        let (start, _, caret) = completion_span(source, cursor);
        let choices = completions(source, &source[start..caret]);
        ui.horizontal_wrapped(|ui| {
            if choices.is_empty() {
                ui.small("No matching symbols");
            }
            for choice in choices {
                if ui.small_button(&choice).clicked() {
                    if let Some(next) = apply_completion(source, cursor, &choice) {
                        output
                            .state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(
                                egui::text::CCursor::new(next),
                            )));
                        output.state.store(ui.ctx(), output.response.id);
                        output.response.request_focus();
                    }
                    open = false;
                    break;
                }
            }
            if ui.small_button("Close suggestions").clicked() {
                open = false;
            }
        });
    }
    ui.data_mut(|d| d.insert_temp(completion_id, open));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_preserves_unicode_and_replaces_the_whole_identifier() {
        let mut source = "let café = 3; regex_mbroken(café)".to_owned();
        let cursor = "let café = 3; regex_m".chars().count();
        let next = apply_completion(&mut source, cursor, "regex_matches").unwrap();
        assert_eq!(source, "let café = 3; regex_matches(café)");
        assert_eq!(next, "let café = 3; regex_matches".chars().count());
        assert!(
            completions("let account_name = 1; fn helper() {}", "acc")
                .contains(&"account_name".into())
        );
        assert!(completions("fn helper() {}", "hel").contains(&"helper".into()));
    }
    #[test]
    fn highlighting_preserves_source_and_completion_cannot_exceed_the_limit() {
        let source = "// comment\nlet café = parse_json(`{\"x\":42}`); if true { throw \"no\"; }";
        let job = highlighted(source, 700., true);
        assert_eq!(job.text, source);
        assert!(
            job.sections
                .iter()
                .map(|s| s.format.color.to_array())
                .collect::<BTreeSet<_>>()
                .len()
                >= 3
        );
        let mut huge = " ".repeat(32_768);
        assert!(apply_completion(&mut huge, 32_768, "emit").is_none());
        assert_eq!(huge.len(), 32_768);
    }
}
