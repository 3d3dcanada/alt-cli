create table public.profiles (
  id uuid primary key references auth.users (id) on delete cascade,
  full_name text,
  email text,
  role text not null default 'customer',
  credits integer not null default 0
);
create table public.orders (
  id bigint generated always as identity primary key,
  customer_id uuid references auth.users (id),
  address text,
  total numeric(10, 2),
  paid boolean not null default false
);
create table public.designs (
  id uuid primary key default gen_random_uuid(),
  owner_id uuid references auth.users (id),
  title text
);
create table public.design_helpers (
  design_id uuid references public.designs (id),
  helper_id uuid references auth.users (id)
);
create table public.messages (
  id uuid primary key default gen_random_uuid(),
  design_id uuid references public.designs (id),
  body text
);
create table public.wishes (
  id uuid primary key default gen_random_uuid(),
  customer_id uuid references auth.users (id),
  words text
);
alter table public.profiles enable row level security;
alter table public.designs enable row level security;
alter table public.design_helpers enable row level security;
alter table public.messages enable row level security;
alter table public.wishes enable row level security;
