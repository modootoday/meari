// Meari: `@container` rule parser and Stylo `CssRule::Container` injector for Servo-mode Stylo.
use crate::url::DocumentUrl;
use cssparser::{Parser, SourceLocation, ToCss as _};
use std::borrow::Cow;
use std::sync::atomic::AtomicBool;
use style::context::QuirksMode;
use style::custom_properties::AttrTaint;
use style::media_queries::MediaList;
use style::parser::ParserContext;
use style::servo_arc::Arc as ServoArc;
use style::shared_lock::SharedRwLock;
use style::stylesheets::container_rule::{ContainerCondition, ContainerConditions, ContainerRule};
use style::stylesheets::{
    AllowImportRules, CssRule, CssRules, DocumentStyleSheet, Namespaces, Origin, Stylesheet,
    StylesheetLoader, UrlExtraData,
};
use style_traits::{ParsingMode, arc_slice::ArcSlice};

struct ExtractedContainer {
    condition: String,
    body: String,
    inner_rules: Option<ServoArc<style::shared_lock::Locked<CssRules>>>,
    parsed_conditions: Option<ContainerConditions>,
}

pub(crate) struct StylesheetParseOptions<'a> {
    pub(crate) url_data: UrlExtraData,
    pub(crate) origin: Origin,
    pub(crate) media: ServoArc<style::shared_lock::Locked<MediaList>>,
    pub(crate) shared_lock: SharedRwLock,
    pub(crate) loader: Option<&'a dyn StylesheetLoader>,
    pub(crate) quirks_mode: QuirksMode,
    pub(crate) allow_import_rules: AllowImportRules,
}

pub(crate) fn parse_stylesheet_with_containers(
    css: &str,
    opts: StylesheetParseOptions<'_>,
) -> Stylesheet {
    let StylesheetParseOptions {
        url_data,
        origin,
        media,
        shared_lock,
        loader,
        quirks_mode,
        allow_import_rules,
    } = opts;
    if !contains_at_container(css) {
        return Stylesheet::from_str(
            css,
            url_data,
            origin,
            media,
            shared_lock,
            loader,
            None,
            quirks_mode,
            allow_import_rules,
        );
    }

    let (rewritten, mut extracted) = extract_container_blocks(css);
    if extracted.is_empty() {
        return Stylesheet::from_str(
            css,
            url_data,
            origin,
            media,
            shared_lock,
            loader,
            None,
            quirks_mode,
            allow_import_rules,
        );
    }

    for block in &mut extracted {
        block.parsed_conditions =
            parse_container_conditions(&block.condition, origin, &url_data, quirks_mode);
        let inner_sheet = parse_stylesheet_with_containers(
            &block.body,
            StylesheetParseOptions {
                url_data: url_data.clone(),
                origin,
                media: ServoArc::new(shared_lock.wrap(MediaList::empty())),
                shared_lock: shared_lock.clone(),
                loader,
                quirks_mode,
                allow_import_rules: AllowImportRules::No,
            },
        );
        let guard = shared_lock.read();
        block.inner_rules = Some(inner_sheet.contents.read_with(&guard).rules.clone());
    }

    let sheet = Stylesheet::from_str(
        &rewritten,
        url_data,
        origin,
        media,
        shared_lock.clone(),
        loader,
        None,
        quirks_mode,
        allow_import_rules,
    );

    let root_rules = {
        let read_guard = shared_lock.read();
        sheet.contents.read_with(&read_guard).rules.clone()
    };
    patch_rules(&root_rules, &extracted, &shared_lock);
    sheet
}

