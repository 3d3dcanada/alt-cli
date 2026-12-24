//! What the final state of a database lets strangers do.
use super::{found, sql::*, words};
use crate::redteam::{
    Found,
    Severity::{self, *},
    Sure::{self, *},
};
use regex::Regex;
use std::sync::LazyLock;

fn constant(text: &str) -> Regex {
    Regex::new(text).expect("constant")
}
/// Columns nobody but the person and the shop should see.
static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:.*e_?mail(?:_address)?|(?:.*_)?phone(?:_number)?|mobile|(?:home_|shipping_|billing_|street_)?address(?:_?(?:line_?)?\d)?|street|postal_code|zip(?:_?code)?|birth_?(?:day|date)|date_of_birth|dob|ssn|social_insurance.*|passport.*|national_id|health_card.*|salary|iban|bank_.*|card_number|stripe_customer.*|password.*|(?:access_|refresh_|reset_|api_|auth_|secret_)?token|secret|api_?key|diagnosis|medical_.*|allerg.*|medications?|ip_?address|last_ip)$",
    )
});
/// Tables that hold them, whatever their columns are called.
static PRIVATE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:(?:customer_|shop_|user_)?orders?|order_items|payments?|invoices?|(?:direct_|private_|chat_|contact_)?messages?|conversations?|chats?|transactions?|customers?|patients?|clients?|leads|contacts|contact_(?:forms?|submissions|requests)|subscriptions?|bookings?|appointments?|private_\w+|medical_\w+|\w*_private|journals?|journal_\w+|diar(?:y|ies)|diary_\w+|documents?|user_files|api_keys?|\w*tokens|user_sessions|subscribers|newsletter_\w+|waitlist\w*|children|user_addresses|addresses|carts?|support_\w+|payouts?|payroll\w*|prescriptions?)$",
    )
});
/// Tables whose addresses and mail are there to be found.
static PUBLIC_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"business|compan|stores?$|shops?$|vendor|venue|location|restaurant|sponsor|setting|branch|office|dealer|event|propert|listing|provider|partner|organi[sz]ation|clinic|school|supplier|directory|contact_info|site_",
    )
});
/// A column that decides what a person may do.
static POWER: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:role|roles|user_role|app_role|access_level|permissions?|is_?(?:admin|superuser|super_admin|staff|moderator|owner)|admin|account_role)$",
    )
});
/// A column that decides what a person has paid for.
static MONEY: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:credits?(?:_\w+)?|\w+_credits|(?:\w+_)?balance|points|coins|tokens_(?:left|remaining|balance)|plan|plan_(?:id|type|name|tier|status|expires\w*)|tier|\w+_tier|subscription|subscription_(?:status|plan|tier|type|active|end\w*|expires?\w*)|is_?(?:pro|premium|paid|vip|member|subscribed|subscriber|verified|approved)|paid|has_paid|premium|premium_until|(?:message_|usage_|monthly_)?quota|usage_limit)$",
    )
});
/// Tables where such a column speaks of the person and not of a job title, a
/// chat message or a loyalty card.
static ACCOUNT_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"profile|^users?$|user_|account|member|^teams?_|staff|employee|people|person|customer|subscri|credit|wallet|balance|billing|entitle|usage|quota",
    )
});
fn power(table: &Table, column: &str) -> bool {
    POWER.is_match(column)
        && (ACCOUNT_TABLE.is_match(&table.name) || column.contains("admin"))
        && !table.columns.iter().any(|c| c == "content")
}
fn money(table: &Table, column: &str) -> bool {
    MONEY.is_match(column) && ACCOUNT_TABLE.is_match(&table.name)
}
fn price(table: &Table, column: &str) -> bool {
    PRICE.is_match(column) && ORDER_TABLE.is_match(&table.name)
}
fn power_or_paid(table: &Table, column: &str) -> bool {
    power(table, column) || money(table, column) || price(table, column)
}
/// Any column that says what a person may do or has paid.
fn weighty(table: &Table) -> bool {
    table.columns.iter().any(|c| power_or_paid(table, c))
}
static PRICE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:total|subtotal|grand_total|total_\w+|amount|amount_\w+|price|unit_price|price_\w+|discount\w*|paid|is_?paid|paid_at|payment_status|paid_amount|refund\w*)$",
    )
});
static ORDER_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"^(?:\w+_)?(?:orders?|order_items?|order_lines?|purchases?|payments?|checkouts?|entitlements?|licen[sc]es?)$",
    )
});
static ROLE_TABLE: LazyLock<Regex> = LazyLock::new(|| {
    constant(r"^(?:user_roles?|roles|admins?|admin_users|staff|user_permissions|app_admins)$")
});
/// A function that asks who is calling.
static ASKS: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?i)\bauth\s*\.\s*(?:uid|jwt|role|email)\s*\(|request\.(?:jwt|headers)|\b(?:is|has|check|require|assert|can|verify)_\w*(?:admin|role|owner|member|permission|access|user|staff|secret)\w*\s*\(|\bsession_user\b|\bcurrent_user\b|_secret\b",
    )
});

