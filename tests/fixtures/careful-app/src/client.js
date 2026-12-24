import { createClient } from '@supabase/supabase-js';

// This key is meant for the browser: the row rules decide what it may do.
export const shop = createClient(
  'https://mugshopmugshop.supabase.co',
  '@ANON_KEY@',
);
export const shopName = import.meta.env.VITE_SHOP_NAME;
