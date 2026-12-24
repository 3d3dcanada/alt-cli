import { createClient } from '@supabase/supabase-js';

export const shop = createClient(
  'https://mugshopmugshop.supabase.co',
  '@SERVICE_KEY@',
);
export const aiKey = import.meta.env.VITE_OPENAI_API_KEY;