fn private_columns(table: &Table) -> Vec<&str> {
    if PUBLIC_TABLE.is_match(&table.name) {
        return vec![];
    }
    table
        .columns
        .iter()
        .filter(|c| PRIVATE.is_match(c))
        .map(|c| &**c)
        .collect()
}
fn people(who: Who) -> &'static str {
    match who {
        Who::Everyone => "Everyone",
        _ => "Every signed-in person",
    }
}
fn page_role(who: Who) -> &'static str {
    match who {
        Who::Everyone => "anon",
        _ => "authenticated",
    }
}
fn with(columns: &[&str]) -> String {
    if columns.is_empty() {
        return String::new();
    }
    format!("Columns: {}", words(columns.iter().copied(), 5))
}

/// `admins`: the page treats some people as admins, so a role means something.
pub fn judge(db: &Database, admins: bool) -> Vec<Found> {
    let mut out = Vec::new();
    let admin = admins
        || db
            .functions
            .values()
            .map(|f| &f.body)
            .chain(
                db.tables
                    .values()
                    .flat_map(|t| &t.policies)
                    .flat_map(|p| p.using.iter().chain(&p.check)),
            )
            .any(|t| t.to_lowercase().contains("admin"));
    for table in db.tables.values().filter(|t| t.schema == "public") {
        rows(db, table, admin, &mut out);
    }
    if let Some(files) = db.tables.get("storage.objects") {
        storage(db, files, &mut out);
    }
    for bucket in db.buckets.values().filter(|b| b.public) {
        static NAMES: LazyLock<Regex> = LazyLock::new(|| {
            constant(
                r"(?i)invoice|contract|document|receipt|medical|passport|licen[sc]e|\bid[_-]?(?:s|cards?)?$|kyc|private|resume|\bcvs?\b|signature|statement|verification|patient|order",
            )
        });
        if NAMES.is_match(&bucket.name) {
            out.push(found(
                "db.open-files",
                Medium,
                Look,
                format!("The file folder \"{}\" is public", bucket.name),
                &bucket.place,
                "Anyone who has or guesses a file's address can open it",
                "If these files belong to people, set public to false and give out links that run out (createSignedUrl).",
                &bucket.name,
            ));
        }
    }
    for f in db.functions.values().filter(|f| f.schema == "public") {
        function(db, f, &mut out);
    }
    static USERS: LazyLock<Regex> =
        LazyLock::new(|| constant(r"(?i)\b(?:from|join)\s+auth\s*\.\s*users\b"));
    for v in db.views.values() {
        if v.schema == "public" && !v.closed && !v.asker && USERS.is_match(&v.body) {
            out.push(found(
                "db.open-read",
                High,
                Likely,
                format!("The view \"{}\" shows the list of accounts", v.name),
                &v.place,
                "It reads auth.users and stands where the page can ask for it",
                "Drop the view, or move it out of the public schema and take the right to read it from anon and authenticated.",
                &v.name,
            ));
        }
    }
    out
}

