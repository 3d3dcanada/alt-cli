//! What a server lets anybody ask of it, one address at a time.
//!
//! A handler is judged by what it does (asks an AI, takes a payment, opens a
//! row) and by what it asks first (who is there, how often, whose row). A check
//! this file cannot see, such as a middleware elsewhere, makes a finding less
//! sure and never more.
use super::{
    code::{Code, Sent, commas, line_of},
    found,
    sql::Place,
    words,
};
use crate::redteam::{
    Found,
    Severity::*,
    Sure::{self, *},
};
use regex::Regex;
use std::{collections::BTreeSet, ops::Range, sync::LazyLock};

macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("constant"));)*
    };
}
patterns! {
    FRAMEWORK = r#"(?:from\s+|require\(\s*|import\s+)["'](?:npm:|jsr:@?|https://\S*?)?(?:express|fastify|hono|koa|@koa/router|koa-router|itty-router|elysia|polka|restify|@hono/[\w-]+|@fastify/[\w-]+|@oak/oak|oak)\b"#;
    ROUTE = r#"\b(?:[A-Za-z_$][\w$]*)\s*\.\s*(?:get|post|put|patch|delete|all)\s*(?:<[^>]*>)?\(\s*["'`]([^"'`]*)["'`]\s*,"#;
    METHOD = r"\bexport\s+(?:(?:async\s+)?function\s+(GET|POST|PUT|PATCH|DELETE|action|loader|onRequest\w*)\s*\(|const\s+(GET|POST|PUT|PATCH|DELETE|action|loader|onRequest\w*)\s*(?::[^=]+)?=)";
    ACTION = r"\bexport\s+(?:default\s+)?(?:async\s+function\s+(\w+)\s*\(|const\s+(\w+)\s*=\s*async\s*\()";
    FIREBASE_FUNCTION = r"\b(?:exports\.(\w+)|export\s+const\s+(\w+))\s*=\s*(?:functions\b|https\b|onRequest\b|onCall\b)";
    PYTHON_ROUTE = r#"(?m)^@[\w.]+\.(?:get|post|put|patch|delete|route)\(\s*["']([^"']*)["'][^\n]*"#;
    WHOLE = r"\bDeno\.serve\s*\(|\bserve\s*\(\s*(?:async|\w+\s*[,)])|\bexport\s+default\s*(?:async\s+function|function|\{|async\s*\(|defineEventHandler|eventHandler|handler\b|with\w+\()|\bexports\.handler\s*=|\bexport\s+const\s+handler\b|\bmodule\.exports\s*=|\bexport\s+(?:async\s+)?function\s+handler\b";
    LOCAL = r"\b(?:async\s+)?function\s+(\w+)\s*\(|\bconst\s+(\w+)\s*=\s*(?:async\s*)?(?:\([^)]*\)|\w+)\s*(?::[^=]+)?=>";

    AI = r"(?i)\b(?:chat\.completions\.(?:create|parse|stream)|responses\.create|completions\.create|images\.(?:generate|edit)|audio\.speech\.create|generateContent(?:Stream)?|generate_content|embeddings\.create)\s*\(|\b(?:generateText|streamText|generateObject|streamObject|experimental_generateImage|generateImage)\s*\(|api\.openai\.com|api\.anthropic\.com|generativelanguage\.googleapis\.com|openrouter\.ai/api|\bai\.gateway\.|gateway\.ai\.|api\.groq\.com|api\.mistral\.ai|api\.deepseek\.com|api\.together\.xyz|api\.perplexity\.ai|api\.replicate\.com|\breplicate\.run\s*\(|\bfal\.(?:run|subscribe)\s*\(|api\.elevenlabs\.io|api\.x\.ai|\bAI\.run\s*\(|api\.stability\.ai";
    ANTHROPIC = r"\bmessages\.(?:create|stream)\s*\(";
    MAIL = r"\bemails\.send\s*\(|\bsendMail\s*\(|\bsgMail\.send\s*\(|api\.resend\.com|api\.sendgrid\.com|api\.mailgun\.net|api\.postmarkapp\.com|\bsendEmail\s*\(";

    SIGN_IN = r"\b(?:getUser|getSession|getServerSession|unstable_getServerSession|getServerAuthSession|currentUser|verifyIdToken|verifySessionCookie|jwtVerify|getClaims|validateSession\w*|validateRequest|verifySession\w*|verifyToken|verifyJWT|verifyJwt|verifyAuth\w*|verifyUser\w*|checkAuth\w*|checkSession\w*|requireAuth\w*|requireUser\w*|requireSession\w*|requireAdmin\w*|requireLogin\w*|require[A-Z]\w*(?:Auth|User|Session|Role|Admin|Owner)\w*|ensureAuth\w*|ensureUser\w*|ensureLoggedIn|ensureAdmin\w*|isAuthenticated|isAuthorized|isLoggedIn|authenticate\w*|authorize\w*|withAuth\w*|with[A-Z]\w*Auth\w*|withSession\w*|withUser\w*|protect|protectRoute|getUserFrom\w+|getUserId\w*|getCurrentUser\w*|getAuthUser\w*|getSessionUser\w*|getSessionFrom\w+|getAuthenticated\w*|assertAuth\w*|assertUser\w*|clerkMiddleware|expressjwt|ClerkExpress\w+|basicAuth|bearerAuth|getIronSession|getLoggedIn\w*|loginRequired|auth_required)\s*\(|\bgetAuth\(\s*(?:req|request|c|ctx|event|args)\b|\b(?:await\s+|=\s*)auth\(\s*\)|\bauth\(\s*async\b|\bjwt\.verify\s*\(|\bprotectedProcedure\b|\bpassport\.authenticate\b|\b(?:req|request|ctx|context|c|event|locals|res\.locals|ctx\.state|context\.locals)\.(?:user|auth|session|userId|currentUser|state\.user)\b|\bc\.get\(\s*['\x22](?:user|session|userId|jwtPayload)";
    PYTHON_SIGN_IN = r"(?i)Depends\(\s*[\w.]*(?:user|auth|token|verify|session|admin|key|claims)\w*|Security\(|@\w*(?:login|jwt|token|auth|session|admin)\w*(?:_required|required)?\b|@requires\w*|\bcurrent_user\b|get_jwt_identity|\bsession\[|\bsession\.get\(|\bverify_\w+\(|\brequire_\w+\(|\bis_authenticated\b|IsAuthenticated|HTTPBearer|CurrentUser";
    HEADER_ONLY = r#"(?i)headers?(?:\.get\(\s*|\[\s*|\.)["']?authorization"#;
    SECRET = r"(?i)\b(?:CRON|INTERNAL|FUNCTION|SHARED|ADMIN|API|WEBHOOK|HOOK|EDGE|TRIGGER|SERVICE)\w*_(?:SECRET|TOKEN)\w*|\b(?:INTERNAL|ADMIN)_(?:API_)?KEY|x-(?:api-key|cron\w*|internal[\w-]*|[\w-]*secret[\w-]*)|timingSafeEqual";
    SIGNATURE = r"(?i)constructEvent|construct_event|webhooks?\.verify|verify\w*(?:signature|webhook|hmac|stripe|event|callback)\w*\s*\(|createHmac|hmac\.new|new Webhook\(|svix|validateWebhook|validateEvent|WebhooksHelper|subtle\.(?:verify|sign)|verify-webhook-signature|webhooks\.unmarshal|crypto_auth";
    ASKED_AGAIN = r"\b(?:events|sessions|paymentIntents|subscriptions|payments|orders|invoices)\.(?:retrieve|get|getPayment)\s*\(";
    LIMIT = r"(?i)\brate_?limit\w*\s*[.(]|\blimiter\b|limiter\s*[.(]|\bratelimit|slidingWindow|fixedWindow|tokenBucket|upstash|throttl|check_?(?:rate_?)?limit|check_?quota|check_?usage|check_?credits|(?:use|consume|deduct|spend|charge)_?credits?|daily_?(?:limit|count|usage|cap)|monthly_?(?:limit|count|usage|cap)|usage_?(?:limit|count)|credits?_?(?:left|remaining|balance)|\.credits\b|['\x22](?:credits|usage|rate_limits?|ai_usage|usage_logs?)['\x22]|per_?(?:day|hour|minute|user)|max_?(?:per|requests|messages|calls)|requests_?(?:per|today|count)|turnstile|h?captcha|siteverify|RATE_LIMIT|\bquota\b|\bbudget\b|spend_?cap";
    // What the browser says about its own role is no check of it.
    CLAIM = r"(?i)\b(?:body|payload|input|data|params|query|values)\??\.(?:role|is_?admin)\b|\b(?:role|is_?admin)\s*[,:}]";
    ROLE_CHECK = r"(?i)\brole\b\s*(?:===?|!==?)|\.role\b|is_?(?:admin|founder|staff|super_?\w+|moderator|root|manager)\b|has_?role|require_?admin|admin_?(?:emails?|ids?|users?)|assert\w*owner|check\w*owner|verify\w*owner|is\w*owner|owns\w*\(|can(?:Access|Edit|View|Read|Delete|Update|Manage)\w*\(|authorize\(|permission|has_?access|check_?access|ability\.";

    EVENT = r#"["'`](?:checkout\.session\.\w+|payment_intent\.\w+|invoice\.(?:paid|payment_succeeded)|customer\.subscription\.\w+|charge\.succeeded|PAYMENT\.CAPTURE\.COMPLETED|CHECKOUT\.ORDER\.\w+|BILLING\.SUBSCRIPTION\.\w+|payment\.(?:updated|created|captured|completed)|order\.paid|order_created|subscription_created|subscription_payment_success|transaction\.completed|checkout\.completed)["'`]"#;
    VENDOR = r"(?i)stripe|paypal|squareup|\bsquare\b|mollie|razorpay|paddle|lemon_?squeezy|braintree|adyen";
    CHARGE = r"\b(?:paymentIntents|sessions|charges|paymentLinks|invoiceItems|orders|payments|prices|transaction)\.(?:create\w*|sale)\s*\(|\b(?:createPayment\w*|createOrder|createCheckout\w*|OrdersCreateRequest)\s*\(|\bpurchase_units\s*:\s*\[|\bprice_data\s*:\s*\{";
    PRICE_KEY = r"[{,]\s*(unit_amount(?:_decimal)?|amount(?:_?cents|_?money|_total)?|value|price|total(?:_?amount|_?price)?)\s*(:|,|\}|\n)";
    PRICE_NAME = r"(?i)(?:price|amount|total|cost|cents|fee)";
    GIFT = r"(?i)donat|\btips?\b|tip_?amount|top_?-?up|gift_?card|pay_?what|add_?funds|deposit|pledge|contribut|fundrais|sponsor";

    SUPABASE = r#"([A-Za-z_$][\w$]*)\s*!?\s*(\.\s*storage)?\s*\.\s*from\(\s*["'`]([\w-]+)["'`]\s*\)"#;
    PRISMA = r"\b(prisma|db|tx|database|client)\s*\.\s*(\w+)\s*\.\s*(findUnique|findUniqueOrThrow|findFirst|findFirstOrThrow|findMany|update|updateMany|upsert|create|delete|deleteMany)\s*\(";
    DRIZZLE = r"\b(?:db|tx|database)\s*\.\s*(?:(update|insert|delete)\s*\(\s*(?:schema\.)?(\w+)\s*\)|query\s*\.\s*(\w+)\s*\.\s*find(?:First|Many)\s*\()|\.\s*from\(\s*(?:schema\.)?([a-z]\w*)\s*\)";
    MONGOOSE = r"\b([A-Z]\w+)\s*\.\s*(findById|findOne|findByIdAndUpdate|findOneAndUpdate|updateOne|findByIdAndDelete|findOneAndDelete|deleteOne|create)\s*\(";
    RAW_SQL = r#"(?i)["'`]\s*(select|update|delete)\b[^"'`;]*?\b(?:from|update)\s+["'`\\]*(?:public\.)?(\w+)|["'`]\s*(update)\s+(?:public\.)?(\w+)"#;
    FIRESTORE = r#"\.\s*collection\(\s*["'`](\w+)["'`]\s*\)\s*\.\s*doc\("#;
    PERSONAL = r"(?i)^(?:\w*_)?(?:orders?|purchases?|invoices?|payments?|receipts?|transactions?|bookings?|appointments?|messages?|conversations?|chats?|threads?|documents?|files?|uploads?|attachments?|notes?|journals?|diary|children|patients?|customers?|clients?|leads?|contacts?|address(?:es)?|subscriptions?|tickets?|prescriptions?|records?|submissions?|applications?|contracts?|statements?|payrolls?|carts?|api_?keys?|sessions?)$";
    PEOPLE = r"(?i)^(?:\w*_)?(?:users?|profiles?|accounts?|members?|user_?profiles?)$";
    ORDERS = r"(?i)^(?:\w*_)?(?:orders?|purchases?|payments?|checkouts?)$";
    ID_FIELD = r"^(?i:id|ids|\w+_?id|uid|uuid|path|file|filename|file_?name|file_?path|key|number|\w+_?number)$";
    FREE_FIELD = r"^(?i:slug|\w*token|\w*code|\w*secret|\w*hash|public_?id|share_?id|session_?id|checkout_?id|product_?id|price_?id|plan_?id|variant_?id|category_?id|email)$";
    PUBLIC_ROW = r"(?i)published|is_?public|\bpublic\b\s*[:=]|visibility|share_?token|shared";
    SERVICE_CLIENT = r"(?i)SERVICE_?ROLE|SERVICE_?KEY|SUPABASE_SECRET|SB_SECRET|supabaseAdmin|serviceClient|adminClient|createAdminClient|createServiceClient|createServiceRoleClient";
    ADMIN_PATH = r"(?i)(?:^|/)(?:_)?admin(?:[/-]|$)";
    DOOR = r"(?i)log-?in|sign-?in|log-?out|sign-?out|callback|auth|setup|reset|health|status";
    ALLOWED = r"(?i)(?:allowed|supported|valid|available|known)_?\w*\s*(?:\.includes\(|\.has\(|\.find\(|\[)|z\.enum\(|\bmodels?\w*\s*(?:\[|\.includes\(|\.has\(|\.find\()|\.includes\(\s*[\w.]*model|\bin\s+\w*MODELS";
    CLIENT_MADE = r"\b(?:const|let|var)\s+([\w$]+)\s*(?::[^=]+)?=\s*(?:await\s+)?((?:create|get)\w*Client\w*|supabaseAdmin\w*)\s*(?:<[^>]*>)?\(";
    PAID_FOR = r#"Deno\.env\.get\(\s*["'](?:\w*(?:API_?KEY|AUTH_TOKEN|ACCESS_TOKEN|SECRET_KEY))["']"#;
}

