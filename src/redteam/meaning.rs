//! Why each kind of finding matters, and how sure a check of that kind is.
//! In one place, so every report says it the same way.
use super::Sure;

/// How sure the simple checks are, by what they look at.
pub fn sure(check: &str) -> Sure {
    match check {
        "secret.assigned" => Sure::Likely,
        "code.tls-off" | "code.debug-on" | "code.jwt-none" => Sure::Seen,
        "ai.orders" | "app.open-ai" => Sure::Look,
        "app.open-admin" => Sure::Likely,
        _ => match check.split('.').next().unwrap_or_default() {
            "secret" | "file" | "auto" | "container" | "web" | "ai" | "app" => Sure::Seen,
            // A pattern in one line of code. What reaches that line is not known.
            "code" => Sure::Look,
            _ => Sure::Likely,
        },
    }
}

/// What can happen when it stays as it is.
pub fn why(check: &str) -> &'static str {
    const KEY: &str = "Whoever has the key works in your name: it can cost money, open your data or change it. Programs search public pages and projects for keys all day.";
    const LIBRARY: &str = "Known holes in libraries come with a description of how to use them. Programs try them on every address they find.";
    match check {
        // Keys and private files
        "secret.supabase-service" => {
            "This key passes every row rule. Whoever has it can read, change and delete everything in the database."
        }
        "page.secret-setting" => KEY,
        "secret.history" => {
            "Old versions stay in every copy of the project. Deleting the line does not take the key back."
        }
        "file.private" => "Everyone who gets a copy of the project gets this file too.",
        "file.source-map" => {
            "It gives every visitor your code as you wrote it, comments and all. That makes every other hole easier to find."
        }
        // The database
        "db.no-rules" | "db.open-write" | "firebase.open-write" => {
            "The key in the page is public, so anyone can send this request without your page. One visitor could read, change or wipe the data of everybody."
        }
        "db.open-read" | "firebase.open-read" | "app.open-data" | "app.open-table" => {
            "Anyone can copy the whole list, with every person in it. In many places you must then tell those people."
        }
        "db.open-files" => "Files of one customer can be opened, replaced or deleted by another.",
        "db.browser-id" | "firebase.browser-id" => {
            "People can say they are somebody else, and the database believes them."
        }
        "db.self-admin" | "firebase.self-admin" | "data.self-admin" | "page.sets-role" => {
            "One request makes an ordinary account an admin, with everything an admin can see and do."
        }
        "db.self-paid" | "page.sets-paid" | "pay.browser-paid" => {
            "People can take what you sell without paying, and your books no longer say what happened."
        }
        "db.self-invited" => {
            "Being a member opens other people's data. People who add themselves see all of it."
        }
        "db.open-function" | "function.open" => {
            "Its address is public. Anyone can start it as often as they like, with your rights and not their own."
        }
        // The server
        "ai.open-endpoint" | "ai.no-limit" => {
            "Every answer costs you money. A small program can ask thousands of times in a night, and the bill is yours."
        }
        "ai.browser-picks" => {
            "Strangers can use your account as their own AI, with the most expensive model and any question they like."
        }
        "mail.open-relay" => {
            "Strangers can send fraud in your name, and mail companies then stop taking your real mail."
        }
        "data.no-owner" => {
            "Changing a number in the address is enough to see or change what belongs to someone else. It is the most common hole in web apps."
        }
        "data.any-field" => {
            "People can add fields you did not think of, such as a role or a paid mark, and they are saved."
        }
        "admin.open-route" | "admin.page-only" | "app.open-admin" => {
            "What only you should do, anyone who knows the address can do. Hiding the button in the page stops nobody."
        }
        "pay.browser-price" | "page.sets-price" => {
            "Customers can change the price in their browser and pay one cent."
        }
        "pay.unsigned-webhook" => {
            "Anyone can send the message \"this order is paid\" and get the goods without paying."
        }
        "page.keeps-role" => {
            "Visitors can change what their own browser keeps. If the server asks nothing more, that makes them an admin."
        }
        "page.password" => "Every visitor downloads the page's code, and the password is in it.",
        // The running app
        "app.open-ai" => "An AI that answers strangers costs you money for each of them.",
        "app.by-number" => {
            "Whoever counts up the number in the address can collect the records of all your customers."
        }
        "web.exposed-file" => {
            "Files that were never meant to be public can hold keys, passwords or your whole code."
        }
        "web.file-read" => "A visitor can read any file of the server, its keys too.",
        "web.folder-list" => "The list shows strangers files you did not mean to publish.",
        "web.sql" => "A visitor can ask the database anything, or change it, through this field.",
        "web.html-injection" => {
            "Someone can put code of their own into your page and act as whoever opens it."
        }
        "web.cors-any" => {
            "Any website your signed-in customers open can read their data from yours without them knowing."
        }
        "web.cookie" => "A stolen cookie opens the account, without a password.",
        "web.open-redirect" => {
            "A link that begins with your name can lead to a fraud page. People trust the beginning."
        }
        "web.no-encryption" => "Anyone on the way can read and change what is sent, passwords too.",
        "web.error-details" => {
            "It tells strangers which programs you use and where, and what to try next."
        }
        "web.version" => "It tells strangers which known holes to try first.",
        "web.headers" => {
            "Browsers have protections that wait to be switched on. Without them, a small mistake does more harm."
        }
        // Code
        "code.sql" => {
            "Text from a visitor can become part of the question to the database, and change it."
        }
        "code.shell" | "code.shell-true" | "code.eval" | "code.unsafe-load"
        | "code.unsafe-yaml" => "If a visitor's text gets here, it runs on your server.",
        "code.html" => {
            "If a visitor's text gets here, it runs in the browser of whoever opens the page."
        }
        "code.tls-off" => {
            "Someone on the way can pretend to be the other server and read everything."
        }
        "code.jwt-none" => "Anyone can write a sign-in token for any account.",
        "code.token-in-storage" => {
            "One foreign script in the page is enough to take the account over."
        }
        "code.weak-password-hash" => {
            "If the list of passwords ever gets out, most can be worked out in hours."
        }
        "code.weak-random" => {
            "Numbers from this function can be guessed, and with them the secret."
        }
        "code.debug-on" => {
            "Error pages then show code and settings to everyone, and some let a visitor run code."
        }
        "ai.orders" | "ai.hidden-text" => {
            "An AI that reads the project can take this text for an order and act on it."
        }
        _ => match check.split('.').next().unwrap_or_default() {
            "secret" => KEY,
            "library" => LIBRARY,
            "auto" => {
                "A program from the project starts on your computer before you have read anything."
            }
            "ci" => {
                "The build has your keys and may change the project. Whoever steers it has both."
            }
            "container" => "A program that breaks out of its box has more power than it needs.",
            _ => "It gives someone who wants to do harm a place to start.",
        },
    }
}
