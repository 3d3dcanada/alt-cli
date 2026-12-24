import { prisma } from '../lib/prisma.js';
import { requireUser } from '../lib/session.js';

export default async function handler(req, res) {
  const user = await requireUser(req);
  await prisma.profile.update({ where: { id: user.id }, data: { credits: req.body.credits } });
  res.json({ ok: true });
}