pub enum Side {
    Server,
    Browser,
    Unknown,
}
/// What the names of a project's files say about it.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    pub next: bool,
    /// Its pages are built once and run in the browser alone.
    pub pages_only: bool,
}
impl Shape {
    pub fn of(files: &[String]) -> Self {
        let has = |start: &str| {
            files
                .iter()
                .any(|f| f.rsplit('/').next().is_some_and(|n| n.starts_with(start)))
        };
        let server = has("next.config")
            || has("nuxt.config")
            || has("svelte.config")
            || has("astro.config")
            || has("remix.config");
        Self {
            next: has("next.config"),
            pages_only: !server
                && (has("vite.config")
                    || files.iter().any(|f| {
                        f.ends_with("src/App.jsx")
                            || f.ends_with("src/App.tsx")
                            || f.ends_with("src/App.js")
                    })),
        }
    }
    pub fn side(&self, path: &str, text: &str) -> Side {
        let name = path.rsplit('/').next().unwrap_or(path);
        let head: String = text.chars().take(400).collect();
        let start = head.trim_start();
        if start.starts_with("\"use client\"") || start.starts_with("'use client'") {
            return Side::Browser;
        }
        if start.starts_with("\"use server\"") || start.starts_with("'use server'") {
            return Side::Server;
        }
        patterns! {
            NODE = r#"(?:from\s+|require\(\s*)["'](?:node:\w+|fs|pg|mysql2?|express|fastify|hono|koa|next/server|next/headers|firebase-admin|@prisma/client|mongoose|server-only|npm:[^"']+|jsr:[^"']+|https://(?:deno\.land|esm\.sh)[^"']*)\b|\bDeno\.|\bmodule\.exports\b"#;
            PAGE = r#"\bdocument\.\w|\bwindow\.\w|\blocalStorage\b|import\.meta\.env\.VITE_|(?:from\s+)["'](?:react|react-dom|vue|svelte|preact|react-router-dom|solid-js)["']"#;
        }
        let part = |names: &[&str]| path.split('/').rev().skip(1).any(|p| names.contains(&p));
        if NODE.is_match(text)
            || is_function(path)
            || name.starts_with("route.")
            || name.starts_with("+server.")
            || name.contains(".server.")
            || part(&[
                "server",
                "backend",
                "functions",
                "netlify",
                "workers",
                "scripts",
                "prisma",
            ])
            || path.starts_with("api/")
            || path.contains("pages/api/")
        {
            return Side::Server;
        }
        if name.ends_with(".vue") || name.ends_with(".svelte") || name.ends_with(".html") {
            return Side::Browser;
        }
        let page = name.ends_with(".jsx") || name.ends_with(".tsx") || PAGE.is_match(text);
        if self.pages_only && !name.contains(".config.") || !self.next && page {
            return Side::Browser;
        }
        if self.next && PAGE.is_match(text) && text.contains("useState") {
            return Side::Browser;
        }
        Side::Unknown
    }
}
fn is_function(path: &str) -> bool {
    path.contains("supabase/functions/") || path.contains("netlify/functions/")
}
/// The name of a Supabase function, from its folder.
pub fn function_name(path: &str) -> Option<&str> {
    path.split_once("supabase/functions/")
        .and_then(|(_, rest)| rest.split('/').next())
        .filter(|n| !n.starts_with('_') && !n.contains('.'))
}

