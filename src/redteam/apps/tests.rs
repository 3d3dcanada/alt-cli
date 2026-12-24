//! Each rule with what it must find and with look-alikes that must stay silent.
use super::*;

const NOW: i64 = 1_798_000_000; // The end of 2026.
fn look(files: &[(&str, &str)]) -> (Vec<Found>, Vec<String>) {
    let names: Vec<String> = files.iter().map(|(name, _)| (*name).into()).collect();
    let mut reader = Reader::new(&names, NOW);
    for (name, text) in files {
        reader.read(name, text);
    }
    reader.finish()
}
fn checks(files: &[(&str, &str)]) -> Vec<String> {
    let mut all: Vec<_> = look(files)
        .0
        .into_iter()
        .map(|f| format!("{} {:?}", f.check, f.sure).to_lowercase())
        .collect();
    all.sort();
    all
}
/// One file: each bad text gives exactly its check, each good one nothing.
fn pairs(path: &str, before: &str, bad: &[(&str, &str)], good: &[&str]) {
    assert!(good.len() >= 2, "every rule needs two look-alikes");
    for (check, text) in bad {
        let text = format!("{before}\n{text}");
        assert_eq!(checks(&[(path, &text)]), [*check], "{text}");
    }
    for text in good {
        let text = format!("{before}\n{text}");
        let (found, _) = look(&[(path, &text)]);
        assert!(found.is_empty(), "{text}\n{found:#?}");
    }
}

// ---- The database ----------------------------------------------------------

const MIGRATION: &str = "supabase/migrations/1_start.sql";
const NOTES: &str = "create table notes (id uuid, user_id uuid references auth.users(id), body text);\nalter table notes enable row level security;";
const PEOPLE: &str = "create table profiles (id uuid primary key references auth.users(id), name text, email text);\nalter table profiles enable row level security;";

#[test]
fn a_table_without_row_rules_is_found() {
    pairs(
        MIGRATION,
        "",
        &[
            (
                "db.no-rules likely",
                "create table orders (id uuid, email text);",
            ),
            (
                "db.no-rules seen",
                "create table orders (id uuid, email text); alter table orders enable row level security;\nalter table orders disable row level security;",
            ),
        ],
        &[
            "create table orders (id uuid); alter table orders enable row level security;",
            "create schema private; create table private.orders (id uuid, email text);",
            "create table orders (id uuid); revoke all on orders from anon, authenticated;",
            "create table orders (id uuid); drop table orders;",
            "do $$ declare t record; begin for t in select tablename from pg_tables where schemaname='public' loop execute format('alter table %I enable row level security', t.tablename); end loop; end $$; create table orders (id uuid); do $$ declare t record; begin for t in select tablename from pg_tables where schemaname='public' loop execute format('alter table %I enable row level security', t.tablename); end loop; end $$;",
        ],
    );
}

#[test]
fn a_later_migration_has_the_last_word() {
    let first = "create table orders (id uuid, email text);\ncreate policy a on orders for all using (true);";
    let start = ("supabase/migrations/1_a.sql", first);
    assert_eq!(checks(&[start]), ["db.no-rules likely"]);
    assert_eq!(
        checks(&[
            start,
            (
                "supabase/migrations/2_b.sql",
                "alter table orders enable row level security;"
            ),
        ]),
        ["db.open-write seen"]
    );
    assert!(
        checks(&[
            start,
            (
                "supabase/migrations/2_b.sql",
                "alter table orders enable row level security;"
            ),
            ("supabase/migrations/3_c.sql", "drop policy a on orders;"),
        ])
        .is_empty()
    );
    // A file outside the migrations may never have been run.
    assert_eq!(
        checks(&[
            start,
            (
                "fix.sql",
                "alter table orders enable row level security; drop policy a on orders;"
            ),
        ]),
        ["db.no-rules look"]
    );
    // Another database, where only the server signs in, has no row rules at all.
    assert!(
        checks(&[(
            "migrations/1.sql",
            "create table orders (id int, email text);"
        )])
        .is_empty()
    );
}

#[test]
fn a_rule_that_lets_everyone_write_is_found() {
    pairs(
        MIGRATION,
        NOTES,
        &[
            (
                "db.open-write seen",
                "create policy a on notes for all using (true);",
            ),
            (
                "db.open-write seen",
                "create policy \"Service role only\" on notes for update using (true) with check (true);",
            ),
            (
                "db.open-write seen",
                "create policy a on notes for delete to authenticated using (auth.uid() is not null);",
            ),
            (
                "db.open-write look",
                "create policy a on notes for insert with check (true);",
            ),
        ],
        &[
            "create policy a on notes for all using (auth.uid() = user_id);",
            "create policy a on notes for all to service_role using (true);",
            "create policy a on notes for all using (auth.role() = 'service_role');",
            "create policy a on notes for all using (exists (select 1 from user_roles r where r.user_id = auth.uid() and r.role = 'admin'));",
            "create policy a on notes for update using (false);",
            "create table contact_requests (id uuid, message text); alter table contact_requests enable row level security; create policy a on contact_requests for insert with check (true);",
        ],
    );
}

