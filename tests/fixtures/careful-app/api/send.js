import { Resend } from 'resend';
import { checkLimit } from '../lib/limit.js';
import { requireUser } from '../lib/session.js';
const resend = new Resend(process.env.RESEND_API_KEY);

export default async function handler(req, res) {
  const user = await requireUser(req);
  if (!(await checkLimit(user, 5))) return res.status(429).end();
  await resend.emails.send({
    from: 'Mug Shop <hello@mugs.example>',
    to: 'help@mugs.example',
    subject: 'A question from the shop',
    text: String(req.body.message).slice(0, 2000),
  });
  res.json({ ok: true });
}