pub(crate) fn parse_ua_stylesheet_with_containers(css: &str) -> DocumentStyleSheet {
    if !contains_at_container(css) {
        let lock = SharedRwLock::read_only();
        let data = Stylesheet::from_str(
            css,
            DocumentUrl::default().url_extra_data(),
            Origin::UserAgent,
            ServoArc::new(lock.wrap(MediaList::empty())),
            lock,
            None,
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::No,
        );
        return DocumentStyleSheet(ServoArc::new(data));
    }

    let tmp_lock = SharedRwLock::new();
    let media = ServoArc::new(tmp_lock.wrap(MediaList::empty()));
    let sheet = parse_stylesheet_with_containers(
        css,
        StylesheetParseOptions {
            url_data: DocumentUrl::default().url_extra_data(),
            origin: Origin::UserAgent,
            media,
            shared_lock: tmp_lock.clone(),
            loader: None,
            quirks_mode: QuirksMode::NoQuirks,
            allow_import_rules: AllowImportRules::No,
        },
    );
    let ro_lock = SharedRwLock::read_only();
    let read_guard = tmp_lock.read();
    let cloned_contents =
        sheet
            .contents
            .read_with(&read_guard)
            .deep_clone(&ro_lock, None, &read_guard);
    let ro_sheet = Stylesheet {
        contents: ro_lock.wrap(cloned_contents),
        shared_lock: ro_lock.clone(),
        media: ServoArc::new(ro_lock.wrap(MediaList::empty())),
        disabled: AtomicBool::new(false),
    };
    DocumentStyleSheet(ServoArc::new(ro_sheet))
}

fn contains_at_container(css: &str) -> bool {
    css.as_bytes()
        .windows(10)
        .any(|window| window.eq_ignore_ascii_case(b"@container"))
}

fn parse_container_conditions(
    condition_text: &str,
    origin: Origin,
    url_data: &UrlExtraData,
    quirks_mode: QuirksMode,
) -> Option<ContainerConditions> {
    static PREF_INIT: std::sync::Once = std::sync::Once::new();
    PREF_INIT.call_once(|| {
        style_config::set_pref!("layout.container-queries.enabled", true);
    });
    let namespaces = Namespaces::default();
    let context = ParserContext::new(
        origin,
        url_data,
        None,
        ParsingMode::DEFAULT,
        quirks_mode,
        Cow::Borrowed(&namespaces),
        None,
        None,
        AttrTaint::default(),
    );
    let mut parser = Parser::new(condition_text);
    let conditions = parser
        .parse_comma_separated(|input| ContainerCondition::parse(&context, input))
        .ok()?;
    if conditions.is_empty() {
        return None;
    }
    Some(ContainerConditions(ArcSlice::from_iter(
        conditions.into_iter(),
    )))
}

fn patch_rules(
    rules_lock: &ServoArc<style::shared_lock::Locked<CssRules>>,
    extracted: &[ExtractedContainer],
    shared_lock: &SharedRwLock,
) {
    let (nested_locks, replacements): (Vec<_>, Vec<(usize, usize)>) = {
        let read_guard = shared_lock.read();
        let rules = rules_lock.read_with(&read_guard);
        let mut locks = Vec::new();
        let mut matches = Vec::new();
        for (rule_idx, rule) in rules.0.iter().enumerate() {
            match rule {
                CssRule::Media(media) => locks.push(media.rules.clone()),
                CssRule::LayerBlock(layer) => locks.push(layer.rules.clone()),
                CssRule::Supports(supports) => locks.push(supports.rules.clone()),
                CssRule::Scope(scope) => locks.push(scope.rules.clone()),
                CssRule::Container(container) => locks.push(container.rules.clone()),
                CssRule::Style(style_lock) => {
                    let style_rule = style_lock.read_with(&read_guard);
                    if let Some(block_idx) =
                        parse_marker_index(&style_rule.selectors.to_css_string())
                    {
                        matches.push((rule_idx, block_idx));
                    }
                }
                _ => {}
            }
        }
        (locks, matches)
    };
    for lock in nested_locks {
        patch_rules(&lock, extracted, shared_lock);
    }

    if replacements.is_empty() {
        return;
    }
    let mut write_guard = shared_lock.write();
    let rules = rules_lock.write_with(&mut write_guard);
    for (rule_idx, block_idx) in replacements {
        let Some(block) = extracted.get(block_idx) else {
            continue;
        };
        let (Some(conditions), Some(inner_rules)) = (&block.parsed_conditions, &block.inner_rules)
        else {
            continue;
        };
        rules.0[rule_idx] = CssRule::Container(ServoArc::new(ContainerRule {
            conditions: conditions.clone(),
            rules: inner_rules.clone(),
            source_location: SourceLocation { line: 0, column: 0 },
        }));
    }
}

