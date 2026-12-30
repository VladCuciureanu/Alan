//! Names that people and browsers see.

use std::{collections::BTreeSet, ops::RangeInclusive};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_security::confusable_detection::skeleton;

use crate::{Refused, Result};

pub const MAX_NAME: usize = 32;

/// Characters that no display name contains: control, invisible, text direction, private use, and every space but
/// U+0020. A fixed list, so that every implementation gives the same answer.
pub const REFUSED_IN_DISPLAY_NAMES: &[RangeInclusive<u32>] = &[
    0x0000..=0x001f,
    0x007f..=0x00a0,
    0x00ad..=0x00ad,
    0x034f..=0x034f,
    0x0600..=0x0605,
    0x061c..=0x061c,
    0x06dd..=0x06dd,
    0x070f..=0x070f,
    0x0890..=0x0891,
    0x08e2..=0x08e2,
    0x115f..=0x1160,
    0x1680..=0x1680,
    0x17b4..=0x17b5,
    0x180b..=0x180f,
    0x2000..=0x200f,
    0x2028..=0x202f,
    0x205f..=0x206f,
    0x2800..=0x2800,
    0x3000..=0x3000,
    0x3164..=0x3164,
    0xe000..=0xf8ff,
    0xfe00..=0xfe0f,
    0xfeff..=0xfeff,
    0xffa0..=0xffa0,
    0xfff0..=0xffff,
    0x110bd..=0x110bd,
    0x110cd..=0x110cd,
    0x13430..=0x1343f,
    0x1bca0..=0x1bca3,
    0x1d173..=0x1d17a,
    0xe0000..=0x10ffff,
];

/// Names of rooms and of their entries: one label of a domain name.
pub fn check_name(name: &str) -> Result<()> {
    let good = (1..=MAX_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    good.then_some(()).ok_or(Refused::BadName)
}

/// 1 to 32 characters (Unicode scalar values), none of them refused, and no space at an end or next to another.
pub fn check_display_name(name: &str) -> Result<()> {
    check_visible(name, MAX_NAME)
}

pub fn check_visible(text: &str, max: usize) -> Result<()> {
    let refused = |c: char| REFUSED_IN_DISPLAY_NAMES.iter().any(|r| r.contains(&u32::from(c)));
    // Bytes first, so that a huge text costs nothing.
    let good = (1..=4 * max).contains(&text.len())
        && text.chars().count() <= max
        && !text.chars().any(refused)
        && !text.starts_with(' ')
        && !text.ends_with(' ')
        && !text.contains("  ");
    good.then_some(()).ok_or(Refused::BadDisplayName)
}

/// Makes an acceptable display name out of what somebody typed, if anything is left of it.
pub fn clean_display_name(typed: &str) -> Option<String> {
    let visible: String = typed
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| check_visible(&c.to_string(), 1).is_ok() || *c == ' ')
        .collect();
    let words = visible.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>();
    let short: String = words.join(" ").chars().take(MAX_NAME).collect();
    let name = short.trim_end().to_string();
    check_display_name(&name).is_ok().then_some(name)
}

/// What a display name becomes in an address: "Ștefan Pop" is `stefan-pop`. `None` if no Latin letter or digit is in it.
pub fn slug(name: &str) -> Option<String> {
    let plain: String = name.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let plain = plain.to_lowercase();
    let words = plain.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
    let slug = shortened(&words.join("-"), MAX_NAME);
    (!slug.is_empty()).then_some(slug)
}

/// The first name of `slug`, `slug-2`, `slug-3` ... that is not in use.
pub fn first_unused(slug: &str, used: &BTreeSet<String>) -> String {
    let mut name = slug.to_string();
    let mut n = 2;
    while used.contains(&name) {
        let end = format!("-{n}");
        name = shortened(slug, MAX_NAME - end.len()) + &end;
        n += 1;
    }
    name
}

fn shortened(slug: &str, max: usize) -> String {
    slug[..slug.len().min(max)].trim_end_matches('-').to_string()
}

/// Two display names with the same result look alike to a person, or nearly.
pub fn look(name: &str) -> String {
    let first: String = skeleton(name).collect();
    // `I` looks like `l`, and becomes `i` in lower case.
    let second = first.to_lowercase().replace('i', "l");
    skeleton(&second).filter(|c| *c != ' ').collect()
}

/// Tells equal names apart: the second "map" becomes "map (2)", or what `with` makes of it. The order decides, and no
/// result is equal to another name.
pub fn numbered(names: &[String], with: impl Fn(&str, usize) -> String) -> Vec<String> {
    let given: BTreeSet<&String> = names.iter().collect();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let one = |name: &String| {
        let mut shown = name.clone();
        let mut n = 2;
        while used.contains(&shown) || (n > 2 && given.contains(&shown)) {
            shown = with(name, n);
            n += 1;
        }
        used.insert(shown.clone());
        shown
    };
    names.iter().map(one).collect()
}

/// For people.
pub fn in_brackets(name: &str, n: usize) -> String {
    format!("{name} ({n})")
}

/// For domain names.
pub fn with_dash(name: &str, n: usize) -> String {
    format!("{name}-{n}")
}