struct Handler {
    /// As a visitor would name it: `/api/chat`.
    address: String,
    range: Range<usize>,
    /// What it uses from elsewhere in the file.
    more: String,
    given: Vec<String>,
}

/// What a file is served as, from where it stands.
fn address_of(path: &str) -> String {
    if let Some(name) = function_name(path) {
        return name.to_owned();
    }
    let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
    let stem = stem
        .trim_end_matches("/route")
        .trim_end_matches("/+server")
        .trim_end_matches("/index");
    for start in ["/api/", "app/", "pages/", "routes/", "functions/"] {
        if let Some(at) = format!("/{stem}/").find(start) {
            let from = if start == "/api/" {
                at
            } else {
                at + start.len() - 1
            };
            let whole = format!("/{stem}");
            return whole.get(from..).unwrap_or(&whole).to_owned();
        }
    }
    format!("/{stem}")
}

fn handlers(path: &str, code: &Code, python: bool) -> Vec<Handler> {
    let mut out: Vec<Handler> = Vec::new();
    let one = |address: String, range: Range<usize>, given: Vec<String>| Handler {
        address: super::plain_name(&address),
        range,
        more: String::new(),
        given,
    };
    let served = path.split('/').any(|p| p == "_shared");
    if served {
        return out;
    }
    if python {
        for c in PYTHON_ROUTE.captures_iter(&code.text) {
            let start = c.get(0).map_or(0, |m| m.start());
            // Up to the next line that begins at the edge and is no `def`.
            let mut at = start;
            let mut seen = false;
            for line in code.text[start..].split_inclusive('\n') {
                let top = !line.starts_with([' ', '\t', ')', '\n', '\r']);
                if seen && top {
                    break;
                }
                seen |= line.starts_with("def ") || line.starts_with("async def ");
                at += line.len();
            }
            out.push(one(c[1].to_owned(), start..at, vec![]));
        }
        return out;
    }
    if FRAMEWORK.is_match(&code.text) {
        for c in ROUTE.captures_iter(&code.text) {
            let whole = c.get(0).expect("the match");
            let open = whole.start() + whole.as_str().find('(').unwrap_or(0);
            out.push(one(
                c[1].to_owned(),
                whole.start()..code.close(open),
                vec![],
            ));
        }
        if !out.is_empty() {
            share(code, &mut out);
            return out;
        }
    }
    let head = code.text.trim_start();
    if head.starts_with("\"use server\"") || head.starts_with("'use server'") {
        for c in ACTION.captures_iter(&code.text) {
            let whole = c.get(0).expect("the match");
            let open = whole.end() - 1;
            let close = code.close(open);
            let given = commas(&code.bare[open + 1..close.saturating_sub(1).max(open + 1)])
                .into_iter()
                .filter_map(|r| {
                    let name = code.text[open + 1..][r].trim();
                    let name = name.split([':', '=', ' ']).next().unwrap_or_default();
                    (!name.is_empty() && !name.starts_with(['{', '[', '_']))
                        .then(|| name.to_owned())
                })
                .collect();
            let body = code.bare[close..].find('{').map_or(close, |n| close + n);
            let name = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
            out.push(one(
                format!("{name}()"),
                whole.start()..code.close(body),
                given,
            ));
        }
        share(code, &mut out);
        return out;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let api = path.starts_with("api/") || path.contains("/api/");
    if name.starts_with("route.")
        || name.starts_with("+server.")
        || api
        || path.contains("routes/")
        || path.contains("functions/")
    {
        for c in METHOD.captures_iter(&code.text) {
            let whole = c.get(0).expect("the match");
            let end = if c.get(1).is_some() {
                let close = code.close(whole.end() - 1);
                let body = code.bare[close..].find('{').map_or(close, |n| close + n);
                code.close(body)
            } else {
                code.statement(whole.end())
            };
            out.push(one(address_of(path), whole.start()..end, vec![]));
        }
        if !out.is_empty() {
            share(code, &mut out);
            return out;
        }
    }
    for c in FIREBASE_FUNCTION.captures_iter(&code.text) {
        let whole = c.get(0).expect("the match");
        let name = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
        let equals = whole
            .as_str()
            .find('=')
            .map_or(whole.end(), |n| whole.start() + n + 1);
        out.push(one(
            name.to_owned(),
            whole.start()..code.statement(equals),
            vec![],
        ));
    }
    if !out.is_empty() {
        share(code, &mut out);
        return out;
    }
    let place = is_function(path)
        || path.starts_with("api/")
        || path.contains("pages/api/")
        || path.contains("/api/")
        || path.contains("functions/")
        || code.text.contains("Deno.serve")
        || code.text.contains("fetch(request");
    if place && WHOLE.is_match(&code.text) {
        out.push(one(address_of(path), 0..code.text.len(), vec![]));
    }
    out
}
/// Give each handler the text of the file's own functions it calls, and of
/// what the file puts before every handler.
fn share(code: &Code, all: &mut [Handler]) {
    patterns! {
        USE = r#"\.\s*use\s*\("#;
    }
    let ranges: Vec<_> = all.iter().map(|h| h.range.clone()).collect();
    let outside = |at: usize| !ranges.iter().any(|r| r.contains(&at));
    let locals: Vec<(String, Range<usize>)> = LOCAL
        .captures_iter(&code.text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let name = c.get(1).or(c.get(2))?.as_str().to_owned();
            outside(whole.start()).then(|| {
                let from = if c.get(1).is_some() {
                    code.close(whole.end() - 1)
                } else {
                    whole.end()
                };
                let body = code.bare[from..].find('{').map_or(from, |n| from + n);
                (name, whole.start()..code.close(body))
            })
        })
        .collect();
    let uses: Vec<(usize, String)> = USE
        .find_iter(&code.text)
        .filter(|m| outside(m.start()))
        .map(|m| {
            (
                m.start(),
                code.text[m.end()..code.close(m.end() - 1)].to_owned(),
            )
        })
        .collect();
    for h in all {
        let text = &code.text[h.range.clone()];
        for (name, range) in &locals {
            if text.contains(&format!("{name}(")) || text.contains(&format!("{name},")) {
                h.more.push('\n');
                h.more.push_str(&code.text[range.clone()]);
            }
        }
        for (at, text) in &uses {
            let path = text.trim_start().strip_prefix(['"', '\'', '`']);
            let covers = match path {
                Some(p) => {
                    let p = p.split(['"', '\'', '`']).next().unwrap_or_default();
                    h.address.starts_with(p.trim_end_matches(['*', '/']))
                }
                None => true,
            };
            if *at < h.range.start && covers {
                h.more.push_str("\nuse, ");
                h.more.push_str(text);
                h.more.push(',');
            }
        }
    }
}
/// The functions a route goes through before its own, by their names.
fn passes(text: &str, wanted: &Regex) -> bool {
    patterns! { STEP = r"[,(]\s*([A-Za-z_$][\w$.]*)\s*(?:\([^()]*\))?\s*,"; }
    let mut at = 0;
    let head: String = text.chars().take(600).collect();
    let mut found = false;
    while let Some(c) = STEP.captures_at(&head, at) {
        let whole = c.get(0).expect("the match");
        found |= wanted.is_match(&c[1]);
        // The comma can begin the next step.
        at = whole.end() - 1;
    }
    found
}

