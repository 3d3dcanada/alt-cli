use super::*;

fn entry(state: State, passed: &[bool], files: usize, seconds: u64) -> Entry {
    Entry {
        state,
        seconds,
        checks: passed
            .iter()
            .map(|p| Checked {
                name: "test".into(),
                passed: *p,
                ..Checked::default()
            })
            .collect(),
        turn: Turn {
            files: vec![
                crate::turns::TurnFile {
                    change: String::new(),
                    path: "a".into(),
                    added: 1,
                    removed: 0,
                    kind: "changed".into(),
                };
                files
            ],
            ..Turn::default()
        },
        ..Entry::default()
    }
}
fn record(entries: Vec<Entry>) -> Record {
    Record {
        entries,
        finished: true,
        ..Record::default()
    }
}

#[test]
fn checks_rank_before_time_and_nobody_wins_by_default() {
    let mut cheat = entry(State::Done, &[true, true], 1, 1);
    cheat.touched = vec!["tests/a.py".into()];
    let mut found = record(vec![
        entry(State::Failed("gone".into()), &[], 1, 1),
        entry(State::Done, &[], 0, 1),
        entry(State::Done, &[false, false], 1, 1),
        entry(State::Done, &[true, false], 1, 9),
        cheat,
        entry(State::Done, &[true, true], 1, 90),
    ]);
    assert_eq!(found.ranking(), [5, 4, 3, 2, 1, 0]);
    let (at, why) = found.winner().unwrap();
    assert_eq!(at, 5);
    assert!(why.starts_with("The only one to pass"), "{why}");
    // Passing what passed before is worth a warning.
    assert_eq!(found.caution(), None);
    found.before = Some(found.entries[5].checks.clone());
    assert!(found.caution().unwrap().contains("nothing broke"));
    // The rest may not win: one changed the tests, the others failed.
    found.entries.truncate(5);
    assert!(found.winner().is_none());
    assert!(found.caution().unwrap().contains("in the tests first"));
    found.entries.truncate(4);
    assert_eq!(found.caution().unwrap(), "Nobody passed every check.");
    // Nothing is said about a contest that still runs.
    found.finished = false;
    assert!(found.winner().is_none() && found.caution().is_none());
    // A check that never started is not a failure of the result.
    let mut none = record(vec![entry(State::Done, &[false], 1, 1)]);
    none.entries[0].checks[0].not_run = true;
    none.entries[0].checks[0].said = "no isolation".into();
    assert!(none.caution().unwrap().contains("could not run"));
}

#[test]
fn a_copy_that_cannot_be_deleted_does_not_stand_in_the_way() {
    let (data, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let project = work.path().canonicalize().unwrap();
    std::fs::create_dir(data.path().join("contests")).unwrap();
    let done = Record {
        id: "one".into(),
        project: project.clone(),
        ..record(vec![entry(State::Done, &[], 1, 1)])
    };
    save(data.path(), &done).unwrap();
    // Not a folder, so deleting it as one fails like another user's folder does.
    let copies = data.path().join(COPIES);
    std::fs::create_dir(&copies).unwrap();
    std::fs::write(copies.join("one"), "").unwrap();
    let closed = close(data.path(), "one").unwrap();
    assert!(closed.closed && closed.left == [copies.join("one")]);
    assert!(table(&closed).contains("could not delete"));
    assert!(current(data.path(), &project).unwrap().is_none());
    // Once it can be deleted, closing again or forgetting does it.
    std::fs::remove_file(copies.join("one")).unwrap();
    std::fs::create_dir(copies.join("one")).unwrap();
    assert!(close(data.path(), "one").unwrap().left.is_empty());
    assert!(!copies.join("one").exists());
}

#[test]
fn a_program_being_started_does_not_keep_a_contest_locked() {
    let data = tempfile::tempdir().unwrap();
    let held = hold(data.path(), "one").unwrap();
    assert!(hold(data.path(), "one").is_err());
    // What a new process has until it runs its program: the same open file.
    let child = held.0.try_clone().unwrap();
    drop(held);
    assert!(hold(data.path(), "one").is_ok());
    drop(child);
}

#[test]
fn a_contest_is_only_ever_looked_up_by_its_own_name() {
    let data = tempfile::tempdir().unwrap();
    for id in ["", "../sessions", "a/b", ".."] {
        assert!(load(data.path(), id).is_err());
        assert!(close(data.path(), id).is_err(), "{id}");
    }
    assert!(all(data.path()).is_empty());
}

#[test]
fn a_source_without_files_to_keep_is_not_called_idle_unless_it_was() {
    let mut entry = Entry {
        state: State::Done,
        ..Entry::default()
    };
    assert_eq!(entry.nothing(), "changed nothing");
    entry.turn.unrestorable.push("logo.png".into());
    assert_eq!(entry.nothing(), "nothing to keep");
    entry.turn.problem = Some("too many files".into());
    let record = Record {
        finished: true,
        entries: vec![entry],
        ..Record::default()
    };
    assert!(table(&record).contains("changes unknown"));
    assert!(record.winner().is_none());
}
