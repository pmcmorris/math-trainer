//! The store, where students spend the gold they earn on rewards.

/// Something a student can buy in the store.
pub struct Item {
    /// Stable id recorded with each purchase, such as `screen-time-15`.
    pub slug: &'static str,
    pub name: &'static str,
    /// Gold the item costs.
    pub price: i64,
}

/// Everything for sale, in the order the store lists it.
pub const ITEMS: &[Item] = &[Item {
    slug: "screen-time-15",
    name: "Screen Time: 15 Minutes",
    price: 15000,
}];

/// The item for sale with the given slug, if any.
pub fn find(slug: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|item| item.slug == slug)
}