pub struct Maybe {
    pub found: Found,
    /// It holds only when this imported client uses the master key.
    pub client: Option<String>,
    /// It says that nobody is asked who he is; a middleware may do that.
    pub sign_in: bool,
}

/// One row or file that is asked for.
struct Query {
    table: String,
    write: bool,
    remove: bool,
    span: Range<usize>,
    client: Option<String>,
    files: bool,
    prisma: bool,
}
fn queries(code: &Code) -> Vec<Query> {
    let mut out = Vec::new();
    for c in SUPABASE.captures_iter(&code.text) {
        let start = c.get(0).map_or(0, |m| m.start());
        if matches!(&c[1], "Array" | "Buffer" | "Uint8Array" | "Set") {
            continue;
        }
        let span = start..code.statement(start);
        let text = &code.bare[span.clone()];
        let has = |w: &str| text.contains(w);
        out.push(Query {
            table: c[3].to_owned(),
            write: has(".update(") || has(".upsert(") || has(".insert("),
            remove: has(".delete(") || has(".remove("),
            files: c.get(2).is_some(),
            client: Some(c[1].to_owned()),
            prisma: false,
            span,
        });
    }
    for c in PRISMA.captures_iter(&code.text) {
        let whole = c.get(0).expect("the match");
        out.push(Query {
            table: c[2].to_owned(),
            write: matches!(&c[3], "update" | "updateMany" | "upsert" | "create"),
            remove: c[3].starts_with("delete"),
            files: false,
            client: None,
            prisma: true,
            span: whole.start()..code.close(whole.end() - 1),
        });
    }
    for c in DRIZZLE.captures_iter(&code.text) {
        let start = c.get(0).map_or(0, |m| m.start());
        let table = c
            .get(2)
            .or(c.get(3))
            .or(c.get(4))
            .map_or("", |m| m.as_str());
        out.push(Query {
            table: table.to_owned(),
            write: c.get(1).is_some_and(|m| m.as_str() != "delete"),
            remove: c.get(1).is_some_and(|m| m.as_str() == "delete"),
            files: false,
            client: None,
            prisma: false,
            span: start..code.statement(start),
        });
    }
    for c in MONGOOSE.captures_iter(&code.text) {
        let whole = c.get(0).expect("the match");
        if matches!(&c[1], "Object" | "Schema" | "Promise") {
            continue;
        }
        out.push(Query {
            table: c[1].to_owned(),
            write: c[2].contains("pdate") || &c[2] == "create",
            remove: c[2].contains("elete"),
            files: false,
            client: None,
            prisma: true,
            span: whole.start()..code.close(whole.end() - 1),
        });
    }
    for c in RAW_SQL.captures_iter(&code.text) {
        let start = c.get(0).map_or(0, |m| m.start());
        let verb = c
            .get(1)
            .or(c.get(3))
            .map_or("", |m| m.as_str())
            .to_lowercase();
        // The values follow the text, up to the end of the call.
        let end = code.statement(start);
        if !code.text[start..end].to_lowercase().contains("where") {
            continue;
        }
        out.push(Query {
            table: c.get(2).or(c.get(4)).map_or("", |m| m.as_str()).to_owned(),
            write: verb == "update",
            remove: verb == "delete",
            files: false,
            client: None,
            prisma: false,
            span: start..end,
        });
    }
    for c in FIRESTORE.captures_iter(&code.text) {
        let start = c.get(0).map_or(0, |m| m.start());
        let span = start..code.statement(start);
        let text = &code.bare[span.clone()];
        out.push(Query {
            table: c[1].to_owned(),
            write: text.contains(".update(") || text.contains(".set("),
            remove: text.contains(".delete("),
            files: false,
            client: None,
            prisma: false,
            span,
        });
    }
    out
}
/// Prisma and Mongoose name one thing; tables name many.
fn thing(q: &Query) -> String {
    let mut name = String::new();
    for (at, c) in q.table.chars().enumerate() {
        if c.is_uppercase() && at > 0 && q.prisma {
            name.push('_');
        }
        name.extend(c.to_lowercase());
    }
    name
}

/// Names that hold who is signed in, and whether the handler does more with
/// them than look that somebody is.
fn knows_owner(code: &Code) -> bool {
    patterns! {
        DECLARED = r"\b(?:const|let|var)\s+";
        ROOT = r"\b(?:req|request|ctx|context|c|event|locals|res\.locals)\.(?:user|auth|session|userId|currentUser)\b";
    }
    let mut names = BTreeSet::new();
    let mut made: Vec<Range<usize>> = Vec::new();
    for m in DECLARED.find_iter(&code.bare) {
        let end = code.statement(m.end());
        let text = &code.text[m.end()..end];
        let Some((left, right)) = text.split_once('=') else {
            continue;
        };
        if !SIGN_IN.is_match(right) && !SIGN_IN.is_match(&format!("= {right}")) {
            // `const userId = session.user.id` and the like.
            let first = right
                .trim()
                .trim_start_matches("await ")
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .unwrap_or_default();
            if !names.contains(first) {
                continue;
            }
        }
        // The function that is called looks after the whole handler.
        if right.contains("=>") && right.contains('{') {
            continue;
        }
        made.push(m.start()..end);
        for word in left.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            let lower = word.to_lowercase();
            if word.len() > 1
                && !lower.contains("err")
                && !matches!(&*lower, "const" | "response" | "status")
            {
                names.insert(word.to_owned());
            }
        }
    }
    let inside = |at: usize| made.iter().any(|r| r.contains(&at));
    let used = |at: usize, end: usize| {
        let before = code.bare[..at].trim_end();
        let after = code.bare[end..].trim_start();
        let asks = before.ends_with('!')
            || before.ends_with("if (")
            || before.ends_with("if(")
            || (before.ends_with('(') && before[..before.len() - 1].trim_end().ends_with("if"))
                && after.starts_with(')')
            || after.starts_with("== null")
            || after.starts_with("=== null");
        let noise =
            before.ends_with("console.log(") || before.ends_with('.') || after.starts_with(':');
        !inside(at) && !asks && !noise
    };
    let word = |name: &str| {
        let mut from = 0;
        while let Some(at) = code.bare[from..].find(name).map(|n| from + n) {
            let end = at + name.len();
            from = end;
            let edge =
                |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
            if edge(code.bare[..at].chars().last())
                && edge(code.bare[end..].chars().next())
                && used(at, end)
            {
                return true;
            }
        }
        false
    };
    names.iter().any(|n| word(n)) || ROOT.find_iter(&code.bare).any(|m| used(m.start(), m.end()))
}

/// Every match of a pattern that begins and ends with a comma or a bracket.
/// One's end is the next one's beginning.
fn fields<'a>(pattern: &Regex, text: &'a str) -> Vec<regex::Captures<'a>> {
    let (mut all, mut at) = (Vec::new(), 0);
    while let Some(c) = pattern.captures_at(text, at) {
        at = c.get(1).map_or(text.len(), |m| m.end());
        all.push(c);
    }
    all
}
/// Whether the braces around a place take something apart, as in
/// `const { model } = body`, and do not put it together.
fn taken_apart(code: &Code, at: usize) -> bool {
    let mut depth = 0usize;
    for (open, b) in code
        .bare
        .bytes()
        .enumerate()
        .take(at)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        match b {
            b'}' | b')' | b']' => depth += 1,
            b'{' if depth == 0 => {
                let rest = code.bare[code.close(open)..].trim_start();
                return rest.starts_with('=') && !rest.starts_with("==")
                    || rest
                        .strip_prefix(')')
                        .is_some_and(|r| r.trim_start().starts_with("=>"));
            }
            b'(' | b'[' if depth == 0 => return false,
            b'{' | b'(' | b'[' => depth -= 1,
            _ => {}
        }
    }
    false
}
/// The keys of an object, with the range of each value; a short one names both.
fn keys(code: &Code, range: Range<usize>) -> Vec<(String, Range<usize>)> {
    let bare = &code.bare[range.clone()];
    let inner = bare.trim_start();
    if !inner.starts_with('{') {
        return vec![];
    }
    let open = range.start + (bare.len() - inner.len());
    let close = code.close(open);
    commas(&code.bare[open + 1..close.saturating_sub(1).max(open + 1)])
        .into_iter()
        .filter_map(|r| {
            let r = open + 1 + r.start..open + 1 + r.end;
            let text = &code.text[r.clone()];
            let name = text.trim();
            if name.starts_with("...") {
                return Some(("...".to_owned(), r.start + text.find("...")? + 3..r.end));
            }
            match code.bare[r.clone()].find(':') {
                Some(n) => {
                    let key = text[..n].trim().trim_matches(['"', '\'', '`']);
                    Some((key.to_owned(), r.start + n + 1..r.end))
                }
                None if name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
                    && !name.is_empty() =>
                {
                    Some((name.to_owned(), r))
                }
                None => None,
            }
        })
        .collect()
}
/// The object that a write puts down.
fn written(code: &Code, q: &Query) -> Vec<Range<usize>> {
    patterns! {
        PUT = r"\.\s*(?:update|insert|upsert|set|values|create)\s*\(\s*|\bdata\s*:\s*|\$set\s*:\s*";
    }
    let text = &code.text[q.span.clone()];
    PUT.find_iter(text)
        .filter(|m| {
            // Prisma's `update(` holds a `where` and a `data`.
            !(q.prisma && m.as_str().contains('(') && text.contains("where"))
        })
        .map(|m| {
            let from = q.span.start + m.end();
            // One object, or a list with one in it.
            let from = from + code.bare[from..].len()
                - code.bare[from..].trim_start_matches(['[', ' ', '\n']).len();
            from..code.value(from)
        })
        .collect()
}

