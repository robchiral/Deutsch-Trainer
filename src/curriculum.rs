use std::collections::HashMap;

use anyhow::{Result, bail};
use serde::Deserialize;

pub const LEVELS: [&str; 4] = ["B1", "B2", "C1", "C2"];

/// Mechanical surface tags (spelling, capitalization, commas) that don't count as substantive grammar failures.
pub fn is_mechanical_tag(tag: &str) -> bool {
    matches!(tag, "rechtschreibung" | "kommasetzung" | "gross-klein")
}

/// Error tags that are not grammar items but still useful for tracking.
pub const EXTRA_TAGS: [(&str, &str); 4] = [
    ("wortwahl", "Wortwahl / Kollokation"),
    ("rechtschreibung", "Rechtschreibung / Tippfehler"),
    ("bedeutung", "Bedeutung verfehlt / Inhalt fehlt"),
    ("sonstiges", "Sonstiges"),
];

#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub id: String,
    pub level: String,
    pub category: String,
    pub title: String,
    /// Short German subtitle.
    pub kurz: String,
    pub rule: String,
    pub examples: Vec<String>,
    /// Introduction order for new cards: by level, round-robin across categories.
    #[serde(default)]
    pub order: usize,
}

pub struct Curriculum {
    pub items: Vec<Item>,
    index: HashMap<String, usize>,
    tag_list: String,
}

fn level_rank(level: &str) -> usize {
    LEVELS.iter().position(|l| *l == level).unwrap_or(LEVELS.len())
}

impl Curriculum {
    pub fn load() -> Result<Self> {
        let mut items: Vec<Item> = serde_json::from_str(include_str!("../data/grammar.json"))?;
        let mut categories: Vec<String> = Vec::new();
        let mut seen: HashMap<(String, String), usize> = HashMap::new();
        let mut keys = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            if level_rank(&item.level) == LEVELS.len() {
                bail!("grammar item {} has unknown level {}", item.id, item.level);
            }
            let cat_idx = categories.iter().position(|c| *c == item.category).unwrap_or_else(|| {
                categories.push(item.category.clone());
                categories.len() - 1
            });
            let rank = seen.entry((item.level.clone(), item.category.clone())).or_insert(0);
            keys.push((level_rank(&item.level), *rank, cat_idx, i));
            *rank += 1;
        }
        keys.sort();
        for (order, (.., i)) in keys.into_iter().enumerate() {
            items[i].order = order;
        }

        let mut index = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            if index.insert(item.id.clone(), i).is_some() {
                bail!("duplicate grammar item id {}", item.id);
            }
        }
        // Compact prompt list: topic ids grouped by area (~1/3 the tokens of "id: title" lines).
        let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
        for i in &items {
            match groups.iter_mut().find(|(c, _)| *c == i.category) {
                Some((_, ids)) => ids.push(&i.id),
                None => groups.push((i.category.clone(), vec![&i.id])),
            }
        }
        let tag_list = groups
            .iter()
            .map(|(c, ids)| format!("{c}: {}", ids.join(", ")))
            .chain(std::iter::once(format!(
                "Sonstiges: {}",
                EXTRA_TAGS.iter().map(|(id, t)| format!("{id} ({t})")).collect::<Vec<_>>().join(", ")
            )))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(Self { items, index, tag_list })
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.index.get(id).map(|&i| &self.items[i])
    }

    /// Every valid error tag, grouped by area (one line per area), used in grading prompts.
    pub fn tag_list(&self) -> &str {
        &self.tag_list
    }

    pub fn tag_title(&self, tag: &str) -> String {
        self.get(tag)
            .map(|i| i.title.clone())
            .or_else(|| EXTRA_TAGS.iter().find(|(id, _)| *id == tag).map(|(_, t)| t.to_string()))
            .or_else(|| (tag == "wortschatz").then(|| "Eigene Karten".to_string()))
            .or_else(|| (tag == "idiomatisch").then(|| "Idiomatischer".to_string()))
            .unwrap_or_else(|| tag.to_string())
    }

    pub fn normalize_tag(&self, tag: &str) -> String {
        let tag = tag.trim();
        if self.index.contains_key(tag) || EXTRA_TAGS.iter().any(|(id, _)| *id == tag) {
            tag.to_string()
        } else {
            "sonstiges".to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_list_names_every_topic_compactly() {
        let cur = Curriculum::load().unwrap();
        let list = cur.tag_list();
        for i in &cur.items {
            assert!(list.split([',', ':', '\n']).any(|x| x.trim() == i.id), "{} fehlt", i.id);
        }
        assert!(list.len() < 4_500, "Themenliste zu lang für die Prompts: {}", list.len());
    }
}
