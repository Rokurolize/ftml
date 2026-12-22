/*
 * tree/image_source.rs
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

use super::FileSource;
use super::clone::string_to_owned;
use std::borrow::Cow;

#[derive(Serialize, Deserialize, Debug, Hash, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case", tag = "type", content = "data")]
pub enum ImageSource<'t> {
    Direct(FileSource<'t>),

    /// A filename inferred as an attachment on a page.
    ///
    /// `file` retains the exact attachment filename for caller-side lookup and
    /// authorization. `alt` retains authored spelling when URL materialization
    /// normalizes characters such as backslashes. `page` names the page that
    /// owns the attachment when the source was page-qualified; `None` means
    /// the current page, and is omitted from the serialized form so trees
    /// written before page-qualified attachments were supported stay valid.
    ImplicitAttachment {
        file: Cow<'t, str>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<Cow<'t, str>>,
        alt: Cow<'t, str>,
        size: ImageSize,
    },

    FirstAttachment {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<ImageSize>,
    },

    Flickr {
        photo_id: Cow<'t, str>,
    },
}

#[derive(Serialize, Deserialize, Debug, Hash, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ImageSize {
    Square,
    Thumbnail,
    Small,
    Medium,
}

impl ImageSize {
    pub(crate) fn parse_wikidot(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("square") {
            Some(ImageSize::Square)
        } else if value.eq_ignore_ascii_case("thumbnail") {
            Some(ImageSize::Thumbnail)
        } else if value.eq_ignore_ascii_case("small") {
            Some(ImageSize::Small)
        } else if value.eq_ignore_ascii_case("medium") {
            Some(ImageSize::Medium)
        } else {
            None
        }
    }

    pub(crate) const fn file_name(self) -> &'static str {
        match self {
            ImageSize::Square => "square.jpg",
            ImageSize::Thumbnail => "thumbnail.jpg",
            ImageSize::Small => "small.jpg",
            ImageSize::Medium => "medium.jpg",
        }
    }

    pub(crate) fn wikidot_attachment_default(file: &str) -> Option<Self> {
        const ORIGINAL_DISPLAY_EXTENSIONS: [&str; 3] = ["png", "jpg", "gif"];

        let displays_original =
            file.trim_end()
                .rsplit_once('.')
                .is_some_and(|(_, extension)| {
                    ORIGINAL_DISPLAY_EXTENSIONS
                        .iter()
                        .any(|original| extension.eq_ignore_ascii_case(original))
                });
        (!displays_original).then_some(ImageSize::Medium)
    }
}

impl<'t> ImageSource<'t> {
    #[inline]
    pub fn name(&self) -> &'static str {
        match self {
            ImageSource::Direct(source) => source.name(),
            ImageSource::ImplicitAttachment { .. } => "implicit-attachment",
            ImageSource::FirstAttachment { .. } => "first-attachment",
            ImageSource::Flickr { .. } => "flickr",
        }
    }

    pub fn to_owned(&self) -> ImageSource<'static> {
        match self {
            ImageSource::Direct(source) => ImageSource::Direct(source.to_owned()),
            ImageSource::ImplicitAttachment {
                file,
                page,
                alt,
                size,
            } => ImageSource::ImplicitAttachment {
                file: string_to_owned(file),
                page: page.as_ref().map(|page| string_to_owned(page)),
                alt: string_to_owned(alt),
                size: *size,
            },
            ImageSource::FirstAttachment { size } => {
                ImageSource::FirstAttachment { size: *size }
            }
            ImageSource::Flickr { photo_id } => ImageSource::Flickr {
                photo_id: string_to_owned(photo_id),
            },
        }
    }
}
