/*
 * conditionals/tests/mod.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */
use super::*;
use crate::includes::IncludeScan;
use crate::preproc::WikidotZeroOperatorPolicy;
use crate::settings::{WikitextMode, WikitextSettings};
use crate::{data::PageInfo, layout::Layout, render::Render, render::text::TextRender};

const ROOT: SourceIdentity = SourceIdentity {
    source: 1,
    occurrence: 0,
    owner: SourceOwner::Root,
};

fn include(occurrence: u64) -> SourceIdentity {
    SourceIdentity {
        source: 2,
        occurrence,
        owner: SourceOwner::Include(occurrence),
    }
}

fn root(text: &str) -> ComposedSource {
    ComposedSource::authored(text, ROOT)
}

fn settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
}

fn assert_origins(composed: &ComposedSource) {
    let mut end = 0;
    for span in composed.origins() {
        assert_eq!(span.range.start, end);
        assert!(!span.range.is_empty());
        assert!(composed.text().get(span.range.clone()).is_some());
        assert_eq!(
            span.source_start.is_some(),
            matches!(span.origin, SourceOrigin::Authored(_))
        );
        end = span.range.end;
    }
    assert_eq!(end, composed.text().len());
}

fn resolve(source: &ComposedSource) -> ComposedSource {
    let output = resolve_wikidot_conditionals(source, ConditionalPolicy::default());
    assert_origins(&output);
    output
}

mod composition;
mod functions;
mod gates;