/// Judge one server file. `off` says that Supabase lets calls without any
/// token through to this function. Also how many addresses it answers at.
pub fn server(path: &str, code: &Code, off: Option<&str>) -> (usize, Vec<Maybe>) {
    let python = path.ends_with(".py");
    let mut out = Vec::new();
    let file_clients = clients(&code.text, code);
    let all = handlers(path, code, python);
    let count = all.len();
    for h in all {
        let part = code.part(h.range.clone());
        let text = format!("{}\n{}", quiet(&part.text), quiet(&h.more));
        let at = |offset: usize| Place {
            file: path.to_owned(),
            line: line_of(&code.text, h.range.start + offset),
        };
        let first = at(part.text.len() - part.text.trim_start().len());
        patterns! {
            GUARD = r"(?i)auth|protect|signed|logged|jwt|verify|session|admin|guard|require|clerk|passport";
            SLOW = r"(?i)limit|throttle|slow|quota";
        }
        let signed_in = if python {
            PYTHON_SIGN_IN.is_match(&text)
        } else {
            SIGN_IN.is_match(&text) || passes(&part.text, &GUARD) || passes(&h.more, &GUARD)
        };
        let signature = SIGNATURE.is_match(&text);
        let secret = SECRET.is_match(&text);
        let asked = signed_in || signature || secret;
        let limited = LIMIT.is_match(&text) || passes(&part.text, &SLOW);
        let sent = if python {
            Sent::default()
        } else {
            Sent::new(&part, &h.given)
        };
        let mut push = |f: Found, sign_in: bool, client: Option<String>| {
            out.push(Maybe {
                found: f,
                client,
                sign_in,
            });
        };
        let open_door = match off {
            Some(place) => format!("verify_jwt is off in {place}"),
            None if function_name(path).is_some() => {
                "The public key in the page is enough to call it".into()
            }
            None => String::new(),
        };
        let and_door = |text: &str| match open_door.is_empty() {
            true => text.to_owned(),
            false => format!("{text}. {open_door}"),
        };
        let unsure: Sure = if HEADER_ONLY.is_match(&text) {
            Look
        } else {
            Likely
        };

        // ---- An AI that anybody can ask --------------------------------
        let ai = AI.find(&part.text).or_else(|| {
            ANTHROPIC
                .find(&part.text)
                .filter(|_| code.text.to_lowercase().contains("anthropic"))
        });
        if let Some(call) = ai {
            if !asked && !limited {
                push(
                    found(
                        "ai.open-endpoint",
                        High,
                        unsure,
                        format!("Anybody can use the AI behind {}", h.address),
                        &at(call.start()),
                        and_door("No sign-in check and no limit were found on the way to the AI"),
                        "Ask who is calling before the AI is asked, count the calls of each person and day, and set a spending limit where you bought the AI.",
                        &h.address,
                    ),
                    true,
                    None,
                );
            } else if signed_in && !limited && !secret {
                push(
                    found(
                        "ai.no-limit",
                        Low,
                        Look,
                        format!("One person can use the AI behind {} without end", h.address),
                        &at(call.start()),
                        "It asks who is there, but no limit was found",
                        "Count the calls of each person and day, and set a spending limit where you bought the AI.",
                        &h.address,
                    ),
                    false,
                    None,
                );
            }
            let mut picks: Vec<&str> = Vec::new();
            patterns! {
                MODEL = r"[{,(]\s*(model)\s*(:|,|\}|\n)";
                SYSTEM = r"[{,]\s*(system|systemPrompt|system_prompt|instructions|systemInstruction)\s*(:|,|\}|\n)";
                MESSAGES = r"[{,]\s*(messages|prompt|input|contents)\s*(:|,|\}|\n)";
                OWN_WORDS = r#"role\s*:\s*["'](?:system|developer)["']|\bsystem\b|systemInstruction|SYSTEM|instructions\s*:"#;
            }
            // `model: body.model`, and `model` alone, which says the same.
            let given = |pattern: &Regex| -> Vec<String> {
                fields(pattern, &part.text)
                    .into_iter()
                    .filter_map(|c| {
                        let (name, after) = (c.get(1)?, c.get(2)?);
                        if after.as_str() == ":" {
                            let end = part.value(after.end());
                            return Some(part.text[after.end()..end].to_owned());
                        }
                        (!taken_apart(&part, name.start())).then(|| name.as_str().to_owned())
                    })
                    .collect()
            };
            if given(&MODEL).iter().any(|v| {
                sent.mentions(v)
                    .iter()
                    .any(|o| o.field.to_lowercase().contains("model"))
            }) && !ALLOWED.is_match(&text)
            {
                picks.push("the model");
            }
            if given(&SYSTEM).iter().any(|v| {
                sent.origin(v)
                    .is_some_and(|o| !o.whole && o.field.to_lowercase().contains("system"))
            }) {
                picks.push("the instructions");
            } else if !OWN_WORDS.is_match(&part.text)
                && given(&MESSAGES).iter().any(|v| {
                    sent.origin(v).is_some_and(|o| {
                        !o.whole
                            && matches!(&*o.field, "messages" | "prompt" | "contents" | "input")
                    })
                })
            {
                picks.push("the whole prompt");
            }
            if !picks.is_empty() {
                push(
                    found(
                        "ai.browser-picks",
                        if asked { Low } else { Medium },
                        if picks.contains(&"the model") {
                            Likely
                        } else {
                            Look
                        },
                        format!(
                            "The browser chooses {} for {}",
                            words(picks.iter().copied(), 3),
                            h.address
                        ),
                        &at(call.start()),
                        "What the page sends goes to the AI as it is",
                        "Write the model and the instructions on the server. Take only the person's own words from the page, and cut them at a fixed length.",
                        &h.address,
                    ),
                    false,
                    None,
                );
            }
        }

        // ---- Mail to anybody, in the owner's name ----------------------
        patterns! { FIELD = r"[{,]\s*(to|html|text|subject|body)\s*(:|,|\}|\n)"; }
        // What of one mail comes from the page. Another mail in the same
        // handler, such as the note to the owner, is judged by itself.
        let mail = MAIL.find_iter(&part.text).find_map(|call| {
            let end = match call.as_str().ends_with('(') {
                true => part.close(call.end() - 1),
                false => part.statement(call.start()),
            };
            let inner = &part.text[call.start()..end];
            let mut from_page = BTreeSet::new();
            for c in fields(&FIELD, inner) {
                let (name, after) = (c.get(1).expect("the group"), c.get(2).expect("the group"));
                let value = match after.as_str() {
                    ":" => {
                        let from = call.start() + after.end();
                        &part.text[from..part.value(from)]
                    }
                    _ => name.as_str(),
                };
                if sent.origin(value.trim_start_matches(['[', ' '])).is_some() {
                    from_page.insert(name.as_str().to_owned());
                }
            }
            (from_page.contains("to") && from_page.len() > 1).then_some((call.start(), from_page))
        });
        if let Some((place, from_page)) = mail.filter(|_| !asked && !limited) {
            push(
                found(
                    "mail.open-relay",
                    High,
                    unsure,
                    format!("Anybody can send mail in your name through {}", h.address),
                    &at(place),
                    and_door(&format!(
                        "The page sends {}",
                        words(from_page.iter().map(|s| &**s), 5)
                    )),
                    "Write the text on the server, send only to an address the server already knows, and ask who is calling.",
                    &h.address,
                ),
                true,
                None,
            );
        }

        // ---- A payment message anybody can write -----------------------
        if let Some(event) = EVENT.find(&part.text)
            && !signature
            && !ASKED_AGAIN.is_match(&part.text)
            && !secret
        {
            push(
                found(
                    "pay.unsigned-webhook",
                    Critical,
                    Likely,
                    format!("Anybody can tell {} that a payment came in", h.address),
                    &at(event.start()),
                    "It acts on the message without checking the payment company's signature",
                    "Check the signature with the raw body before anything else, such as stripe.webhooks.constructEvent, and refuse the message when it does not fit.",
                    &h.address,
                ),
                false,
                None,
            );
        }

        // ---- The admin's side ------------------------------------------
        if ADMIN_PATH.is_match(&h.address) && !DOOR.is_match(&h.address) {
            if !asked && !HEADER_ONLY.is_match(&text) {
                push(
                    found(
                        "admin.open-route",
                        Critical,
                        Likely,
                        format!("Nobody is asked who they are at {}", h.address),
                        &first,
                        "No sign-in check was found in an address for admins",
                        "Ask on the server who is calling and whether that person is an admin. Hiding the button in the page stops nobody.",
                        &h.address,
                    ),
                    true,
                    None,
                );
            } else if signed_in
                && !secret
                && !text
                    .replace(&h.address, "")
                    .to_lowercase()
                    .contains("admin")
                && !ROLE_CHECK.is_match(&text)
                && !text.contains("403")
            {
                push(
                    found(
                        "admin.open-route",
                        High,
                        Look,
                        format!("Every signed-in person may use {}", h.address),
                        &first,
                        "It asks who is there, but not whether that person is an admin",
                        "Also ask for the admin role, from a table or a claim people cannot change themselves.",
                        &h.address,
                    ),
                    true,
                    None,
                );
            }
        }
        if python {
            continue;
        }
        let role_check = ROLE_CHECK.is_match(&CLAIM.replace_all(&text, ""));
        let trusted = signature || secret || role_check;

        // ---- The price -------------------------------------------------
        let gift = GIFT.is_match(&text) || GIFT.is_match(&h.address);
        if !trusted
            && !gift
            && VENDOR.is_match(&code.text)
            && let Some((place, name)) = price_sent(&part, &sent)
        {
            push(
                found(
                    "pay.browser-price",
                    Critical,
                    Likely,
                    format!("The browser says how much {} charges", h.address),
                    &at(place),
                    format!("\"{name}\" comes from the page and goes to the payment company"),
                    "Take only the product and the number of pieces from the page. Look the price up on the server.",
                    &h.address,
                ),
                false,
                None,
            );
        }

        // ---- Rows ------------------------------------------------------
        let owner =
            !trusted && !h.more.is_empty() && ROLE_CHECK.is_match(&h.more) || knows_owner(&part);
        let mut said = BTreeSet::new();
        let mut touched = None;
        for q in queries(&part) {
            let table = thing(&q);
            let personal = PERSONAL.is_match(&table) || q.files;
            let people = PEOPLE.is_match(&table);
            // Supabase keeps the row rules unless the master key is used.
            let (master, wait) = match &q.client {
                None => (true, None),
                Some(name) => match file_clients.iter().find(|(n, _)| n == name) {
                    Some((_, master)) => (*master, None),
                    None if SERVICE_CLIENT.is_match(name)
                        || name.to_lowercase().contains("admin") =>
                    {
                        (true, None)
                    }
                    None => (true, Some(name.clone())),
                },
            };
            if !master {
                continue;
            }
            let span = &part.text[q.span.clone()];
            if (q.write && !span.contains(".insert(")) || q.remove || personal {
                touched.get_or_insert((q.span.start, table.clone(), wait.clone()));
            }
            if trusted {
                continue;
            }
            // What is written, and which of it the page chose.
            for object in written(&part, &q).into_iter().filter(|_| q.write) {
                let whole = part.text[object.clone()].to_owned();
                let spread = keys(&part, object.clone());
                let everything = sent.origin(&whole).is_some_and(|o| o.whole && !o.picked)
                    || spread.iter().any(|(k, v)| {
                        k == "..."
                            && sent
                                .origin(&part.text[v.clone()])
                                .is_some_and(|o| o.whole && !o.picked)
                    });
                if everything
                    && (people || ORDERS.is_match(&table))
                    && said.insert(("all", table.clone()))
                {
                    push(
                        found(
                            "data.any-field",
                            High,
                            Likely,
                            format!(
                                "The page can change any field of \"{table}\" through {}",
                                h.address
                            ),
                            &at(q.span.start),
                            "Everything the browser sends is written down, a role or a paid mark too",
                            "Name the fields people may change and take only those, with a schema or one by one.",
                            &format!("{} {table}", h.address),
                        ),
                        false,
                        wait.clone(),
                    );
                }
                for (key, value) in &spread {
                    patterns! {
                        ROLE_KEY = r"(?i)^(?:role|roles|is_?admin|user_?role|permissions?|admin)$";
                        PAID_KEY = r"(?i)^(?:credits?|balance|is_?(?:pro|premium|paid|vip)|paid|payment_?status|subscription_?(?:status|tier|plan)|tokens_?(?:left|remaining))$";
                        TOTAL_KEY = r"(?i)^(?:total|amount|price|total_?(?:amount|price)|subtotal)$";
                    }
                    let Some(origin) = sent.origin(&part.text[value.clone()]) else {
                        continue;
                    };
                    if origin.whole {
                        continue;
                    }
                    let (check, severity, sure, title, fix) = if ROLE_KEY.is_match(key) && people {
                        (
                            "data.self-admin",
                            Critical,
                            Likely,
                            format!(
                                "People can choose their own \"{key}\" through {}",
                                h.address
                            ),
                            "Write a fixed role for new accounts, and let only an admin change it.",
                        )
                    } else if PAID_KEY.is_match(key) {
                        (
                            "pay.browser-paid",
                            High,
                            Likely,
                            format!("The browser says what \"{key}\" is at {}", h.address),
                            "Change this only after the payment company's signed message, by an amount the server knows.",
                        )
                    } else if TOTAL_KEY.is_match(key) && ORDERS.is_match(&table) && !gift {
                        (
                            "pay.browser-price",
                            High,
                            Look,
                            format!(
                                "The browser says the \"{key}\" of an order at {}",
                                h.address
                            ),
                            "Take only the product and the number of pieces from the page. Work the total out on the server.",
                        )
                    } else {
                        continue;
                    };
                    if said.insert((check, table.clone())) {
                        push(
                            found(
                                check,
                                severity,
                                sure,
                                title,
                                &at(value.start),
                                format!(
                                    "\"{}\" from the page is written to \"{table}\"",
                                    if origin.field.is_empty() {
                                        key
                                    } else {
                                        &origin.field
                                    }
                                ),
                                fix,
                                &format!("{} {table}", h.address),
                            ),
                            false,
                            wait.clone(),
                        );
                    }
                }
            }
            // Whose row it is.
            if owner
                || !(personal || people)
                || span.contains(".insert(")
                || span.contains(".create(")
                || PUBLIC_ROW.is_match(span)
            {
                continue;
            }
            let fields: Vec<_> = sent.mentions(span);
            let by_id = fields
                .iter()
                .find(|o| ID_FIELD.is_match(&o.field) && !FREE_FIELD.is_match(&o.field));
            // An order number and the buyer's mail together are a proof of sorts.
            let proof = fields.iter().any(|o| {
                let f = o.field.to_lowercase();
                f.contains("mail")
                    || f.contains("token")
                    || f.contains("code")
                    || f.contains("phone")
            });
            let Some(id) = by_id.filter(|_| !proof) else {
                continue;
            };
            if !said.insert(("row", table.clone())) {
                continue;
            }
            let change = q.write || q.remove;
            let who = if signed_in {
                "A signed-in person"
            } else {
                "Anybody"
            };
            let what = match (q.files, q.remove, q.write) {
                (true, true, _) => "delete other people's files".to_owned(),
                (true, _, _) => "open other people's files".to_owned(),
                (_, true, _) => format!("delete other people's \"{table}\""),
                (_, _, true) => format!("change other people's \"{table}\""),
                _ => format!("read other people's \"{table}\""),
            };
            push(
                found(
                    "data.no-owner",
                    if people && !change { Medium } else { High },
                    if people && !change { Look } else { Likely },
                    format!("{who} can {what} through {}", h.address),
                    &at(q.span.start),
                    format!(
                        "It takes \"{}\" from the request and never asks whose it is",
                        id.field
                    ),
                    "Add the signed-in person to the question, such as where id = … and user_id = the person from the session. Answer \"not found\" when it does not fit.",
                    &format!("{} {table}", h.address),
                ),
                false,
                wait.clone(),
            );
        }
        // A function with every right that asks nobody who they are.
        if function_name(path).is_some()
            && !asked
            && ai.is_none()
            && said.is_empty()
            && SERVICE_CLIENT.is_match(&code.text)
            && let Some((place, table, wait)) = touched
        {
            push(
                found(
                    "function.open",
                    High,
                    unsure,
                    format!("Anybody can start the function {}", h.address),
                    &at(place),
                    and_door(&format!(
                        "It works on \"{table}\" with the master key and asks nobody who they are"
                    )),
                    "Ask who is calling with auth.getUser, or for a secret only your own server knows, before anything is read or changed.",
                    &h.address,
                ),
                true,
                wait,
            );
        } else if let Some(place) = off
            && !asked
            && !limited
            && said.is_empty()
            && ai.is_none()
            && let Some(key) = PAID_FOR.find(&part.text)
        {
            push(
                found(
                    "function.open",
                    Medium,
                    Look,
                    format!("Anybody can start the function {}", h.address),
                    &at(key.start()),
                    format!(
                        "It uses a key of yours, asks nobody who they are, and verify_jwt is off in {place}"
                    ),
                    "If only signed-in people need it, switch verify_jwt on and ask who is calling. If everyone does, count the calls of each visitor.",
                    &h.address,
                ),
                true,
                None,
            );
        }
    }
    (count, out)
}
/// Lines that only talk about signing in, for a browser or for another server,
/// and messages to people.
fn quiet(text: &str) -> String {
    patterns! {
        ALLOWS = r"(?i)allow-headers|allowedHeaders|corsHeaders\s*=";
        SENDS = r#"(?i)["']?authorization["']?\s*:\s*[`"']"#;
        SENTENCE = r#""[^"\n]*\s[^"\n]*\s[^"\n]*"|'[^'\n]*\s[^'\n]*\s[^'\n]*'|`[^`\n$]*\s[^`\n$]*\s[^`\n$]*`"#;
    }
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        if !ALLOWS.is_match(line) && !SENDS.is_match(line) {
            out.push_str(&SENTENCE.replace_all(line, "''"));
        }
        out.push('\n');
    }
    out
}
/// Database clients made in this file, and whether they use the master key.
fn clients(text: &str, code: &Code) -> Vec<(String, bool)> {
    CLIENT_MADE
        .captures_iter(text)
        .map(|c| {
            let whole = c.get(0).expect("the match");
            let call = &text[whole.start()..code.close(whole.end() - 1)];
            // A key can be read into a name first.
            let named = commas(&code.bare[whole.end()..code.close(whole.end() - 1)])
                .into_iter()
                .filter_map(|r| {
                    let name = text[whole.end()..][r]
                        .trim()
                        .trim_end_matches(['!', ')'])
                        .to_owned();
                    let name = name.split_whitespace().next()?.to_owned();
                    let made = Regex::new(&format!(
                        r"\b{}\s*(?::[^=]+)?=\s*([^\n;]+)",
                        regex::escape(&name)
                    ))
                    .ok()?;
                    made.captures(text).map(|c| c[1].to_owned())
                })
                .any(|v| SERVICE_CLIENT.is_match(&v));
            let passes_on = call.contains("Authorization") || call.contains("cookies");
            (
                c[1].to_owned(),
                !passes_on && (SERVICE_CLIENT.is_match(call) || named),
            )
        })
        .collect()
}
/// Exported clients that use the master key.
pub fn service_clients(code: &Code) -> Vec<String> {
    clients(&code.text, code)
        .into_iter()
        .filter(|(_, master)| *master)
        .map(|(name, _)| name)
        .collect()
}

