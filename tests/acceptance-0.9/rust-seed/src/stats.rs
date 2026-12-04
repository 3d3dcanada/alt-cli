use crate::Item;

/// Total value of all items (sum of quantity times price).
pub fn total_value(items: &[Item]) -> f64 {
    items.iter().map(Item::value).sum()
}

/// Number of units on hand across all items.
pub fn total_units(items: &[Item]) -> u64 {
    items.iter().map(|i| i.qty as u64).sum()
}

/// The item with the highest total value, or `None` for an empty list.
pub fn most_valuable(items: &[Item]) -> Option<&Item> {
    items
        .iter()
        .max_by(|a, b| a.value().partial_cmp(&b.value()).unwrap())
}

// TODO: implement this function.
//
// /// Median unit price of the items, or `None` for an empty list.
// /// With an even number of items it is the mean of the two middle prices.
// /// The order of `items` must not matter, and `items` must not be modified.
// pub fn median_price(items: &[Item]) -> Option<f64>

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item> {
        vec![
            Item { name: "a".into(), qty: 2, price: 1.5 },
            Item { name: "b".into(), qty: 1, price: 4.0 },
        ]
    }

    #[test]
    fn totals() {
        assert_eq!(total_value(&items()), 7.0);
        assert_eq!(total_units(&items()), 3);
        assert_eq!(most_valuable(&items()).unwrap().name, "b");
    }
}
