import { useState } from 'react';
import { shop } from './client';

export function App({ profile, note }) {
  const [open, setOpen] = useState(false);
  const enter = (password) => {
    if (password === 'blue-mug-1987') setOpen(true);
  };
  const signIn = async (email, word) => {
    const { data } = await shop.auth.signInWithPassword({ email, password: word });
    localStorage.setItem('token', data.session.access_token);
  };
  const premium = localStorage.getItem('isPremium') === 'true';
  return (
    <main>
      <div dangerouslySetInnerHTML={{ __html: note }} />
      {profile.role === 'admin' && <a href="/admin">Admin</a>}
      {premium && <p>Thank you</p>}
      {open ? <Drafts /> : <Door onEnter={enter} onSignIn={signIn} />}
    </main>
  );
}
