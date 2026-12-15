//! Static OLX.kz category tree.
//!
//! The tree (2052 nodes, four levels) is embedded at build time from
//! `categories.json`, extracted from the category map OLX ships in its
//! category pages. The offers API filters by numeric `category_id`;
//! selecting a parent includes all of its descendants.

use std::collections::HashMap;

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

use crate::listing::{query_tokens, tokens_match, tokens_match_name};

/// One category node. `path` is the full slug path (e.g.
/// `elektronika/telefony-i-aksesuary/mobilnye-telefony-smartfony`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    pub parent_id: i64,
    pub path: String,
}

static CATEGORIES: Lazy<Vec<Category>> = Lazy::new(|| {
    serde_json::from_str(include_str!("categories.json"))
        .expect("embedded OLX category tree must be valid")
});

static BY_ID: Lazy<HashMap<i64, usize>> = Lazy::new(|| {
    CATEGORIES
        .iter()
        .enumerate()
        .map(|(index, category)| (category.id, index))
        .collect()
});

/// The whole flat tree, sorted by slug path.
pub fn all() -> &'static [Category] {
    &CATEGORIES
}

/// One category by id.
pub fn by_id(id: i64) -> Option<&'static Category> {
    BY_ID.get(&id).map(|index| &CATEGORIES[*index])
}

/// Category names from the root down to `id` (cycle-safe).
pub fn path_names(id: i64) -> Vec<String> {
    let mut names = Vec::new();
    let mut current = Some(id);
    for _ in 0..16 {
        let Some(category_id) = current else { break };
        let Some(category) = by_id(category_id) else {
            break;
        };
        names.push(category.name.clone());
        current = (category.parent_id != 0).then_some(category.parent_id);
    }
    names.reverse();
    names
}

fn depth(id: i64) -> usize {
    let mut depth = 0;
    let mut current = by_id(id);
    for _ in 0..16 {
        let Some(category) = current else { break };
        depth += 1;
        current = (category.parent_id != 0)
            .then(|| by_id(category.parent_id))
            .flatten();
    }
    depth
}

/// True when `id` is `root` itself or one of its descendants.
pub fn in_subtree(root: i64, id: i64) -> bool {
    let mut current = Some(id);
    for _ in 0..16 {
        let Some(category_id) = current else {
            return false;
        };
        if category_id == root {
            return true;
        }
        current = by_id(category_id)
            .filter(|category| category.parent_id != 0)
            .map(|category| category.parent_id);
    }
    false
}

/// Well-known generic intents whose category name would be ambiguous:
/// "телефон" also matches accessories and spare-parts categories.
const INTENT_CATEGORY: &[(&str, i64)] = &[
    ("телефон", 85),
    ("смартфон", 85),
    ("айфон", 85),
    ("iphone", 85),
];

/// Names that describe accessories or parts rather than the item itself;
/// skipped when a name-based suggestion has other candidates.
const ACCESSORY_MARKERS: &[&str] = &["аксессуар", "запчаст", "комплектующ", "расходн"];

fn is_accessory_name(name: &str) -> bool {
    let lowered = name.to_lowercase();
    ACCESSORY_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

/// Suggests a category for a free-form query: hard intents first, then the
/// deepest category whose name matches every query token (accessory and
/// parts categories only when nothing else matches).
pub fn suggest(query: &str) -> Option<&'static Category> {
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        return None;
    }
    if tokens.len() == 1
        && let Some((_, id)) = INTENT_CATEGORY
            .iter()
            .find(|(word, _)| tokens_match(word, &tokens[0]))
    {
        return by_id(*id);
    }
    let matches = |category: &Category| {
        let name_tokens = query_tokens(&category.name);
        tokens
            .iter()
            .all(|token| name_tokens.iter().any(|name| tokens_match(token, name)))
    };
    let mut candidates: Vec<&Category> = CATEGORIES.iter().filter(|c| matches(c)).collect();
    if candidates.is_empty() {
        return None;
    }
    let plain: Vec<&Category> = candidates
        .iter()
        .copied()
        .filter(|category| !is_accessory_name(&category.name))
        .collect();
    if !plain.is_empty() {
        candidates = plain;
    }
    // Prefer the category that simply *is* the thing ("Ноутбуки", one word)
    // over deeper names that merely mention it ("Рюкзаки для ноутбука"):
    // fewest name tokens first, then deepest, then lowest id.
    candidates.sort_by_key(|category| {
        (
            query_tokens(&category.name).len(),
            std::cmp::Reverse(depth(category.id)),
            category.id,
        )
    });
    candidates.first().copied()
}

/// True when the query only names the category itself ("телефон" for
/// category 85) instead of a specific item ("iphone 13"). Such queries
/// search the whole category feed rather than title words.
pub fn is_generic_query(query: &str, category_id: i64) -> bool {
    if by_id(category_id).is_none() {
        return false;
    }
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        return false;
    }
    let mut name_tokens = Vec::new();
    for name in path_names(category_id) {
        name_tokens.extend(query_tokens(&name));
    }
    // Literal name/stem matches only: brand words like "iphone"/"айфон"
    // or "samsung" are text searches inside the category, not requests to
    // browse the whole category feed.
    tokens.iter().all(|token| {
        name_tokens
            .iter()
            .any(|name| tokens_match_name(token, name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_tree_is_complete() {
        assert!(all().len() > 1000);
        let roots = all().iter().filter(|c| c.parent_id == 0).count();
        assert_eq!(roots, 14);
        assert_eq!(by_id(85).unwrap().name, "Мобильные телефоны / смартфоны");
        assert!(in_subtree(37, 85));
        assert!(in_subtree(85, 85));
        assert!(!in_subtree(85, 37));
    }

    #[test]
    fn path_names_walk_to_the_root() {
        assert_eq!(
            path_names(85),
            [
                "Электроника",
                "Телефоны и аксессуары",
                "Мобильные телефоны / смартфоны"
            ]
        );
    }

    #[test]
    fn suggests_categories_from_free_text() {
        assert_eq!(suggest("телефон").unwrap().id, 85);
        assert_eq!(suggest("смартфон").unwrap().id, 85);
        assert_eq!(suggest("айфон").unwrap().id, 85);
        assert_eq!(suggest("ноутбук").unwrap().id, 80);
        assert_eq!(suggest("мобильные телефоны").unwrap().id, 85);
        // Specific models are not generic category intents.
        assert!(suggest("iphone 13").is_none());
        assert!(suggest("thinkpad t14").is_none());
        assert!(suggest("").is_none());
    }

    #[test]
    fn generic_queries_are_category_names_only() {
        assert!(is_generic_query("телефон", 85));
        assert!(is_generic_query("смартфоны", 85));
        // Brands and models are text searches inside the category, not the
        // whole category feed.
        assert!(!is_generic_query("айфон", 85));
        assert!(!is_generic_query("iphone", 85));
        assert!(is_generic_query("ноутбук", 80));
        assert!(!is_generic_query("iphone 13", 85));
        assert!(!is_generic_query("thinkpad", 80));
        assert!(!is_generic_query("телефон", 999999));
    }
}
