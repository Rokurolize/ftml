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
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;

#[derive(Debug, Hash, Clone, PartialEq, Eq)]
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
        page: Option<Cow<'t, str>>,
        alt: Cow<'t, str>,
        size: ImageSize,
    },

    FirstAttachment {
        size: Option<ImageSize>,
    },

    Flickr {
        photo_id: Cow<'t, str>,
    },
}

impl Serialize for ImageSource<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        #[derive(Serialize)]
        #[serde(tag = "type", content = "data", rename_all = "kebab-case")]
        enum Tagged<'a, 't> {
            Direct(&'a FileSource<'t>),
            ImplicitAttachment {
                file: &'a Cow<'t, str>,
                #[serde(skip_serializing_if = "Option::is_none")]
                page: Option<&'a Cow<'t, str>>,
                alt: &'a Cow<'t, str>,
                size: &'a ImageSize,
            },
            Flickr {
                photo_id: &'a Cow<'t, str>,
            },
        }

        #[derive(Serialize)]
        struct TagOnly {
            #[serde(rename = "type")]
            kind: &'static str,
        }

        #[derive(Serialize)]
        struct Sized<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            data: SizedData<'a>,
        }

        #[derive(Serialize)]
        struct SizedData<'a> {
            size: &'a ImageSize,
        }

        match self {
            ImageSource::Direct(source) => Tagged::Direct(source).serialize(serializer),
            ImageSource::ImplicitAttachment {
                file,
                page,
                alt,
                size,
            } => Tagged::ImplicitAttachment {
                file,
                page: page.as_ref(),
                alt,
                size,
            }
            .serialize(serializer),
            ImageSource::FirstAttachment { size: None } => TagOnly {
                kind: "first-attachment",
            }
            .serialize(serializer),
            ImageSource::FirstAttachment { size: Some(size) } => Sized {
                kind: "first-attachment",
                data: SizedData { size },
            }
            .serialize(serializer),
            ImageSource::Flickr { photo_id } => {
                Tagged::Flickr { photo_id }.serialize(serializer)
            }
        }
    }
}

impl<'de, 't> Deserialize<'de> for ImageSource<'t> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawOuter<'t> {
            #[serde(rename = "type")]
            kind: String,
            #[serde(default)]
            data: Option<RawData<'t>>,
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum RawData<'t> {
            Direct(FileSource<'t>),
            ImplicitAttachment(RawImplicitAttachment<'t>),
            Flickr(RawFlickr<'t>),
            FirstAttachment(RawFirstAttachment),
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawImplicitAttachment<'t> {
            file: Cow<'t, str>,
            #[serde(default)]
            page: Option<Cow<'t, str>>,
            alt: Cow<'t, str>,
            size: ImageSize,
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawFlickr<'t> {
            photo_id: Cow<'t, str>,
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawFirstAttachment {
            #[serde(default)]
            size: Option<ImageSize>,
        }

        let RawOuter { kind, data } = RawOuter::deserialize(deserializer)?;
        let invalid = || {
            <D::Error as serde::de::Error>::custom(format!(
                "invalid image source data for type `{kind}`"
            ))
        };
        match kind.as_str() {
            "direct" => match data {
                Some(RawData::Direct(source)) => Ok(ImageSource::Direct(source)),
                _ => Err(invalid()),
            },
            "implicit-attachment" => match data {
                Some(RawData::ImplicitAttachment(RawImplicitAttachment {
                    file,
                    page,
                    alt,
                    size,
                })) => Ok(ImageSource::ImplicitAttachment {
                    file,
                    page,
                    alt,
                    size,
                }),
                _ => Err(invalid()),
            },
            "first-attachment" => match data {
                None => Ok(ImageSource::FirstAttachment { size: None }),
                Some(RawData::FirstAttachment(RawFirstAttachment { size })) => {
                    Ok(ImageSource::FirstAttachment { size })
                }
                _ => Err(invalid()),
            },
            "flickr" => match data {
                Some(RawData::Flickr(RawFlickr { photo_id })) => {
                    Ok(ImageSource::Flickr { photo_id })
                }
                _ => Err(invalid()),
            },
            _ => Err(invalid()),
        }
    }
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

        let displays_original = file
            .strip_suffix('\n')
            .unwrap_or(file)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_attachment_serde_keeps_legacy_tag_only_and_sized_data_forms() {
        let legacy: ImageSource =
            serde_json::from_str(r#"{"type":"first-attachment"}"#).unwrap();
        assert_eq!(legacy, ImageSource::FirstAttachment { size: None });
        assert_eq!(
            serde_json::to_string(&legacy).unwrap(),
            r#"{"type":"first-attachment"}"#,
        );

        let sized = ImageSource::FirstAttachment {
            size: Some(ImageSize::Thumbnail),
        };
        let json = serde_json::to_string(&sized).unwrap();
        assert_eq!(
            json,
            r#"{"type":"first-attachment","data":{"size":"thumbnail"}}"#,
        );
        let parsed: ImageSource = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, sized);
    }

    #[test]
    fn invalid_image_source_data_reports_its_type() {
        for (json, kind) in [
            (r#"{"type":"direct","data":{"photo_id":"123"}}"#, "direct"),
            (
                r#"{"type":"implicit-attachment","data":{"photo_id":"123"}}"#,
                "implicit-attachment",
            ),
            (
                r#"{"type":"first-attachment","data":{"photo_id":"123"}}"#,
                "first-attachment",
            ),
            (r#"{"type":"flickr","data":{"size":"thumbnail"}}"#, "flickr"),
            (
                r#"{"type":"unknown","data":{"size":"thumbnail"}}"#,
                "unknown",
            ),
        ] {
            let error = serde_json::from_str::<ImageSource>(json).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("invalid image source data for type `{kind}`"),
            );
        }
    }

    #[test]
    fn other_image_source_variants_keep_their_serialized_shapes() {
        for (json, expected) in [
            (
                r#"{"type":"direct","data":{"type":"file1","data":{"file":"a.png"}}}"#,
                ImageSource::Direct(FileSource::File1 {
                    file: Cow::Borrowed("a.png"),
                }),
            ),
            (
                r#"{"type":"implicit-attachment","data":{"file":"a.png","alt":"a.png","size":"medium"}}"#,
                ImageSource::ImplicitAttachment {
                    file: Cow::Borrowed("a.png"),
                    page: None,
                    alt: Cow::Borrowed("a.png"),
                    size: ImageSize::Medium,
                },
            ),
            (
                r#"{"type":"flickr","data":{"photo_id":"123"}}"#,
                ImageSource::Flickr {
                    photo_id: Cow::Borrowed("123"),
                },
            ),
        ] {
            let parsed: ImageSource = serde_json::from_str(json).unwrap();
            assert_eq!(parsed, expected);
            assert_eq!(serde_json::to_string(&parsed).unwrap(), json);
        }
    }
}
