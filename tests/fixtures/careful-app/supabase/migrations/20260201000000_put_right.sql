-- The first two files are the careless ones. What counts is the state after this one.
alter table public.orders enable row level security;
create policy "People read their orders" on public.orders
  for select using (auth.uid() = customer_id);

drop policy "Everyone sees profiles" on public.profiles;
create policy "People read their profile" on public.profiles
  for select using (auth.uid() = id);
revoke update on public.profiles from anon, authenticated;
grant update (full_name) on public.profiles to authenticated;

drop policy "Service role changes designs" on public.designs;
create policy "Owners keep their designs" on public.designs
  for all using (auth.uid() = owner_id) with check (auth.uid() = owner_id);

drop policy "Helpers join" on public.design_helpers;
create policy "Owners add helpers" on public.design_helpers
  for insert with check (exists (
    select 1 from public.designs d
    where d.id = design_id and d.owner_id = auth.uid()
  ));

drop policy "People read their wishes" on public.wishes;
create policy "People see their wishes" on public.wishes
  for select using (auth.uid() = customer_id);

revoke execute on function public.add_credits(uuid, integer) from public, anon, authenticated;

create or replace function public.new_customer() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  insert into public.profiles (id, full_name, email)
  values (new.id, new.raw_user_meta_data ->> 'full_name', new.email);
  return new;
end;
$$;

drop policy "Photos can be removed" on storage.objects;
create policy "People remove their photos" on storage.objects
  for delete to authenticated
  using (bucket_id = 'photos' and (storage.foldername(name))[1] = auth.uid()::text);