#[test]
fn a_private_table_everyone_can_read_is_found() {
    pairs(
        MIGRATION,
        PEOPLE,
        &[
            (
                "db.open-read seen",
                "create policy a on profiles for select using (true);",
            ),
            (
                "db.open-read look",
                "create table messages (id uuid, body text); alter table messages enable row level security; create policy a on messages for select using (true);",
            ),
        ],
        &[
            "create policy a on profiles for select using (auth.uid() = id);",
            "create policy a on profiles for select using (true); revoke select on profiles from anon, authenticated; grant select (id, name) on profiles to anon, authenticated;",
            "create table products (id uuid, name text, price int); alter table products enable row level security; create policy a on products for select using (true);",
            "create table store_locations (id uuid, address text, phone text); alter table store_locations enable row level security; create policy a on store_locations for select using (true);",
        ],
    );
}

#[test]
fn a_user_id_the_browser_may_set_is_found() {
    pairs(
        MIGRATION,
        NOTES,
        &[
            (
                "db.browser-id likely",
                "create policy a on notes for select using (user_id::text = current_setting('request.headers', true)::json->>'x-user-id');",
            ),
            (
                "db.browser-id likely",
                "create policy a on notes for all using ((auth.jwt() -> 'user_metadata' ->> 'role') = 'admin');",
            ),
            (
                "db.browser-id likely",
                "create function public.set_me(p_user text) returns void language sql as $$ select set_config('app.user_id', p_user, false) $$; create policy a on notes for select using (user_id::text = current_setting('app.user_id', true));",
            ),
        ],
        &[
            "create policy a on notes for all using ((auth.jwt() -> 'app_metadata' ->> 'role') = 'admin');",
            "create policy a on notes for select using ((current_setting('request.jwt.claims', true)::json->>'sub')::uuid = user_id);",
            "create policy a on notes for select using (user_id::text = current_setting('app.user_id', true));",
        ],
    );
}

#[test]
fn a_person_who_can_make_himself_an_admin_is_found() {
    let people = "create table profiles (id uuid primary key references auth.users(id), name text, role text default 'user');\nalter table profiles enable row level security;\ncreate function public.is_admin() returns boolean language sql security definer as $$ select exists (select 1 from public.profiles where id = auth.uid() and role = 'admin') $$;";
    let own = "create policy own on profiles for update using (auth.uid() = id);";
    let with = |more: &str| format!("{own} {more}");
    let (grant, guard) = (
        with(
            "revoke update on profiles from anon, authenticated; grant update (name) on profiles to authenticated;",
        ),
        with(
            "create function keep() returns trigger language plpgsql as $$ begin new.role := old.role; return new; end $$; create trigger keep before update on profiles for each row execute function keep();",
        ),
    );
    pairs(
        MIGRATION,
        people,
        &[("db.self-admin likely", own)],
        &[
            "create policy see on profiles for select using (auth.uid() = id);",
            &grant,
            &guard,
            "create policy own on profiles for update using (auth.uid() = id) with check (auth.uid() = id and role = 'user');",
        ],
    );
    let roles = "create table user_roles (id uuid, user_id uuid references auth.users(id), role text);\nalter table user_roles enable row level security;";
    pairs(
        MIGRATION,
        roles,
        &[(
            "db.self-admin seen",
            "create policy a on user_roles for insert with check (auth.uid() = user_id);",
        )],
        &[
            "create policy a on user_roles for select using (auth.uid() = user_id);",
            "create policy a on user_roles for all using (public.has_role(auth.uid(), 'admin'));",
        ],
    );
    let signup = |value: &str| {
        format!(
            "create function public.new_user() returns trigger language plpgsql security definer as $$ begin insert into public.profiles (id, name, role) values (new.id, new.raw_user_meta_data->>'full_name', {value}); return new; end $$; create trigger t after insert on auth.users for each row execute function public.new_user();"
        )
    };
    let table = "create table profiles (id uuid, name text, role text);\nalter table profiles enable row level security;";
    pairs(
        MIGRATION,
        table,
        &[(
            "db.self-admin likely",
            &signup("coalesce(new.raw_user_meta_data->>'role', 'user')"),
        )],
        &[
            &signup("'user'"),
            &signup(
                "case when new.raw_user_meta_data->>'role' in ('buyer', 'seller') then new.raw_user_meta_data->>'role' else 'buyer' end",
            ),
        ],
    );
}

