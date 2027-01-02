use crate::parsing::{Parser, Token};
use crate::tree::Module;
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

const CLOSER: &str = "[[/module]]";

static INCOMPLETE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i-u:^\[\[module[\t ]+listpages)(?P<arguments>(?:[\t ]+(?i-u:[a-z0-9_-]+)="(?:\\.|[^"\\])*")*)(?P<open_quote>[\t ]+(?i-u:[a-z0-9_-]+)="[^"\[\]]*(?:\][\t ]*\]?)?)?[\t ]*$"#,
    )
    .unwrap()
});

pub(super) fn recover<'t>(
    parser: &mut Parser<'_, 't>,
    opener: usize,
) -> Option<Module<'t>> {
    let source = parser.full_text().inner();
    let suffix = &source[opener..];
    if opener != 0 && source.as_bytes()[opener - 1] != b'\n' {
        return None;
    }
    let name_start = suffix
        .get("[[module".len()..)?
        .trim_start_matches([' ', '\t']);
    if !name_start
        .get(.."ListPages".len())?
        .eq_ignore_ascii_case("ListPages")
    {
        return None;
    }
    let (line, rest) = suffix.split_once('\n')?;
    let matched = INCOMPLETE_HEAD.captures(line.trim_end_matches('\r'))?;
    let arguments = matched.name("arguments")?;
    let close_offset = rest.find("[[")?;
    let discarded = &rest[..close_offset];
    if discarded.contains("[!--") || discarded.contains("@@") || discarded.contains("@<")
    {
        return None;
    }
    if matched.name("open_quote").is_none()
        && (arguments.is_empty() || !discarded.trim().is_empty())
    {
        return None;
    }
    let close = rest.get(close_offset..close_offset + CLOSER.len())?;
    if !close.eq_ignore_ascii_case(CLOSER)
        || !discarded
            .rsplit('\n')
            .next()
            .is_some_and(|line| line.trim_matches([' ', '\t', '\r']).is_empty())
        || rest.as_bytes().get(close_offset + CLOSER.len()) == Some(&b']')
    {
        return None;
    }

    let line_end = opener + line.len();
    let close_start = line_end + 1 + close_offset;
    let close_end = close_start + CLOSER.len();
    let mut probe = parser.clone();
    while probe.current().span_start() < close_start {
        probe.step().ok()?;
    }
    if probe.current().span_start() != close_start
        || probe.current().token != Token::LeftBlockEnd
    {
        return None;
    }
    probe.get_end_block().ok()?;
    let arguments = parser
        .authored_module_arguments(opener + arguments.start()..opener + arguments.end())
        .into_raw_vec();
    parser.update(&probe);
    Some(Module::ListPages {
        arguments,
        body: Cow::Borrowed(""),
        legacy_tail: Cow::Borrowed(&source[line_end..close_end]),
    })
}