fn rows(db: &Database, table: &Table, admin: bool, out: &mut Vec<Found>) {
    let name = &table.name;
    let columns = private_columns(table);
    let sensitive = !columns.is_empty()
        || PRIVATE_TABLE.is_match(name)
        || ROLE_TABLE.is_match(name)
        || weighty(table);
    if !table.reachable() {
        return;
    }
    if !table.rules {
        let place = table.off.as_ref().unwrap_or(&table.place);
        let mut shown = match (&table.off, table.policies.len()) {
            (Some(_), _) => "Its row rules are switched off here".to_owned(),
            (None, 0) => "No file switches its row rules on".into(),
            (None, n) => format!("It has {n} rule(s), but nothing switches them on"),
        };
        if !columns.is_empty() {
            shown = format!("{shown}. {}", with(&columns));
        }
        out.push(found(
            "db.no-rules",
            if sensitive { Critical } else { High },
            if table.off.is_some() { Seen } else { Likely },
            format!("Everyone can read and change the table \"{name}\""),
            place,
            shown,
            format!("Run: alter table {name} enable row level security; then add one policy for each thing people may do with their own rows."),
            name,
        ));
        return;
    }
    let closes = table.policies.iter().any(|p| p.limits);

    // Rules that let everybody in.
    let mut open_verbs: Vec<(&str, Who, &Policy)> = Vec::new();
    for (verb, word) in [
        (Verb::Update, "change"),
        (Verb::Delete, "delete"),
        (Verb::Insert, "add"),
    ] {
        let widest = table
            .policies
            .iter()
            .map(|p| (p.open(verb), p))
            .filter(|(who, _)| *who > Who::Some)
            .max_by_key(|(who, _)| *who);
        let Some((who, policy)) = widest else {
            continue;
        };
        if let Columns::Only(some) = table.may(page_role(who), verb)
            && some.is_empty()
        {
            continue;
        }
        // Adding rows is what a contact form does. It matters when a row can be
        // put down in somebody else's name, or says who has paid.
        static LOG: LazyLock<Regex> = LazyLock::new(|| {
            constant(r"log|event|analytic|view|visit|click|track|metric|feedback|rating|vote")
        });
        if verb == Verb::Insert
            && !ROLE_TABLE.is_match(name)
            && (table.people.is_empty() || LOG.is_match(name))
        {
            continue;
        }
        open_verbs.push((word, who, policy));
    }
    let mut told = false;
    if let Some(who) = open_verbs.iter().map(|(_, who, _)| *who).max() {
        let policy = open_verbs
            .iter()
            .find(|(_, w, _)| *w == who)
            .map(|(_, _, p)| *p)
            .expect("the widest is one of them");
        let does: Vec<_> = open_verbs
            .iter()
            .filter(|(_, w, _)| *w == who)
            .map(|(v, _, _)| *v)
            .collect();
        let only_adds = does == ["add"];
        let doing = words(does.iter().copied().filter(|v| *v != "add"), 3);
        let also = if does.contains(&"add") {
            " and add new ones"
        } else {
            ""
        };
        let severity = match (who, sensitive) {
            _ if only_adds => {
                if weighty(table) || ROLE_TABLE.is_match(name) {
                    High
                } else {
                    Medium
                }
            }
            (Who::Everyone, true) => Critical,
            (Who::Everyone, false) | (_, true) => High,
            _ => Medium,
        };
        let mut shown = format!(
            "The rule \"{}\" has no condition that limits it",
            policy.name
        );
        if policy.name.to_lowercase().contains("service")
            || policy.name.to_lowercase().contains("admin")
        {
            shown.push_str(", and its name is only a name: it counts for whoever asks");
        }
        told = policy.open(Verb::Select) == who;
        out.push(found(
            "db.open-write",
            severity,
            if closes || only_adds && !weighty(table) { Look } else { Seen },
            if only_adds {
                format!("{} can add rows to \"{name}\" in anyone's name", people(who))
            } else {
                format!("{} can {doing} every row of \"{name}\"{also}", people(who))
            },
            &policy.place,
            shown,
            "Tie the rule to the owner of the row, such as using (auth.uid() = user_id). The server's own key passes every rule and needs none.",
            name,
        ));
    }
    let widest = table
        .policies
        .iter()
        .map(|p| (p.open(Verb::Select), p))
        .filter(|(who, _)| *who > Who::Some)
        .max_by_key(|(who, _)| *who);
    if let Some((who, policy)) = widest.filter(|_| !told) {
        let visible: Vec<&str> = columns
            .iter()
            .copied()
            .filter(|c| table.may(page_role(who), Verb::Select).has(c))
            .collect();
        let by_name = PRIVATE_TABLE.is_match(name)
            && *table.may(page_role(who), Verb::Select) == Columns::All;
        if !visible.is_empty() || by_name {
            let sure = match (visible.is_empty(), closes) {
                (false, false) => Seen,
                _ => Look,
            };
            out.push(found(
                "db.open-read",
                match (who, visible.is_empty()) {
                    (Who::Everyone, false) => High,
                    _ => Medium,
                },
                sure,
                format!("{} can read every row of \"{name}\"", people(who)),
                &policy.place,
                match visible.is_empty() {
                    true => format!("The rule \"{}\" has no condition that limits it", policy.name),
                    false => with(&visible),
                },
                "Let people read their own rows only, using (auth.uid() = user_id). If some columns are meant for everyone, give those out through a view.",
                name,
            ));
        }
    }

    // Who a person is, taken from something the page may write.
    static HEADER: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r"(?is)request\.headers.{0,60}?->>?\s*'[^']*(?:user|admin|role|tenant|org|account|e-?mail|customer)[^']*'|request\.header\.[\w-]*(?:user|admin|role|tenant|org|account|email|customer)",
        )
    });
    static METADATA: LazyLock<Regex> = LazyLock::new(|| constant(r"(?i)(?:raw_)?user_meta_?data"));
    static SETTING: LazyLock<Regex> = LazyLock::new(|| {
        constant(r"(?i)current_setting\(\s*'((?:app|my|custom|session|rls)\.[\w.]+)'")
    });
    for policy in table
        .policies
        .iter()
        .filter(|p| p.role().is_some() && !p.limits)
    {
        let mut text = [&policy.using, &policy.check]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        for f in called(db, &text) {
            text.push(' ');
            text.push_str(&f.body);
        }
        let (title, shown, fix) = if METADATA.is_match(&text) {
            (
                format!("A rule of \"{name}\" believes what people write about themselves"),
                format!("The rule \"{}\" reads user_metadata", policy.name),
                "Every signed-in person can change their own user_metadata. Keep roles in a table only the server writes, or in app_metadata.",
            )
        } else if HEADER.is_match(&text) {
            (
                format!("A rule of \"{name}\" believes a user name the browser sends"),
                format!(
                    "The rule \"{}\" reads it from a request header",
                    policy.name
                ),
                "Anyone can send any header. Use auth.uid(), which the server has checked.",
            )
        } else if let Some(c) = SETTING.captures(&text)
            && let Some(f) = db.functions.values().find(|f| {
                f.schema == "public"
                    && !f.closed
                    && !f.args.is_empty()
                    && f.body.contains("set_config")
                    && f.body.contains(&c[1])
                    && !ASKS.is_match(&f.body)
            })
        {
            (
                format!("A rule of \"{name}\" believes a user id the browser may set"),
                format!(
                    "It reads {}, and anyone may call {}() to set it",
                    &c[1], f.name
                ),
                "Use auth.uid(), which the server has checked, in place of a setting.",
            )
        } else {
            continue;
        };
        out.push(found(
            "db.browser-id",
            if sensitive { Critical } else { High },
            Likely,
            title,
            &policy.place,
            shown,
            fix,
            name,
        ));
        break;
    }

    own_rows(db, table, admin, out);
    membership(db, table, out);
}