#[test]
fn a_customer_who_can_change_what_he_paid_is_found() {
    pairs(
        MIGRATION,
        "create table orders (id uuid, user_id uuid references auth.users(id), note text, total int, status text);\nalter table orders enable row level security;",
        &[(
            "db.self-paid likely",
            "create policy own on orders for update using (auth.uid() = user_id);",
        )],
        &[
            "create policy own on orders for select using (auth.uid() = user_id);",
            "create policy own on orders for update using (auth.uid() = user_id); revoke update on orders from authenticated, anon; grant update (note) on orders to authenticated;",
        ],
    );
    pairs(
        MIGRATION,
        "create table listings (id uuid, user_id uuid references auth.users(id), title text, price int);\nalter table listings enable row level security;\ncreate table profiles (id uuid references auth.users(id), name text, credits int);\nalter table profiles enable row level security;",
        &[(
            "db.self-paid likely",
            "create policy own on profiles for update using (auth.uid() = id);",
        )],
        &[
            "create policy own on listings for update using (auth.uid() = user_id);",
            "create policy own on profiles for select using (auth.uid() = id);",
        ],
    );
}

#[test]
fn a_person_who_can_add_himself_to_a_team_is_found() {
    let base = "create table team_members (id uuid, team_id uuid, user_id uuid references auth.users(id));\nalter table team_members enable row level security;\ncreate table files_list (id uuid, team_id uuid, title text);\nalter table files_list enable row level security;\ncreate policy team on files_list for select using (exists (select 1 from team_members m where m.team_id = files_list.team_id and m.user_id = auth.uid()));";
    pairs(
        MIGRATION,
        base,
        &[(
            "db.self-invited likely",
            "create policy join_team on team_members for insert with check (auth.uid() = user_id);",
        )],
        &[
            "create policy join_team on team_members for insert with check (exists (select 1 from teams t where t.id = team_id and t.owner_id = auth.uid()));",
            "create policy see on team_members for select using (auth.uid() = user_id);",
        ],
    );
    // Two people, side by side, and a function that looks them up.
    let pair = "create table pairs (id uuid, user_id_1 uuid, user_id_2 uuid);\nalter table pairs enable row level security;\ncreate function paired(a uuid, b uuid) returns boolean language sql security definer as $$ select exists (select 1 from pairs where user_id_1 = a and user_id_2 = b) $$;\ncreate table diary (id uuid, user_id uuid, body text);\nalter table diary enable row level security;\ncreate policy p on diary for select using (public.paired(auth.uid(), user_id));";
    pairs(
        MIGRATION,
        pair,
        &[(
            "db.self-invited likely",
            "create policy a on pairs for insert with check (auth.uid() = user_id_1 or auth.uid() = user_id_2);",
        )],
        &[
            "create policy a on pairs for select using (auth.uid() = user_id_1 or auth.uid() = user_id_2);",
            "create policy a on pairs for insert with check (public.was_invited(user_id_1, user_id_2));",
        ],
    );
    pairs(
        MIGRATION,
        "create table likes (id uuid, post_id uuid, user_id uuid references auth.users(id));\nalter table likes enable row level security;",
        &[],
        &[
            "create policy a on likes for insert with check (auth.uid() = user_id);",
            "create policy a on likes for all using (auth.uid() = user_id);",
        ],
    );
}

#[test]
fn a_function_past_the_row_rules_is_found() {
    let table = "create table profiles (id uuid, user_id uuid references auth.users(id), points int, views int);\nalter table profiles enable row level security;";
    let function = |body: &str, more: &str| {
        format!(
            "create function public.add_points(p_user uuid, n int) returns void language plpgsql security definer as $$ begin {body} end $$; {more}"
        )
    };
    let add = "update profiles set points = points + n where user_id = p_user;";
    pairs(
        MIGRATION,
        table,
        &[("db.open-function likely", &function(add, ""))],
        &[
            &function(
                add,
                "revoke execute on function public.add_points(uuid, int) from public, anon, authenticated;",
            ),
            &function(
                &format!("if auth.uid() <> p_user then raise exception 'no'; end if; {add}"),
                "",
            ),
            "create function public.has_role(p_user uuid, r text) returns boolean language sql security definer as $$ select exists (select 1 from user_roles where user_id = p_user and role = r) $$;",
            "create function public.seen(p_id uuid) returns void language sql security definer as $$ update profiles set views = views + 1 where id = p_id $$;",
        ],
    );
}

#[test]
fn files_that_are_open_are_found() {
    pairs(
        MIGRATION,
        "select auth.uid();",
        &[
            (
                "db.open-files likely",
                "create policy a on storage.objects for delete to authenticated using (bucket_id = 'photos');",
            ),
            (
                "db.open-files look",
                "insert into storage.buckets (id, name, public) values ('invoices', 'invoices', true);",
            ),
        ],
        &[
            "create policy a on storage.objects for delete using (bucket_id = 'photos' and (storage.foldername(name))[1] = auth.uid()::text);",
            "insert into storage.buckets (id, name, public) values ('avatars', 'avatars', true);",
            "insert into storage.buckets (id, name, public) values ('invoices', 'invoices', false);",
        ],
    );
    pairs(
        MIGRATION,
        "select auth.uid();",
        &[(
            "db.open-read likely",
            "create view public.people as select id, email from auth.users;",
        )],
        &[
            "create view public.people as select id, name from public.profiles;",
            "create view public.people as select id, email from auth.users; revoke all on public.people from anon, authenticated;",
        ],
    );
}

