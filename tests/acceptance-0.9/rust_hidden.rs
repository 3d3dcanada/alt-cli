// Hidden independent test for the rust-crate project. Copied to <project>/tests/hidden.rs
// only after the model's run, then `cargo test` runs outside Alt.
use inventory::{parse_line, parse_lines, stats, Item};

fn item(name: &str, price: f64) -> Item {
    Item { name: name.into(), qty: 1, price }
}

#[test]
fn spaces_are_ignored_in_every_field() {
    assert_eq!(parse_line(" bolt , 3 , 0.25 ").unwrap(), Item { name: "bolt".into(), qty: 3, price: 0.25 });
    assert_eq!(parse_lines("# stock\n nut , 10 , 0.05\n\n").unwrap().len(), 1);
}

#[test]
fn median_of_odd_and_even_lists() {
    assert_eq!(stats::median_price(&[]), None);
    assert_eq!(stats::median_price(&[item("a", 3.0)]), Some(3.0));
    assert_eq!(stats::median_price(&[item("a", 5.0), item("b", 1.0), item("c", 3.0)]), Some(3.0));
    assert_eq!(stats::median_price(&[item("a", 4.0), item("b", 1.0), item("c", 3.0), item("d", 2.0)]), Some(2.5));
}

#[test]
fn median_leaves_the_input_untouched() {
    let items = vec![item("z", 9.0), item("y", 1.0), item("x", 5.0)];
    let before = items.clone();
    assert_eq!(stats::median_price(&items), Some(5.0));
    assert_eq!(items, before);
}