/// The functions a condition calls, and those they call.
fn called<'a>(db: &'a Database, text: &str) -> Vec<&'a Function> {
    static CALL: LazyLock<Regex> = LazyLock::new(|| constant(r"\b(?:[\w]+\.)?([A-Za-z_]\w*)\s*\("));
    let find = |text: &str| -> Vec<&'a Function> {
        CALL.captures_iter(text)
            .filter_map(|c| {
                let name = c[1].to_lowercase();
                db.functions
                    .values()
                    .find(|f| f.name.to_lowercase() == name)
            })
            .collect()
    };
    let mut all = find(text);
    let deeper: Vec<_> = all.iter().flat_map(|f| find(&f.body)).collect();
    all.extend(deeper);
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all.dedup_by(|a, b| std::ptr::eq(*a, *b));
    all
}
fn mentions(text: &str, name: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| w == name)
}
/// Something besides the rule keeps this column as it is.
fn kept(db: &Database, table: &Table, column: &str, verb: Verb) -> bool {
    !table.may("authenticated", verb).has(column)
        || table.guards.iter().any(|(guard, on)| {
            *on == verb
                && db
                    .functions
                    .values()
                    .filter(|f| f.name.eq_ignore_ascii_case(guard))
                    .any(|f| mentions(&f.body, column))
        })
        || table.policies.iter().any(|p| {
            let text = p.check.as_deref().unwrap_or_default();
            (p.limits || p.verbs.contains(&verb)) && mentions(text, column)
        })
}