// ---- The server ------------------------------------------------------------

const AI: &str = "const answer = await openai.chat.completions.create({ model: 'small', messages: [{ role: 'system', content: RULES }, { role: 'user', content: message }] });\n return Response.json(answer);";
fn post(body: &str) -> String {
    format!(
        "export async function POST(request) {{\n const {{ message }} = await request.json();\n {body}\n}}"
    )
}

#[test]
fn an_ai_anybody_can_ask_is_found() {
    pairs(
        "app/api/chat/route.ts",
        "import OpenAI from 'openai';\nconst openai = new OpenAI();",
        &[
            ("ai.open-endpoint likely", &post(AI)),
            (
                "ai.no-limit look",
                &post(&format!(
                    "const session = await getServerSession(options);\n if (!session) return new Response('', {{ status: 401 }});\n {AI}"
                )),
            ),
        ],
        &[
            &post(&format!(
                "const {{ data: {{ user }} }} = await supabase.auth.getUser();\n if (!user) return no();\n if (!(await limiter.limit(user.id)).success) return slow();\n {AI}"
            )),
            &post(&format!(
                "const {{ success }} = await ratelimit.limit(ip(request));\n if (!success) return slow();\n {AI}"
            )),
            &post(&format!(
                "if (request.headers.get('x-internal-secret') !== process.env.CRON_SECRET) return no();\n {AI}"
            )),
            // It only says so in a message.
            &post("return Response.json({ say: 'chat.completions.create is not used here' });"),
        ],
    );
    // A limit somebody else has is no limit of this address.
    let upstream = post(&format!(
        "{AI}\n if (answer.status === 429) return Response.json({{ error: 'Rate limit reached, try again later.' }}, {{ status: 429 }});"
    ));
    assert_eq!(
        checks(&[(
            "api/chat.ts",
            &format!("export default handler;\n{upstream}")
        )]),
        ["ai.open-endpoint likely"]
    );
}

#[test]
fn a_function_without_the_token_check_is_found() {
    let function = "Deno.serve(async (req) => {\n const cors = { 'Access-Control-Allow-Headers': 'authorization, x-client-info' };\n const { message } = await req.json();\n const r = await fetch('https://api.openai.com/v1/chat/completions', { method: 'POST', headers: { Authorization: `Bearer ${Deno.env.get('OPENAI_API_KEY')}` }, body: JSON.stringify({ model: 'small', messages: [{ role: 'system', content: 'x' }, { role: 'user', content: message }] }) });\n return new Response(r.body, { headers: cors });\n});";
    let path = "supabase/functions/chat/index.ts";
    let (found, _) = look(&[
        (
            "supabase/config.toml",
            "[functions.chat]\nverify_jwt = false\n",
        ),
        (path, function),
    ]);
    assert_eq!((found.len(), &*found[0].check), (1, "ai.open-endpoint"));
    assert!(
        found[0]
            .shown
            .contains("verify_jwt is off in supabase/config.toml:1"),
        "{}",
        found[0].shown
    );
    let (found, _) = look(&[(path, function)]);
    assert!(found[0].shown.contains("public key"), "{}", found[0].shown);
    let deploy = r#"{"scripts":{"deploy":"supabase functions deploy --no-verify-jwt"}}"#;
    let (found, _) = look(&[("package.json", deploy), (path, function)]);
    assert!(
        found[0].shown.contains("package.json:1"),
        "{}",
        found[0].shown
    );

    let work = |first: &str| {
        format!(
            "import {{ createClient }} from 'https://esm.sh/@supabase/supabase-js@2';\nDeno.serve(async (req) => {{\n const admin = createClient(Deno.env.get('SUPABASE_URL')!, Deno.env.get('SUPABASE_SERVICE_ROLE_KEY')!);\n {first}\n const {{ userId }} = await req.json();\n await admin.from('reports').update({{ sent: true }}).eq('owner', userId);\n return new Response('ok');\n}});"
        )
    };
    pairs(
        "supabase/functions/report/index.ts",
        "",
        &[("function.open likely", &work(""))],
        &[
            &work(
                "const { data: { user } } = await admin.auth.getUser(token); if (!user) return new Response('', { status: 401 });",
            ),
            &work(
                "if (req.headers.get('x-cron-secret') !== Deno.env.get('CRON_SECRET')) return new Response('', { status: 401 });",
            ),
        ],
    );
}

