use crate::Item;
use std::fmt;

#[derive(Debug, PartialEq)]
pub enum ParseError {
    /// The line did not have exactly three comma-separated fields.
    FieldCount(usize),
    /// The quantity was not a whole number.
    Quantity(String),
    /// The price was not a number, or was negative.
    Price(String),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::FieldCount(n) => write!(f, "expected 3 fields, found {n}"),
            ParseError::Quantity(q) => write!(f, "bad quantity: {q}"),
            ParseError::Price(p) => write!(f, "bad price: {p}"),
        }
    }
}

/// Parse one `name,qty,price` line. Spaces around each field are ignored.
pub fn parse_line(line: &str) -> Result<Item, ParseError> {
    let fields: Vec<&str> = line.split(',').collect();
    if fields.len() != 3 {
        return Err(ParseError::FieldCount(fields.len()));
    }
    let name = fields[0].trim().to_string();
    let qty = fields[1]
        .parse::<u32>()
        .map_err(|_| ParseError::Quantity(fields[1].to_string()))?;
    let price = fields[2]
        .trim()
        .parse::<f64>()
        .map_err(|_| ParseError::Price(fields[2].to_string()))?;
    if price < 0.0 {
        return Err(ParseError::Price(fields[2].to_string()));
    }
    Ok(Item { name, qty, price })
}

/// Parse many lines, skipping blank lines and lines starting with `#`.
pub fn parse_lines(text: &str) -> Result<Vec<Item>, ParseError> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(parse_line)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_plain_line() {
        let item = parse_line("nut,10,0.05").unwrap();
        assert_eq!(item.name, "nut");
        assert_eq!(item.qty, 10);
    }

    #[test]
    fn spaces_around_fields_are_ignored() {
        let item = parse_line(" washer , 12 , 0.10 ").unwrap();
        assert_eq!(item, Item { name: "washer".into(), qty: 12, price: 0.10 });
    }

    #[test]
    fn negative_prices_are_rejected() {
        assert!(matches!(parse_line("x,1,-2"), Err(ParseError::Price(_))));
    }
}
