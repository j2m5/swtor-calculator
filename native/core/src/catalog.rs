use crate::RawStats;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Item {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub category: String,
    pub quality: String,
    pub icon: String,
    pub rating: u32,
    pub price: u64,
    #[serde(default)]
    pub statmodifiers: String,
    #[serde(default)]
    pub components: Vec<String>,
    #[serde(default)]
    pub secondarystat: u32,
    #[serde(skip)]
    pub stats: RawStats,
}

impl Item {
    pub fn is_pve_augment(&self) -> bool {
        self.category == "augment" && self.stats.expertise == 0
    }

    pub fn is_pvp_augment(&self) -> bool {
        self.category == "augment" && self.stats.expertise > 0
    }

    pub fn kalikoran_family(&self) -> Option<&str> {
        if self.rating != 380 {
            return None;
        }
        self.name
            .strip_prefix("Kalikoran ")?
            .split_once("'s ")
            .map(|(family, _)| family)
    }

    /// Only converted Kalikoran pieces carry a stat suffix on their primary
    /// catalog name. Stock pieces may have a stat-qualified search alias.
    pub fn kalikoran_stat_change(&self) -> Option<&str> {
        self.kalikoran_family()?;
        let (_, stat) = self.name.strip_suffix(')')?.rsplit_once(" (")?;
        matches!(
            stat,
            "Accuracy" | "Critical" | "Alacrity" | "Shield" | "Absorb"
        )
        .then_some(stat)
    }

    /// Retired purchase family; keep raw rows and indexes for existing builds.
    pub fn is_archived(&self) -> bool {
        self.name.starts_with("Rakata ")
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }
}
#[derive(Clone, Debug)]
pub struct Catalog {
    pub items: Vec<Item>,
}
impl Catalog {
    pub fn load() -> Self {
        let mut items: Vec<Item> = serde_json::from_str(include_str!("../../data/catalog.json"))
            .expect("checked-in equipment catalog must be valid JSON");
        for item in &mut items {
            item.stats = RawStats::parse(&item.statmodifiers);
        }
        Self { items }
    }
    /// Return original catalog indexes in source order, preserving filtered click identity.
    /// Values within a dimension are alternatives; an empty dimension accepts all.
    pub fn filter(&self, categories: &[&str], ratings: &[u32], qualities: &[&str]) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                !item.is_archived()
                    && (categories.is_empty() || categories.contains(&item.category.as_str()))
                    && (ratings.is_empty() || ratings.contains(&item.rating))
                    && (qualities.is_empty() || qualities.contains(&item.quality.as_str()))
            })
            .map(|(index, _)| index)
            .collect()
    }
}
