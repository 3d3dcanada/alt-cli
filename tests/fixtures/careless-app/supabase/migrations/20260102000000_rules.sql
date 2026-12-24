create policy "Everyone sees profiles" on public.profiles
  for select using (true);
create policy "People change their profile" on public.profiles
  for update using (auth.uid() = id);

create policy "Service role changes designs" on public.designs
  for all using (true) with check (true);

create policy "Helpers join" on public.design_helpers
  for insert with check (auth.uid() = helper_id);
create policy "Helpers read messages" on public.messages
  for select using (exists (
    select 1 from public.design_helpers h
    where h.design_id = messages.design_id and h.helper_id = auth.uid()
  ));

create policy "People read their wishes" on public.wishes
  for select using (
    customer_id::text = current_setting('request.headers', true)::json ->> 'x-user-id'
  );

create function public.add_credits(p_user uuid, p_count integer) returns void
language sql security definer set search_path = '' as $$
  update public.profiles set credits = credits + p_count where id = p_user;
$$;

create function public.new_customer() returns trigger
language plpgsql security definer set search_path = '' as $$
begin
  insert into public.profiles (id, full_name, email, role)
  values (
    new.id, new.raw_user_meta_data ->> 'full_name', new.email,
    coalesce(new.raw_user_meta_data ->> 'role', 'customer')
  );
  return new;
end;
$$;
create trigger new_customer after insert on auth.users
  for each row execute function public.new_customer();

insert into storage.buckets (id, name, public) values ('photos', 'photos', false);
create policy "Photos can be removed" on storage.objects
  for delete to authenticated using (bucket_id = 'photos');
