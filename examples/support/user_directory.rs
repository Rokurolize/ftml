use ftml::data::UserInfo;
use ftml::render::{UserInfoResolver, wikidot_user_slug};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct RecordedUser {
    id: i64,
    name: String,
}

#[derive(Debug, Deserialize)]
pub struct UserDirectory(HashMap<String, Option<RecordedUser>>);

impl UserInfoResolver for UserDirectory {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        if !name.is_ascii() {
            return None;
        }
        let slug = wikidot_user_slug(name);
        let user = self.0.get(&slug)?.as_ref()?;
        Some(UserInfo {
            user_id: user.id,
            user_name: Cow::Owned(user.name.clone()),
            user_profile_url: Cow::Owned(format!(
                "https://www.wikidot.com/user:info/{slug}"
            )),
            user_slug: Cow::Owned(slug),
            ..UserInfo::fallback()
        })
    }
}
