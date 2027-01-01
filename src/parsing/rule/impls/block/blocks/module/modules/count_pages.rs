use super::prelude::*;

pub const MODULE_COUNT_PAGES: ModuleRule = ModuleRule {
    name: "module-count-pages",
    accepts_names: &["CountPages"],
    parse_fn,
    reads_body: true,
    owns_opener_line: false,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &'t str,
    arguments: Arguments<'t>,
    _opener_start: usize,
) -> ParseResult<'r, 't, ModuleParseOutput<'t>> {
    assert_module_name(&MODULE_COUNT_PAGES, name);
    let body = if parser.settings().layout.legacy() {
        parser.get_wikidot_module_optional_body(&BLOCK_MODULE)?
    } else {
        parser.get_body_text(&BLOCK_MODULE)?
    };
    ok!(false; Module::CountPages {
        arguments: arguments.into_raw_vec(),
        body,
    })
}
