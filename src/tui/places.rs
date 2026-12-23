//! Where everything is. Five places hold every page, so the first choice is
//! always one of five; a place opens on its first page and shows the others.
use super::{app::App, relay::State};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Chat,
    Sessions,
    Task,
    Files,
    Jobs,
    Context,
    Automations,
    Contest,
    Relay,
    Council,
    Schedules,
    RedTeam,
    Connections,
    Models,
    Settings,
    Help,
}

pub struct Place {
    pub name: &'static str,
    pub pages: &'static [Page],
}
pub const PLACES: [Place; 5] = [
    Place {
        name: "Home",
        pages: &[Page::Home],
    },
    Place {
        name: "Chat",
        pages: &[
            Page::Chat,
            Page::Sessions,
            Page::Task,
            Page::Files,
            Page::Jobs,
            Page::Context,
        ],
    },
    Place {
        name: "Automations",
        pages: &[
            Page::Automations,
            Page::Contest,
            Page::Relay,
            Page::Council,
            Page::Schedules,
            Page::RedTeam,
        ],
    },
    Place {
        name: "Sources",
        pages: &[Page::Connections, Page::Models],
    },
    Place {
        name: "Settings",
        pages: &[Page::Settings, Page::Help],
    },
];

impl Page {
    pub const ALL: [Self; 17] = [
        Self::Home,
        Self::Chat,
        Self::Sessions,
        Self::Task,
        Self::Files,
        Self::Jobs,
        Self::Context,
        Self::Automations,
        Self::Contest,
        Self::Relay,
        Self::Council,
        Self::Schedules,
        Self::RedTeam,
        Self::Connections,
        Self::Models,
        Self::Settings,
        Self::Help,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Chat => "Chat",
            Self::Models => "Models",
            Self::Connections => "Sources",
            Self::Sessions => "Conversations",
            Self::Settings => "Settings",
            Self::Help => "Help",
            Self::Task => "Task progress",
            Self::Files => "Project files",
            Self::Jobs => "Terminal jobs",
            Self::Context => "Memory",
            Self::Automations => "Automations",
            Self::Council => "Council",
            Self::Contest => "Contest",
            Self::Relay => "Relay",
            Self::Schedules => "Schedules",
            Self::RedTeam => "Red team",
        }
    }
    /// For a row of tabs in a narrow terminal.
    pub fn short(self) -> &'static str {
        match self {
            Self::Automations | Self::Connections => "Overview",
            Self::Sessions => "Saved",
            Self::Task => "Task",
            Self::Files => "Files",
            Self::Jobs => "Jobs",
            _ => self.name(),
        }
    }
    pub fn place(self) -> &'static Place {
        PLACES
            .iter()
            .find(|p| p.pages.contains(&self))
            .unwrap_or(&PLACES[0])
    }
    /// A place opens on this page.
    pub fn first(self) -> bool {
        self.place().pages[0] == self
    }
    /// The next or previous page of the same place, around the end.
    pub fn beside(self, next: bool) -> Self {
        let pages = self.place().pages;
        let at = pages.iter().position(|p| *p == self).unwrap_or(0);
        pages[(at + if next { 1 } else { pages.len() - 1 }) % pages.len()]
    }
    /// The digit that opens it together with Alt.
    pub fn digit(self) -> Option<char> {
        Some(match self {
            Self::Home => '1',
            Self::Chat => '2',
            Self::Automations => '3',
            Self::Connections => '4',
            Self::Settings => '5',
            Self::Sessions => '6',
            Self::Help => '7',
            Self::Task => '8',
            Self::Files => '9',
            Self::Jobs => '0',
            _ => return None,
        })
    }
    pub fn at_digit(digit: char) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.digit() == Some(digit))
    }
    /// The page with the place it is in: "Chat › Project files".
    pub fn path(self) -> String {
        if self.first() {
            self.name().into()
        } else {
            format!("{} › {}", self.place().name, self.name())
        }
    }
}

/// What the side list shows: every place, and the pages of the open one.
pub fn rows(open: Page) -> Vec<Page> {
    PLACES
        .iter()
        .flat_map(|place| {
            let shown = if place.pages.contains(&open) {
                place.pages
            } else {
                &place.pages[..1]
            };
            shown.iter().copied()
        })
        .collect()
}

/// The Automations page: name, words, where it leads.
pub const WAYS: [(Page, &str); 5] = [
    (
        Page::Contest,
        "The same job for several sources, each in its own copy. Checks decide.",
    ),
    (
        Page::Relay,
        "One source plans, one builds, one reviews. You see every step.",
    ),
    (
        Page::Council,
        "One question, several answers side by side. Nobody changes anything.",
    ),
    (
        Page::Schedules,
        "Work that starts by itself: every morning, every night, once a week.",
    ),
    (
        Page::RedTeam,
        "Look for security mistakes in your project or your running app.",
    ),
];