fn parse_marker_index(selector: &str) -> Option<usize> {
    selector
        .trim()
        .strip_prefix("#__meari_cq_marker_")?
        .strip_suffix("__")?
        .parse::<usize>()
        .ok()
}

fn extract_container_blocks(css: &str) -> (String, Vec<ExtractedContainer>) {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        if let Some(next_i) = skip_string_or_comment(css, i, &mut out) {
            i = next_i;
            continue;
        }

        if is_at_container_start(bytes, i) {
            let mut cursor = i + 10;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let cond_start = cursor;
            let mut open_brace = None;
            while cursor < bytes.len() {
                if let Some(next_c) = skip_string_or_comment_offset(bytes, cursor) {
                    cursor = next_c;
                    continue;
                }
                if bytes[cursor] == b'{' {
                    open_brace = Some(cursor);
                    break;
                }
                if bytes[cursor] == b';' {
                    break;
                }
                cursor += 1;
            }
            if let Some(brace_pos) = open_brace
                && let Some(close_pos) = find_matching_brace(bytes, brace_pos)
            {
                let condition = css[cond_start..brace_pos].trim().to_owned();
                let body = css[brace_pos + 1..close_pos].to_owned();
                let idx = blocks.len();
                blocks.push(ExtractedContainer {
                    condition,
                    body,
                    inner_rules: None,
                    parsed_conditions: None,
                });
                out.push_str(&format!("#__meari_cq_marker_{idx}__ {{}}"));
                i = close_pos + 1;
                continue;
            }
        }

        let ch = css[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    (out, blocks)
}

fn is_at_container_start(bytes: &[u8], i: usize) -> bool {
    if i + 10 >= bytes.len() || !bytes[i..i + 10].eq_ignore_ascii_case(b"@container") {
        return false;
    }
    let next = bytes[i + 10];
    if !next.is_ascii_whitespace() && next != b'(' {
        return false;
    }
    if i == 0 {
        return true;
    }
    let prev = bytes[i - 1];
    prev.is_ascii_whitespace() || matches!(prev, b'{' | b'}' | b';' | b'/')
}

fn find_matching_brace(bytes: &[u8], open_pos: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_pos;
    while i < bytes.len() {
        if let Some(next_i) = skip_string_or_comment_offset(bytes, i) {
            i = next_i;
            continue;
        }
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn skip_string_or_comment(css: &str, i: usize, out: &mut String) -> Option<usize> {
    let next = skip_string_or_comment_offset(css.as_bytes(), i)?;
    out.push_str(&css[i..next]);
    Some(next)
}

fn skip_string_or_comment_offset(bytes: &[u8], i: usize) -> Option<usize> {
    if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
        let mut j = i + 2;
        while j + 1 < bytes.len() {
            if bytes[j] == b'*' && bytes[j + 1] == b'/' {
                return Some(j + 2);
            }
            j += 1;
        }
        return Some(bytes.len());
    }
    if bytes[i] == b'"' || bytes[i] == b'\'' {
        let quote = bytes[i];
        let mut j = i + 1;
        while j < bytes.len() {
            if bytes[j] == b'\\' {
                j = (j + 2).min(bytes.len());
                continue;
            }
            if bytes[j] == quote {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(bytes.len());
    }
    None
}