/// A person who may change his own row may change every column of it.
fn own_rows(db: &Database, table: &Table, admin: bool, out: &mut Vec<Found>) {
    let name = &table.name;
    // A person adds a role for himself.
    if ROLE_TABLE.is_match(name) {
        if let Some(policy) = table
            .policies
            .iter()
            .find(|p| p.own(Verb::Insert).is_some() || p.own(Verb::Update).is_some())
            && !table.guards.iter().any(|(_, v)| *v == Verb::Insert)
        {
            out.push(found(
                "db.self-admin",
                Critical,
                Seen,
                format!("People can give themselves a role in \"{name}\""),
                &policy.place,
                format!("The rule \"{}\" only asks that the row is their own", policy.name),
                "Take this rule away. Only the server, or somebody who is an admin already, should add or change roles.",
                name,
            ));
        }
        return;
    }
    let made_by_server = db.functions.values().any(|f| {
        f.returns.contains("trigger") && mentions(&f.body, name) && {
            let lower = f.body.to_lowercase();
            lower.contains("insert into")
        }
    });
    let choice = [Verb::Update, Verb::Insert].into_iter().find_map(|verb| {
        if verb == Verb::Insert && made_by_server {
            return None;
        }
        let policy = table.policies.iter().find(|p| p.own(verb).is_some())?;
        let free = |says: fn(&Table, &str) -> bool| -> Vec<&str> {
            table
                .columns
                .iter()
                .filter(|c| says(table, c) && !kept(db, table, c, verb))
                .map(|c| &**c)
                .collect()
        };
        let (power, money, price) = (free(power), free(money), free(price));
        (!power.is_empty() || !money.is_empty() || !price.is_empty())
            .then_some((verb, policy, power, money, price))
    });
    let Some((verb, policy, power, money, price)) = choice else {
        return;
    };
    let fix = |columns: &[&str]| {
        let others: Vec<_> = table
            .columns
            .iter()
            .filter(|c| {
                !power_or_paid(table, c)
                    && !table.people.contains(c)
                    && !matches!(&***c, "id" | "created_at" | "updated_at")
            })
            .map(|c| &**c)
            .take(3)
            .collect();
        format!(
            "A row rule cannot protect one column. Take the right to change the row away and give back only what people may edit: revoke update on {name} from anon, authenticated; grant update ({}) on {name} to authenticated. Change {} on the server.",
            if others.is_empty() {
                "their columns".to_owned()
            } else {
                others.join(", ")
            },
            words(columns.iter().copied(), 3),
        )
    };
    let how = match verb {
        Verb::Insert => "When the row is first made, the page chooses these columns",
        _ => "The row is theirs to change, and nothing keeps these columns apart",
    };
    if !power.is_empty() {
        let named_admin = admin || power.iter().any(|c| c.contains("admin"));
        out.push(found(
            "db.self-admin",
            if named_admin { Critical } else { High },
            if !named_admin { Look } else { Likely },
            format!("People can make themselves an admin in \"{name}\""),
            &policy.place,
            format!("{how}: {}", words(power.iter().copied(), 5)),
            fix(&power),
            name,
        ));
    }
    let paid: Vec<&str> = money.iter().chain(&price).copied().collect();
    if !paid.is_empty() {
        out.push(found(
            "db.self-paid",
            High,
            if verb == Verb::Insert
                || (price.is_empty() && paid.iter().all(|c| *c == "plan" || *c == "tier"))
            {
                Look
            } else {
                Likely
            },
            if price.is_empty() {
                format!("People can give themselves paid features in \"{name}\"")
            } else {
                format!("Customers can change the price or the paid mark of their own \"{name}\"")
            },
            &policy.place,
            format!("{how}: {}", words(paid.iter().copied(), 5)),
            fix(&paid),
            name,
        ));
    }
}