/// The first price that goes from the page to the payment company.
fn price_sent(code: &Code, sent: &Sent) -> Option<(usize, String)> {
    patterns! {
        DECLARED = r"\b(?:const|let|var)\s+([\w$]+)\s*(?::[^=\n]+)?=\s*";
        PLUS = r"\b([\w$]+)\s*\+=\s*";
    }
    let priced = |expression: &str| {
        sent.mentions(expression)
            .into_iter()
            .find(|o| PRICE_NAME.is_match(&o.field) && !o.field.to_lowercase().contains("id"))
            .map(|o| o.field)
    };
    // Names for sums made of prices from the page.
    let mut sums: Vec<(String, String)> = Vec::new();
    for c in DECLARED
        .captures_iter(&code.text)
        .chain(PLUS.captures_iter(&code.text))
    {
        let from = c.get(0).map_or(0, |m| m.end());
        let text = &code.text[from..code.statement(from)];
        if !text.starts_with("await")
            && let Some(field) = priced(text)
        {
            sums.push((c[1].to_owned(), field));
        }
    }
    let judge = |expression: &str| {
        priced(expression).or_else(|| {
            sums.iter()
                .find(|(name, _)| {
                    expression
                        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                        .any(|w| w == name)
                })
                .map(|(_, field)| field.clone())
        })
    };
    for call in CHARGE.find_iter(&code.text) {
        let end = code.close(call.end() - 1);
        let mut at = call.end() - 1;
        while let Some(c) = PRICE_KEY.captures_at(&code.text[..end], at) {
            let key = c.get(1).expect("the group");
            let after = c.get(2).expect("the group");
            at = key.end();
            let value = match after.as_str() {
                ":" => code.text[after.end()..code.value(after.end())].to_owned(),
                _ => key.as_str().to_owned(),
            };
            // An object holds the number one level deeper.
            if value.trim_start().starts_with('{') {
                continue;
            }
            if let Some(field) = judge(&value) {
                // It is held against a price the server knows.
                let compared = code.text.lines().any(|l| {
                    (l.contains("!==") || l.contains("!= "))
                        && l.contains(&*field)
                        && PRICE_NAME.find_iter(l).count() > 1
                });
                if !compared {
                    return Some((key.start(), field));
                }
            }
        }
    }
    None
}

