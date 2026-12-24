//! Settings shared by two windows, and keys pasted into the wrong field.
use alt_cli::config::{Config, Preferences, Profile, Provider};

fn profile(model: &str) -> Profile {
    Profile {
        provider: Provider::Openai,
        endpoint: "http://127.0.0.1:9/v1".into(),
        model: model.into(),
        context_tokens: 8192,
        max_turns: 4,
        uncensored: false,
        api_key_env: None,
        local_model: None,
        inference: None,
        agent_options: Default::default(),
        runtime_key: None,
    }
}

#[test]
fn a_window_saves_its_own_changes_and_keeps_the_other_windows() {
    let root = tempfile::tempdir().unwrap();
    let mut first = Config::default();
    first.upsert("one".into(), profile("a")).unwrap();
    first.upsert("two".into(), profile("b")).unwrap();
    first.save(root.path()).unwrap();

    // Both windows are open now.
    let mut left = Config::read(root.path()).unwrap();
    let mut right = Config::read(root.path()).unwrap();
    left.upsert("three".into(), profile("c")).unwrap();
    left.save(root.path()).unwrap();
    right.profiles.get_mut("two").unwrap().model = "changed".into();
    right.profiles.remove("one");
    right.default_profile = "two".into();
    right.save(root.path()).unwrap();

    let now = Config::read(root.path()).unwrap();
    assert_eq!(
        now.profiles.keys().collect::<Vec<_>>(),
        ["three", "two"],
        "the other window's connection was lost or a removed one came back"
    );
    assert_eq!(now.profiles["two"].model, "changed");
    assert_eq!(now.default_profile, "two");

    // The left window still has "one" and saves something unrelated: "one" stays gone.
    left.profiles.get_mut("three").unwrap().max_turns = 9;
    left.default_profile = "three".into();
    left.save(root.path()).unwrap();
    let now = Config::read(root.path()).unwrap();
    assert!(!now.profiles.contains_key("one"));
    assert_eq!(now.profiles["two"].model, "changed");
    assert_eq!(now.profiles["three"].max_turns, 9);
}

#[test]
fn an_old_window_never_brings_back_full_access() {
    use alt_cli::project::Policy;
    let root = tempfile::tempdir().unwrap();
    let start = Preferences {
        access_policy: Policy::Trusted,
        ..Preferences::default()
    };
    start.save(root.path()).unwrap();
    let mut old = Preferences::load(root.path()).unwrap();
    let mut new = Preferences::load(root.path()).unwrap();
    new.access_policy = Policy::ReviewOnly;
    new.save(root.path()).unwrap();
    old.mouse = !old.mouse;
    old.save(root.path()).unwrap();
    let now = Preferences::load(root.path()).unwrap();
    assert_eq!(now.access_policy, Policy::ReviewOnly);
    assert_eq!(now.mouse, old.mouse);
}

#[test]
fn a_pasted_key_is_refused_without_being_repeated_and_leaves_the_file() {
    let root = tempfile::tempdir().unwrap();
    // Assembled here so that no scanner takes the fixture for a real key.
    let pasted = format!("sk-{}", "fixture0".repeat(5));
    let bare = "aB3".repeat(12);
    for wrong in [&pasted, &bare] {
        let mut bad = profile("a");
        bad.api_key_env = Some(wrong.clone());
        let error = Config::default().upsert("one".into(), bad).unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.contains("name of one") && !text.contains(wrong.as_str()),
            "{text}"
        );
    }
    for right in ["OPENAI_API_KEY", "my_company_team_openai_api_key"] {
        let mut good = profile("a");
        good.api_key_env = Some(right.into());
        Config::default().upsert("one".into(), good).unwrap();
    }
    // A file that already holds one still opens, and the next save removes it.
    let mut config = Config::default();
    config.upsert("one".into(), profile("a")).unwrap();
    config.save(root.path()).unwrap();
    let file = root.path().join("config.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut table: toml::Table = toml::from_str(&text).unwrap();
    table["profiles"]["one"]
        .as_table_mut()
        .unwrap()
        .insert("api_key_env".into(), pasted.clone().into());
    std::fs::write(&file, toml::to_string(&table).unwrap()).unwrap();
    let config = Config::read(root.path()).unwrap();
    assert_eq!(config.profiles["one"].api_key_env, None);
    config.save(root.path()).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains(&pasted));
}