#[test]
fn a_browser_that_picks_the_model_or_the_prompt_is_found() {
    let ask = |inner: &str| {
        format!(
            "import OpenAI from 'openai';\nconst openai = new OpenAI();\nexport async function POST(request) {{\n const body = await request.json();\n await limiter.limit(ip(request));\n return Response.json(await openai.chat.completions.create({{ {inner} }}));\n}}"
        )
    };
    pairs(
        "app/api/chat/route.ts",
        "",
        &[
            (
                "ai.browser-picks likely",
                &ask(
                    "model: body.model, messages: [{ role: 'system', content: RULES }, { role: 'user', content: body.text }]",
                ),
            ),
            (
                "ai.browser-picks look",
                &ask("model: 'small', messages: body.messages"),
            ),
        ],
        &[
            &ask(
                "model: 'small', messages: [{ role: 'system', content: RULES }, { role: 'user', content: body.text }]",
            ),
            &ask(
                "model: MODELS[body.model] ?? 'small', messages: [{ role: 'system', content: RULES }, ...body.messages]",
            ),
            &ask(
                "model: ALLOWED_MODELS.includes(body.model) ? body.model : 'small', messages: [{ role: 'system', content: RULES }]",
            ),
        ],
    );
}

#[test]
fn mail_in_the_owners_name_is_found() {
    pairs(
        "pages/api/send.ts",
        "import { Resend } from 'resend';",
        &[(
            "mail.open-relay likely",
            "export default async function handler(req, res) {\n const { to, subject, html } = req.body;\n await resend.emails.send({ from: 'a@shop.test', to, subject, html });\n}",
        )],
        &[
            "export default async function handler(req, res) {\n const { text, email } = req.body;\n await resend.emails.send({ from: 'a@shop.test', to: 'owner@shop.test', replyTo: email, subject: 'Contact', text });\n}",
            "export default async function handler(req, res) {\n const { email } = req.body;\n await resend.emails.send({ from: 'a@shop.test', to: email, subject: 'Welcome', html: welcome() });\n}",
            // A note to the owner and a fixed answer to the visitor.
            "export default async function handler(req, res) {\n const { email, text, subject } = req.body;\n await resend.emails.send({ from: 'a@shop.test', to: 'owner@shop.test', subject, text });\n await resend.emails.send({ from: 'a@shop.test', to: email, subject: 'We got it', html: thanks() });\n}",
        ],
    );
}

#[test]
fn a_payment_message_without_a_signature_is_found() {
    let hook = |first: &str| {
        format!(
            "import Stripe from 'stripe';\nexport async function POST(request) {{\n {first}\n if (event.type === 'checkout.session.completed') {{ await markPaid(event.data.object.id); }}\n return new Response('ok');\n}}"
        )
    };
    pairs(
        "app/api/webhook/route.ts",
        "",
        &[("pay.unsigned-webhook likely", &hook("const event = await request.json();"))],
        &[
            &hook("const event = stripe.webhooks.constructEvent(await request.text(), request.headers.get('stripe-signature'), key);"),
            &hook("const sent = await request.json(); const event = await stripe.events.retrieve(sent.id);"),
            "export async function POST(request) {\n const event = await request.json();\n track('order_created');\n console.log(event);\n}".replace("order_created", "page_view").as_str(),
        ],
    );
}

#[test]
fn a_price_from_the_browser_is_found() {
    let pay = |inner: &str| {
        format!(
            "import Stripe from 'stripe';\nconst stripe = new Stripe(process.env.STRIPE_SECRET_KEY);\nexport async function POST(request) {{\n const {{ items, amount, plan, productId }} = await request.json();\n {inner}\n}}"
        )
    };
    pairs(
        "app/api/checkout/route.ts",
        "",
        &[
            (
                "pay.browser-price likely",
                &pay(
                    "return stripe.paymentIntents.create({ amount: amount * 100, currency: 'cad' });",
                ),
            ),
            (
                "pay.browser-price likely",
                &pay(
                    "return stripe.checkout.sessions.create({ line_items: items.map((i) => ({ quantity: i.quantity, price_data: { currency: 'cad', unit_amount: Math.round(i.price * 100), product_data: { name: i.name } } })) });",
                ),
            ),
            (
                "pay.browser-price likely",
                &pay(
                    "const total = items.reduce((sum, i) => sum + i.price * i.quantity, 0);\n return stripe.paymentIntents.create({ amount: total, currency: 'cad' });",
                ),
            ),
        ],
        &[
            &pay("return stripe.paymentIntents.create({ amount: PRICES[plan], currency: 'cad' });"),
            &pay(
                "const product = await db.product.findUnique({ where: { id: productId } });\n return stripe.paymentIntents.create({ amount: product.price * 100, currency: 'cad' });",
            ),
            &pay(
                "return stripe.checkout.sessions.create({ line_items: [{ price: PRICE_IDS[plan], quantity: 1 }] });",
            ),
            &pay(
                "// a donation is what the giver says\n return stripe.checkout.sessions.create({ line_items: [{ price_data: { unit_amount: amount * 100, product_data: { name: 'Donation' } } }] });",
            ),
        ],
    );
}