/// Being a member opens other tables, and people may add themselves.
fn membership(db: &Database, table: &Table, out: &mut Vec<Found>) {
    if table.guards.iter().any(|(_, v)| *v == Verb::Insert) {
        return;
    }
    static LINK: LazyLock<Regex> = LazyLock::new(|| constant(r"_id(?:_?\d+)?$"));
    for policy in &table.policies {
        let Some(own) = policy.own(Verb::Insert) else {
            continue;
        };
        for link in table
            .columns
            .iter()
            .filter(|c| **c != own && (LINK.is_match(c) || table.people.contains(c)))
        {
            let uses = |text: &str| mentions(text, &table.name) && mentions(text, link);
            let opened = db.tables.values().find(|other| {
                (other.name != table.name || other.schema != table.schema)
                    && other.policies.iter().any(|p| {
                        let text = [&p.using, &p.check]
                            .into_iter()
                            .flatten()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ");
                        uses(&text) || called(db, &text).iter().any(|f| uses(&f.body))
                    })
            });
            if let Some(other) = opened {
                out.push(found(
                    "db.self-invited",
                    High,
                    Likely,
                    format!("People can add themselves to \"{}\" without being asked in", table.name),
                    &policy.place,
                    format!(
                        "The rule \"{}\" checks {own} and not {link}, and \"{}\" is opened by it",
                        policy.name, other.name
                    ),
                    "Let the owner of the other side add people, or let the server do it after an invitation was accepted.",
                    &table.name,
                ));
                return;
            }
        }
    }
}

fn storage(db: &Database, files: &Table, out: &mut Vec<Found>) {
    static BUCKET: LazyLock<Regex> = LazyLock::new(|| constant(r"(?i)bucket_id\s*=\s*'([^']+)'"));
    for policy in &files.policies {
        let bucket = policy
            .using
            .as_deref()
            .or(policy.check.as_deref())
            .and_then(|t| BUCKET.captures(t))
            .map(|c| c[1].to_owned())
            .unwrap_or_default();
        let who = policy.open(Verb::Update).max(policy.open(Verb::Delete));
        if who > Who::Some {
            out.push(found(
                "db.open-files",
                High,
                Likely,
                format!("{} can replace or delete everyone's files", people(who)),
                &policy.place,
                format!(
                    "The rule \"{}\" names the folder and not the owner",
                    policy.name
                ),
                "Also ask for the owner, such as (storage.foldername(name))[1] = auth.uid()::text.",
                &format!("{bucket} write"),
            ));
            continue;
        }
        // A folder that is not public, and a rule that lets everyone read it.
        let who = policy.open(Verb::Select);
        if who > Who::Some && db.buckets.get(&bucket).is_some_and(|b| !b.public) {
            out.push(found(
                "db.open-files",
                Medium,
                Look,
                format!("{} can open every file in \"{bucket}\"", people(who)),
                &policy.place,
                format!(
                    "The rule \"{}\" names the folder and not the owner",
                    policy.name
                ),
                "Also ask for the owner, such as (storage.foldername(name))[1] = auth.uid()::text.",
                &format!("{bucket} read"),
            ));
        }
    }
}