impl App {
    /// Keys while the list of places has the focus.
    pub(super) fn nav_key(&mut self, key: KeyEvent) -> Result<()> {
        let rows = rows(self.page);
        let count = rows.len();
        let at = self.nav_index.min(count - 1);
        match key.code {
            KeyCode::Down => self.nav_index = (at + 1) % count,
            KeyCode::Up => self.nav_index = (at + count - 1) % count,
            KeyCode::Enter | KeyCode::Right => self.set_page(rows[at]),
            KeyCode::Esc => self.nav_focus = false,
            _ => {}
        }
        Ok(())
    }
    pub(super) fn automations_key(&mut self, key: KeyEvent) {
        let count = WAYS.len();
        match key.code {
            KeyCode::Down | KeyCode::Right => self.way = (self.way + 1) % count,
            KeyCode::Up | KeyCode::Left => self.way = (self.way + count - 1) % count,
            KeyCode::Enter => self.set_page(WAYS[self.way.min(count - 1)].0),
            _ => {}
        }
    }
    /// Something to say about a page before it is opened, and whether it is news.
    pub(super) fn page_note(&self, page: Page) -> Option<(String, bool)> {
        match page {
            Page::Relay => {
                let run = self.relay.run.as_ref()?;
                let step = run.kind.steps()[run.at];
                Some(match &run.state {
                    State::Finished => ("finished".into(), false),
                    State::Paused(_) => (format!("paused at {step}"), true),
                    _ => (format!("{step} with {}", run.who()), true),
                })
            }
            Page::Contest => {
                let asks = !self.contest.asks.is_empty();
                let record = self.contest.shown().filter(|r| !r.closed)?;
                let done = record.entries.iter().filter(|e| e.state.over()).count();
                Some(match &record.kept {
                    _ if asks => ("asks you something".into(), true),
                    _ if record.running() => {
                        (format!("{done} of {} done", record.entries.len()), true)
                    }
                    Some(k) if !k.undone => ("result kept".into(), false),
                    _ => ("choose a result".into(), true),
                })
            }
            Page::Council if self.council.running() => Some(("answering".into(), true)),
            Page::Council => {
                let count = self.council.members.len();
                (count > 0).then(|| (format!("{count} answers to read"), false))
            }
            Page::Schedules => match (self.schedules_unread(), self.schedules.all.len()) {
                (0, 0) => None,
                (0, all) => {
                    let on = self.schedules.all.iter().filter(|s| s.enabled).count();
                    Some((format!("{on} of {all} on"), false))
                }
                (new, _) => Some((format!("{new} new"), true)),
            },
            Page::RedTeam => {
                let known = !self.redteam.project_differs(&self.preferences.project);
                let count = self.redteam_shelf(0).len();
                (known && count > 0).then(|| (format!("{count} to deal with"), false))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_reaches_a_page_through_its_place() {
        let data = tempfile::tempdir().unwrap();
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        let press = |app: &mut App, code| app.key(KeyEvent::from(code)).unwrap();
        // Home, Chat, Automations; opening it shows its pages below it.
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.page, Page::Automations);
        // Its own list works as well.
        for (i, way) in WAYS.iter().enumerate() {
            app.set_page(Page::Automations);
            app.way = i;
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.page, way.0);
        }
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.page, Page::Connections);
        let beside = KeyEvent::new(KeyCode::Right, crossterm::event::KeyModifiers::ALT);
        app.key(beside).unwrap();
        assert_eq!(app.page, Page::Models);
    }

    #[test]
    fn every_page_is_in_exactly_one_place_and_has_its_own_digit() {
        for page in Page::ALL {
            let homes = PLACES.iter().filter(|p| p.pages.contains(&page)).count();
            assert_eq!(homes, 1, "{page:?}");
            assert!(rows(page).contains(&page), "{page:?}");
            if let Some(digit) = page.digit() {
                assert_eq!(Page::at_digit(digit), Some(page));
            }
            // It has to fit the header next to the state.
            assert!(page.path().chars().count() <= 26, "{}", page.path());
        }
        let digits: Vec<_> = PLACES.iter().filter_map(|p| p.pages[0].digit()).collect();
        assert_eq!(digits, ['1', '2', '3', '4', '5']);
        assert!(('0'..='9').all(|d| Page::at_digit(d).is_some()));
        // The overview leaves none of its place's pages out.
        let ways: Vec<_> = WAYS.iter().map(|w| w.0).collect();
        assert_eq!(ways, Page::Automations.place().pages[1..]);
        assert_eq!(rows(Page::Home).len(), 5);
        assert_eq!(Page::Connections.beside(true), Page::Models);
        assert_eq!(Page::Chat.beside(false), Page::Context);
        assert_eq!(Page::Home.beside(true), Page::Home);
        assert_eq!(Page::Files.path(), "Chat › Project files");
    }
}
