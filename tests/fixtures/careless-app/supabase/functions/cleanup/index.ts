import { createClient } from 'npm:@supabase/supabase-js@2';

Deno.serve(async (req) => {
  const db = createClient(
    Deno.env.get('SUPABASE_URL')!,
    Deno.env.get('SUPABASE_SERVICE_ROLE_KEY')!,
  );
  const { before } = await req.json();
  await db.from('drafts').delete().lt('created_at', before);
  return new Response('done');
});