#[test]
fn somebody_elses_row_is_found() {
    let get = |inner: &str| {
        format!(
            "import {{ db }} from '@/lib/db';\nexport async function GET(request, {{ params }}) {{\n {inner}\n}}"
        )
    };
    pairs(
        "app/api/orders/[id]/route.ts",
        "",
        &[
            (
                "data.no-owner likely",
                &get(
                    "return Response.json(await db.order.findUnique({ where: { id: params.id } }));",
                ),
            ),
            (
                "data.no-owner likely",
                &get(
                    "const session = await auth();\n if (!session) return no();\n return Response.json(await db.order.findUnique({ where: { id: params.id } }));",
                ),
            ),
        ],
        &[
            &get(
                "const session = await auth();\n if (!session) return no();\n return Response.json(await db.order.findFirst({ where: { id: params.id, userId: session.user.id } }));",
            ),
            &get(
                "const session = await auth();\n const order = await db.order.findUnique({ where: { id: params.id } });\n if (order.userId !== session.user.id) return no();\n return Response.json(order);",
            ),
            &get(
                "return Response.json(await db.product.findUnique({ where: { id: params.id } }));",
            ),
            &get(
                "return Response.json(await db.order.findFirst({ where: { shareToken: params.token } }));",
            ),
        ],
    );
    // Express, with text for the database, and the same with the owner in it.
    pairs(
        "server/index.js",
        "import express from 'express';\nconst app = express();",
        &[(
            "data.no-owner likely",
            "app.get('/api/invoices/:id', async (req, res) => {\n const { rows } = await pool.query('select * from invoices where id = $1', [req.params.id]);\n res.json(rows[0]);\n});",
        )],
        &[
            "app.get('/api/invoices/:id', requireAuth, async (req, res) => {\n const { rows } = await pool.query('select * from invoices where id = $1 and user_id = $2', [req.params.id, req.user.id]);\n res.json(rows[0]);\n});",
            "app.get('/api/products/:id', async (req, res) => {\n const { rows } = await pool.query('select * from products where id = $1', [req.params.id]);\n res.json(rows[0]);\n});",
        ],
    );
}

#[test]
fn a_client_from_another_file_counts_with_its_key() {
    let handler = |from: &str| {
        format!(
            "import {{ supabase }} from '{from}';\nexport async function GET(request, {{ params }}) {{\n const {{ data }} = await supabase.from('orders').select('*').eq('id', params.id).single();\n return Response.json(data);\n}}"
        )
    };
    let client = |key: &str| {
        format!(
            "import {{ createClient }} from '@supabase/supabase-js';\nexport const supabase = createClient(process.env.NEXT_PUBLIC_SUPABASE_URL!, process.env.{key}!);"
        )
    };
    let master = client("SUPABASE_SERVICE_ROLE_KEY");
    let public = client("NEXT_PUBLIC_SUPABASE_ANON_KEY");
    let route = "app/api/orders/[id]/route.ts";
    assert_eq!(
        checks(&[
            ("lib/server-db.ts", &master),
            (route, &handler("@/lib/server-db"))
        ]),
        ["data.no-owner likely"]
    );
    // The same when a file of the page makes the client.
    assert_eq!(
        checks(&[("src/db.js", &master), (route, &handler("@/src/db"))]),
        ["data.no-owner likely"]
    );
    assert!(checks(&[("src/db.js", &public), (route, &handler("@/src/db"))]).is_empty());
    // The row rules decide for the public key.
    assert!(checks(&[("lib/db.ts", &public), (route, &handler("@/lib/db"))]).is_empty());
    assert!(
        checks(&[
            ("lib/server-db.ts", &master),
            ("lib/db.ts", &public),
            (route, &handler("@/lib/db")),
        ])
        .is_empty()
    );
}

#[test]
fn fields_the_browser_may_add_are_found() {
    let put = |inner: &str| {
        format!(
            "import {{ db }} from '@/lib/db';\nexport async function PATCH(request) {{\n const session = await auth();\n if (!session) return no();\n const body = await request.json();\n {inner}\n}}"
        )
    };
    pairs(
        "app/api/me/route.ts",
        "",
        &[
            (
                "data.any-field likely",
                &put("await db.user.update({ where: { id: session.user.id }, data: body });"),
            ),
            (
                "data.any-field likely",
                &put(
                    "await db.user.update({ where: { id: session.user.id }, data: { ...body, seen: now() } });",
                ),
            ),
            (
                "data.self-admin likely",
                &put(
                    "await db.user.update({ where: { id: session.user.id }, data: { name: body.name, role: body.role } });",
                ),
            ),
            (
                "pay.browser-paid likely",
                &put(
                    "await db.user.update({ where: { id: session.user.id }, data: { credits: body.credits } });",
                ),
            ),
        ],
        &[
            &put(
                "await db.user.update({ where: { id: session.user.id }, data: { name: body.name } });",
            ),
            &put(
                "const data = ProfileSchema.parse(body);\n await db.user.update({ where: { id: session.user.id }, data });",
            ),
            &put(
                "await db.user.update({ where: { id: session.user.id }, data: { name: body.name, role: 'member' } });",
            ),
            &put(
                "await db.message.create({ data: { role: body.role, text: body.text, userId: session.user.id } });",
            ),
        ],
    );
}

