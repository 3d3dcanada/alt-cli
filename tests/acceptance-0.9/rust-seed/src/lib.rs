//! A small inventory library: parse CSV lines into items and compute statistics.

pub mod parse;
pub mod stats;

pub use parse::{parse_line, parse_lines, ParseError};

/// One stock line: a name, how many are on hand and the unit price.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub qty: u32,
    pub price: f64,
}

impl Item {
    /// Value of this line: quantity times unit price.
    pub fn value(&self) -> f64 {
        self.qty as f64 * self.price
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_is_qty_times_price() {
        let item = Item { name: "bolt".into(), qty: 4, price: 0.25 };
        assert_eq!(item.value(), 1.0);
    }
}
