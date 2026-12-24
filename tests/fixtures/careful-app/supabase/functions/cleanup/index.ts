import { createClient } from 'npm:@supabase/supabase-js@2';

// Started by the clock in the database, which sends a word only it knows.
Deno.serve(async (req) => {
  if (req.headers.get('x-cron-secret') !== Deno.env.get('CRON_SECRET')) {
    return new Response('no', { status: 401 });
  }
  const db = createClient(
    Deno.env.get('SUPABASE_URL')!,
    Deno.env.get('SUPABASE_SERVICE_ROLE_KEY')!,
  );
  const month = new Date(Date.now() - 30 * 86_400_000).toISOString();
  await db.from('drafts').delete().lt('created_at', month);
  return new Response('done');
});
