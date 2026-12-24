import { Resend } from 'resend';
const resend = new Resend(process.env.RESEND_API_KEY);

export default async function handler(req, res) {
  const { to, subject, html } = req.body;
  await resend.emails.send({ from: 'Mug Shop <hello@mugs.example>', to, subject, html });
  res.json({ ok: true });
}