#[test]
fn an_admin_address_without_a_check_is_found() {
    let get = |first: &str| {
        format!(
            "import {{ db }} from '@/lib/db';\nexport async function GET() {{\n {first}\n return Response.json(await db.metric.findMany());\n}}"
        )
    };
    pairs(
        "app/api/admin/metrics/route.ts",
        "",
        &[
            ("admin.open-route likely", &get("")),
            (
                "admin.open-route look",
                &get("const session = await auth();\n if (!session) return no();"),
            ),
        ],
        &[
            &get(
                "const session = await auth();\n if (session?.user.role !== 'admin') return no();",
            ),
            &get("await requireAdmin();"),
            &get(
                "const session = await verifySession(token);\n if (!session) return no();\n if (!isFounder(session)) return json({ error: 'Forbidden' }, 403);",
            ),
        ],
    );
    // What stands in front of every address may already ask.
    let files = [
        (
            "middleware.ts",
            "import { getToken } from 'next-auth/jwt';\nexport async function middleware(req) { if (!(await getToken({ req }))) return no(); }",
        ),
        ("app/api/admin/metrics/route.ts", &get("")),
    ];
    assert_eq!(checks(&files), ["admin.open-route look"]);
    // An address for signing in cannot ask who is signed in.
    assert!(checks(&[("app/api/admin/login/route.ts", &get(""))]).is_empty());
}

#[test]
fn python_servers_are_read_too() {
    let ask = |head: &str, first: &str| {
        format!(
            "from fastapi import FastAPI, Depends\nimport openai\napp = FastAPI()\n\n{head}\nasync def chat(body: Ask, who=None):\n    {first}\n    return client.chat.completions.create(model='small', messages=[{{'role': 'system', 'content': RULES}}])\n\ndef other():\n    pass\n"
        )
    };
    pairs(
        "server/main.py",
        "",
        &[(
            "ai.open-endpoint likely",
            &ask("@app.post('/chat')", "pass"),
        )],
        &[
            &ask(
                "@app.post('/chat', dependencies=[Depends(current_user)])\n@limiter.limit('5/minute')",
                "pass",
            ),
            &ask("@app.post('/chat')\n@limiter.limit('5/minute')", "pass"),
        ],
    );
}

// ---- The page --------------------------------------------------------------

#[test]
fn a_page_that_writes_roles_or_payments_is_found() {
    let page = |inner: &str| {
        format!(
            "import {{ useState }} from 'react';\nimport {{ supabase }} from './client';\nexport function Page() {{\n const save = async () => {{ {inner} }};\n return <button onClick={{save}}>Save</button>;\n}}"
        )
    };
    pairs(
        "src/Page.tsx",
        "",
        &[
            (
                "page.sets-paid likely",
                &page(
                    "await supabase.from('profiles').update({ credits: credits + 10 }).eq('id', user.id);",
                ),
            ),
            (
                "page.sets-paid likely",
                &page("await supabase.from('orders').update({ status: 'paid' }).eq('id', id);"),
            ),
            (
                "page.sets-role likely",
                &page("await supabase.from('profiles').insert({ id: user.id, role: 'member' });"),
            ),
            (
                "page.sets-price look",
                &page(
                    "await supabase.from('orders').insert({ user_id: user.id, total: total, note });",
                ),
            ),
        ],
        &[
            &page("await supabase.from('profiles').update({ name }).eq('id', user.id);"),
            &page("await supabase.from('orders').update({ status: 'cancelled' }).eq('id', id);"),
            &page("await supabase.from('listings').insert({ user_id: user.id, price: price });"),
            &page("await supabase.from('messages').insert({ role: 'user', text });"),
        ],
    );
    // The table's own rules settle it, when they are there to read.
    let write = page("await supabase.from('profiles').update({ credits: 10 }).eq('id', user.id);");
    let table = "create table profiles (id uuid references auth.users(id), credits int);\nalter table profiles enable row level security;\ncreate policy see on profiles for select using (auth.uid() = id);";
    assert!(checks(&[("src/Page.tsx", &write), (MIGRATION, table)]).is_empty());
    pairs(
        "src/Gate.tsx",
        "import { useState } from 'react';",
        &[
            (
                "page.password likely",
                "const open = () => { if (password === 'sunflower-29') setOpen(true); };",
            ),
            (
                "page.keeps-role look",
                "const admin = localStorage.getItem('isAdmin') === 'true';",
            ),
            (
                "data.self-admin likely",
                "const admin = user.user_metadata.role;",
            ),
        ],
        &[
            "const same = () => password === confirmPassword;",
            "const bad = () => { if (password === '') setError('Type your password'); };",
            "const wires = pins.filter((pin) => pin === 'out-4b');",
            "const theme = localStorage.getItem('theme');",
            "const kind = type === 'password' ? 'text' : 'password';",
            "const name = user.user_metadata.full_name;",
        ],
    );
}

