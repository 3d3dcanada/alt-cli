# 0.9 small-project acceptance (order P07)

Three small projects run once each with the best hosted and the best local model from the
0.9 matrix, through `alt run --access guided --allow-tools` at 16K context. Independent
checks run outside Alt after the run; the model never sees them. Prompts: `prompts.json`.

| Project | Start | Independent check |
| --- | --- | --- |
| `todo-cli` | empty folder | `python3 -I todo_check.py <project>`: 8 assertions through subprocess |
| `rust-crate` | copy of `rust-seed/` (one failing test, one function described only by a doc comment) | copy `rust_hidden.rs` to `<project>/tests/hidden.rs`, then `cargo test` |
| `unit-converter` | empty folder | `node converter_check.js <project>`: 6 conversions, `convert.js` loaded by `index.html`, no external URL |

Each check was validated before any model run: it fails on the seed or an empty folder and
passes on a reference solution.

Pass bar, fixed before the runs: hosted model 3 of 3 projects; local 9B on the reference
GTX 1070 2 of 3; one TUI walk of `todo-cli` on the hosted model with no dead end. One attempt
per project, plus one retry only after a recorded provider fault; 15 minutes per project;
no manual intervention in a passing run.