fn function(db: &Database, f: &Function, out: &mut Vec<Found>) {
    static WRITES: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r#"(?i)\b(insert\s+into|update|delete\s+from)\s+(?:only\s+)?(?:"?\w+"?\s*\.\s*)?"?(\w+)"?"#,
        )
    });
    let trigger = f.returns.contains("trigger");
    // A role taken from what somebody typed at sign-up.
    static CLAIMED: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r"(?is)raw_user_meta_data\s*->>?\s*'(role|roles|is_?admin|user_role|admin|plan|tier|credits|permissions?)'",
        )
    });
    if trigger && let Some(c) = CLAIMED.captures(&f.body) {
        let lower = f.body.to_lowercase();
        // A list of the roles people may choose from.
        let listed =
            lower.contains(" in (") || lower.contains("= any") || lower.contains("not in(");
        if !listed
            || lower.contains("'admin'")
                && !lower.contains("<> 'admin'")
                && !lower.contains("!= 'admin'")
        {
            out.push(found(
                "db.self-admin",
                Critical,
                Likely,
                "A new account chooses its own role".into(),
                &f.place,
                format!(
                    "{}() copies \"{}\" from what was sent at sign-up",
                    f.name, &c[1]
                ),
                "Write a fixed role for new accounts. Whoever signs up can send any value here.",
                &f.name,
            ));
        }
        return;
    }
    if trigger || !f.definer || f.closed || f.args.is_empty() || ASKS.is_match(&f.body) {
        return;
    }
    let yes_or_no = matches!(&*f.returns, "boolean" | "bool");
    let person = f.args.iter().any(|(n, t)| {
        (t.contains("uuid") || t.contains("text"))
            && (n.contains("user")
                || n.contains("owner")
                || n.contains("customer")
                || n.contains("profile"))
    });
    let mut worst: Option<(Severity, Sure, String)> = None;
    for c in WRITES.captures_iter(&f.body) {
        let (verb, name) = (c[1].to_lowercase(), c[2].to_lowercase());
        let Some(table) = db.tables.get(&format!("public.{name}")) else {
            continue;
        };
        // Counting a view up by one is what such functions are for.
        static COUNTS: LazyLock<Regex> = LazyLock::new(|| {
            constant(
                r"(?is)\bset\s+(\w+)\s*=\s*(?:coalesce\(\s*)?(?:\w+\.)?(\w+)(?:\s*,\s*0\s*\))?\s*\+\s*1\b",
            )
        });
        let power = ROLE_TABLE.is_match(&name)
            || table
                .columns
                .iter()
                .any(|c| power_or_paid(table, c) && mentions(&f.body, c));
        if !power
            && COUNTS
                .captures(&f.body)
                .is_some_and(|c| c[1].eq_ignore_ascii_case(&c[2]))
        {
            continue;
        }
        let private = !private_columns(table).is_empty() || PRIVATE_TABLE.is_match(&name);
        let now = if power {
            (Critical, Likely, name)
        } else if verb.starts_with("insert") {
            continue;
        } else if private || person && !table.people.is_empty() {
            (High, Likely, name)
        } else {
            continue;
        };
        if worst.as_ref().is_none_or(|w| w.0 < now.0) {
            worst = Some(now);
        }
    }
    if let Some((severity, sure, table)) = worst {
        out.push(found(
            "db.open-function",
            severity,
            sure,
            format!("Everyone can call {}() and change \"{table}\"", f.name),
            &f.place,
            "It runs past every row rule and never asks who is calling",
            format!("Ask inside the function: if auth.uid() is null or auth.uid() is not the person it is about, raise an exception. If only the server needs it: revoke execute on function {} from public, anon, authenticated.", f.name),
            &f.name,
        ));
        return;
    }
    static USERS: LazyLock<Regex> =
        LazyLock::new(|| constant(r"(?i)\b(?:from|join)\s+auth\s*\.\s*users\b"));
    let gives = !yes_or_no
        && !f.returns.is_empty()
        && !matches!(&*f.returns, "void" | "uuid" | "integer" | "bigint" | "int");
    if gives && USERS.is_match(&f.body) {
        out.push(found(
            "db.open-function",
            High,
            Likely,
            format!("Everyone can ask {}() about accounts", f.name),
            &f.place,
            "It reads auth.users past every row rule and never asks who is calling",
            format!("Ask inside the function who is calling, or: revoke execute on function {} from public, anon, authenticated.", f.name),
            &f.name,
        ));
    }
}