#[test]
fn a_secret_that_is_built_into_the_page_is_found() {
    pairs(
        "src/client.ts",
        "",
        &[
            (
                "page.secret-setting likely",
                "const key = import.meta.env.VITE_SUPABASE_SERVICE_ROLE_KEY;",
            ),
            (
                "page.secret-setting likely",
                "const key = process.env.NEXT_PUBLIC_OPENAI_API_KEY;",
            ),
        ],
        &[
            "const key = import.meta.env.VITE_SUPABASE_ANON_KEY;",
            "const key = import.meta.env.VITE_SUPABASE_PUBLISHABLE_KEY;",
            "const key = process.env.NEXT_PUBLIC_STRIPE_PUBLISHABLE_KEY;",
            "const key = import.meta.env.VITE_GOOGLE_MAPS_API_KEY;",
            "const model = import.meta.env.VITE_OPENAI_MODEL;",
            "const key = process.env.OPENAI_API_KEY;",
        ],
    );
    pairs(
        "vite.config.ts",
        "",
        &[(
            "page.secret-setting likely",
            "export default { define: { 'process.env.GEMINI_API_KEY': JSON.stringify(env.GEMINI_API_KEY) } };",
        )],
        &[
            "export default { define: { 'process.env.APP_VERSION': JSON.stringify(version) } };",
            "export default { server: { port: 3000 } };",
        ],
    );
}

#[test]
fn only_the_page_knowing_the_admin_is_said() {
    let page = (
        "src/App.tsx",
        "import { useState } from 'react';\nexport const App = ({ profile }) => profile.role === 'admin' ? <Admin /> : <Home />;",
    );
    let tables = "create table notes (id uuid, user_id uuid references auth.users(id));\nalter table notes enable row level security;\ncreate policy own on notes for all using (auth.uid() = user_id);";
    assert_eq!(
        checks(&[page, (MIGRATION, tables)]),
        ["admin.page-only look"]
    );
    let known = format!(
        "{tables}\ncreate policy admins on notes for select using (public.has_role(auth.uid(), 'admin'));"
    );
    assert!(checks(&[page, (MIGRATION, &known)]).is_empty());
    // A column that no rule asks for checks nothing, and the page may ask the other way round.
    let door = (
        "src/Admin.jsx",
        "import { Users } from './Users';\nexport function Admin({ user }) {\n  if (user.role !== \"admin\") return null;\n  return <Users />;\n}",
    );
    let column = format!(
        "create table people (id uuid, is_admin boolean default false);\nalter table people enable row level security;\n{tables}"
    );
    assert_eq!(
        checks(&[door, (MIGRATION, &column)]),
        ["admin.page-only look"]
    );
    let used = format!(
        "{column}\ncreate function boss() returns boolean language sql as $$ select is_admin from people where id = auth.uid() $$;"
    );
    assert!(checks(&[door, (MIGRATION, &used)]).is_empty());
    // A word beside someone's name keeps nobody out.
    let label = (
        "src/People.jsx",
        "export const People = ({ list }) => list.map((p) => <li>{p.role === 'admin' ? 'Team lead' : 'Member'}</li>);",
    );
    assert!(checks(&[label, (MIGRATION, tables)]).is_empty());
    // Nothing of the server was there to read.
    assert!(checks(&[page]).is_empty());
}

#[test]
fn what_could_not_be_judged_is_said() {
    let (found, notes) = look(&[(
        "src/client.ts",
        "import { createClient } from '@supabase/supabase-js';\nexport const db = createClient(url, key);",
    )]);
    assert!(found.is_empty());
    assert!(notes[0].contains("uses Supabase"), "{notes:?}");
    let (_, notes) = look(&[("src/a.ts", "import { getDoc } from 'firebase/firestore';")]);
    assert!(notes[0].contains("Firebase rules"), "{notes:?}");
}

#[test]
fn odd_files_do_no_harm() {
    for text in [
        "",
        "`${`${`",
        "export async function POST(",
        "app.post('/x', ",
        "const { = req.body",
        "\u{feff}'use server'\nexport async function a(",
        "ünïcode('é', `ü${",
    ] {
        for path in [
            "app/api/x/route.ts",
            "server/a.js",
            "src/a.vue",
            "a.py",
            "supabase/functions/x/index.ts",
            MIGRATION,
            "firestore.rules",
            "supabase/config.toml",
            "database.rules.json",
        ] {
            let _ = look(&[(path, text)]);
            let _ = look(&[(
                path,
                &format!("import express from 'express'; service cloud.firestore {{ {text}"),
            )]);
        }
    }
}