/// Judge one file of the page.
pub fn browser(path: &str, code: &Code) -> Vec<Found> {
    let mut out = Vec::new();
    let text = &code.text;
    let at = |offset: usize| Place {
        file: path.to_owned(),
        line: line_of(text, offset),
    };
    let mut push = |f: Found| out.push(f);
    let admin_page = path.to_lowercase().contains("admin");
    patterns! {
        ROLE_KEY = r"(?i)^(?:role|is_?admin|user_?role|admin)$";
        PAID_KEY = r"(?i)^(?:credits?|balance|is_?(?:pro|premium|paid|vip|subscribed)|paid|payment_?status|subscription_?(?:status|tier|plan)|tokens_?(?:left|remaining))$";
        TOTAL_KEY = r"(?i)^(?:total|total_?(?:amount|price)|amount|price|subtotal)$";
        LITERAL_PAID = r#"^["'`](?:paid|completed|active|premium|pro)["'`]"#;
        KEPT = r#"(?:localStorage|sessionStorage)\.getItem\(\s*["'`](is_?[aA]dmin|admin|role|user_?[rR]ole|is_?[pP]remium|is_?[pP]ro|credits)["'`]"#;
        SELF_WRITTEN = r"(?:user_metadata|unsafeMetadata)\s*!?\??\.\s*(role|is_?[aA]dmin|isAdmin|plan|tier|is_?[pP]remium)\b";
        PASSWORD = r#"(?i)\b(?:\w*passw(?:or)?d|pass_?code|pass_?phrase|pwd|pin_?code|access_?code|admin_?key|secret_?code)\s*={2,3}\s*["'`]([^"'`\s]{4,})["'`]"#;
    }
    let mut said = BTreeSet::new();
    for q in queries(code)
        .into_iter()
        .filter(|q| q.write && !q.files && !admin_page)
    {
        let table = thing(&q);
        let insert = code.text[q.span.clone()].contains(".insert(");
        for object in written(code, &q) {
            for (key, value) in keys(code, object) {
                let value_text = text[value.clone()].trim();
                let people = PEOPLE.is_match(&table) || table.to_lowercase().contains("role");
                let (check, severity, sure, title) = if ROLE_KEY.is_match(&key) && people {
                    (
                        "page.sets-role",
                        High,
                        Likely,
                        format!("The page itself writes \"{key}\" to \"{table}\""),
                    )
                } else if PAID_KEY.is_match(&key)
                    || key == "status"
                        && ORDERS.is_match(&table)
                        && LITERAL_PAID.is_match(value_text)
                        && value_text.contains("paid")
                {
                    (
                        "page.sets-paid",
                        High,
                        Likely,
                        format!("The page itself writes \"{key}\" to \"{table}\""),
                    )
                } else if insert && TOTAL_KEY.is_match(&key) && ORDERS.is_match(&table) {
                    (
                        "page.sets-price",
                        Medium,
                        Look,
                        format!("The page itself writes the \"{key}\" of an order"),
                    )
                } else {
                    continue;
                };
                if said.insert((check, table.clone())) {
                    push(found(
                        check,
                        severity,
                        sure,
                        title,
                        &at(value.start),
                        "Whatever the page may write, a visitor may write with any value they like",
                        "Let the server write it, after it has checked the payment or the person, and take the right away from the page.",
                        &format!("{table} {key}"),
                    ));
                }
            }
        }
    }
    if let Some(c) = SELF_WRITTEN.captures(text) {
        push(found(
            "data.self-admin",
            High,
            Likely,
            format!("People can write their own \"{}\"", &c[1]),
            &at(c.get(0).map_or(0, |m| m.start())),
            "It is read from metadata people can change for themselves",
            "Keep it in app_metadata or in a table only the server writes.",
            &c[1],
        ));
    }
    if let Some(c) = KEPT.captures(text) {
        push(found(
            "page.keeps-role",
            Medium,
            Look,
            format!("The visitor's own browser decides \"{}\"", &c[1]),
            &at(c.get(0).map_or(0, |m| m.start())),
            "It is read from the browser's storage, where anybody can write",
            "Show what you like in the page, and let the server or the row rules decide every time data is asked for.",
            &c[1],
        ));
    }
    if let Some(c) = PASSWORD.captures(text)
        && !matches!(
            &*c[1].to_lowercase(),
            "password"
                | "text"
                | "string"
                | "undefined"
                | "confirm"
                | "function"
                | "object"
                | "hidden"
        )
    {
        push(found(
            "page.password",
            High,
            Likely,
            "A password is compared inside the page".into(),
            &at(c.get(0).map_or(0, |m| m.start())),
            format!(
                "The right answer, {} characters long, is in the code every visitor downloads",
                c[1].chars().count()
            ),
            "Let the server compare it, and keep only a hash of it there.",
            "",
        ));
    }
    out
}

