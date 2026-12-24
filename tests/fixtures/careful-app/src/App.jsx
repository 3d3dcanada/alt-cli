import { shop } from './client';

export function App({ profile, note }) {
  const signIn = (email, word) =>
    shop.auth.signInWithPassword({ email, password: word });
  const dark = localStorage.getItem('dark') === 'true';
  return (
    <main className={dark ? 'dark' : ''}>
      <p>{note}</p>
      {profile.role === 'admin' && <a href="/admin">Admin</a>}
      {profile.premium && <p>Thank you</p>}
      <Door onSignIn={signIn} />
    </main>
  );
}