/// A role people can write for themselves, read on the server.
pub fn self_written(path: &str, code: &Code) -> Option<Found> {
    patterns! {
        SELF_WRITTEN = r"(?:user_metadata|unsafeMetadata)\s*!?\??\.\s*(role|is_?admin|isAdmin|plan|tier|is_?premium|isPremium)\b";
    }
    let c = SELF_WRITTEN.captures(&code.text)?;
    Some(found(
        "data.self-admin",
        Critical,
        Likely,
        format!(
            "The server believes a \"{}\" that people write themselves",
            &c[1]
        ),
        &Place {
            file: path.to_owned(),
            line: line_of(&code.text, c.get(0).map_or(0, |m| m.start())),
        },
        "It is read from metadata people can change for themselves",
        "Keep it in app_metadata or in a table only the server writes.",
        &c[1],
    ))
}

/// It asks who is there for more than its own file: a middleware, or an `app.use`.
pub fn guards(path: &str, code: &Code) -> bool {
    patterns! {
        USED = r"\.\s*use\s*\([^;\n]*(?i:auth|protect|session|jwt|clerk|passport|guard|verify)";
        MIDDLE = r"(?i)auth|session|clerk|jwt|getToken|getUser|verify";
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let middle = matches!(
        name,
        "middleware.ts"
            | "middleware.js"
            | "proxy.ts"
            | "proxy.js"
            | "_middleware.ts"
            | "_middleware.js"
            | "hooks.server.ts"
            | "hooks.server.js"
    );
    // Next's middleware is often told to leave the server addresses alone.
    middle && MIDDLE.is_match(&code.text) && !code.text.contains("(?!api")
        || USED.is_match(&code.text)
}

patterns! {
    PUBLIC_ENV = r"\b(?:import\.meta\.env|process\.env)\.((?:VITE|NEXT_PUBLIC|REACT_APP|EXPO_PUBLIC|NUXT_PUBLIC|GATSBY|PUBLIC|VUE_APP|SNOWPACK_PUBLIC)_\w+)";
    BUILT_IN = r#"["'`](?:process\.env|import\.meta\.env)\.(\w+)["'`]\s*:\s*JSON\.stringify\("#;
    NEXT_ENV = r"\benv\s*:\s*\{([^{}]*)\}";
    MASTER = r"(?i)SERVICE_?ROLE|SERVICE_?KEY|SECRET|PRIVATE_?KEY|PASSWORD|ADMIN_?(?:API_?)?KEY|DATABASE_?URL";
    AI_KEY = r"(?i)(?:OPENAI|ANTHROPIC|CLAUDE|GEMINI|GROQ|MISTRAL|OPENROUTER|DEEPSEEK|PERPLEXITY|REPLICATE|ELEVEN_?LABS|RESEND|SENDGRID|MAILGUN|TWILIO|HUGGING_?FACE|TOGETHER|XAI|COHERE|STABILITY|AI_GATEWAY|LOVABLE)\w*(?:KEY|TOKEN)$|^HF_TOKEN$";
    HARMLESS = r"(?i)PUBLISHABLE|ANON|PUBLIC_KEY|SITE_?KEY|_ENABLED$|_MODEL$|_NAME$|_ID$|_LENGTH$|_REQUIRED$";
}
/// Whether a setting of this name is a secret nobody else may have.
pub fn secret_name(name: &str) -> Option<bool> {
    let bare = [
        "VITE_",
        "NEXT_PUBLIC_",
        "REACT_APP_",
        "EXPO_PUBLIC_",
        "NUXT_PUBLIC_",
        "GATSBY_",
        "PUBLIC_",
        "VUE_APP_",
        "SNOWPACK_PUBLIC_",
    ]
    .iter()
    .find_map(|p| name.strip_prefix(p))
    .unwrap_or(name);
    if HARMLESS.is_match(bare) {
        return None;
    }
    if MASTER.is_match(bare) {
        Some(true)
    } else if AI_KEY.is_match(bare) {
        Some(false)
    } else {
        None
    }
}
/// Secret settings that the build writes into the page.
pub fn built_in(path: &str, code: &Code) -> Vec<Found> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut names: Vec<(String, usize)> = PUBLIC_ENV
        .captures_iter(&code.text)
        .map(|c| (c[1].to_owned(), c.get(0).map_or(0, |m| m.start())))
        .collect();
    if name.starts_with("vite.config") {
        names.extend(
            BUILT_IN
                .captures_iter(&code.text)
                .map(|c| (c[1].to_owned(), c.get(0).map_or(0, |m| m.start()))),
        );
    }
    if name.starts_with("next.config")
        && let Some(c) = NEXT_ENV.captures(&code.text)
    {
        let inner = c.get(1).expect("the group");
        names.extend(commas(inner.as_str()).into_iter().filter_map(|r| {
            let key = inner.as_str()[r.clone()].split(':').next()?.trim();
            Some((
                key.trim_matches(['"', '\'']).to_owned(),
                inner.start() + r.start + 1,
            ))
        }));
    }
    let mut seen = BTreeSet::new();
    names
        .into_iter()
        .filter(|(name, _)| seen.insert(name.clone()))
        .filter_map(|(name, at)| {
            let master = secret_name(&name)?;
            Some(found(
                "page.secret-setting",
                if master { Critical } else { High },
                Likely,
                format!("The secret {name} is built into the page"),
                &Place {
                    file: path.to_owned(),
                    line: line_of(&code.text, at),
                },
                "A setting that is written into the page's files is no secret: every visitor downloads it",
                "Take it out of the page and out of the build. Call your own server, let that use the key, and replace the key where it was issued.",
                &name,
            ))
        })
        .collect()
}
